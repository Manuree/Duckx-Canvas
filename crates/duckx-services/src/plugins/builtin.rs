//! Built-in Python add-on sync & GitHub updater.
//!
//! Built-in add-ons live in the repository under `/built-in-plugins/` and are synced to
//! `<config_dir>/plugins/built-in-plugins/` — completely separate from user-installed
//! `<config_dir>/plugins/external-plugins/`.
//!
//! Update check design:
//! - One lightweight call to `GET /repos/{owner}/{repo}/commits?path={subdir}&sha={branch}&per_page=1`
//!   with `If-None-Match` ETag caching (`304 Not Modified` costs no API quota).
//! - Sync/update always downloads fresh files into a staging directory:
//!   1. Primary: GitHub recursive tree API + `raw.githubusercontent.com/{owner}/{repo}/{sha}/...`
//!      (fast, small, pinned to the exact commit SHA with zero CDN lag).
//!   2. Fallback: `codeload.github.com/{owner}/{repo}/zip/refs/heads/{branch}` extracting only
//!      `*/{subdir}/**` when API requests are rate-limited (`403`/`429`) or the tree is truncated.
//! - Swaps only `plugins/built-in-plugins/`, never touching `plugins/external-plugins/` or user
//!   enable/disable toggles in `plugins_config.json`.

use std::collections::BTreeSet;
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use reqwest::StatusCode;
use reqwest::blocking::Client;
use reqwest::header::{ACCEPT, ETAG, IF_NONE_MATCH, USER_AGENT};
use serde::{Deserialize, Serialize};

use super::manifest::{
    InstalledPlugin, PluginConfig, PluginError, PluginOrigin, builtin_plugins_dir,
    copy_dir_filtered, discover_plugins_in_dir, ensure_plugin_dirs, safe_zip_rel_path,
};

pub const DEFAULT_BUILTIN_REPO_OWNER: &str = "Manuree";
pub const DEFAULT_BUILTIN_REPO_NAME: &str = "Duckx-Canvas";
pub const DEFAULT_BUILTIN_REPO_BRANCH: &str = "main";
pub const DEFAULT_BUILTIN_REPO_SUBDIR: &str = "built-in-plugins";
pub const BUILTIN_SYNC_STATE_FILE: &str = ".builtin-sync.json";

const API_TIMEOUT: Duration = Duration::from_secs(20);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(120);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);

fn http_user_agent() -> String {
    format!("duckx-canvas/{}", env!("CARGO_PKG_VERSION"))
}

fn unix_now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

/// Repository coordinates and HTTP base URLs for syncing built-in plugins.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BuiltinPluginRepo {
    pub owner: String,
    pub repo: String,
    pub branch: String,
    pub subdir: String,
    pub api_base: String,
    pub raw_base: String,
    pub codeload_base: String,
}

impl Default for BuiltinPluginRepo {
    fn default() -> Self {
        Self {
            owner: DEFAULT_BUILTIN_REPO_OWNER.to_string(),
            repo: DEFAULT_BUILTIN_REPO_NAME.to_string(),
            branch: DEFAULT_BUILTIN_REPO_BRANCH.to_string(),
            subdir: DEFAULT_BUILTIN_REPO_SUBDIR.to_string(),
            api_base: "https://api.github.com".to_string(),
            raw_base: "https://raw.githubusercontent.com".to_string(),
            codeload_base: "https://codeload.github.com".to_string(),
        }
    }
}

impl BuiltinPluginRepo {
    /// Returns the default repository config, honoring optional `DUCKX_BUILTIN_PLUGINS_REPO`
    /// (`owner/name`) and `DUCKX_BUILTIN_PLUGINS_BRANCH` overrides.
    pub fn from_env() -> Self {
        let mut cfg = Self::default();
        if let Ok(raw) = std::env::var("DUCKX_BUILTIN_PLUGINS_REPO")
            && let Some((owner, repo)) = raw.trim().split_once('/')
            && !owner.trim().is_empty()
            && !repo.trim().is_empty()
        {
            cfg.owner = owner.trim().to_string();
            cfg.repo = repo.trim().to_string();
        }
        if let Ok(branch) = std::env::var("DUCKX_BUILTIN_PLUGINS_BRANCH") {
            let trimmed = branch.trim();
            if !trimmed.is_empty() {
                cfg.branch = trimmed.to_string();
            }
        }
        cfg
    }

    pub fn repo_slug(&self) -> String {
        format!("{}/{}", self.owner, self.repo)
    }

    fn normalized_subdir(&self) -> String {
        self.subdir.trim_matches('/').replace('\\', "/")
    }
}

/// Source used for the last built-in plugin sync.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BuiltinSyncSource {
    GitHubApi,
    GitHubZip,
    LocalSeed,
}

/// Metadata persisted in `<plugins_dir>/built-in-plugins/.builtin-sync.json`.
///
/// The leading dot ensures `discover_plugins` ignores it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BuiltinPluginSyncState {
    pub repo: String,
    pub branch: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit_sha: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit_date: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit_message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub etag: Option<String>,
    pub synced_at_unix: u64,
    pub source: BuiltinSyncSource,
    #[serde(default)]
    pub plugin_ids: Vec<String>,
}

impl BuiltinPluginSyncState {
    /// Returns the 7-character short commit SHA, if available.
    pub fn short_sha(&self) -> Option<&str> {
        let sha = self.commit_sha.as_deref()?;
        if sha.len() >= 7 {
            Some(&sha[..7])
        } else if !sha.is_empty() {
            Some(sha)
        } else {
            None
        }
    }
}

