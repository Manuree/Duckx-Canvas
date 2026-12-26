//! Managed Python venv setup, hardware/torch detection, requirement parsing,
//! dependency health inspection, and streaming `pip` installer.
//!
//! Strictly manages **Python packages** (`requirements.txt`). Never downloads AI model weights.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use duckx_core::AppPaths;
use serde::{Deserialize, Serialize};

use super::manifest::{InstalledPlugin, PluginConfig, PluginError};
use super::worker::{PythonInterpreter, detect_python};

/// Target PyTorch wheel backend when installing `torch` / `torchvision` / `torchaudio`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ComputeBackend {
    #[default]
    Auto,
    Cuda128,
    Cuda124,
    Cuda121,
    Cpu,
}

impl ComputeBackend {
    pub const ALL: [Self; 5] = [
        Self::Auto,
        Self::Cuda128,
        Self::Cuda124,
        Self::Cuda121,
        Self::Cpu,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Auto => "auto",
            Self::Cuda128 => "cuda128",
            Self::Cuda124 => "cuda124",
            Self::Cuda121 => "cuda121",
            Self::Cpu => "cpu",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Self::Auto => "Auto (Recommended)",
            Self::Cuda128 => "NVIDIA CUDA 12.8",
            Self::Cuda124 => "NVIDIA CUDA 12.4",
            Self::Cuda121 => "NVIDIA CUDA 12.1",
            Self::Cpu => "CPU Only",
        }
    }

    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "auto" => Some(Self::Auto),
            "cuda" | "cuda128" | "cuda-128" | "cu128" => Some(Self::Cuda128),
            "cuda124" | "cuda-124" | "cu124" => Some(Self::Cuda124),
            "cuda121" | "cuda-121" | "cu121" => Some(Self::Cuda121),
            "cpu" => Some(Self::Cpu),
            _ => None,
        }
    }

    /// Returns the official PyTorch wheel index URL for this backend (or `None` to use PyPI).
    pub fn pytorch_index_url(self) -> Option<&'static str> {
        match self {
            Self::Auto => None,
            Self::Cuda128 => Some("https://download.pytorch.org/whl/cu128"),
            Self::Cuda124 => Some("https://download.pytorch.org/whl/cu124"),
            Self::Cuda121 => Some("https://download.pytorch.org/whl/cu121"),
            Self::Cpu => {
                #[cfg(target_os = "macos")]
                {
                    None
                }
                #[cfg(not(target_os = "macos"))]
                {
                    Some("https://download.pytorch.org/whl/cpu")
                }
            }
        }
    }
}

/// Hardware probe result used to recommend a PyTorch compute backend.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GpuProbeInfo {
    pub recommended_backend: ComputeBackend,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu_name: Option<String>,
}

/// Returns the default managed virtual environment root (`<config_dir>/runtime/venv`).
pub fn managed_venv_dir() -> PathBuf {
    AppPaths::resolve()
        .config_dir()
        .join("runtime")
        .join("venv")
}

/// Returns the Python executable path inside a virtual environment directory.
pub fn managed_venv_python(venv_dir: &Path) -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        venv_dir.join("Scripts").join("python.exe")
    }
    #[cfg(not(target_os = "windows"))]
    {
        venv_dir.join("bin").join("python")
    }
}

fn hide_window(cmd: &mut Command) {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = cmd;
    }
}

