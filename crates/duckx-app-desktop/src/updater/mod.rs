//! Headless in-app updater: GitHub Releases check, download, install, relaunch.
//!
//! Ported from the legacy `Duckx-GPUI` prototype (`src/updater.rs`) and rewritten for the new
//! app. No GPUI types live here; the editor drives it from background threads
//! (`editor/update.rs`) and renders it through `gpui-duckx-desktop::UpdateModal`.

mod archive;
mod state;

use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use serde::Deserialize;

pub use state::{UpdateState, load_state, save_state, unix_now};

pub const REPO_OWNER: &str = "Manuree";
pub const REPO_NAME: &str = "Duckx-Canvas";
/// Public repository page shown in Settings → About.
pub const REPO_URL: &str = "https://github.com/Manuree/Duckx-Canvas";
/// Release page opened when the app cannot update itself (read-only install, missing asset).
pub const LATEST_RELEASE_PAGE: &str = "https://github.com/Manuree/Duckx-Canvas/releases/latest";

/// Version compiled into this build (workspace `version`).
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

/// Executable name (without `.exe`) expected inside release archives.
///
/// Release archives ship `duckx-canvas[.exe]` (`scripts/package-windows.ps1` renames the
/// Cargo binary). The updater still accepts `duckx-app-desktop[.exe]` for older archives
/// (see [`ARCHIVE_BINARY_FALLBACKS`]).
pub const RELEASE_BINARY_NAME: &str = "duckx-canvas";
/// Companion CLI binary synced alongside the desktop app when present in a release archive.
pub const CLI_BINARY_NAME: &str = "duckx-cli";
const LICENSE_FILES: &[&str] = &[
    "LICENSE",
    "THIRD_PARTY_NOTICES.md",
    "THIRD_PARTY_LICENSES.md",
];
/// Other executable names accepted inside an archive, in priority order after
/// [`RELEASE_BINARY_NAME`].
pub const ARCHIVE_BINARY_FALLBACKS: &[&str] = &["duckx-app-desktop"];

/// Release asset names per platform.
pub const ASSET_WINDOWS_X64: &str = "duckx-canvas-windows-x64.zip";
pub const ASSET_MACOS_UNIVERSAL: &str = "duckx-canvas-macos-universal.zip";
pub const ASSET_LINUX_X64: &str = "duckx-canvas-linux-x64.tar.gz";

/// Environment variable that turns off the background startup check (CI, offline use).
pub const DISABLE_STARTUP_CHECK_ENV: &str = "DUCKX_NO_UPDATE_CHECK";

const API_TIMEOUT: Duration = Duration::from_secs(20);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
const UPDATE_TEMP_PREFIX: &str = ".duckx-update-";

/// Release asset for this platform.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseAsset {
    pub name: String,
    pub download_url: String,
    pub size: u64,
}

/// The latest published GitHub release.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseInfo {
    pub tag: String,
    pub version: semver::Version,
    pub title: String,
    /// Release notes (GitHub Markdown).
    pub notes: String,
    pub html_url: String,
    /// RFC 3339 timestamp from GitHub, if any.
    pub published_at: Option<String>,
    /// `None` when the release has no archive for this platform.
    pub asset: Option<ReleaseAsset>,
}

impl ReleaseInfo {
    /// `v1.2.3` display label.
    pub fn version_label(&self) -> String {
        format!("v{}", self.version)
    }

    /// Publish date as `YYYY-MM-DD`, if GitHub sent one.
    pub fn published_date(&self) -> Option<String> {
        let raw = self.published_at.as_deref()?;
        chrono::DateTime::parse_from_rfc3339(raw).ok().map(|dt| {
            dt.with_timezone(&chrono::Local)
                .format("%Y-%m-%d")
                .to_string()
        })
    }
}

/// Result of [`check_for_update`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CheckOutcome {
    /// The latest release is newer than [`CURRENT_VERSION`].
    Available(ReleaseInfo),
    /// The running build is the latest release (or newer).
    UpToDate(ReleaseInfo),
}

/// Progress reported by [`apply_update`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ApplyProgress {
    Downloading { downloaded: u64, total: Option<u64> },
    Installing,
}

impl ApplyProgress {
    /// Download fraction in `0.0..=1.0`, when the size is known.
    pub fn fraction(self) -> Option<f32> {
        match self {
            ApplyProgress::Downloading {
                downloaded,
                total: Some(total),
            } if total > 0 => Some((downloaded as f64 / total as f64).clamp(0.0, 1.0) as f32),
            _ => None,
        }
    }
}