/// Result of [`check_builtin_plugins_update`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum BuiltinUpdateCheck {
    UpdateAvailable {
        current_sha: Option<String>,
        latest_sha: String,
        commit_date: Option<String>,
        commit_message: Option<String>,
    },
    UpToDate {
        commit_sha: String,
        commit_date: Option<String>,
    },
}

/// Outcome returned by [`update_builtin_plugins`] or [`sync_builtin_plugins_from_local_dir`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BuiltinSyncReport {
    pub state: BuiltinPluginSyncState,
    pub installed: Vec<InstalledPlugin>,
    pub added_ids: Vec<String>,
    pub updated_ids: Vec<String>,
    pub removed_ids: Vec<String>,
    pub already_latest: bool,
}

fn sync_state_path(plugins_dir: &Path) -> PathBuf {
    builtin_plugins_dir(plugins_dir).join(BUILTIN_SYNC_STATE_FILE)
}

/// Loads persisted sync metadata from `<plugins_dir>/built-in-plugins/.builtin-sync.json`.
pub fn load_builtin_sync_state(plugins_dir: &Path) -> Option<BuiltinPluginSyncState> {
    let raw = fs::read_to_string(sync_state_path(plugins_dir)).ok()?;
    serde_json::from_str(&raw).ok()
}

/// Saves sync metadata to `<plugins_dir>/built-in-plugins/.builtin-sync.json`.
pub fn save_builtin_sync_state(
    plugins_dir: &Path,
    state: &BuiltinPluginSyncState,
) -> Result<(), PluginError> {
    let dir = builtin_plugins_dir(plugins_dir);
    fs::create_dir_all(&dir)?;
    let body = serde_json::to_string_pretty(state)
        .map_err(|e| PluginError::Io(format!("Failed to serialize built-in sync state: {e}")))?;
    fs::write(dir.join(BUILTIN_SYNC_STATE_FILE), body)?;
    Ok(())
}

#[derive(Debug, Clone)]
struct LatestCommitInfo {
    sha: String,
    date: Option<String>,
    message: Option<String>,
    etag: Option<String>,
}

#[derive(Deserialize)]
struct GitHubCommitItem {
    sha: String,
    #[serde(default)]
    commit: GitHubCommitMeta,
}

#[derive(Default, Deserialize)]
struct GitHubCommitMeta {
    #[serde(default)]
    message: String,
    #[serde(default)]
    committer: Option<GitHubCommitActor>,
    #[serde(default)]
    author: Option<GitHubCommitActor>,
}

#[derive(Deserialize)]
struct GitHubCommitActor {
    #[serde(default)]
    date: String,
}

#[derive(Deserialize)]
struct GitHubTreeResponse {
    #[serde(default)]
    truncated: bool,
    #[serde(default)]
    tree: Vec<GitHubTreeEntry>,
}

#[derive(Deserialize)]
struct GitHubTreeEntry {
    path: String,
    #[serde(rename = "type")]
    entry_type: String,
}

fn build_http_client(timeout: Duration) -> Result<Client, PluginError> {
    Client::builder()
        .timeout(timeout)
        .connect_timeout(CONNECT_TIMEOUT)
        .user_agent(http_user_agent())
        .build()
        .map_err(|e| PluginError::Io(format!("Failed to build HTTP client: {e}")))
}

enum CommitFetchResult {
    NotModified,
    Commit(LatestCommitInfo),
    RateLimited(String),
}

fn fetch_latest_commit(
    client: &Client,
    repo: &BuiltinPluginRepo,
    if_none_match: Option<&str>,
) -> Result<CommitFetchResult, PluginError> {
    let subdir = repo.normalized_subdir();
    let url = format!(
        "{}/repos/{}/{}/commits?path={}&sha={}&per_page=1",
        repo.api_base.trim_end_matches('/'),
        repo.owner,
        repo.repo,
        subdir,
        repo.branch
    );
    let mut req = client
        .get(&url)
        .header(ACCEPT, "application/vnd.github+json")
        .header(USER_AGENT, http_user_agent());
    if let Some(etag) = if_none_match.filter(|s| !s.trim().is_empty()) {
        req = req.header(IF_NONE_MATCH, etag);
    }

    let resp = req
        .send()
        .map_err(|e| PluginError::Io(format!("Failed to check built-in plugins on GitHub: {e}")))?;

    let status = resp.status();
    if status == StatusCode::NOT_MODIFIED {
        return Ok(CommitFetchResult::NotModified);
    }
    if status == StatusCode::FORBIDDEN || status == StatusCode::TOO_MANY_REQUESTS {
        return Ok(CommitFetchResult::RateLimited(format!(
            "GitHub API rate limit reached (HTTP {status})"
        )));
    }
    if !status.is_success() {
        return Err(PluginError::Io(format!(
            "GitHub returned HTTP {status} when checking built-in plugins at {url}"
        )));
    }

    let etag = resp
        .headers()
        .get(ETAG)
        .and_then(|v| v.to_str().ok())
        .map(ToString::to_string);

    let body = resp
        .bytes()
        .map_err(|e| PluginError::Io(format!("Failed to read GitHub commits response: {e}")))?;
    let items: Vec<GitHubCommitItem> = serde_json::from_slice(&body)
        .map_err(|e| PluginError::Io(format!("Failed to parse GitHub commits response: {e}")))?;
    let Some(first) = items.into_iter().next() else {
        return Err(PluginError::NotFound(format!(
            "No commits found under `{subdir}` on `{}` ({})",
            repo.repo_slug(),
            repo.branch
        )));
    };

    let date = first
        .commit
        .committer
        .or(first.commit.author)
        .map(|a| a.date)
        .filter(|d| !d.trim().is_empty());
    let message = first
        .commit
        .message
        .lines()
        .next()
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .map(ToString::to_string);

    Ok(CommitFetchResult::Commit(LatestCommitInfo {
        sha: first.sha,
        date,
        message,
        etag,
    }))
}