/// Detects NVIDIA GPU hardware via `nvidia-smi` (non-fatal if absent).
pub fn detect_gpu_hardware() -> GpuProbeInfo {
    #[cfg(target_os = "macos")]
    {
        GpuProbeInfo {
            recommended_backend: ComputeBackend::Cpu,
            gpu_name: None,
        }
    }
    #[cfg(not(target_os = "macos"))]
    {
        let mut cmd = Command::new("nvidia-smi");
        cmd.args(["--query-gpu=name", "--format=csv,noheader"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        hide_window(&mut cmd);
        if let Ok(output) = cmd.output()
            && output.status.success()
        {
            let stdout = String::from_utf8_lossy(&output.stdout);
            if let Some(first_line) = stdout.lines().map(str::trim).find(|l| !l.is_empty()) {
                return GpuProbeInfo {
                    recommended_backend: ComputeBackend::Cuda128,
                    gpu_name: Some(first_line.to_string()),
                };
            }
        }
        GpuProbeInfo {
            recommended_backend: ComputeBackend::Cpu,
            gpu_name: None,
        }
    }
}

/// Normalizes a Python package name following PEP 503 (`Pillow` -> `pillow`, `a_b.c` -> `a-b-c`).
pub fn canonicalize_pkg_name(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_dash = false;
    for ch in raw.trim().chars() {
        if matches!(ch, '-' | '_' | '.') {
            if !prev_dash && !out.is_empty() {
                out.push('-');
                prev_dash = true;
            }
        } else {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        }
    }
    if out.ends_with('-') {
        out.pop();
    }
    out
}

/// Parsed single line from a `requirements.txt` file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedRequirement {
    pub raw: String,
    pub canonical_name: String,
    pub display_name: String,
    pub constraint: Option<String>,
}

/// Parses a single requirement specification line (returns `None` for comments, blanks, or flags).
pub fn parse_requirement(line: &str) -> Option<ParsedRequirement> {
    let no_comment = line.split('#').next().unwrap_or("").trim();
    if no_comment.is_empty() || no_comment.starts_with('-') {
        return None;
    }
    let no_marker = no_comment.split(';').next().unwrap_or("").trim();
    if no_marker.is_empty() {
        return None;
    }

    let name_end = no_marker
        .find(|c: char| matches!(c, '[' | '>' | '<' | '=' | '!' | '~' | ' ' | '\t'))
        .unwrap_or(no_marker.len());
    let display_name = no_marker[..name_end].trim();
    if display_name.is_empty() {
        return None;
    }
    let canonical_name = canonicalize_pkg_name(display_name);
    if canonical_name.is_empty() {
        return None;
    }

    let mut rest = no_marker[name_end..].trim();
    if rest.starts_with('[')
        && let Some(close) = rest.find(']')
    {
        rest = rest[close + 1..].trim();
    }
    let constraint = (!rest.is_empty()).then(|| rest.to_string());
    Some(ParsedRequirement {
        raw: no_marker.to_string(),
        canonical_name,
        display_name: display_name.to_string(),
        constraint,
    })
}

fn parse_version_tuple(raw: &str) -> Vec<u64> {
    // Strip local build suffix (`+cu124`, `+cpu`) and any trailing prerelease letters.
    let core = raw.trim().split('+').next().unwrap_or("").trim();
    let mut parts = Vec::new();
    for seg in core.split('.') {
        let digits: String = seg.chars().take_while(|c| c.is_ascii_digit()).collect();
        if digits.is_empty() {
            break;
        }
        if let Ok(n) = digits.parse::<u64>() {
            parts.push(n);
        } else {
            break;
        }
    }
    parts
}

/// Compares two numeric version strings (ignoring local build suffixes like `+cu124`).
pub fn compare_versions(a: &str, b: &str) -> Ordering {
    let va = parse_version_tuple(a);
    let vb = parse_version_tuple(b);
    let len = va.len().max(vb.len());
    for i in 0..len {
        let x = va.get(i).copied().unwrap_or(0);
        let y = vb.get(i).copied().unwrap_or(0);
        match x.cmp(&y) {
            Ordering::Equal => continue,
            other => return other,
        }
    }
    Ordering::Equal
}

/// Returns whether `installed` satisfies a comma-separated requirement specifier (`>=2.1.0,<3.0`).
pub fn version_satisfies(installed: &str, constraint: &str) -> bool {
    for raw_clause in constraint.split(',') {
        let clause = raw_clause.trim();
        if clause.is_empty() {
            continue;
        }
        let ok = if let Some(target) = clause.strip_prefix(">=") {
            compare_versions(installed, target) != Ordering::Less
        } else if let Some(target) = clause.strip_prefix("<=") {
            compare_versions(installed, target) != Ordering::Greater
        } else if let Some(target) = clause.strip_prefix("==") {
            compare_versions(installed, target) == Ordering::Equal
        } else if let Some(target) = clause.strip_prefix("!=") {
            compare_versions(installed, target) != Ordering::Equal
        } else if let Some(target) = clause.strip_prefix("~=") {
            let t_parts = parse_version_tuple(target);
            if compare_versions(installed, target) == Ordering::Less {
                false
            } else if t_parts.len() >= 2 {
                let mut upper = t_parts[..t_parts.len() - 1].to_vec();
                if let Some(last) = upper.last_mut() {
                    *last += 1;
                }
                let upper_str = upper
                    .iter()
                    .map(|n| n.to_string())
                    .collect::<Vec<_>>()
                    .join(".");
                compare_versions(installed, &upper_str) == Ordering::Less
            } else {
                true
            }
        } else if let Some(target) = clause.strip_prefix('>') {
            compare_versions(installed, target) == Ordering::Greater
        } else if let Some(target) = clause.strip_prefix('<') {
            compare_versions(installed, target) == Ordering::Less
        } else {
            true
        };
        if !ok {
            return false;
        }
    }
    true
}

/// Health status of a single Python dependency required by one or more add-ons.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum PackageStatus {
    Installed,
    UpdateAvailable { latest: String },
    NeedsUpgrade,
    Missing,
    Unknown,
}

/// Dependency row in a [`RuntimeHealthReport`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PackageHealthEntry {
    pub name: String,
    pub display_name: String,
    pub spec: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installed_version: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_version: Option<String>,
    pub status: PackageStatus,
    #[serde(default)]
    pub required_by: Vec<String>,
}

/// High-level readiness state for one installed Python add-on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AddonHealthKind {
    Ready,
    NeedsSetup,
    UpdateAvailable,
    Error,
    #[default]
    Unknown,
}

/// Per-add-on dependency & load status entry.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AddonHealthReport {
    pub plugin_id: String,
    pub kind: AddonHealthKind,
    pub label: String,
    pub detail: String,
    #[serde(default)]
    pub missing_specs: Vec<String>,
    #[serde(default)]
    pub outdated_specs: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub load_error: Option<String>,
}

/// Full runtime & add-on dependency snapshot returned by [`inspect_runtime_health`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeHealthReport {
    pub python_found: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub python_executable: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub python_version: Option<String>,
    pub is_managed_venv: bool,
    pub managed_venv_exists: bool,
    pub managed_venv_dir: PathBuf,
    pub pip_available: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub torch_version: Option<String>,
    pub cuda_available: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cuda_version: Option<String>,
    pub mps_available: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu_name: Option<String>,
    pub recommended_backend: ComputeBackend,
    pub checked_updates: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default)]
    pub packages: Vec<PackageHealthEntry>,
    #[serde(default)]
    pub addons: Vec<AddonHealthReport>,
}

