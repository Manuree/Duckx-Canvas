//! Concise Runtime Setup & Add-on Dependency Health cards for `AddonsSection::Runtime`.

use gpui::{IntoElement, ParentElement, Styled, div, px};
use gpui_duckx_primitives::{
    Badge, Button, ButtonSize, Column, Divider, Dropdown, DropdownOption, Frame, Icon,
    NumberInput, Row, SurfaceKind, Text, TextInput,
};
use gpui_duckx_theme::{Density, Theme};

use super::{
    ModelsPluginsEvent, ModelsPluginsEventCallback, ModelsPluginsProps, PackageHealthUi,
    RuntimePackageProps,
};

const BACKEND_OPTIONS: &[(&str, &str)] = &[
    ("auto", "Auto (Recommended)"),
    ("cuda128", "NVIDIA CUDA 12.8"),
    ("cuda124", "NVIDIA CUDA 12.4"),
    ("cuda121", "NVIDIA CUDA 12.1"),
    ("cpu", "CPU Only"),
];

pub(super) fn render_python_env_card(
    props: &ModelsPluginsProps,
    on_event: &Option<ModelsPluginsEventCallback>,
    theme: &Theme,
    density: Density,
) -> impl IntoElement {
    let missing_count = props
        .runtime_packages
        .iter()
        .filter(|p| matches!(p.status, PackageHealthUi::Missing | PackageHealthUi::NeedsUpgrade))
        .count();
    let update_count = props
        .runtime_packages
        .iter()
        .filter(|p| matches!(p.status, PackageHealthUi::UpdateAvailable))
        .count();
    let installed_count = props
        .runtime_packages
        .iter()
        .filter(|p| {
            matches!(
                p.status,
                PackageHealthUi::Installed | PackageHealthUi::UpdateAvailable
            )
        })
        .count();

    Column::new()
        .gap_medium()
        .fill()
        .theme(theme.clone())
        .density(density)
        .child(render_setup_card(
            props,
            missing_count,
            on_event,
            theme,
            density,
        ))
        .child(render_packages_card(
            props,
            installed_count,
            missing_count,
            update_count,
            on_event,
            theme,
            density,
        ))
}