fn has_local_builtin_plugins(plugins_dir: &Path, config: &PluginConfig) -> bool {
    !discover_plugins_in_dir(
        &builtin_plugins_dir(plugins_dir),
        config,
        PluginOrigin::BuiltIn,
        false,
    )
    .is_empty()
}

/// Checks GitHub for updates to `/built-in-plugins/` using a single conditional commits query.
pub fn check_builtin_plugins_update(
    plugins_dir: &Path,
    repo: &BuiltinPluginRepo,
) -> Result<BuiltinUpdateCheck, PluginError> {
    let client = build_http_client(API_TIMEOUT)?;
    let local_state = load_builtin_sync_state(plugins_dir);
    let cfg = PluginConfig::default();
    let local_present = has_local_builtin_plugins(plugins_dir, &cfg);

    let matching_state = local_state.as_ref().filter(|s| {
        local_present
            && s.repo.eq_ignore_ascii_case(&repo.repo_slug())
            && s.branch == repo.branch
            && s.commit_sha.is_some()
    });

    let etag = matching_state.and_then(|s| s.etag.as_deref());
    match fetch_latest_commit(&client, repo, etag)? {
        CommitFetchResult::NotModified => {
            if let Some(state) = matching_state
                && let Some(sha) = state.commit_sha.clone()
            {
                return Ok(BuiltinUpdateCheck::UpToDate {
                    commit_sha: sha,
                    commit_date: state.commit_date.clone(),
                });
            }
            Err(PluginError::Io(
                "GitHub returned 304 Not Modified without a matching local sync state".to_string(),
            ))
        }
        CommitFetchResult::RateLimited(msg) => Err(PluginError::Io(format!(
            "{msg}. Try again later or click Update Built-in to download directly."
        ))),
        CommitFetchResult::Commit(latest) => {
            if let Some(state) = matching_state
                && state.commit_sha.as_deref() == Some(latest.sha.as_str())
            {
                return Ok(BuiltinUpdateCheck::UpToDate {
                    commit_sha: latest.sha,
                    commit_date: latest.date.or_else(|| state.commit_date.clone()),
                });
            }
            Ok(BuiltinUpdateCheck::UpdateAvailable {
                current_sha: local_state.and_then(|s| s.commit_sha),
                latest_sha: latest.sha,
                commit_date: latest.date,
                commit_message: latest.message,
            })
        }
    }
}

/// Freshly downloads and installs all plugins from GitHub's `built-in-plugins/` folder into
/// `<plugins_dir>/built-in-plugins/`.
///
/// Uses the GitHub Tree + Raw CDN API pinned to the latest commit SHA first, and falls back to
/// downloading the branch zip archive if rate-limited (`403`/`429`) or if the tree is truncated.
pub fn update_builtin_plugins(
    plugins_dir: &Path,
    config: &mut PluginConfig,
    repo: &BuiltinPluginRepo,
) -> Result<BuiltinSyncReport, PluginError> {
    let _ = ensure_plugin_dirs(plugins_dir)?;
    let prev_state = load_builtin_sync_state(plugins_dir);
    let stage = new_staging_dir(plugins_dir)?;

    let api_client = build_http_client(API_TIMEOUT)?;
    let download_client = build_http_client(DOWNLOAD_TIMEOUT)?;

    let fetch_outcome = match fetch_latest_commit(&api_client, repo, None) {
        Ok(CommitFetchResult::Commit(commit)) => {
            match stage_via_github_tree_and_raw(
                &api_client,
                &download_client,
                repo,
                &commit.sha,
                &stage,
            ) {
                Ok(()) => Ok((Some(commit), BuiltinSyncSource::GitHubApi)),
                Err(TreeFetchError::FallbackToZip(_reason)) => {
                    let _ = fs::remove_dir_all(&stage);
                    fs::create_dir_all(&stage)?;
                    stage_via_github_zip(&download_client, repo, &stage)
                        .map(|()| (Some(commit), BuiltinSyncSource::GitHubZip))
                }
                Err(TreeFetchError::Fatal(err)) => Err(err),
            }
        }
        Ok(CommitFetchResult::RateLimited(_)) | Ok(CommitFetchResult::NotModified) => {
            stage_via_github_zip(&download_client, repo, &stage)
                .map(|()| (None, BuiltinSyncSource::GitHubZip))
        }
        Err(err) => Err(err),
    };

    let (commit_opt, source) = match fetch_outcome {
        Ok(ok) => ok,
        Err(err) => {
            let _ = fs::remove_dir_all(&stage);
            return Err(err);
        }
    };

    let already_latest = prev_state.as_ref().is_some_and(|prev| {
        commit_opt
            .as_ref()
            .is_some_and(|c| prev.commit_sha.as_deref() == Some(c.sha.as_str()))
            && prev.repo.eq_ignore_ascii_case(&repo.repo_slug())
            && prev.branch == repo.branch
            && has_local_builtin_plugins(plugins_dir, config)
    });

    let commit_sha = commit_opt.as_ref().map(|c| c.sha.clone());
    let commit_date = commit_opt.as_ref().and_then(|c| c.date.clone());
    let commit_message = commit_opt.as_ref().and_then(|c| c.message.clone());
    let etag = commit_opt.as_ref().and_then(|c| c.etag.clone());

    let result = commit_staged_builtin_plugins(
        &stage,
        plugins_dir,
        config,
        repo.repo_slug(),
        repo.branch.clone(),
        commit_sha,
        commit_date,
        commit_message,
        etag,
        source,
        already_latest,
    );
    let _ = fs::remove_dir_all(&stage);
    result
}