impl RuntimeHealthReport {
    pub fn missing_specs(&self) -> Vec<String> {
        self.packages
            .iter()
            .filter(|p| {
                matches!(
                    p.status,
                    PackageStatus::Missing | PackageStatus::NeedsUpgrade
                )
            })
            .map(|p| p.spec.clone())
            .collect()
    }

    pub fn outdated_specs(&self) -> Vec<String> {
        self.packages
            .iter()
            .filter(|p| matches!(p.status, PackageStatus::UpdateAvailable { .. }))
            .map(|p| p.spec.clone())
            .collect()
    }

    pub fn addon(&self, plugin_id: &str) -> Option<&AddonHealthReport> {
        self.addons
            .iter()
            .find(|a| a.plugin_id.eq_ignore_ascii_case(plugin_id))
    }

    /// True when an NVIDIA GPU is present, PyTorch is installed, yet CUDA is unavailable (`+cpu`).
    pub fn is_cpu_torch_on_nvidia_gpu(&self) -> bool {
        self.python_found
            && self.torch_version.is_some()
            && !self.cuda_available
            && self.gpu_name.is_some()
            && self.recommended_backend != ComputeBackend::Cpu
    }

    /// Returns a concise single-line summary suitable for Settings → Add-ons → Runtime.
    pub fn summary_line(&self) -> String {
        if !self.python_found {
            return "Python 3.9+ not found".to_string();
        }
        let ver = self.python_version.as_deref().unwrap_or("3.x");
        let env_kind = if self.is_managed_venv {
            "Managed Venv"
        } else {
            "System / Custom"
        };
        let mut parts = vec![format!("Python {ver} ({env_kind})")];
        if let Some(torch) = self.torch_version.as_deref() {
            parts.push(format!("PyTorch {torch}"));
        }
        if self.cuda_available {
            match self.cuda_version.as_deref() {
                Some(c) if !c.is_empty() => parts.push(format!("CUDA {c}")),
                _ => parts.push("CUDA".to_string()),
            }
        } else if self.mps_available {
            parts.push("Apple MPS".to_string());
        } else if self.torch_version.is_some() {
            parts.push("CPU".to_string());
        }
        if let Some(gpu) = self.gpu_name.as_deref() {
            parts.push(gpu.to_string());
        }
        parts.join(" · ")
    }
}

#[derive(Deserialize)]
struct RawPythonProbe {
    executable: String,
    version: String,
    pip_available: bool,
    #[serde(default)]
    installed: BTreeMap<String, String>,
    #[serde(default)]
    torch_version: Option<String>,
    #[serde(default)]
    cuda_available: bool,
    #[serde(default)]
    cuda_version: Option<String>,
    #[serde(default)]
    mps_available: bool,
    #[serde(default)]
    gpu_name: Option<String>,
}

const PYTHON_PROBE_SCRIPT: &str = r#"
import importlib.metadata, importlib.util, json, re, sys
def norm(n):
    return re.sub(r"[-_.]+", "-", n).lower().strip("-")
installed = {}
for dist in importlib.metadata.distributions():
    try:
        name = dist.metadata["Name"]
        if name:
            installed[norm(name)] = str(dist.version)
    except Exception:
        pass
out = {
    "executable": sys.executable,
    "version": f"{sys.version_info.major}.{sys.version_info.minor}.{sys.version_info.micro}",
    "pip_available": importlib.util.find_spec("pip") is not None,
    "installed": installed,
    "torch_version": None,
    "cuda_available": False,
    "cuda_version": None,
    "mps_available": False,
    "gpu_name": None,
}
if "torch" in installed:
    try:
        import torch
        out["torch_version"] = str(getattr(torch, "__version__", installed["torch"]))
        cuda_ok = bool(hasattr(torch, "cuda") and torch.cuda.is_available())
        out["cuda_available"] = cuda_ok
        out["cuda_version"] = getattr(torch.version, "cuda", None)
        if cuda_ok:
            try:
                out["gpu_name"] = str(torch.cuda.get_device_name(0))
            except Exception:
                pass
        out["mps_available"] = bool(
            hasattr(torch.backends, "mps") and torch.backends.mps.is_available()
        )
    except Exception:
        pass
print(json.dumps(out))
"#;

fn probe_installed_packages(interp: &PythonInterpreter) -> Result<RawPythonProbe, String> {
    let mut cmd = Command::new(&interp.executable);
    for arg in &interp.prefix_args {
        cmd.arg(arg);
    }
    cmd.args(["-c", PYTHON_PROBE_SCRIPT])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    hide_window(&mut cmd);
    let output = cmd.output().map_err(|e| e.to_string())?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        return Err(stderr.trim().to_string());
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let last_line = stdout
        .lines()
        .rev()
        .map(str::trim)
        .find(|l| l.starts_with('{'))
        .ok_or_else(|| "Python runtime probe returned invalid output".to_string())?;
    serde_json::from_str(last_line).map_err(|e| format!("Invalid probe JSON: {e}"))
}

#[derive(Deserialize)]
struct PipOutdatedEntry {
    name: String,
    #[serde(default)]
    latest_version: String,
}