fn render_setup_card(
    props: &ModelsPluginsProps,
    missing_count: usize,
    on_event: &Option<ModelsPluginsEventCallback>,
    theme: &Theme,
    density: Density,
) -> Frame {
    let (status_label, status_color, status_icon, status_spin) = if props.runtime_busy {
        ("Working…", theme.accent, "loader", true)
    } else if !props.runtime_probed || props.runtime_checking {
        ("Checking…", theme.text.muted, "loader", true)
    } else if !props.runtime_python_found {
        ("Python Missing", theme.status.error, "circle-x", false)
    } else if props.runtime_cpu_torch_on_gpu {
        ("CPU PyTorch", theme.status.warning, "alert-triangle", false)
    } else if missing_count > 0 {
        ("Setup Needed", theme.status.warning, "alert-circle", false)
    } else {
        ("Ready", theme.status.success, "circle-check", false)
    };

    let mut refresh_btn = Button::icon_square("refresh")
        .id("mp-py-refresh")
        .size(ButtonSize::Medium)
        .ghost()
        .disabled(props.runtime_busy || props.runtime_checking)
        .tooltip("Refresh runtime & dependency status")
        .theme(theme.clone())
        .density(density);
    if let Some(cb) = on_event {
        let f = cb.clone();
        refresh_btn = refresh_btn.on_click(move |w, cx| f(ModelsPluginsEvent::CheckPython, w, cx));
    }

    let mut check_updates_btn = Button::new("Check Updates")
        .id("mp-py-check-updates")
        .icon("arrow-up")
        .size(ButtonSize::Medium)
        .disabled(props.runtime_busy || props.runtime_checking || !props.runtime_python_found)
        .theme(theme.clone())
        .density(density);
    if let Some(cb) = on_event {
        let f = cb.clone();
        check_updates_btn =
            check_updates_btn.on_click(move |w, cx| f(ModelsPluginsEvent::CheckPackageUpdates, w, cx));
    }

    // Primary one-click CTA adapts to what the user actually needs next.
    let primary_cta = if !props.runtime_managed_venv_exists && props.python_path.trim().is_empty() {
        let mut btn = Button::new(if props.runtime_busy {
            "Setting up…"
        } else {
            "Setup Managed Venv"
        })
        .id("mp-py-setup-venv")
        .icon("sparkles")
        .primary()
        .size(ButtonSize::Medium)
        .disabled(props.runtime_busy)
        .theme(theme.clone())
        .density(density);
        if let Some(cb) = on_event {
            let f = cb.clone();
            btn = btn.on_click(move |w, cx| f(ModelsPluginsEvent::SetupManagedVenv, w, cx));
        }
        btn
    } else if props.runtime_cpu_torch_on_gpu {
        let mut btn = Button::new(if props.runtime_busy {
            "Switching…"
        } else {
            "Switch to CUDA"
        })
        .id("mp-py-switch-cuda")
        .icon("cpu")
        .primary()
        .size(ButtonSize::Medium)
        .disabled(props.runtime_busy)
        .theme(theme.clone())
        .density(density);
        if let Some(cb) = on_event {
            let f = cb.clone();
            btn = btn.on_click(move |w, cx| f(ModelsPluginsEvent::ReinstallTorchBackend, w, cx));
        }
        btn
    } else if missing_count > 0 {
        let mut btn = Button::new(if props.runtime_busy {
            "Installing…"
        } else {
            "Install Missing"
        })
        .id("mp-py-install-missing")
        .icon("download")
        .primary()
        .size(ButtonSize::Medium)
        .disabled(props.runtime_busy)
        .theme(theme.clone())
        .density(density);
        if let Some(cb) = on_event {
            let f = cb.clone();
            btn = btn.on_click(move |w, cx| f(ModelsPluginsEvent::InstallAllMissingDeps, w, cx));
        }
        btn
    } else {
        let mut btn = Button::new(if props.runtime_checking {
            "Checking…"
        } else {
            "Check Runtime"
        })
        .id("mp-py-check")
        .icon("player-play")
        .size(ButtonSize::Medium)
        .disabled(props.runtime_busy || props.runtime_checking)
        .theme(theme.clone())
        .density(density);
        if let Some(cb) = on_event {
            let f = cb.clone();
            btn = btn.on_click(move |w, cx| f(ModelsPluginsEvent::CheckPython, w, cx));
        }
        btn
    };

    let backend_items: Vec<DropdownOption> = BACKEND_OPTIONS
        .iter()
        .map(|(v, label)| DropdownOption::new(*v, *label))
        .collect();
    let mut backend_dd = Dropdown::new(
        "mp-py-backend",
        backend_items,
        Some(props.runtime_backend.clone()),
    )
    .disabled(props.runtime_busy)
    .theme(theme.clone())
    .density(density);
    if let Some(cb) = on_event {
        let f = cb.clone();
        backend_dd = backend_dd.on_select(move |v, w, cx| {
            f(ModelsPluginsEvent::RuntimeBackendChanged(v), w, cx);
        });
    }

    let mut py_input = TextInput::new("mp-py-path", props.python_path.clone())
        .mono(true)
        .placeholder("Auto (uses Duckx managed venv if created, else system python)")
        .clearable(true)
        .theme(theme.clone())
        .density(density);
    if let Some(cb) = on_event {
        let f = cb.clone();
        py_input =
            py_input.on_change(move |v, w, cx| f(ModelsPluginsEvent::PythonPathChanged(v), w, cx));
    }

    let mut browse_btn = Button::icon_square("folder-open")
        .id("mp-py-browse")
        .size(ButtonSize::Medium)
        .ghost()
        .tooltip("Select Python executable…")
        .theme(theme.clone())
        .density(density);
    if let Some(cb) = on_event {
        let f = cb.clone();
        browse_btn =
            browse_btn.on_click(move |w, cx| f(ModelsPluginsEvent::BrowsePythonPath, w, cx));
    }

    let mut lru_input = NumberInput::new(
        "mp-py-max-models",
        props.max_loaded_models as f32,
        1.0..=16.0,
    )
    .step(1.0)
    .integer()
    .theme(theme.clone())
    .density(density);
    if let Some(cb) = on_event {
        let f = cb.clone();
        lru_input = lru_input.on_change(move |v, w, cx| {
            f(
                ModelsPluginsEvent::SetMaxLoadedModels(v.round().clamp(1.0, 16.0) as u32),
                w,
                cx,
            );
        });
    }

    let mut card = Frame::medium()
        .surface(SurfaceKind::Field)
        .bordered(true)
        .fill_width()
        .theme(theme.clone())
        .density(density)
        .child(
            Row::new()
                .fill()
                .wrap()
                .justify_between()
                .gap_small()
                .theme(theme.clone())
                .density(density)
                .child(
                    Row::new()
                        .wrap()
                        .gap_small()
                        .theme(theme.clone())
                        .density(density)
                        .child(
                            Text::new("Python Sidecar Runtime")
                                .md()
                                .medium()
                                .primary()
                                .theme(theme.clone()),
                        )
                        .child(
                            Badge::new(status_label)
                                .icon(status_icon)
                                .icon_spin(status_spin)
                                .color(status_color)
                                .filled(true)
                                .theme(theme.clone())
                                .density(density),
                        ),
                )
                .child(
                    Row::new()
                        .gap_small()
                        .theme(theme.clone())
                        .density(density)
                        .child(refresh_btn)
                        .child(check_updates_btn)
                        .child(primary_cta),
                ),
        );

    let summary_text = if !props.runtime_task_label.trim().is_empty() && props.runtime_busy {
        props.runtime_task_label.clone()
    } else if !props.runtime_python_summary.trim().is_empty() {
        props.runtime_python_summary.clone()
    } else if !props.runtime_error.trim().is_empty() {
        props.runtime_error.clone()
    } else {
        "Click Check Runtime or Setup Managed Venv to inspect Python and GPU support.".into()
    };
    card = card.child(
        Text::new(summary_text)
            .sm()
            .color(if !props.runtime_python_found && props.runtime_probed && !props.runtime_busy {
                theme.status.error
            } else if props.runtime_busy {
                theme.accent
            } else {
                theme.text.secondary
            })
            .theme(theme.clone()),
    );

    if props.runtime_cpu_torch_on_gpu && !props.runtime_busy {
        card = card.child(
            Text::new(
                "NVIDIA GPU detected, but CPU-only PyTorch is installed. Click Switch to CUDA to reinstall PyTorch with CUDA 12.8.",
            )
            .xs()
            .color(theme.status.warning)
            .theme(theme.clone()),
        );
    }

    card = card.child(
        Row::new()
            .fill()
            .wrap()
            .justify_between()
            .gap_small()
            .theme(theme.clone())
            .density(density)
            .child(
                Text::new("PyTorch Compute Backend")
                    .sm()
                    .primary()
                    .theme(theme.clone()),
            )
            .child(div().w(super::density_width(210.0, density)).child(backend_dd)),
    );

    let mut path_row = Row::new()
        .fill()
        .gap_small()
        .theme(theme.clone())
        .density(density)
        .child(div().flex_1().min_w_0().child(py_input))
        .child(browse_btn);
    if props.runtime_managed_venv_exists && !props.runtime_is_managed_venv {
        let mut use_venv_btn = Button::new("Use Managed")
            .id("mp-py-use-venv")
            .size(ButtonSize::Medium)
            .disabled(props.runtime_busy)
            .theme(theme.clone())
            .density(density);
        if let Some(cb) = on_event {
            let f = cb.clone();
            use_venv_btn =
                use_venv_btn.on_click(move |w, cx| f(ModelsPluginsEvent::UseManagedVenv, w, cx));
        }
        path_row = path_row.child(use_venv_btn);
    }

    card.child(Divider::horizontal().theme(theme.clone()))
        .child(path_row)
        .child(
            Row::new()
                .fill()
                .wrap()
                .justify_between()
                .gap_small()
                .theme(theme.clone())
                .density(density)
                .child(
                    Text::new("Warm Models in VRAM (LRU Limit)")
                        .sm()
                        .primary()
                        .theme(theme.clone()),
                )
                .child(lru_input),
        )
}