/// Syncs built-in plugins from a local directory (for first-run offline seeding, dev testing,
/// and `duckx-cli plugins update-builtin --from-local <dir>`).
pub fn sync_builtin_plugins_from_local_dir(
    src_dir: &Path,
    plugins_dir: &Path,
    config: &mut PluginConfig,
) -> Result<BuiltinSyncReport, PluginError> {
    if !src_dir.is_dir() {
        return Err(PluginError::NotFound(format!(
            "Local built-in plugins directory does not exist: {}",
            src_dir.display()
        )));
    }
    let _ = ensure_plugin_dirs(plugins_dir)?;
    let stage = new_staging_dir(plugins_dir)?;
    let copy_res = copy_dir_filtered(src_dir, &stage);
    if let Err(err) = copy_res {
        let _ = fs::remove_dir_all(&stage);
        return Err(err);
    }

    let repo = BuiltinPluginRepo::from_env();
    let result = commit_staged_builtin_plugins(
        &stage,
        plugins_dir,
        config,
        repo.repo_slug(),
        repo.branch,
        None,
        None,
        Some(format!("Seeded from {}", src_dir.display())),
        None,
        BuiltinSyncSource::LocalSeed,
        false,
    );
    let _ = fs::remove_dir_all(&stage);
    result
}

/// Looks for a bundled or repository-local `built-in-plugins` directory for offline seeding.
pub fn find_local_builtin_plugins_source() -> Option<PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe()
        && let Some(dir) = exe.parent()
    {
        candidates.push(dir.join("built-in-plugins"));
        if let Some(parent) = dir.parent() {
            candidates.push(parent.join("built-in-plugins"));
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.join("built-in-plugins"));
    }
    candidates.into_iter().find(|p| p.is_dir())
}

/// On first run, ensures `built-in-plugins/` and `external-plugins/` exist and seeds
/// `built-in-plugins/` from a bundled or dev-repo `built-in-plugins/` folder if empty.
pub fn seed_builtin_plugins_if_empty(
    plugins_dir: &Path,
    config: &mut PluginConfig,
) -> Option<BuiltinSyncReport> {
    let _ = ensure_plugin_dirs(plugins_dir);
    if load_builtin_sync_state(plugins_dir).is_some()
        || has_local_builtin_plugins(plugins_dir, config)
    {
        return None;
    }
    let src = find_local_builtin_plugins_source()?;
    sync_builtin_plugins_from_local_dir(&src, plugins_dir, config).ok()
}

enum TreeFetchError {
    FallbackToZip(String),
    Fatal(PluginError),
}

fn stage_via_github_tree_and_raw(
    api_client: &Client,
    download_client: &Client,
    repo: &BuiltinPluginRepo,
    commit_sha: &str,
    stage: &Path,
) -> Result<(), TreeFetchError> {
    let tree_url = format!(
        "{}/repos/{}/{}/git/trees/{commit_sha}?recursive=1",
        repo.api_base.trim_end_matches('/'),
        repo.owner,
        repo.repo
    );
    let resp = api_client
        .get(&tree_url)
        .header(ACCEPT, "application/vnd.github+json")
        .header(USER_AGENT, http_user_agent())
        .send()
        .map_err(|e| TreeFetchError::FallbackToZip(format!("Tree API request failed: {e}")))?;

    let status = resp.status();
    if status == StatusCode::FORBIDDEN || status == StatusCode::TOO_MANY_REQUESTS {
        return Err(TreeFetchError::FallbackToZip(format!(
            "GitHub Tree API rate limited (HTTP {status})"
        )));
    }
    if !status.is_success() {
        return Err(TreeFetchError::FallbackToZip(format!(
            "GitHub Tree API returned HTTP {status}"
        )));
    }

    let tree_bytes = resp
        .bytes()
        .map_err(|e| TreeFetchError::FallbackToZip(format!("Failed to read Tree API body: {e}")))?;
    let tree: GitHubTreeResponse = serde_json::from_slice(&tree_bytes)
        .map_err(|e| TreeFetchError::FallbackToZip(format!("Invalid Tree API JSON: {e}")))?;
    if tree.truncated {
        return Err(TreeFetchError::FallbackToZip(
            "GitHub Tree API response was truncated".to_string(),
        ));
    }

    let subdir = repo.normalized_subdir();
    let prefix = format!("{subdir}/");
    let blobs: Vec<(String, PathBuf)> = tree
        .tree
        .into_iter()
        .filter(|e| e.entry_type == "blob")
        .filter_map(|e| {
            let rel_str = e.path.strip_prefix(&prefix)?;
            let rel = safe_zip_rel_path(rel_str).ok()?;
            if !is_allowed_builtin_rel_path(&rel) {
                return None;
            }
            Some((e.path, rel))
        })
        .collect();

    if blobs.is_empty() {
        return Err(TreeFetchError::Fatal(PluginError::NotFound(format!(
            "No plugin files found under `{subdir}` in `{}` at commit {commit_sha}",
            repo.repo_slug()
        ))));
    }

    for (repo_path, rel) in blobs {
        let raw_url = format!(
            "{}/{}/{}/{commit_sha}/{repo_path}",
            repo.raw_base.trim_end_matches('/'),
            repo.owner,
            repo.repo
        );
        let raw_resp = download_client
            .get(&raw_url)
            .header(USER_AGENT, http_user_agent())
            .send()
            .map_err(|e| {
                TreeFetchError::Fatal(PluginError::Io(format!(
                    "Failed downloading `{repo_path}`: {e}"
                )))
            })?;
        if !raw_resp.status().is_success() {
            return Err(TreeFetchError::Fatal(PluginError::Io(format!(
                "Failed downloading `{repo_path}`: HTTP {}",
                raw_resp.status()
            ))));
        }
        let bytes = raw_resp.bytes().map_err(|e| {
            TreeFetchError::Fatal(PluginError::Io(format!(
                "Failed reading `{repo_path}` body: {e}"
            )))
        })?;
        let dest = stage.join(&rel);
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| TreeFetchError::Fatal(PluginError::Io(e.to_string())))?;
        }
        fs::write(&dest, &bytes)
            .map_err(|e| TreeFetchError::Fatal(PluginError::Io(e.to_string())))?;
    }

    Ok(())
}