fn probe_outdated_packages(interp: &PythonInterpreter) -> BTreeMap<String, String> {
    let mut cmd = Command::new(&interp.executable);
    for arg in &interp.prefix_args {
        cmd.arg(arg);
    }
    cmd.args([
        "-m",
        "pip",
        "list",
        "--outdated",
        "--format=json",
        "--disable-pip-version-check",
    ])
    .stdin(Stdio::null())
    .stdout(Stdio::piped())
    .stderr(Stdio::null());
    hide_window(&mut cmd);
    let Ok(output) = cmd.output() else {
        return BTreeMap::new();
    };
    if !output.status.success() {
        return BTreeMap::new();
    }
    let Ok(entries) = serde_json::from_slice::<Vec<PipOutdatedEntry>>(&output.stdout) else {
        return BTreeMap::new();
    };
    entries
        .into_iter()
        .filter(|e| !e.latest_version.trim().is_empty())
        // `pip list --outdated` queries PyPI, whose torch/torchvision/torchaudio releases differ
        // from the CUDA/CPU wheel index and must move together. Never offer them individually;
        // PyTorch is managed as a set via the compute-backend reinstall action.
        .filter(|e| !is_torch_family(&canonicalize_pkg_name(&e.name)))
        .map(|e| {
            (
                canonicalize_pkg_name(&e.name),
                e.latest_version.trim().to_string(),
            )
        })
        .collect()
}

/// Evaluates package & add-on health from an already-collected installed/outdated map (pure helper
/// ideal for deterministic unit tests).
pub fn evaluate_health_from_snapshot(
    plugins: &[InstalledPlugin],
    installed: Option<&BTreeMap<String, String>>,
    outdated: &BTreeMap<String, String>,
    plugin_load_errors: &BTreeMap<String, String>,
) -> (Vec<PackageHealthEntry>, Vec<AddonHealthReport>) {
    #[derive(Default)]
    struct AggPkg {
        display_name: String,
        spec: String,
        constraints: Vec<String>,
        required_by: BTreeSet<String>,
    }

    let mut agg: BTreeMap<String, AggPkg> = BTreeMap::new();
    let mut addon_reqs: BTreeMap<String, Vec<ParsedRequirement>> = BTreeMap::new();

    for plugin in plugins {
        let mut parsed_list = Vec::new();
        for raw_req in &plugin.manifest.requirements {
            let Some(parsed) = parse_requirement(raw_req) else {
                continue;
            };
            let entry = agg
                .entry(parsed.canonical_name.clone())
                .or_insert_with(|| AggPkg {
                    display_name: parsed.display_name.clone(),
                    spec: parsed.raw.clone(),
                    constraints: Vec::new(),
                    required_by: BTreeSet::new(),
                });
            if let Some(c) = &parsed.constraint
                && !entry.constraints.contains(c)
            {
                entry.constraints.push(c.clone());
                let joined = entry.constraints.join(",");
                entry.spec = if joined.starts_with('@') {
                    format!("{} {joined}", entry.display_name)
                } else {
                    format!("{}{joined}", entry.display_name)
                };
            }
            entry.required_by.insert(plugin.manifest.name.clone());
            parsed_list.push(parsed);
        }
        addon_reqs.insert(plugin.manifest.id.clone(), parsed_list);
    }

    let mut pkg_map: BTreeMap<String, PackageHealthEntry> = BTreeMap::new();
    for (canon, item) in agg {
        let installed_ver = installed.and_then(|m| m.get(&canon)).cloned();
        let latest_ver = outdated.get(&canon).cloned();
        let status = match (installed, installed_ver.as_deref()) {
            (None, _) => PackageStatus::Unknown,
            (Some(_), None) => PackageStatus::Missing,
            (Some(_), Some(ver)) => {
                let constraint = item.constraints.join(",");
                if !constraint.is_empty() && !version_satisfies(ver, &constraint) {
                    PackageStatus::NeedsUpgrade
                } else if let Some(latest) = latest_ver.as_ref()
                    && compare_versions(ver, latest) == Ordering::Less
                {
                    PackageStatus::UpdateAvailable {
                        latest: latest.clone(),
                    }
                } else {
                    PackageStatus::Installed
                }
            }
        };
        pkg_map.insert(
            canon.clone(),
            PackageHealthEntry {
                name: canon,
                display_name: item.display_name,
                spec: item.spec,
                installed_version: installed_ver,
                latest_version: latest_ver,
                status,
                required_by: item.required_by.into_iter().collect(),
            },
        );
    }

    let mut addon_reports = Vec::with_capacity(plugins.len());
    for plugin in plugins {
        let pid = &plugin.manifest.id;
        let load_error = plugin_load_errors.get(pid).cloned();
        let reqs = addon_reqs.get(pid).map(Vec::as_slice).unwrap_or(&[]);

        let mut missing_specs = Vec::new();
        let mut outdated_specs = Vec::new();
        let mut unknown_count = 0usize;

        for req in reqs {
            let Some(ph) = pkg_map.get(&req.canonical_name) else {
                continue;
            };
            match &ph.status {
                PackageStatus::Missing | PackageStatus::NeedsUpgrade => {
                    missing_specs.push(ph.spec.clone());
                }
                PackageStatus::UpdateAvailable { .. } => {
                    outdated_specs.push(ph.spec.clone());
                }
                PackageStatus::Unknown => {
                    unknown_count += 1;
                }
                PackageStatus::Installed => {}
            }
        }

        let (kind, label, detail) = if let Some(err) = load_error.as_deref() {
            (AddonHealthKind::Error, "Error".to_string(), err.to_string())
        } else if !missing_specs.is_empty() {
            let n = missing_specs.len();
            (
                AddonHealthKind::NeedsSetup,
                format!("{n} missing"),
                format!("Missing or outdated: {}", missing_specs.join(", ")),
            )
        } else if unknown_count > 0 {
            (
                AddonHealthKind::Unknown,
                "No Python".to_string(),
                "Set up Python runtime to check dependencies.".to_string(),
            )
        } else if !outdated_specs.is_empty() {
            let n = outdated_specs.len();
            (
                AddonHealthKind::UpdateAvailable,
                format!("{n} update{}", if n == 1 { "" } else { "s" }),
                format!("Updates available: {}", outdated_specs.join(", ")),
            )
        } else {
            (AddonHealthKind::Ready, "Ready".to_string(), String::new())
        };

        addon_reports.push(AddonHealthReport {
            plugin_id: pid.clone(),
            kind,
            label,
            detail,
            missing_specs,
            outdated_specs,
            load_error,
        });
    }

    (pkg_map.into_values().collect(), addon_reports)
}