/// Why [`apply_update`] did not install.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ApplyError {
    /// The install folder is read-only; the user has to install from the release page.
    NeedsManualInstall,
    Failed(String),
}

impl std::fmt::Display for ApplyError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ApplyError::NeedsManualInstall => {
                write!(
                    f,
                    "The install folder is read-only. Install from the release page."
                )
            }
            ApplyError::Failed(msg) => f.write_str(msg),
        }
    }
}

/// A successful install. The new executable is on disk; the app relaunches it with
/// [`relaunch`] and then quits.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Installed {
    pub version: semver::Version,
    /// Path captured before the swap. On Linux `current_exe()` would point at the deleted inode
    /// afterwards.
    pub relaunch_exe: PathBuf,
}

/// Release asset name for the running platform, or `None` when there is no published build.
pub fn platform_asset_name() -> Option<&'static str> {
    if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
        Some(ASSET_WINDOWS_X64)
    } else if cfg!(target_os = "macos") {
        Some(ASSET_MACOS_UNIVERSAL)
    } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        Some(ASSET_LINUX_X64)
    } else {
        None
    }
}

/// Parses `v1.2.3` / `1.2.3`.
pub fn parse_version(raw: &str) -> Option<semver::Version> {
    semver::Version::parse(raw.trim().trim_start_matches(['v', 'V'])).ok()
}

pub fn current_version() -> semver::Version {
    parse_version(CURRENT_VERSION).unwrap_or_else(|| semver::Version::new(0, 0, 0))
}

pub fn is_newer(remote: &semver::Version, current: &semver::Version) -> bool {
    remote > current
}

#[derive(Debug, Deserialize)]
struct GhRelease {
    tag_name: String,
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    body: Option<String>,
    #[serde(default)]
    html_url: Option<String>,
    #[serde(default)]
    published_at: Option<String>,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    #[serde(default)]
    assets: Vec<GhAsset>,
}

#[derive(Debug, Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: u64,
}

/// Parses a GitHub `releases/latest` JSON body into a [`ReleaseInfo`] for `asset_name`.
fn parse_release(json: &str, asset_name: Option<&str>) -> Result<ReleaseInfo, String> {
    let release: GhRelease =
        serde_json::from_str(json).map_err(|err| format!("Unexpected release data: {err}"))?;
    if release.draft || release.prerelease {
        return Err("The latest release is not published yet.".into());
    }
    let version = parse_version(&release.tag_name)
        .ok_or_else(|| format!("Release tag {} is not a version.", release.tag_name))?;
    let asset = asset_name.and_then(|wanted| {
        release
            .assets
            .iter()
            .find(|asset| asset.name.eq_ignore_ascii_case(wanted))
            .map(|asset| ReleaseAsset {
                name: asset.name.clone(),
                download_url: asset.browser_download_url.clone(),
                size: asset.size,
            })
    });
    Ok(ReleaseInfo {
        title: release
            .name
            .filter(|name| !name.trim().is_empty())
            .unwrap_or_else(|| release.tag_name.clone()),
        tag: release.tag_name,
        version,
        notes: release.body.unwrap_or_default(),
        html_url: release
            .html_url
            .unwrap_or_else(|| LATEST_RELEASE_PAGE.to_string()),
        published_at: release.published_at,
        asset,
    })
}

fn http_client(timeout: Option<Duration>) -> Result<reqwest::blocking::Client, String> {
    let mut builder = reqwest::blocking::Client::builder()
        .user_agent(format!("Duckx-Canvas/{CURRENT_VERSION} (in-app updater)"))
        .connect_timeout(CONNECT_TIMEOUT);
    // `None` disables the overall timeout so large downloads can finish on slow links.
    builder = builder.timeout(timeout);
    builder
        .build()
        .map_err(|err| format!("Network setup failed: {err}"))
}