fn stage_via_github_zip(
    download_client: &Client,
    repo: &BuiltinPluginRepo,
    stage: &Path,
) -> Result<(), PluginError> {
    let zip_url = format!(
        "{}/{}/{}/zip/refs/heads/{}",
        repo.codeload_base.trim_end_matches('/'),
        repo.owner,
        repo.repo,
        repo.branch
    );
    let mut resp = download_client
        .get(&zip_url)
        .header(USER_AGENT, http_user_agent())
        .send()
        .map_err(|e| PluginError::Io(format!("Failed downloading repository archive: {e}")))?;
    if !resp.status().is_success() {
        return Err(PluginError::Io(format!(
            "Failed downloading repository archive: HTTP {}",
            resp.status()
        )));
    }
    let mut zip_bytes = Vec::new();
    resp.read_to_end(&mut zip_bytes)
        .map_err(|e| PluginError::Io(format!("Failed reading archive download: {e}")))?;

    let cursor = std::io::Cursor::new(zip_bytes);
    let mut archive = zip::ZipArchive::new(cursor)
        .map_err(|e| PluginError::InvalidAddon(format!("Invalid repository zip archive: {e}")))?;

    let subdir = repo.normalized_subdir();
    let subdir_parts: Vec<&str> = subdir.split('/').filter(|s| !s.is_empty()).collect();

    for idx in 0..archive.len() {
        let mut entry = archive
            .by_index(idx)
            .map_err(|e| PluginError::InvalidAddon(format!("Bad zip entry: {e}")))?;
        if entry.is_dir() {
            continue;
        }
        let name = entry
            .name()
            .map_err(|e| PluginError::InvalidAddon(format!("Bad zip entry name: {e}")))?
            .into_owned();
        let safe = safe_zip_rel_path(&name)?;
        let comps: Vec<String> = safe
            .components()
            .filter_map(|c| match c {
                Component::Normal(s) => Some(s.to_string_lossy().into_owned()),
                _ => None,
            })
            .collect();
        // Expect `<repo-branch>/<subdir...>/<rel...>`.
        if comps.len() <= subdir_parts.len() + 1 {
            continue;
        }
        let matches_subdir = subdir_parts
            .iter()
            .enumerate()
            .all(|(i, expected)| comps[i + 1] == *expected);
        if !matches_subdir {
            continue;
        }
        let mut rel = PathBuf::new();
        for part in &comps[subdir_parts.len() + 1..] {
            rel.push(part);
        }
        if !is_allowed_builtin_rel_path(&rel) {
            continue;
        }
        let out_path = stage.join(&rel);
        if let Some(parent) = out_path.parent() {
            fs::create_dir_all(parent)?;
        }
        let mut buf = Vec::new();
        entry
            .read_to_end(&mut buf)
            .map_err(|e| PluginError::Io(e.to_string()))?;
        fs::write(&out_path, buf)?;
    }

    Ok(())
}

/// Filters files inside `built-in-plugins/`:
/// - Rejects hidden dotfiles/dirs and junk (`__pycache__`, `.git`, `.venv`, `venv`, `.DS_Store`).
/// - At top level, only `.py` single-file plugins are synced (skips `README.md`, etc.).
/// - Inside plugin subdirectories, keeps all non-junk files (`__init__.py`, helpers, `requirements.txt`, etc.).
fn is_allowed_builtin_rel_path(rel: &Path) -> bool {
    let parts: Vec<&str> = rel
        .components()
        .filter_map(|c| match c {
            Component::Normal(s) => s.to_str(),
            _ => None,
        })
        .collect();
    if parts.is_empty() {
        return false;
    }
    for part in &parts {
        if part.starts_with('.')
            || matches!(
                *part,
                "__pycache__" | ".git" | ".venv" | "venv" | ".DS_Store"
            )
        {
            return false;
        }
    }
    if parts.len() == 1 {
        return Path::new(parts[0])
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("py"));
    }
    true
}