/// Inspects the active Python runtime, GPU/CUDA/MPS support, and every installed add-on's
/// `requirements.txt` status.
pub fn inspect_runtime_health(
    config: &PluginConfig,
    plugins: &[InstalledPlugin],
    plugin_load_errors: &BTreeMap<String, String>,
    check_updates: bool,
) -> RuntimeHealthReport {
    let venv_dir = managed_venv_dir();
    let venv_py = managed_venv_python(&venv_dir);
    let managed_venv_exists = venv_py.is_file();
    let hw = detect_gpu_hardware();

    let interp = match detect_python(config.python_path.as_deref()) {
        Ok(i) => i,
        Err(err) => {
            let (packages, addons) =
                evaluate_health_from_snapshot(plugins, None, &BTreeMap::new(), plugin_load_errors);
            return RuntimeHealthReport {
                python_found: false,
                python_executable: None,
                python_version: None,
                is_managed_venv: false,
                managed_venv_exists,
                managed_venv_dir: venv_dir,
                pip_available: false,
                torch_version: None,
                cuda_available: false,
                cuda_version: None,
                mps_available: false,
                gpu_name: hw.gpu_name,
                recommended_backend: hw.recommended_backend,
                checked_updates: false,
                error: Some(err.to_string()),
                packages,
                addons,
            };
        }
    };

    let probe = match probe_installed_packages(&interp) {
        Ok(p) => p,
        Err(err) => {
            let (packages, addons) =
                evaluate_health_from_snapshot(plugins, None, &BTreeMap::new(), plugin_load_errors);
            return RuntimeHealthReport {
                python_found: true,
                python_executable: Some(interp.executable),
                python_version: Some(interp.version),
                is_managed_venv: false,
                managed_venv_exists,
                managed_venv_dir: venv_dir,
                pip_available: false,
                torch_version: None,
                cuda_available: false,
                cuda_version: None,
                mps_available: false,
                gpu_name: hw.gpu_name,
                recommended_backend: hw.recommended_backend,
                checked_updates: false,
                error: Some(err),
                packages,
                addons,
            };
        }
    };

    let is_managed_venv =
        managed_venv_exists && same_path_best_effort(Path::new(&probe.executable), &venv_py);

    let outdated = if check_updates && probe.pip_available {
        probe_outdated_packages(&interp)
    } else {
        BTreeMap::new()
    };

    let (packages, addons) = evaluate_health_from_snapshot(
        plugins,
        Some(&probe.installed),
        &outdated,
        plugin_load_errors,
    );

    RuntimeHealthReport {
        python_found: true,
        python_executable: Some(probe.executable),
        python_version: Some(probe.version),
        is_managed_venv,
        managed_venv_exists,
        managed_venv_dir: venv_dir,
        pip_available: probe.pip_available,
        torch_version: probe.torch_version,
        cuda_available: probe.cuda_available,
        cuda_version: probe.cuda_version,
        mps_available: probe.mps_available,
        gpu_name: probe.gpu_name.or(hw.gpu_name),
        recommended_backend: hw.recommended_backend,
        checked_updates: check_updates && probe.pip_available,
        error: None,
        packages,
        addons,
    }
}

fn same_path_best_effort(a: &Path, b: &Path) -> bool {
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(ca), Ok(cb)) => ca == cb,
        _ => a
            .to_string_lossy()
            .eq_ignore_ascii_case(&b.to_string_lossy()),
    }
}

fn run_streaming_command<F: FnMut(&str)>(
    cmd: &mut Command,
    mut on_status: F,
) -> Result<Vec<String>, String> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    hide_window(cmd);

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed spawning process: {e}"))?;
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();

    let (tx, rx) = std::sync::mpsc::channel::<String>();
    if let Some(out) = stdout {
        let tx = tx.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(out).lines().map_while(Result::ok) {
                let _ = tx.send(line);
            }
        });
    }
    if let Some(err) = stderr {
        let tx = tx.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(err).lines().map_while(Result::ok) {
                let _ = tx.send(line);
            }
        });
    }
    drop(tx);

    let mut tail = Vec::new();
    for line in rx {
        let trimmed = line.trim();
        if !trimmed.is_empty() {
            on_status(trimmed);
            tail.push(trimmed.to_string());
            if tail.len() > 24 {
                tail.remove(0);
            }
        }
    }

    let status = child.wait().map_err(|e| format!("Wait failed: {e}"))?;
    if !status.success() {
        let msg = tail
            .iter()
            .rev()
            .take(5)
            .cloned()
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect::<Vec<_>>()
            .join(" | ");
        return Err(if msg.is_empty() {
            format!("Process exited with status {status}")
        } else {
            msg
        });
    }
    Ok(tail)
}