/// Blocking: fetches the latest GitHub release and compares it with [`CURRENT_VERSION`].
pub fn check_for_update() -> Result<CheckOutcome, String> {
    let client = http_client(Some(API_TIMEOUT))?;
    let response = client
        .get(format!(
            "https://api.github.com/repos/{REPO_OWNER}/{REPO_NAME}/releases/latest"
        ))
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .send()
        .map_err(|err| format!("Could not reach GitHub: {err}"))?;
    let status = response.status();
    if status == reqwest::StatusCode::NOT_FOUND {
        return Err("No published releases yet.".into());
    }
    if status == reqwest::StatusCode::FORBIDDEN || status == reqwest::StatusCode::TOO_MANY_REQUESTS
    {
        return Err("GitHub rate limit reached. Try again later.".into());
    }
    if !status.is_success() {
        return Err(format!("GitHub returned {status}."));
    }
    let body = response
        .text()
        .map_err(|err| format!("Could not read release data: {err}"))?;
    let info = parse_release(&body, platform_asset_name())?;
    if is_newer(&info.version, &current_version()) {
        Ok(CheckOutcome::Available(info))
    } else {
        Ok(CheckOutcome::UpToDate(info))
    }
}

/// Folder holding the running executable.
pub fn install_dir() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
}

fn dir_is_writable(dir: &Path) -> bool {
    if !dir.is_dir() {
        return false;
    }
    let probe = dir.join(".duckx-update-write-probe");
    match fs::write(&probe, b"x") {
        Ok(()) => {
            let _ = fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

/// Blocking: downloads the platform archive, swaps the executable, and syncs `assets/`.
///
/// `on_progress` is called from the calling thread. On success the caller relaunches
/// [`Installed::relaunch_exe`] and quits.
pub fn apply_update(
    info: &ReleaseInfo,
    mut on_progress: impl FnMut(ApplyProgress),
) -> Result<Installed, ApplyError> {
    let asset = info
        .asset
        .as_ref()
        .ok_or_else(|| ApplyError::Failed("This release has no build for your platform.".into()))?;
    let current_exe = std::env::current_exe()
        .and_then(|exe| exe.canonicalize().or(Ok(exe)))
        .map_err(|err| ApplyError::Failed(format!("Could not find the running app: {err}")))?;
    let install_dir = current_exe
        .parent()
        .map(Path::to_path_buf)
        .ok_or_else(|| ApplyError::Failed("Could not find the install folder.".into()))?;
    if !dir_is_writable(&install_dir) {
        return Err(ApplyError::NeedsManualInstall);
    }

    // Stage next to the install so the final rename stays on one volume.
    let temp_dir = tempfile::Builder::new()
        .prefix(UPDATE_TEMP_PREFIX)
        .tempdir_in(&install_dir)
        .or_else(|_| tempfile::tempdir())
        .map_err(|err| ApplyError::Failed(format!("Could not create a temp folder: {err}")))?;

    let archive_path = temp_dir.path().join(&asset.name);
    on_progress(ApplyProgress::Downloading {
        downloaded: 0,
        total: (asset.size > 0).then_some(asset.size),
    });
    download(asset, &archive_path, &mut on_progress).map_err(ApplyError::Failed)?;

    on_progress(ApplyProgress::Installing);
    let extract_dir = temp_dir.path().join("extracted");
    fs::create_dir_all(&extract_dir)
        .map_err(|err| ApplyError::Failed(format!("Could not create a temp folder: {err}")))?;
    let kind = archive::ArchiveKind::from_file_name(&asset.name)
        .ok_or_else(|| ApplyError::Failed(format!("Unsupported archive type: {}", asset.name)))?;
    archive::extract(kind, &archive_path, &extract_dir)
        .map_err(|err| ApplyError::Failed(format!("Could not unpack the update: {err}")))?;

    let (new_binary, payload_root) = archive::find_binary(&extract_dir).ok_or_else(|| {
        ApplyError::Failed(format!(
            "The update archive has no {} executable.",
            executable_file_name(RELEASE_BINARY_NAME)
        ))
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&new_binary, fs::Permissions::from_mode(0o755));
    }

    self_replace::self_replace(&new_binary)
        .map_err(|err| ApplyError::Failed(format!("Could not replace the app: {err}")))?;

    let staged_assets = payload_root.join("assets");
    if staged_assets.is_dir()
        && let Err(err) = sync_assets_dir(&install_dir.join("assets"), &staged_assets)
    {
        // The new executable is already in place; it still starts with the old assets.
        log::warn!("update: could not sync assets: {err}");
    }

    let staged_builtin_plugins = payload_root.join("built-in-plugins");
    if staged_builtin_plugins.is_dir()
        && let Err(err) = sync_dir_atomic(
            &install_dir.join("built-in-plugins"),
            &staged_builtin_plugins,
        )
    {
        log::warn!("update: could not sync built-in-plugins: {err}");
    }

    let cli_name = executable_file_name(CLI_BINARY_NAME);
    let staged_cli = payload_root.join(&cli_name);
    if staged_cli.is_file()
        && let Err(err) = sync_companion_binary(&install_dir.join(&cli_name), &staged_cli)
    {
        // Companion CLI sync is best-effort (for example if an MCP server holds a lock on it).
        log::warn!("update: could not sync {cli_name}: {err}");
    }

    sync_license_files(&install_dir, &payload_root);

    drop(temp_dir);
    Ok(Installed {
        version: info.version.clone(),
        relaunch_exe: current_exe,
    })
}

fn download(
    asset: &ReleaseAsset,
    dest: &Path,
    on_progress: &mut impl FnMut(ApplyProgress),
) -> Result<(), String> {
    let client = http_client(None)?;
    let mut response = client
        .get(&asset.download_url)
        .header(reqwest::header::ACCEPT, "application/octet-stream")
        .send()
        .map_err(|err| format!("Download failed: {err}"))?;
    if !response.status().is_success() {
        return Err(format!(
            "Download failed: GitHub returned {}.",
            response.status()
        ));
    }
    let total = response
        .content_length()
        .or((asset.size > 0).then_some(asset.size));
    let mut file =
        File::create(dest).map_err(|err| format!("Could not save the download: {err}"))?;
    let mut buf = vec![0u8; 64 * 1024];
    let mut downloaded = 0u64;
    loop {
        let read = match response.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(err) if err.kind() == io::ErrorKind::Interrupted => continue,
            Err(err) => return Err(format!("Download interrupted: {err}")),
        };
        file.write_all(&buf[..read])
            .map_err(|err| format!("Could not save the download: {err}"))?;
        downloaded += read as u64;
        on_progress(ApplyProgress::Downloading { downloaded, total });
    }
    file.flush()
        .map_err(|err| format!("Could not save the download: {err}"))?;
    if let Some(total) = total
        && downloaded < total
    {
        return Err("Download ended early. Try again.".into());
    }
    Ok(())
}

/// Starts `exe` as a new detached process.
pub fn relaunch(exe: &Path) -> io::Result<()> {
    Command::new(exe).spawn().map(|_| ())
}

/// Best-effort cleanup of `.duckx-update-*` folders and companion CLI swap leftovers.
pub fn cleanup_stale_staging() {
    let Some(dir) = install_dir() else {
        return;
    };
    let cli_name = executable_file_name(CLI_BINARY_NAME);
    for suffix in ["old", "new"] {
        let stale = dir.join(format!("{cli_name}.{suffix}"));
        if stale.is_file() {
            let _ = fs::remove_file(stale);
        }
    }
    let Ok(entries) = fs::read_dir(&dir) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        if name.to_string_lossy().starts_with(UPDATE_TEMP_PREFIX)
            && entry.file_type().is_ok_and(|ty| ty.is_dir())
        {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

pub(crate) fn executable_file_name(stem: &str) -> String {
    if cfg!(windows) {
        format!("{stem}.exe")
    } else {
        stem.to_string()
    }
}

/// Copies license and third-party notice files from `payload_root` into `install_dir`.
fn sync_license_files(install_dir: &Path, payload_root: &Path) {
    for name in LICENSE_FILES {
        let src = payload_root.join(name);
        if src.is_file()
            && let Err(err) = fs::copy(&src, install_dir.join(name))
        {
            log::warn!("update: could not sync {name}: {err}");
        }
    }
}

/// Installs or replaces a companion executable beside the main binary.
fn sync_companion_binary(dest: &Path, src: &Path) -> io::Result<()> {
    let parent = dest
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "binary parent missing"))?;
    let file_name = dest
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid binary name"))?;
    let staging = parent.join(format!("{file_name}.new"));
    if staging.exists() {
        fs::remove_file(&staging)?;
    }
    fs::copy(src, &staging)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&staging, fs::Permissions::from_mode(0o755));
    }
    if dest.exists() {
        let backup = parent.join(format!("{file_name}.old"));
        let _ = fs::remove_file(&backup);
        if let Err(err) = fs::rename(dest, &backup) {
            let _ = fs::remove_file(&staging);
            return Err(err);
        }
        if let Err(err) = fs::rename(&staging, dest) {
            let _ = fs::rename(&backup, dest);
            let _ = fs::remove_file(&staging);
            return Err(err);
        }
        let _ = fs::remove_file(&backup);
    } else if let Err(err) = fs::rename(&staging, dest) {
        let _ = fs::remove_file(&staging);
        return Err(err);
    }
    Ok(())
}

