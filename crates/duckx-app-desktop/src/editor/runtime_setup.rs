//! Desktop background tasks for Python runtime health inspection, managed venv setup,
//! and one-click `pip install` for Python add-on dependencies.
//!
//! Strictly manages Python packages — never downloads AI model weights.

use std::sync::mpsc;

use duckx_services::plugins::{
    AddonHealthKind, ComputeBackend, PackageStatus, RuntimeHealthReport, detect_python,
    inspect_runtime_health, install_requirements, managed_venv_dir, managed_venv_python,
    reinstall_torch_backend, setup_managed_venv,
};
use gpui::Context;
use gpui_duckx::{AddonHealthUi, PackageHealthUi, RuntimePackageProps, SnackbarKind};

use super::Editor;

pub(crate) struct RuntimeSetupUiState {
    pub(crate) health: Option<RuntimeHealthReport>,
    pub(crate) checking: bool,
    pub(crate) busy: bool,
    pub(crate) task_label: String,
    pub(crate) backend: ComputeBackend,
    pub(crate) check_attempted: bool,
    pub(crate) task_gen: u64,
}

impl Default for RuntimeSetupUiState {
    fn default() -> Self {
        Self {
            health: None,
            checking: false,
            busy: false,
            task_label: String::new(),
            backend: ComputeBackend::Auto,
            check_attempted: false,
            task_gen: 0,
        }
    }
}

pub(crate) fn map_addon_health_ui(kind: AddonHealthKind) -> AddonHealthUi {
    match kind {
        AddonHealthKind::Ready => AddonHealthUi::Ready,
        AddonHealthKind::NeedsSetup => AddonHealthUi::NeedsSetup,
        AddonHealthKind::UpdateAvailable => AddonHealthUi::UpdateAvailable,
        AddonHealthKind::Error => AddonHealthUi::Error,
        AddonHealthKind::Unknown => AddonHealthUi::Unknown,
    }
}

pub(crate) fn build_runtime_package_props(
    health: Option<&RuntimeHealthReport>,
) -> Vec<RuntimePackageProps> {
    let Some(report) = health else {
        return Vec::new();
    };
    report
        .packages
        .iter()
        .map(|p| RuntimePackageProps {
            name: p.display_name.clone().into(),
            spec: p.spec.clone().into(),
            installed_version: p.installed_version.clone().map(Into::into),
            latest_version: p.latest_version.clone().map(Into::into),
            status: match &p.status {
                PackageStatus::Installed => PackageHealthUi::Installed,
                PackageStatus::UpdateAvailable { .. } => PackageHealthUi::UpdateAvailable,
                PackageStatus::NeedsUpgrade => PackageHealthUi::NeedsUpgrade,
                PackageStatus::Missing => PackageHealthUi::Missing,
                PackageStatus::Unknown => PackageHealthUi::Unknown,
            },
            required_by: p.required_by.join(", ").into(),
        })
        .collect()
}

impl Editor {
    pub(crate) fn maybe_probe_runtime_health(&mut self, cx: &mut Context<Self>) {
        if !self.ai.models_plugins.runtime.check_attempted
            && !self.ai.models_plugins.runtime.checking
            && !self.ai.models_plugins.runtime.busy
        {
            self.spawn_runtime_health_probe(false, false, cx);
        }
    }