/// Creates (or validates) Duckx Canvas's isolated managed Python virtual environment.
pub fn setup_managed_venv<F: FnMut(&str)>(
    base_python: Option<&str>,
    venv_dir: &Path,
    mut on_status: F,
) -> Result<PythonInterpreter, PluginError> {
    let venv_py = managed_venv_python(venv_dir);
    if !venv_py.is_file() {
        let base = detect_python(base_python)?;
        if let Some(parent) = venv_dir.parent() {
            std::fs::create_dir_all(parent)?;
        }
        on_status(&format!("Creating managed Python {} venv…", base.version));
        let mut cmd = Command::new(&base.executable);
        for arg in &base.prefix_args {
            cmd.arg(arg);
        }
        cmd.args(["-m", "venv"]).arg(venv_dir);
        run_streaming_command(&mut cmd, &mut on_status)
            .map_err(|e| PluginError::Worker(format!("Failed creating venv: {e}")))?;
    }

    let venv_py_str = venv_py.display().to_string();
    let interp = detect_python(Some(&venv_py_str))?;

    // Ensure pip is installed inside the venv.
    if let Ok(probe) = probe_installed_packages(&interp)
        && !probe.pip_available
    {
        on_status("Bootstrapping pip…");
        let mut cmd = Command::new(&interp.executable);
        cmd.args(["-m", "ensurepip", "--upgrade"]);
        let _ = run_streaming_command(&mut cmd, &mut on_status);
    }

    on_status("Upgrading pip…");
    let mut up_cmd = Command::new(&interp.executable);
    up_cmd.args([
        "-m",
        "pip",
        "install",
        "--upgrade",
        "pip",
        "--disable-pip-version-check",
    ]);
    let _ = run_streaming_command(&mut up_cmd, &mut on_status);

    Ok(interp)
}

fn is_torch_family(canonical_name: &str) -> bool {
    matches!(canonical_name, "torch" | "torchvision" | "torchaudio")
}

/// Probe script: prints `torch=<ver>` plus one `broken=<pkg>` line per installed companion
/// (`torchvision`, `torchaudio`) that fails to import or whose compiled ops are not registered
/// (the `operator torchvision::nms does not exist` family of errors).
const TORCH_FAMILY_PROBE: &str = r#"
import importlib.metadata as m
def v(n):
    try:
        return m.version(n)
    except Exception:
        return None
t = v('torch')
if t:
    print('torch=' + t)
    if v('torchvision'):
        try:
            import torch, torchvision
            from torchvision.ops import nms  # noqa: F401
            torch.ops.torchvision.nms
        except Exception:
            print('broken=torchvision')
    if v('torchaudio'):
        try:
            import torchaudio  # noqa: F401
        except Exception:
            print('broken=torchaudio')
"#;

/// Keeps `torchvision` / `torchaudio` binary-compatible with the installed `torch`.
///
/// Any add-on dependency (e.g. `timm`, `depth-pro`) may pull an unpinned `torchvision` from
/// PyPI that does not match the installed (often CUDA) `torch`. Detect that and reinstall the
/// companions together with the exact installed torch release from the selected backend index
/// so pip resolves a matching set. Best-effort: returns `Ok(false)` when nothing was needed.
pub fn sync_torch_family<F: FnMut(&str)>(
    interp: &PythonInterpreter,
    backend: ComputeBackend,
    mut on_status: F,
) -> Result<bool, PluginError> {
    let mut probe = Command::new(&interp.executable);
    for arg in &interp.prefix_args {
        probe.arg(arg);
    }
    probe.args(["-c", TORCH_FAMILY_PROBE]);
    hide_window(&mut probe);
    let Ok(out) = probe.output() else {
        return Ok(false);
    };
    let text = String::from_utf8_lossy(&out.stdout);
    let mut torch_ver = None;
    let mut broken = Vec::new();
    for line in text.lines() {
        if let Some(v) = line.strip_prefix("torch=") {
            torch_ver = Some(v.trim().to_string());
        } else if let Some(p) = line.strip_prefix("broken=") {
            broken.push(p.trim().to_string());
        }
    }
    let Some(torch_ver) = torch_ver else {
        return Ok(false);
    };
    if broken.is_empty() {
        return Ok(false);
    }

    let base_ver = torch_ver
        .split('+')
        .next()
        .unwrap_or(&torch_ver)
        .to_string();
    let resolved = match backend {
        ComputeBackend::Auto => {
            // Prefer the backend the installed torch was built for.
            if let Some((_, local)) = torch_ver.split_once('+') {
                ComputeBackend::ALL
                    .into_iter()
                    .find(|b| b.pytorch_index_url().is_some_and(|u| u.ends_with(local)))
                    .unwrap_or_else(|| detect_gpu_hardware().recommended_backend)
            } else {
                detect_gpu_hardware().recommended_backend
            }
        }
        explicit => explicit,
    };

    on_status(&format!(
        "Repairing {} to match torch {torch_ver}…",
        broken.join(", ")
    ));
    let mut cmd = Command::new(&interp.executable);
    for arg in &interp.prefix_args {
        cmd.arg(arg);
    }
    cmd.args([
        "-m",
        "pip",
        "install",
        "--prefer-binary",
        "--disable-pip-version-check",
        "--force-reinstall",
    ]);
    if let Some(index_url) = resolved.pytorch_index_url() {
        cmd.args(["--index-url", index_url]);
    }
    cmd.arg(format!("torch=={base_ver}"));
    for pkg in &broken {
        cmd.arg(pkg);
    }
    // Do not re-resolve unrelated packages (numpy, pillow, ...).
    cmd.arg("--no-deps");
    run_streaming_command(&mut cmd, &mut on_status)
        .map_err(|e| PluginError::Worker(format!("torch family repair failed: {e}")))?;
    Ok(true)
}