/// Replaces `dest` with a copy of `src`, keeping the old folder until the swap succeeds.
fn sync_assets_dir(dest: &Path, src: &Path) -> io::Result<()> {
    sync_dir_atomic(dest, src)
}

/// Replaces directory `dest` with a copy of `src` via `<name>.new` / `<name>.old` atomic swap.
fn sync_dir_atomic(dest: &Path, src: &Path) -> io::Result<()> {
    let parent = dest
        .parent()
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "directory parent missing"))?;
    let leaf = dest
        .file_name()
        .and_then(|name| name.to_str())
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid directory name"))?;
    let staging = parent.join(format!("{leaf}.new"));
    if staging.exists() {
        fs::remove_dir_all(&staging)?;
    }
    copy_dir_recursive(src, &staging)?;
    if dest.exists() {
        let backup = parent.join(format!("{leaf}.old"));
        if backup.exists() {
            fs::remove_dir_all(&backup)?;
        }
        fs::rename(dest, &backup)?;
        if let Err(err) = fs::rename(&staging, dest) {
            let _ = fs::rename(&backup, dest);
            return Err(err);
        }
        let _ = fs::remove_dir_all(&backup);
    } else {
        fs::rename(&staging, dest)?;
    }
    Ok(())
}

fn copy_dir_recursive(src: &Path, dest: &Path) -> io::Result<()> {
    fs::create_dir_all(dest)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let target = dest.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir_recursive(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAMPLE: &str = r###"{
        "tag_name": "v0.3.2",
        "name": "Duckx Canvas v0.3.2",
        "body": "## Changes\n- Faster canvas",
        "html_url": "https://github.com/Manuree/Duckx-Canvas/releases/tag/v0.3.2",
        "published_at": "2026-01-02T03:04:05Z",
        "draft": false,
        "prerelease": false,
        "assets": [
            {"name": "duckx-canvas-windows-x64.zip", "browser_download_url": "https://example.com/w.zip", "size": 10},
            {"name": "duckx-canvas-linux-x64.tar.gz", "browser_download_url": "https://example.com/l.tgz", "size": 20}
        ]
    }"###;

    #[test]
    fn current_version_parses() {
        assert!(parse_version(CURRENT_VERSION).is_some());
    }

    #[test]
    fn version_compare_handles_v_prefix() {
        let current = parse_version("0.1.0").unwrap();
        assert!(is_newer(&parse_version("v0.3.2").unwrap(), &current));
        assert!(!is_newer(&parse_version("v0.1.0").unwrap(), &current));
        assert!(!is_newer(&parse_version("0.0.9").unwrap(), &current));
        assert!(parse_version("latest").is_none());
    }

    #[test]
    fn parse_release_picks_platform_asset() {
        let info = parse_release(SAMPLE, Some(ASSET_LINUX_X64)).unwrap();
        assert_eq!(info.version, semver::Version::new(0, 3, 2));
        assert_eq!(info.tag, "v0.3.2");
        assert_eq!(info.title, "Duckx Canvas v0.3.2");
        assert!(info.notes.starts_with("## Changes"));
        let asset = info.asset.unwrap();
        assert_eq!(asset.download_url, "https://example.com/l.tgz");
        assert_eq!(asset.size, 20);

        let none = parse_release(SAMPLE, Some("duckx-canvas-freebsd.zip")).unwrap();
        assert!(none.asset.is_none());
    }

    #[test]
    fn parse_release_rejects_prerelease_and_bad_tags() {
        let pre = SAMPLE.replace("\"prerelease\": false", "\"prerelease\": true");
        assert!(parse_release(&pre, Some(ASSET_LINUX_X64)).is_err());
        let bad = SAMPLE.replace(
            "v0.3.2\",\n        \"name\"",
            "nightly\",\n        \"name\"",
        );
        assert!(parse_release(&bad, Some(ASSET_LINUX_X64)).is_err());
    }

    #[test]
    fn progress_fraction() {
        let p = ApplyProgress::Downloading {
            downloaded: 50,
            total: Some(200),
        };
        assert_eq!(p.fraction(), Some(0.25));
        assert_eq!(
            ApplyProgress::Downloading {
                downloaded: 5,
                total: None
            }
            .fraction(),
            None
        );
        assert_eq!(ApplyProgress::Installing.fraction(), None);
    }

    #[test]
    fn platform_asset_exists_on_supported_targets() {
        #[cfg(any(
            all(target_os = "windows", target_arch = "x86_64"),
            target_os = "macos",
            all(target_os = "linux", target_arch = "x86_64"),
        ))]
        assert!(platform_asset_name().is_some());
    }

    #[test]
    fn sync_assets_replaces_folder() {
        let root = tempfile::tempdir().unwrap();
        let dest = root.path().join("assets");
        fs::create_dir_all(dest.join("old")).unwrap();
        fs::write(dest.join("old/a.txt"), "old").unwrap();
        let src = root.path().join("staged");
        fs::create_dir_all(src.join("icons")).unwrap();
        fs::write(src.join("icons/b.txt"), "new").unwrap();
        sync_assets_dir(&dest, &src).unwrap();
        assert!(!dest.join("old").exists());
        assert_eq!(fs::read_to_string(dest.join("icons/b.txt")).unwrap(), "new");
        assert!(!root.path().join("assets.old").exists());
    }

    #[test]
    fn sync_builtin_plugins_replaces_folder() {
        let root = tempfile::tempdir().unwrap();
        let dest = root.path().join("built-in-plugins");
        fs::create_dir_all(dest.join("hello_plugin")).unwrap();
        fs::write(dest.join("hello_plugin/__init__.py"), "v1").unwrap();
        let src = root.path().join("staged-plugins");
        fs::create_dir_all(src.join("hello_plugin")).unwrap();
        fs::write(src.join("hello_plugin/__init__.py"), "v2").unwrap();
        sync_dir_atomic(&dest, &src).unwrap();
        assert_eq!(
            fs::read_to_string(dest.join("hello_plugin/__init__.py")).unwrap(),
            "v2"
        );
        assert!(!root.path().join("built-in-plugins.old").exists());
        assert!(!root.path().join("built-in-plugins.new").exists());
    }

    #[test]
    fn sync_companion_binary_installs_and_replaces() {
        let root = tempfile::tempdir().unwrap();
        let install_dir = root.path().join("bin");
        let staged_dir = root.path().join("staged");
        fs::create_dir_all(&install_dir).unwrap();
        fs::create_dir_all(&staged_dir).unwrap();

        let cli_name = executable_file_name(CLI_BINARY_NAME);
        let dest = install_dir.join(&cli_name);
        let src_v1 = staged_dir.join("v1");
        let src_v2 = staged_dir.join("v2");
        fs::write(&src_v1, b"cli-v1").unwrap();
        fs::write(&src_v2, b"cli-v2").unwrap();

        sync_companion_binary(&dest, &src_v1).unwrap();
        assert_eq!(fs::read(&dest).unwrap(), b"cli-v1");
        assert!(!install_dir.join(format!("{cli_name}.new")).exists());

        sync_companion_binary(&dest, &src_v2).unwrap();
        assert_eq!(fs::read(&dest).unwrap(), b"cli-v2");
        assert!(!install_dir.join(format!("{cli_name}.new")).exists());
        assert!(!install_dir.join(format!("{cli_name}.old")).exists());
    }

    #[test]
    fn sync_license_files_copies_and_updates() {
        let root = tempfile::tempdir().unwrap();
        let install_dir = root.path().join("bin");
        let payload_dir = root.path().join("payload");
        fs::create_dir_all(&install_dir).unwrap();
        fs::create_dir_all(&payload_dir).unwrap();

        for name in LICENSE_FILES {
            fs::write(payload_dir.join(name), format!("v1-{name}")).unwrap();
        }
        sync_license_files(&install_dir, &payload_dir);
        for name in LICENSE_FILES {
            assert_eq!(
                fs::read_to_string(install_dir.join(name)).unwrap(),
                format!("v1-{name}")
            );
        }

        fs::write(payload_dir.join("LICENSE"), "v2-LICENSE").unwrap();
        sync_license_files(&install_dir, &payload_dir);
        assert_eq!(
            fs::read_to_string(install_dir.join("LICENSE")).unwrap(),
            "v2-LICENSE"
        );
    }

    #[test]
    #[ignore = "requires network access to GitHub"]
    fn check_github_smoke() {
        check_for_update().unwrap();
    }
}