    pub(crate) fn spawn_runtime_health_probe(
        &mut self,
        check_updates: bool,
        notify_on_result: bool,
        cx: &mut Context<Self>,
    ) {
        if self.ai.models_plugins.runtime.checking {
            return;
        }
        self.ai.models_plugins.runtime.checking = true;
        self.ai.models_plugins.runtime.check_attempted = true;
        let cfg = self.ai.plugin_config.clone();
        let plugins = self.ai.installed_plugins.clone();
        let load_errors = self.ai.plugin_load_errors.clone();

        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let report = inspect_runtime_health(&cfg, &plugins, &load_errors, check_updates);
            let _ = tx.send(report);
        });

        cx.spawn(async move |this, cx| {
            let report = loop {
                match rx.try_recv() {
                    Ok(r) => break Some(r),
                    Err(mpsc::TryRecvError::Empty) => {
                        cx.background_executor()
                            .timer(std::time::Duration::from_millis(40))
                            .await;
                    }
                    Err(mpsc::TryRecvError::Disconnected) => break None,
                }
            };
            let _ = this.update(cx, |this, cx| {
                this.ai.models_plugins.runtime.checking = false;
                if let Some(report) = report {
                    let missing = report.missing_specs().len();
                    let updates = report.outdated_specs().len();
                    let ok = report.python_found;
                    let summary = report.summary_line();
                    this.ai.models_plugins.runtime.health = Some(report);
                    if notify_on_result {
                        if !ok {
                            this.show_toast(
                                SnackbarKind::Warning,
                                "Python 3.9+ not found. Click Setup Managed Venv or browse to Python.",
                                cx,
                            );
                        } else if check_updates {
                            this.show_toast(
                                SnackbarKind::Info,
                                if updates == 0 {
                                    format!("{summary} · All add-on packages are up to date.")
                                } else {
                                    format!("{summary} · {updates} package update(s) available.")
                                },
                                cx,
                            );
                        } else if missing > 0 {
                            this.show_toast(
                                SnackbarKind::Warning,
                                format!("{summary} · {missing} package(s) missing or outdated."),
                                cx,
                            );
                        } else {
                            this.show_toast(SnackbarKind::Success, format!("Ready · {summary}"), cx);
                        }
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn spawn_setup_managed_venv(&mut self, cx: &mut Context<Self>) {
        if self.ai.models_plugins.runtime.busy {
            return;
        }
        self.ai.models_plugins.runtime.busy = true;
        self.ai.models_plugins.runtime.task_gen =
            self.ai.models_plugins.runtime.task_gen.wrapping_add(1);
        let task_id = self.ai.models_plugins.runtime.task_gen;
        self.ai.models_plugins.runtime.task_label = "Preparing managed Python venv…".to_string();

        let base_py = self.ai.plugin_config.python_path.clone();
        let venv_dir = managed_venv_dir();
        let (tx, rx) = mpsc::channel::<Result<Result<String, String>, String>>();

        std::thread::spawn(move || {
            let res = setup_managed_venv(base_py.as_deref(), &venv_dir, |line| {
                let _ = tx.send(Ok(Err(line.to_string())));
            });
            match res {
                Ok(interp) => {
                    let _ = tx.send(Ok(Ok(format!(
                        "Managed Python {} venv ready ({})",
                        interp.version, interp.executable
                    ))));
                }
                Err(err) => {
                    let _ = tx.send(Err(err.to_string()));
                }
            }
        });

        cx.spawn(async move |this, cx| {
            let mut final_res: Option<Result<String, String>> = None;
            loop {
                let mut saw_progress = false;
                loop {
                    match rx.try_recv() {
                        Ok(Ok(Err(status))) => {
                            saw_progress = true;
                            let _ = this.update(cx, |this, cx| {
                                if this.ai.models_plugins.runtime.task_gen == task_id {
                                    this.ai.models_plugins.runtime.task_label = status;
                                    cx.notify();
                                }
                            });
                        }
                        Ok(Ok(Ok(done_msg))) => {
                            final_res = Some(Ok(done_msg));
                            break;
                        }
                        Ok(Err(err_msg)) => {
                            final_res = Some(Err(err_msg));
                            break;
                        }
                        Err(mpsc::TryRecvError::Empty) => break,
                        Err(mpsc::TryRecvError::Disconnected) => {
                            final_res = Some(Err("Venv setup cancelled".to_string()));
                            break;
                        }
                    }
                }
                if final_res.is_some() {
                    break;
                }
                let wait_ms = if saw_progress { 40 } else { 80 };
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(wait_ms))
                    .await;
            }
            let _ = this.update(cx, |this, cx| {
                if this.ai.models_plugins.runtime.task_gen != task_id {
                    return;
                }
                this.ai.models_plugins.runtime.busy = false;
                this.ai.models_plugins.runtime.task_label.clear();
                match final_res {
                    Some(Ok(msg)) => {
                        // Switch to auto-detected managed venv.
                        this.ai.plugin_config.python_path = None;
                        this.ai.models_plugins.python_path_draft.clear();
                        let _ = this.ai.plugin_config.save();
                        this.ai.python_worker.shutdown();
                        this.nodes.node_errors.clear();
                        this.nodes.engine.invalidate_cache();
                        this.show_toast(SnackbarKind::Success, msg, cx);
                        this.spawn_runtime_health_probe(false, false, cx);
                        this.spawn_plugin_schema_sync(None, cx);
                    }
                    Some(Err(err)) => {
                        this.show_toast(SnackbarKind::Error, err, cx);
                    }
                    None => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn spawn_install_requirements(
        &mut self,
        specs: Vec<String>,
        upgrade: bool,
        cx: &mut Context<Self>,
    ) {
        if self.ai.models_plugins.runtime.busy || specs.is_empty() {
            return;
        }
        self.ai.models_plugins.runtime.busy = true;
        self.ai.models_plugins.runtime.task_gen =
            self.ai.models_plugins.runtime.task_gen.wrapping_add(1);
        let task_id = self.ai.models_plugins.runtime.task_gen;
        self.ai.models_plugins.runtime.task_label = if upgrade {
            format!("Updating {} package(s)…", specs.len())
        } else {
            format!("Installing {} package(s)…", specs.len())
        };

        let configured_py = self.ai.plugin_config.python_path.clone();
        let backend = self.ai.models_plugins.runtime.backend;
        let venv_dir = managed_venv_dir();
        let venv_py = managed_venv_python(&venv_dir);

        let (tx, rx) = mpsc::channel::<Result<Result<String, String>, String>>();
        std::thread::spawn(move || {
            let interp = if configured_py
                .as_deref()
                .map(str::trim)
                .is_some_and(|s| !s.is_empty())
            {
                detect_python(configured_py.as_deref())
            } else if venv_py.is_file() {
                let s = venv_py.display().to_string();
                detect_python(Some(&s))
            } else {
                setup_managed_venv(None, &venv_dir, |line| {
                    let _ = tx.send(Ok(Err(line.to_string())));
                })
            };

            let interp = match interp {
                Ok(i) => i,
                Err(err) => {
                    let _ = tx.send(Err(err.to_string()));
                    return;
                }
            };

            let res = install_requirements(&interp, &specs, backend, upgrade, |line| {
                let _ = tx.send(Ok(Err(line.to_string())));
            });
            match res {
                Ok(msg) => {
                    let _ = tx.send(Ok(Ok(msg)));
                }
                Err(err) => {
                    let _ = tx.send(Err(err.to_string()));
                }
            }
        });

        cx.spawn(async move |this, cx| {
            let mut final_res: Option<Result<String, String>> = None;
            loop {
                loop {
                    match rx.try_recv() {
                        Ok(Ok(Err(status))) => {
                            let _ = this.update(cx, |this, cx| {
                                if this.ai.models_plugins.runtime.task_gen == task_id {
                                    this.ai.models_plugins.runtime.task_label = status;
                                    cx.notify();
                                }
                            });
                        }
                        Ok(Ok(Ok(msg))) => {
                            final_res = Some(Ok(msg));
                            break;
                        }
                        Ok(Err(err_msg)) => {
                            final_res = Some(Err(err_msg));
                            break;
                        }
                        Err(mpsc::TryRecvError::Empty) => break,
                        Err(mpsc::TryRecvError::Disconnected) => {
                            final_res = Some(Err("Package installation cancelled".to_string()));
                            break;
                        }
                    }
                }
                if final_res.is_some() {
                    break;
                }
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(60))
                    .await;
            }

            let _ = this.update(cx, |this, cx| {
                if this.ai.models_plugins.runtime.task_gen != task_id {
                    return;
                }
                this.ai.models_plugins.runtime.busy = false;
                this.ai.models_plugins.runtime.task_label.clear();
                match final_res {
                    Some(Ok(msg)) => {
                        this.ai.python_worker.shutdown();
                        this.nodes.node_errors.clear();
                        this.nodes.engine.invalidate_cache();
                        this.show_toast(SnackbarKind::Success, msg, cx);
                        this.spawn_runtime_health_probe(false, false, cx);
                        this.spawn_plugin_schema_sync(None, cx);
                    }
                    Some(Err(err)) => {
                        this.show_toast(SnackbarKind::Error, err, cx);
                        this.spawn_runtime_health_probe(false, false, cx);
                    }
                    None => {}
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn spawn_reinstall_torch_backend(&mut self, cx: &mut Context<Self>) {
        if self.ai.models_plugins.runtime.busy {
            return;
        }
        self.ai.models_plugins.runtime.busy = true;
        self.ai.models_plugins.runtime.task_gen =
            self.ai.models_plugins.runtime.task_gen.wrapping_add(1);
        let task_id = self.ai.models_plugins.runtime.task_gen;
        self.ai.models_plugins.runtime.task_label = "Switching PyTorch backend…".to_string();

        let configured_py = self.ai.plugin_config.python_path.clone();
        let backend = self.ai.models_plugins.runtime.backend;
        let venv_dir = managed_venv_dir();
        let venv_py = managed_venv_python(&venv_dir);

        let (tx, rx) = mpsc::channel::<Result<Result<String, String>, String>>();
        std::thread::spawn(move || {
            let interp = if configured_py
                .as_deref()
                .map(str::trim)
                .is_some_and(|s| !s.is_empty())
            {
                detect_python(configured_py.as_deref())
            } else if venv_py.is_file() {
                let s = venv_py.display().to_string();
                detect_python(Some(&s))
            } else {
                setup_managed_venv(None, &venv_dir, |line| {
                    let _ = tx.send(Ok(Err(line.to_string())));
                })
            };

            let interp = match interp {
                Ok(i) => i,
                Err(err) => {
                    let _ = tx.send(Err(err.to_string()));
                    return;
                }
            };

            let res = reinstall_torch_backend(&interp, backend, |line| {
                let _ = tx.send(Ok(Err(line.to_string())));
            });
            match res {
                Ok(msg) => {
                    let _ = tx.send(Ok(Ok(msg)));
                }
                Err(err) => {
                    let _ = tx.send(Err(err.to_string()));
                }
            }
        });

        cx.spawn(async move |this, cx| {
            let mut final_res: Option<Result<String, String>> = None;
            loop {
                loop {
                    match rx.try_recv() {
                        Ok(Ok(Err(status))) => {
                            let _ = this.update(cx, |this, cx| {
                                if this.ai.models_plugins.runtime.task_gen == task_id {
                                    this.ai.models_plugins.runtime.task_label = status;
                                    cx.notify();
                                }
                            });
                        }
                        Ok(Ok(Ok(msg))) => {
                            final_res = Some(Ok(msg));
                            break;
                        }
                        Ok(Err(err_msg)) => {
                            final_res = Some(Err(err_msg));
                            break;
                        }
                        Err(mpsc::TryRecvError::Empty) => break,
                        Err(mpsc::TryRecvError::Disconnected) => {
                            final_res = Some(Err("PyTorch switch cancelled".to_string()));
                            break;
                        }
                    }
                }
                if final_res.is_some() {
                    break;
                }
                cx.background_executor()
                    .timer(std::time::Duration::from_millis(60))
                    .await;
            }

            let _ = this.update(cx, |this, cx| {
                if this.ai.models_plugins.runtime.task_gen != task_id {
                    return;
                }
                this.ai.models_plugins.runtime.busy = false;
                this.ai.models_plugins.runtime.task_label.clear();
                match final_res {
                    Some(Ok(msg)) => {
                        this.ai.python_worker.shutdown();
                        this.nodes.node_errors.clear();
                        this.nodes.engine.invalidate_cache();
                        this.show_toast(SnackbarKind::Success, msg, cx);
                        this.spawn_runtime_health_probe(false, false, cx);
                        this.spawn_plugin_schema_sync(None, cx);
                    }
                    Some(Err(err)) => {
                        this.show_toast(SnackbarKind::Error, err, cx);
                        this.spawn_runtime_health_probe(false, false, cx);
                    }
                    None => {}
                }
                cx.notify();
            });
        })
        .detach();
    }
}