/// Installs (or upgrades) Python package requirements into `interp` via `pip`.
///
/// Splits PyTorch-family packages (`torch`, `torchvision`, `torchaudio`) onto the official
/// PyTorch wheel index when a CUDA/CPU index is selected so Windows/Linux users get the proper
/// GPU wheel instead of PyPI's CPU-only default.
pub fn install_requirements<F: FnMut(&str)>(
    interp: &PythonInterpreter,
    requirements: &[String],
    backend: ComputeBackend,
    upgrade: bool,
    mut on_status: F,
) -> Result<String, PluginError> {
    let mut seen = BTreeSet::new();
    let mut torch_specs = Vec::new();
    let mut other_specs = Vec::new();

    for raw in requirements {
        let Some(parsed) = parse_requirement(raw) else {
            continue;
        };
        if !seen.insert(parsed.raw.to_ascii_lowercase()) {
            continue;
        }
        if is_torch_family(&parsed.canonical_name) {
            torch_specs.push(parsed.raw);
        } else {
            other_specs.push(parsed.raw);
        }
    }

    if torch_specs.is_empty() && other_specs.is_empty() {
        return Ok("No Python packages to install.".to_string());
    }

    let resolved_backend = match backend {
        ComputeBackend::Auto => detect_gpu_hardware().recommended_backend,
        explicit => explicit,
    };

    let total = torch_specs.len() + other_specs.len();

    if !torch_specs.is_empty() {
        if let Some(index_url) = resolved_backend.pytorch_index_url() {
            on_status(&format!(
                "Installing {} ({})…",
                torch_specs.join(", "),
                resolved_backend.label()
            ));
            let mut cmd = Command::new(&interp.executable);
            for arg in &interp.prefix_args {
                cmd.arg(arg);
            }
            cmd.args([
                "-m",
                "pip",
                "install",
                "--prefer-binary",
                "--disable-pip-version-check",
                "--index-url",
                index_url,
            ]);
            if upgrade {
                cmd.arg("--upgrade");
            }
            for spec in &torch_specs {
                cmd.arg(spec);
            }
            run_streaming_command(&mut cmd, &mut on_status)
                .map_err(|e| PluginError::Worker(format!("pip install failed: {e}")))?;
        } else {
            other_specs.splice(0..0, torch_specs);
        }
    }

    if !other_specs.is_empty() {
        on_status(&format!("Installing {}…", other_specs.join(", ")));
        let mut cmd = Command::new(&interp.executable);
        for arg in &interp.prefix_args {
            cmd.arg(arg);
        }
        cmd.args([
            "-m",
            "pip",
            "install",
            "--prefer-binary",
            "--disable-pip-version-check",
        ]);
        if upgrade {
            cmd.arg("--upgrade");
        }
        for spec in &other_specs {
            cmd.arg(spec);
        }
        run_streaming_command(&mut cmd, &mut on_status)
            .map_err(|e| PluginError::Worker(format!("pip install failed: {e}")))?;
    }

    // A dependency may have dragged in a torchvision/torchaudio that does not match torch.
    sync_torch_family(interp, resolved_backend, &mut on_status)?;

    Ok(format!(
        "{} {total} package(s) ({}).",
        if upgrade { "Updated" } else { "Installed" },
        resolved_backend.label()
    ))
}