fn prune_non_plugin_stage_entries(stage: &Path) -> Result<(), PluginError> {
    let Ok(entries) = fs::read_dir(stage) else {
        return Ok(());
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
        if name.starts_with('.') || name == "__pycache__" {
            if path.is_dir() {
                let _ = fs::remove_dir_all(&path);
            } else {
                let _ = fs::remove_file(&path);
            }
            continue;
        }
        if path.is_file() {
            let is_py = path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("py"));
            if !is_py {
                let _ = fs::remove_file(&path);
            }
        } else if path.is_dir() && !path.join("__init__.py").is_file() {
            let _ = fs::remove_dir_all(&path);
        }
    }
    Ok(())
}

fn new_staging_dir(plugins_dir: &Path) -> Result<PathBuf, PluginError> {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let stage = plugins_dir.join(format!(".staging-builtin-{}-{nanos}", std::process::id()));
    let _ = fs::remove_dir_all(&stage);
    fs::create_dir_all(&stage)?;
    Ok(stage)
}

#[allow(clippy::too_many_arguments)]
fn commit_staged_builtin_plugins(
    stage: &Path,
    plugins_dir: &Path,
    config: &mut PluginConfig,
    repo_slug: String,
    branch: String,
    commit_sha: Option<String>,
    commit_date: Option<String>,
    commit_message: Option<String>,
    etag: Option<String>,
    source: BuiltinSyncSource,
    already_latest: bool,
) -> Result<BuiltinSyncReport, PluginError> {
    prune_non_plugin_stage_entries(stage)?;

    let staged_plugins = discover_plugins_in_dir(stage, config, PluginOrigin::BuiltIn, false);
    if staged_plugins.is_empty() {
        return Err(PluginError::InvalidAddon(
            "No valid built-in plugins were found in the downloaded package (existing built-in plugins were kept untouched).".to_string(),
        ));
    }

    let builtin_dir = builtin_plugins_dir(plugins_dir);
    let prev_plugins = discover_plugins_in_dir(&builtin_dir, config, PluginOrigin::BuiltIn, false);
    let prev_ids: BTreeSet<String> = prev_plugins.iter().map(|p| p.manifest.id.clone()).collect();
    let new_ids: BTreeSet<String> = staged_plugins
        .iter()
        .map(|p| p.manifest.id.clone())
        .collect();

    let added_ids: Vec<String> = new_ids.difference(&prev_ids).cloned().collect();
    let removed_ids: Vec<String> = prev_ids.difference(&new_ids).cloned().collect();
    let updated_ids: Vec<String> = if already_latest {
        Vec::new()
    } else {
        new_ids.intersection(&prev_ids).cloned().collect()
    };

    // Replace only `plugins/built-in-plugins/`, never touching `plugins/external-plugins/`.
    if builtin_dir.exists() {
        fs::remove_dir_all(&builtin_dir)?;
    }
    if fs::rename(stage, &builtin_dir).is_err() {
        copy_dir_filtered(stage, &builtin_dir)?;
    }

    // Drop stale enable/disable entries only for removed built-in plugins that aren't also external.
    let external_ids: BTreeSet<String> = discover_plugins_in_dir(
        &plugins_dir.join(duckx_core::AppPaths::EXTERNAL_PLUGINS_DIR_NAME),
        config,
        PluginOrigin::External,
        false,
    )
    .into_iter()
    .map(|p| p.manifest.id.to_ascii_lowercase())
    .collect();
    for rid in &removed_ids {
        if !external_ids.contains(&rid.to_ascii_lowercase()) {
            config.enabled.remove(rid);
        }
    }

    let installed = discover_plugins_in_dir(&builtin_dir, config, PluginOrigin::BuiltIn, false);
    let plugin_ids: Vec<String> = installed.iter().map(|p| p.manifest.id.clone()).collect();
    let state = BuiltinPluginSyncState {
        repo: repo_slug,
        branch,
        commit_sha,
        commit_date,
        commit_message,
        etag,
        synced_at_unix: unix_now(),
        source,
        plugin_ids,
    };
    save_builtin_sync_state(plugins_dir, &state)?;

    Ok(BuiltinSyncReport {
        state,
        installed,
        added_ids,
        updated_ids,
        removed_ids,
        already_latest,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};
    use std::thread;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "duckx-builtin-{tag}-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    struct MockResponse {
        status: &'static str,
        content_type: &'static str,
        etag: Option<&'static str>,
        body: Vec<u8>,
    }

    fn spawn_mock_server<F>(handler: F) -> (String, thread::JoinHandle<()>)
    where
        F: Fn(&str, Option<&str>) -> MockResponse + Send + Sync + 'static,
    {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let base = format!("http://{addr}");
        let handler = Arc::new(handler);
        let handle = thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut stream = stream;
                let mut buf = [0u8; 8192];
                let n = stream.read(&mut buf).unwrap_or(0);
                if n == 0 {
                    continue;
                }
                let raw = String::from_utf8_lossy(&buf[..n]);
                let first_line = raw.lines().next().unwrap_or("");
                let path = first_line.split_whitespace().nth(1).unwrap_or("/");
                let if_none_match = raw.lines().find_map(|line| {
                    let (k, v) = line.split_once(':')?;
                    k.trim()
                        .eq_ignore_ascii_case("if-none-match")
                        .then(|| v.trim())
                });
                let resp = handler(path, if_none_match);
                let etag_hdr = resp
                    .etag
                    .map(|e| format!("ETag: {e}\r\n"))
                    .unwrap_or_default();
                let header = format!(
                    "HTTP/1.1 {}\r\nContent-Type: {}\r\n{}Content-Length: {}\r\nConnection: close\r\n\r\n",
                    resp.status,
                    resp.content_type,
                    etag_hdr,
                    resp.body.len()
                );
                let _ = stream.write_all(header.as_bytes());
                let _ = stream.write_all(&resp.body);
                let _ = stream.flush();
            }
        });
        (base, handle)
    }

    fn mock_repo(base: &str) -> BuiltinPluginRepo {
        BuiltinPluginRepo {
            owner: "Manuree".into(),
            repo: "Duckx-Canvas".into(),
            branch: "main".into(),
            subdir: "built-in-plugins".into(),
            api_base: base.to_string(),
            raw_base: base.to_string(),
            codeload_base: base.to_string(),
        }
    }

    fn build_repo_zip(entries: &[(&str, &str)]) -> Vec<u8> {
        let mut cursor = std::io::Cursor::new(Vec::new());
        {
            let mut zw = zip::ZipWriter::new(&mut cursor);
            let opts = zip::write::SimpleFileOptions::default();
            for (name, content) in entries {
                zw.start_file(*name, opts).unwrap();
                zw.write_all(content.as_bytes()).unwrap();
            }
            zw.finish().unwrap();
        }
        cursor.into_inner()
    }

    #[test]
    fn check_and_update_via_mock_github_api_and_raw_preserves_external_and_config() {
        let root = temp_dir("api_sync");
        let plugins_dir = root.join("plugins");
        let (_, external_dir) = ensure_plugin_dirs(&plugins_dir).unwrap();
        fs::write(
            external_dir.join("my_ext.py"),
            "duckx_info = {'id': 'user.ext', 'name': 'User Ext', 'version': '1.0.0'}\n",
        )
        .unwrap();

        let current_sha = Arc::new(Mutex::new("aaa1111222233334444".to_string()));
        let sha_for_srv = Arc::clone(&current_sha);
        let include_second = Arc::new(Mutex::new(false));
        let second_for_srv = Arc::clone(&include_second);

        let (base, _srv) = spawn_mock_server(move |path, inm| {
            let sha = sha_for_srv.lock().unwrap().clone();
            let with_second = *second_for_srv.lock().unwrap();
            let etag = if with_second {
                "\"etag-v2\""
            } else {
                "\"etag-v1\""
            };

            if path.starts_with("/repos/Manuree/Duckx-Canvas/commits") {
                if inm == Some(etag) {
                    return MockResponse {
                        status: "304 Not Modified",
                        content_type: "application/json",
                        etag: Some(etag),
                        body: Vec::new(),
                    };
                }
                let body = serde_json::json!([{
                    "sha": sha,
                    "commit": {
                        "message": "Update built-in plugins\nmore details",
                        "committer": { "date": "2026-12-25T10:00:00Z" }
                    }
                }])
                .to_string();
                MockResponse {
                    status: "200 OK",
                    content_type: "application/json",
                    etag: Some(etag),
                    body: body.into_bytes(),
                }
            } else if path.starts_with("/repos/Manuree/Duckx-Canvas/git/trees/") {
                let mut tree = vec![
                    serde_json::json!({"path": "built-in-plugins/README.md", "type": "blob"}),
                    serde_json::json!({"path": "built-in-plugins/hello_plugin/__init__.py", "type": "blob"}),
                    serde_json::json!({"path": "src/main.rs", "type": "blob"}),
                ];
                if with_second {
                    tree.push(serde_json::json!({"path": "built-in-plugins/extra_tool.py", "type": "blob"}));
                }
                let body = serde_json::json!({"truncated": false, "tree": tree}).to_string();
                MockResponse {
                    status: "200 OK",
                    content_type: "application/json",
                    etag: None,
                    body: body.into_bytes(),
                }
            } else if path.ends_with("/built-in-plugins/hello_plugin/__init__.py") {
                let ver = if with_second { "1.1.0" } else { "1.0.0" };
                MockResponse {
                    status: "200 OK",
                    content_type: "text/plain",
                    etag: None,
                    body: format!(
                        "duckx_info = {{'id': 'demo.hello', 'name': 'Hello', 'version': '{ver}'}}\n"
                    )
                    .into_bytes(),
                }
            } else if path.ends_with("/built-in-plugins/extra_tool.py") {
                MockResponse {
                    status: "200 OK",
                    content_type: "text/plain",
                    etag: None,
                    body:
                        b"duckx_info = {'id': 'demo.extra', 'name': 'Extra', 'version': '0.1.0'}\n"
                            .to_vec(),
                }
            } else {
                MockResponse {
                    status: "404 Not Found",
                    content_type: "text/plain",
                    etag: None,
                    body: b"not found".to_vec(),
                }
            }
        });

        let repo = mock_repo(&base);
        let mut cfg = PluginConfig::default();

        // First check before sync -> UpdateAvailable.
        match check_builtin_plugins_update(&plugins_dir, &repo).unwrap() {
            BuiltinUpdateCheck::UpdateAvailable { latest_sha, .. } => {
                assert_eq!(latest_sha, "aaa1111222233334444");
            }
            other => panic!("expected UpdateAvailable, got {other:?}"),
        }

        // First update installs demo.hello and skips README.md.
        let report1 = update_builtin_plugins(&plugins_dir, &mut cfg, &repo).unwrap();
        assert_eq!(report1.state.source, BuiltinSyncSource::GitHubApi);
        assert_eq!(report1.added_ids, vec!["demo.hello"]);
        assert!(report1.removed_ids.is_empty());
        assert!(!builtin_plugins_dir(&plugins_dir).join("README.md").exists());
        assert!(external_dir.join("my_ext.py").is_file());

        // Disable demo.hello to confirm toggle survives updates.
        cfg.set_enabled("demo.hello", false);

        // Conditional check with matching ETag -> 304 -> UpToDate.
        match check_builtin_plugins_update(&plugins_dir, &repo).unwrap() {
            BuiltinUpdateCheck::UpToDate { commit_sha, .. } => {
                assert_eq!(commit_sha, "aaa1111222233334444");
            }
            other => panic!("expected UpToDate, got {other:?}"),
        }

        // Pressing Update again on the same SHA still reloads cleanly with already_latest=true.
        let report_same = update_builtin_plugins(&plugins_dir, &mut cfg, &repo).unwrap();
        assert!(report_same.already_latest);
        assert!(!cfg.is_enabled("demo.hello"));

        // Advance remote commit with a new plugin -> UpdateAvailable -> adds demo.extra.
        *current_sha.lock().unwrap() = "bbb5555666677778888".to_string();
        *include_second.lock().unwrap() = true;
        match check_builtin_plugins_update(&plugins_dir, &repo).unwrap() {
            BuiltinUpdateCheck::UpdateAvailable { latest_sha, .. } => {
                assert_eq!(latest_sha, "bbb5555666677778888");
            }
            other => panic!("expected UpdateAvailable, got {other:?}"),
        }
        let report2 = update_builtin_plugins(&plugins_dir, &mut cfg, &repo).unwrap();
        assert!(!report2.already_latest);
        assert_eq!(report2.added_ids, vec!["demo.extra"]);
        assert_eq!(report2.updated_ids, vec!["demo.hello"]);
        assert!(!cfg.is_enabled("demo.hello"));
        assert!(external_dir.join("my_ext.py").is_file());

        // Deleting local built-in files makes check report UpdateAvailable again.
        fs::remove_dir_all(builtin_plugins_dir(&plugins_dir).join("hello_plugin")).unwrap();
        fs::remove_file(builtin_plugins_dir(&plugins_dir).join("extra_tool.py")).unwrap();
        assert!(matches!(
            check_builtin_plugins_update(&plugins_dir, &repo).unwrap(),
            BuiltinUpdateCheck::UpdateAvailable { .. }
        ));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn update_falls_back_to_codeload_zip_on_rate_limit() {
        let root = temp_dir("zip_fallback");
        let plugins_dir = root.join("plugins");
        let zip_bytes = build_repo_zip(&[
            ("Duckx-Canvas-main/built-in-plugins/README.md", "# docs"),
            (
                "Duckx-Canvas-main/built-in-plugins/sample_pack/__init__.py",
                "duckx_info = {'id': 'builtin.sample_pack', 'name': 'Sample Pack', 'version': '1.0.0'}\n",
            ),
            (
                "Duckx-Canvas-main/built-in-plugins/empty_dir/notes.txt",
                "should be pruned because no __init__.py",
            ),
            ("Duckx-Canvas-main/Cargo.toml", "[workspace]\n"),
        ]);

        let (base, _srv) = spawn_mock_server(move |path, _| {
            if path.contains("/zip/refs/heads/main") {
                MockResponse {
                    status: "200 OK",
                    content_type: "application/zip",
                    etag: None,
                    body: zip_bytes.clone(),
                }
            } else {
                MockResponse {
                    status: "403 Forbidden",
                    content_type: "application/json",
                    etag: None,
                    body: br#"{"message":"API rate limit exceeded"}"#.to_vec(),
                }
            }
        });

        let repo = mock_repo(&base);
        let mut cfg = PluginConfig::default();
        let report = update_builtin_plugins(&plugins_dir, &mut cfg, &repo).unwrap();
        assert_eq!(report.state.source, BuiltinSyncSource::GitHubZip);
        assert_eq!(report.added_ids, vec!["builtin.sample_pack"]);
        assert!(
            builtin_plugins_dir(&plugins_dir)
                .join("sample_pack")
                .join("__init__.py")
                .is_file()
        );
        assert!(!builtin_plugins_dir(&plugins_dir).join("README.md").exists());
        assert!(!builtin_plugins_dir(&plugins_dir).join("empty_dir").exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn local_sync_and_seed_populate_builtin_without_touching_external() {
        let root = temp_dir("local_seed");
        let src_dir = root.join("repo-builtins");
        fs::create_dir_all(src_dir.join("demo_b")).unwrap();
        fs::write(
            src_dir.join("demo_b").join("__init__.py"),
            "duckx_info = {'id': 'builtin.demo_b', 'name': 'Demo B', 'version': '1.0.0'}\n",
        )
        .unwrap();
        fs::write(src_dir.join("README.md"), "skip me").unwrap();

        let plugins_dir = root.join("plugins");
        let (_, external_dir) = ensure_plugin_dirs(&plugins_dir).unwrap();
        fs::write(
            external_dir.join("ext.py"),
            "duckx_info = {'id': 'user.ext', 'name': 'Ext', 'version': '1.0.0'}\n",
        )
        .unwrap();

        let mut cfg = PluginConfig::default();
        let report = sync_builtin_plugins_from_local_dir(&src_dir, &plugins_dir, &mut cfg).unwrap();
        assert_eq!(report.state.source, BuiltinSyncSource::LocalSeed);
        assert_eq!(report.added_ids, vec!["builtin.demo_b"]);
        assert!(external_dir.join("ext.py").is_file());
        assert!(!builtin_plugins_dir(&plugins_dir).join("README.md").exists());

        let _ = fs::remove_dir_all(&root);
    }
}