fn render_packages_card(
    props: &ModelsPluginsProps,
    installed_count: usize,
    missing_count: usize,
    update_count: usize,
    on_event: &Option<ModelsPluginsEventCallback>,
    theme: &Theme,
    density: Density,
) -> Frame {
    let mut header_left = Row::new()
        .wrap()
        .gap_small()
        .theme(theme.clone())
        .density(density)
        .child(
            Text::new("Add-on Dependencies")
                .md()
                .medium()
                .primary()
                .theme(theme.clone()),
        );
    if !props.runtime_packages.is_empty() {
        header_left = header_left.child(
            Badge::new(format!("{installed_count} installed"))
                .color(theme.status.success)
                .filled(true)
                .theme(theme.clone())
                .density(density),
        );
        if missing_count > 0 {
            header_left = header_left.child(
                Badge::new(format!("{missing_count} missing"))
                    .color(theme.status.warning)
                    .filled(true)
                    .theme(theme.clone())
                    .density(density),
            );
        }
        if update_count > 0 {
            header_left = header_left.child(
                Badge::new(format!("{update_count} update{}", if update_count == 1 { "" } else { "s" }))
                    .color(theme.accent)
                    .filled(true)
                    .theme(theme.clone())
                    .density(density),
            );
        }
    }

    let mut header_right = Row::new()
        .gap_small()
        .theme(theme.clone())
        .density(density);
    if update_count > 0 {
        let mut up_btn = Button::new("Update All")
            .id("mp-pkgs-update-all")
            .icon("arrow-up")
            .size(ButtonSize::Small)
            .disabled(props.runtime_busy)
            .theme(theme.clone())
            .density(density);
        if let Some(cb) = on_event {
            let f = cb.clone();
            up_btn =
                up_btn.on_click(move |w, cx| f(ModelsPluginsEvent::UpdateOutdatedPackages, w, cx));
        }
        header_right = header_right.child(up_btn);
    }
    if missing_count > 0 {
        let mut inst_btn = Button::new("Install All")
            .id("mp-pkgs-install-all")
            .icon("download")
            .primary()
            .size(ButtonSize::Small)
            .disabled(props.runtime_busy)
            .theme(theme.clone())
            .density(density);
        if let Some(cb) = on_event {
            let f = cb.clone();
            inst_btn =
                inst_btn.on_click(move |w, cx| f(ModelsPluginsEvent::InstallAllMissingDeps, w, cx));
        }
        header_right = header_right.child(inst_btn);
    }

    let mut card = Frame::medium()
        .surface(SurfaceKind::Field)
        .bordered(true)
        .fill_width()
        .theme(theme.clone())
        .density(density)
        .child(
            Row::new()
                .fill()
                .wrap()
                .justify_between()
                .gap_small()
                .theme(theme.clone())
                .density(density)
                .child(header_left)
                .child(header_right),
        );

    if props.runtime_packages.is_empty() {
        card = card.child(
            Text::new("No installed add-ons declare extra Python packages.")
                .sm()
                .muted()
                .theme(theme.clone()),
        );
    } else {
        for (idx, pkg) in props.runtime_packages.iter().enumerate() {
            card = card
                .child(Divider::horizontal().theme(theme.clone()))
                .child(render_package_row(idx, pkg, props.runtime_busy, on_event, theme, density));
        }
    }

    card.child(Divider::horizontal().theme(theme.clone())).child(
        Row::new()
            .fill()
            .gap_small()
            .theme(theme.clone())
            .density(density)
            .child(
                Icon::new("info-circle")
                    .size(px(14.0))
                    .color(theme.text.muted)
                    .theme(theme.clone()),
            )
            .child(
                div().flex_1().min_w_0().child(
                    Text::new(
                        "Python packages install automatically here. AI model weights (.safetensors, VAE) are never downloaded automatically — click the (i) icon on any AI node to see where to download them.",
                    )
                    .xs()
                    .muted()
                    .theme(theme.clone()),
                ),
            ),
    )
}