/// Cleanly uninstalls any existing `torch` (e.g. a higher-versioned PyPI `+cpu` wheel) and
/// reinstalls PyTorch strictly from the requested compute backend index.
pub fn reinstall_torch_backend<F: FnMut(&str)>(
    interp: &PythonInterpreter,
    backend: ComputeBackend,
    mut on_status: F,
) -> Result<String, PluginError> {
    let resolved_backend = match backend {
        ComputeBackend::Auto => detect_gpu_hardware().recommended_backend,
        explicit => explicit,
    };

    on_status("Removing existing PyTorch wheel…");
    let mut un_cmd = Command::new(&interp.executable);
    for arg in &interp.prefix_args {
        un_cmd.arg(arg);
    }
    un_cmd.args([
        "-m",
        "pip",
        "uninstall",
        "-y",
        "--disable-pip-version-check",
        "torch",
    ]);
    let _ = run_streaming_command(&mut un_cmd, &mut on_status);

    on_status(&format!(
        "Installing PyTorch ({})…",
        resolved_backend.label()
    ));
    let mut inst_cmd = Command::new(&interp.executable);
    for arg in &interp.prefix_args {
        inst_cmd.arg(arg);
    }
    inst_cmd.args([
        "-m",
        "pip",
        "install",
        "--prefer-binary",
        "--disable-pip-version-check",
    ]);
    if let Some(index_url) = resolved_backend.pytorch_index_url() {
        inst_cmd.args(["--index-url", index_url]);
    }
    inst_cmd.arg("torch");
    run_streaming_command(&mut inst_cmd, &mut on_status)
        .map_err(|e| PluginError::Worker(format!("PyTorch reinstall failed: {e}")))?;

    sync_torch_family(interp, resolved_backend, &mut on_status)?;

    Ok(format!(
        "Reinstalled PyTorch ({}).",
        resolved_backend.label()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugins::manifest::{PluginManifest, PluginOrigin, PluginSource};

    fn fake_plugin(id: &str, name: &str, reqs: &[&str]) -> InstalledPlugin {
        InstalledPlugin {
            manifest: PluginManifest {
                id: id.into(),
                name: name.into(),
                version: "1.0.0".into(),
                author: "Test".into(),
                category: "AI".into(),
                description: String::new(),
                entry: format!("{id}.py"),
                python_requires: String::new(),
                capabilities: Vec::new(),
                requirements: reqs.iter().map(|s| (*s).to_string()).collect(),
            },
            source: PluginSource::SingleFile {
                entry: PathBuf::from(format!("{id}.py")),
            },
            origin: PluginOrigin::BuiltIn,
            enabled: true,
            warning: None,
        }
    }

    #[test]
    fn parse_requirement_and_pep503_normalize() {
        let p =
            parse_requirement("  Pillow[webp]>=10.0.0 ; python_version >= '3.9' # img").unwrap();
        assert_eq!(p.canonical_name, "pillow");
        assert_eq!(p.display_name, "Pillow");
        assert_eq!(p.constraint.as_deref(), Some(">=10.0.0"));

        let s = parse_requirement("scikit_image==0.24.0").unwrap();
        assert_eq!(s.canonical_name, "scikit-image");
        assert!(parse_requirement("# comment").is_none());
        assert!(parse_requirement("--index-url https://evil.example").is_none());
    }

    #[test]
    fn version_comparison_handles_cuda_suffix_and_operators() {
        assert!(version_satisfies("2.6.0+cu124", ">=2.1.0"));
        assert!(!version_satisfies("0.25.0", ">=0.28.0"));
        assert!(version_satisfies("10.4.0", ">=10.0.0,<11.0"));
        assert!(!version_satisfies("11.0.0", ">=10.0.0,<11.0"));
        assert!(version_satisfies("1.26.4", "~=1.24"));
        assert!(version_satisfies("1.24.5", "~=1.24.0"));
        assert!(!version_satisfies("1.26.4", "~=1.24.0"));
        assert!(!version_satisfies("2.0.0", "~=1.24"));
        assert_eq!(compare_versions("2.6.0+cu124", "2.6.0"), Ordering::Equal);
    }

    #[test]
    fn evaluate_health_classifies_ready_missing_upgrade_update_and_error() {
        let plugins = vec![
            fake_plugin("a.ready", "Ready Plugin", &["numpy>=1.24.0"]),
            fake_plugin(
                "b.missing",
                "Missing Plugin",
                &["torch>=2.1.0", "diffusers>=0.28.0"],
            ),
            fake_plugin("c.update", "Update Plugin", &["pillow>=10.0.0"]),
            fake_plugin("d.broken", "Broken Plugin", &[]),
        ];

        let mut installed = BTreeMap::new();
        installed.insert("numpy".to_string(), "1.26.4".to_string());
        installed.insert("diffusers".to_string(), "0.25.0".to_string());
        installed.insert("pillow".to_string(), "10.2.0".to_string());

        let mut outdated = BTreeMap::new();
        outdated.insert("pillow".to_string(), "11.0.0".to_string());

        let mut load_errors = BTreeMap::new();
        load_errors.insert("d.broken".to_string(), "SyntaxError: bad code".to_string());

        let (pkgs, addons) =
            evaluate_health_from_snapshot(&plugins, Some(&installed), &outdated, &load_errors);

        let by_name = |n: &str| pkgs.iter().find(|p| p.name == n).unwrap();
        assert_eq!(by_name("numpy").status, PackageStatus::Installed);
        assert_eq!(by_name("torch").status, PackageStatus::Missing);
        assert_eq!(by_name("diffusers").status, PackageStatus::NeedsUpgrade);
        assert_eq!(
            by_name("pillow").status,
            PackageStatus::UpdateAvailable {
                latest: "11.0.0".to_string()
            }
        );

        let by_id = |id: &str| addons.iter().find(|a| a.plugin_id == id).unwrap();
        assert_eq!(by_id("a.ready").kind, AddonHealthKind::Ready);
        assert_eq!(by_id("b.missing").kind, AddonHealthKind::NeedsSetup);
        assert_eq!(by_id("b.missing").missing_specs.len(), 2);
        assert_eq!(by_id("c.update").kind, AddonHealthKind::UpdateAvailable);
        assert_eq!(by_id("d.broken").kind, AddonHealthKind::Error);
    }

    #[test]
    fn evaluate_health_preserves_space_before_direct_url_at_sign() {
        let plugins = vec![fake_plugin(
            "ext.git_pkg",
            "Git Plugin",
            &["my-pkg @ git+https://example.com/repo"],
        )];
        let mut installed = BTreeMap::new();
        installed.insert("my-pkg".to_string(), "0.1.0".to_string());

        let (pkgs, _) = evaluate_health_from_snapshot(
            &plugins,
            Some(&installed),
            &BTreeMap::new(),
            &BTreeMap::new(),
        );
        assert_eq!(pkgs.len(), 1);
        assert_eq!(pkgs[0].spec, "my-pkg @ git+https://example.com/repo");
        assert_eq!(pkgs[0].status, PackageStatus::Installed);
    }
}