fn render_package_row(
    idx: usize,
    pkg: &RuntimePackageProps,
    runtime_busy: bool,
    on_event: &Option<ModelsPluginsEventCallback>,
    theme: &Theme,
    density: Density,
) -> impl IntoElement {
    let (badge_text, badge_color, badge_icon, action_label, upgrade_flag) = match pkg.status {
        PackageHealthUi::Installed => (
            pkg.installed_version
                .clone()
                .unwrap_or_else(|| "Installed".into()),
            theme.status.success,
            "circle-check",
            None,
            false,
        ),
        PackageHealthUi::UpdateAvailable => {
            let label = match (&pkg.installed_version, &pkg.latest_version) {
                (Some(cur), Some(lat)) => format!("{cur} → {lat}").into(),
                (_, Some(lat)) => format!("→ {lat}").into(),
                _ => "Update".into(),
            };
            (label, theme.accent, "arrow-up", Some("Update"), true)
        }
        PackageHealthUi::NeedsUpgrade => {
            let label = pkg
                .installed_version
                .as_ref()
                .map(|v| format!("{v} (old)").into())
                .unwrap_or_else(|| "Outdated".into());
            (
                label,
                theme.status.warning,
                "alert-triangle",
                Some("Upgrade"),
                true,
            )
        }
        PackageHealthUi::Missing => (
            "Missing".into(),
            theme.status.warning,
            "alert-circle",
            Some("Install"),
            false,
        ),
        PackageHealthUi::Unknown => (
            "Unknown".into(),
            theme.text.muted,
            "help-circle",
            None,
            false,
        ),
    };

    let mut right = Row::new()
        .gap_small()
        .theme(theme.clone())
        .density(density)
        .child(
            Badge::new(badge_text)
                .icon(badge_icon)
                .color(badge_color)
                .filled(true)
                .mono()
                .theme(theme.clone())
                .density(density),
        );
    if let Some(btn_label) = action_label {
        let mut btn = Button::new(btn_label)
            .id(format!("mp-pkg-act-{idx}"))
            .size(ButtonSize::Small)
            .disabled(runtime_busy)
            .theme(theme.clone())
            .density(density);
        if let Some(cb) = on_event {
            let f = cb.clone();
            let spec = pkg.spec.clone();
            btn = btn.on_click(move |w, cx| {
                f(
                    ModelsPluginsEvent::InstallSinglePackage {
                        spec: spec.clone(),
                        upgrade: upgrade_flag,
                    },
                    w,
                    cx,
                );
            });
        }
        right = right.child(btn);
    }

    Row::new()
        .fill()
        .justify_between()
        .gap_small()
        .theme(theme.clone())
        .density(density)
        .child(
            div().flex_1().min_w_0().child(
                Column::new()
                    .gap_small()
                    .theme(theme.clone())
                    .density(density)
                    .child(
                        Text::new(pkg.spec.clone())
                            .sm()
                            .mono()
                            .primary()
                            .theme(theme.clone()),
                    )
                    .child(
                        Text::new(format!("Required by: {}", pkg.required_by))
                            .xs()
                            .muted()
                            .theme(theme.clone()),
                    ),
            ),
        )
        .child(div().flex_shrink_0().child(right))
}
