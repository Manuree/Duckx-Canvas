//! `duckx-cli plugins` subcommands — Blender-style Python Add-on management & headless execution.

use std::collections::BTreeMap;
use std::path::PathBuf;

use duckx_core::AppPaths;
use duckx_services::plugins::{
    BuiltinPluginRepo, BuiltinUpdateCheck, ComputeBackend, PluginConfig, PluginOrigin,
    PythonWorker, builtin_plugins_dir, check_builtin_plugins_update, detect_python,
    discover_plugins, external_plugins_dir, inspect_runtime_health, install_plugin_from_path,
    install_requirements, managed_venv_dir, reinstall_torch_backend, remove_plugin,
    setup_managed_venv, sync_builtin_plugins_from_local_dir, update_builtin_plugins,
};

use crate::CliError;

pub(crate) fn cmd_plugins(args: &[String]) -> Result<String, CliError> {
    let Some(sub) = args.first().map(String::as_str) else {
        return Err(CliError::usage(
            "Missing subcommand for `plugins`: expected `list`, `install`, `enable`, `disable`, `remove`, `check`, `run`, `run-script`, `check-builtin`, `update-builtin`, `runtime`, `setup-venv`, or `install-deps`",
        ));
    };
    match sub {
        "list" => cmd_plugins_list(&args[1..]),
        "install" => cmd_plugins_install(&args[1..]),
        "enable" => cmd_plugins_toggle(&args[1..], true),
        "disable" => cmd_plugins_toggle(&args[1..], false),
        "remove" | "uninstall" => cmd_plugins_remove(&args[1..]),
        "check" => cmd_plugins_check(&args[1..]),
        "run" => cmd_plugins_run(&args[1..]),
        "run-script" => cmd_plugins_run_script(&args[1..]),
        "check-builtin" => cmd_plugins_check_builtin(&args[1..]),
        "update-builtin" => cmd_plugins_update_builtin(&args[1..]),
        "runtime" => cmd_plugins_runtime(&args[1..]),
        "setup-venv" => cmd_plugins_setup_venv(&args[1..]),
        "install-deps" => cmd_plugins_install_deps(&args[1..]),
        other => Err(CliError::usage(format!(
            "Unknown `plugins` subcommand `{other}` (expected list, install, enable, disable, remove, check, run, run-script, check-builtin, update-builtin, runtime, setup-venv, install-deps)"
        ))),
    }
}

pub(crate) fn cmd_import(args: &[String]) -> Result<String, CliError> {
    use duckx_core::{
        Command, FsPolicy, SaveOptions, Session, Vec2, build_session_snapshot, save_duckx_to_path,
    };
    use duckx_services::plugins::{find_importer_for_path, run_importer_direct};

    let opts = parse_plugin_args(args)?;
    let board_path = opts
        .positionals
        .first()
        .map(PathBuf::from)
        .ok_or_else(|| CliError::usage("Missing `<file.duckx>` for `import`"))?;
    let input_path = opts
        .from_local
        .clone()
        .or_else(|| opts.positionals.get(1).map(PathBuf::from))
        .ok_or_else(|| CliError::usage("Missing `--from <input-file>` or `<input-file>` for `import`"))?;

    let fs_policy = if opts.no_fs {
        FsPolicy::Disabled
    } else if let Some(dir) = opts.allow_dirs.first() {
        FsPolicy::AllowDir(dir.clone())
    } else {
        FsPolicy::Unrestricted
    };
    let safe_in = fs_policy
        .check_read(&input_path)
        .map_err(CliError::sandbox)?;
    let safe_board = fs_policy
        .check_read(&board_path)
        .map_err(CliError::sandbox)?;
    let loaded = crate::load_package_for_mutation(&safe_board, opts.allow_recovery)?;
    let mut session = Session::new(Vec2::new(1280.0, 720.0));
    session.replace_document(loaded.document);
    session.select_set(loaded.selection);

    let cfg = PluginConfig::load_from(&opts.config_path);
    let interp = detect_python(opts.python_override.as_deref().or(cfg.python_path.as_deref()))
        .map_err(|e| CliError::exec(e.to_string()))?;
    let plugins = discover_plugins(&opts.plugins_dir, &cfg);
    let runtime_dir = opts
        .config_path
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."))
        .join("runtime")
        .join("python");

    let mut worker = PythonWorker::start_with_dirs(
        &interp,
        &runtime_dir,
        &opts.models_dir,
        cfg.max_loaded_models,
    )
    .map_err(|e| CliError::exec(e.to_string()))?;
    let sync = worker
        .sync_plugins(
            &plugins,
            &opts.models_dir,
            &BTreeMap::new(),
            cfg.max_loaded_models,
        )
        .map_err(|e| CliError::exec(e.to_string()))?;
    let Some(importer) = find_importer_for_path(&sync.importers, &safe_in) else {
        worker.shutdown();
        return Err(CliError::not_found(format!(
            "No enabled add-on importer matches `{}`",
            safe_in.display()
        )));
    };
    let importer_id = importer.id.clone();
    let params: serde_json::Value = match &opts.params_json {
        Some(raw) => serde_json::from_str(raw)
            .map_err(|e| CliError::parse(format!("Invalid `--params` JSON: {e}")))?,
        None => serde_json::json!({}),
    };
    let snap = build_session_snapshot(&session, true);
    let imp_res = run_importer_direct(&worker, &importer_id, &safe_in, snap, params, None, |_| {});
    worker.shutdown();
    let imp = imp_res.map_err(|e| CliError::exec(e.to_string()))?;

    let mut commands = Vec::with_capacity(imp.commands.len());
    for (idx, raw) in imp.commands.iter().enumerate() {
        let cmd: Command = serde_json::from_value(raw.clone())
            .map_err(|e| CliError::parse(format!("Invalid command #{idx} from importer: {e}")))?;
        commands.push(cmd);
    }
    let command_results = if commands.is_empty() {
        Vec::new()
    } else {
        session
            .dispatch_batch_atomic_with_policy(
                commands,
                Some(format!("Import: {}", safe_in.display())),
                &fs_policy,
            )
            .map_err(CliError::exec)?
    };
    let target_out = opts.out_path.as_deref().unwrap_or(&safe_board);
    let safe_out = fs_policy
        .check_write(target_out)
        .map_err(CliError::sandbox)?;
    crate::backup_existing_file_best_effort(&safe_out);
    save_duckx_to_path(
        &safe_out,
        session.document(),
        SaveOptions {
            view: None,
            selection: session.selection().iter().collect(),
            app_name: Some("duckx-cli".to_string()),
            app_version: Some(env!("CARGO_PKG_VERSION").to_string()),
        },
    )
    .map_err(|e| CliError::io(format!("Failed to save `{}`: {e}", safe_out.display())))?;

    let payload = serde_json::json!({
        "ok": true,
        "importer": importer_id,
        "file": safe_in.display().to_string(),
        "out": safe_out.display().to_string(),
        "applied_commands": command_results.len(),
        "outputs": imp.outputs,
    });
    serde_json::to_string_pretty(&payload).map_err(|e| CliError::parse(e.to_string()))
}

struct CommonOpts {
    plugins_dir: PathBuf,
    config_path: PathBuf,
    models_dir: PathBuf,
    python_override: Option<String>,
    repo_override: Option<String>,
    branch_override: Option<String>,
    from_local: Option<PathBuf>,
    as_json: bool,
    positionals: Vec<String>,
    inputs_json: Option<String>,
    params_json: Option<String>,
    as_tool: bool,
    as_object: bool,
    as_script: bool,
    out_path: Option<PathBuf>,
    no_fs: bool,
    allow_recovery: bool,
    allow_dirs: Vec<PathBuf>,
    check_updates: bool,
    upgrade: bool,
    install_all: bool,
    reinstall_torch: bool,
    backend: ComputeBackend,
    venv_override: Option<PathBuf>,
}

fn parse_plugin_args(args: &[String]) -> Result<CommonOpts, CliError> {
    let paths = AppPaths::resolve();
    let mut plugins_dir = paths.plugins_dir();
    let mut config_path = paths.plugins_config_path();
    let mut models_dir = paths.models_dir();
    let mut python_override = None;
    let mut repo_override = None;
    let mut branch_override = None;
    let mut from_local = None;
    let mut as_json = false;
    let mut positionals = Vec::new();
    let mut inputs_json = None;
    let mut params_json = None;
    let mut as_tool = false;
    let mut as_object = false;
    let mut as_script = false;
    let mut out_path: Option<PathBuf> = None;
    let mut no_fs = false;
    let mut allow_recovery = false;
    let mut allow_dirs: Vec<PathBuf> = Vec::new();
    let mut check_updates = false;
    let mut upgrade = false;
    let mut install_all = false;
    let mut reinstall_torch = false;
    let mut backend = ComputeBackend::Auto;
    let mut venv_override = None;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--dir" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--dir`"))?;
                plugins_dir = PathBuf::from(v);
            }
            "--config" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--config`"))?;
                config_path = PathBuf::from(v);
            }
            "--models-dir" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--models-dir`"))?;
                models_dir = PathBuf::from(v);
            }
            "--python" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--python`"))?;
                python_override = Some(v.clone());
            }
            "--repo" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--repo`"))?;
                repo_override = Some(v.clone());
            }
            "--branch" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--branch`"))?;
                branch_override = Some(v.clone());
            }
            "--from-local" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--from-local`"))?;
                from_local = Some(PathBuf::from(v));
            }
            "--inputs" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--inputs`"))?;
                inputs_json = Some(v.clone());
            }
            "--params" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--params`"))?;
                params_json = Some(v.clone());
            }
            "--tool" => as_tool = true,
            "--object" => as_object = true,
            "--script" => as_script = true,
            "--out" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--out`"))?;
                out_path = Some(PathBuf::from(v));
            }
            "--no-fs" => no_fs = true,
            "--allow-recovery" => allow_recovery = true,
            "--allow-dir" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--allow-dir`"))?;
                allow_dirs.push(PathBuf::from(v));
            }
            "--check-updates" => check_updates = true,
            "--upgrade" => upgrade = true,
            "--all" => install_all = true,
            "--reinstall-torch" => reinstall_torch = true,
            "--backend" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--backend`"))?;
                backend = ComputeBackend::parse(v).ok_or_else(|| {
                    CliError::usage(format!(
                        "Unknown `--backend` value `{v}` (expected auto, cuda128, cuda124, cuda121, or cpu)"
                    ))
                })?;
            }
            "--venv" => {
                i += 1;
                let v = args
                    .get(i)
                    .ok_or_else(|| CliError::usage("Missing value after `--venv`"))?;
                venv_override = Some(PathBuf::from(v));
            }
            "--json" => as_json = true,
            flag if flag.starts_with('-') => {
                return Err(CliError::usage(format!(
                    "Unknown flag `{flag}` for `plugins`"
                )));
            }
            pos => positionals.push(pos.to_string()),
        }
        i += 1;
    }

    Ok(CommonOpts {
        plugins_dir,
        config_path,
        models_dir,
        python_override,
        repo_override,
        branch_override,
        from_local,
        as_json,
        positionals,
        inputs_json,
        params_json,
        as_tool,
        as_object,
        as_script,
        out_path,
        no_fs,
        allow_recovery,
        allow_dirs,
        check_updates,
        upgrade,
        install_all,
        reinstall_torch,
        backend,
        venv_override,
    })
}

fn resolve_builtin_repo(opts: &CommonOpts) -> Result<BuiltinPluginRepo, CliError> {
    let mut repo = BuiltinPluginRepo::from_env();
    if let Some(raw) = opts.repo_override.as_deref() {
        let Some((owner, name)) = raw.trim().split_once('/') else {
            return Err(CliError::usage(format!(
                "Invalid `--repo` value `{raw}` (expected `owner/name`)"
            )));
        };
        if owner.trim().is_empty() || name.trim().is_empty() {
            return Err(CliError::usage(format!(
                "Invalid `--repo` value `{raw}` (expected `owner/name`)"
            )));
        }
        repo.owner = owner.trim().to_string();
        repo.repo = name.trim().to_string();
    }
    if let Some(branch) = opts.branch_override.as_deref() {
        let trimmed = branch.trim();
        if trimmed.is_empty() {
            return Err(CliError::usage("`--branch` cannot be empty"));
        }
        repo.branch = trimmed.to_string();
    }
    Ok(repo)
}

fn cmd_plugins_list(args: &[String]) -> Result<String, CliError> {
    let opts = parse_plugin_args(args)?;
    let cfg = PluginConfig::load_from(&opts.config_path);
    let plugins = discover_plugins(&opts.plugins_dir, &cfg);
    let builtin_dir = builtin_plugins_dir(&opts.plugins_dir);
    let external_dir = external_plugins_dir(&opts.plugins_dir);

    if opts.as_json {
        let payload = serde_json::json!({
            "ok": true,
            "plugins_dir": opts.plugins_dir.display().to_string(),
            "builtin_plugins_dir": builtin_dir.display().to_string(),
            "external_plugins_dir": external_dir.display().to_string(),
            "count": plugins.len(),
            "plugins": plugins,
        });
        serde_json::to_string_pretty(&payload).map_err(|e| CliError::parse(e.to_string()))
    } else if plugins.is_empty() {
        Ok(format!(
            "No Python add-ons installed in {}\n",
            opts.plugins_dir.display()
        ))
    } else {
        let mut out = format!("Installed Python Add-ons ({}):\n", plugins.len());
        for p in &plugins {
            let status = if p.enabled { "enabled" } else { "disabled" };
            let origin = match p.origin {
                PluginOrigin::BuiltIn => "built-in",
                PluginOrigin::External => "external",
            };
            out.push_str(&format!(
                "  [{status}] [{origin}] {} ({}) v{} — {}\n",
                p.manifest.name, p.manifest.id, p.manifest.version, p.manifest.category
            ));
        }
        Ok(out)
    }
}

fn cmd_plugins_check_builtin(args: &[String]) -> Result<String, CliError> {
    let opts = parse_plugin_args(args)?;
    let repo = resolve_builtin_repo(&opts)?;
    let outcome = check_builtin_plugins_update(&opts.plugins_dir, &repo)
        .map_err(|e| CliError::exec(e.to_string()))?;

    if opts.as_json {
        let payload = serde_json::json!({
            "ok": true,
            "repo": repo.repo_slug(),
            "branch": repo.branch,
            "check": outcome,
        });
        serde_json::to_string_pretty(&payload).map_err(|e| CliError::parse(e.to_string()))
    } else {
        match outcome {
            BuiltinUpdateCheck::UpdateAvailable {
                current_sha,
                latest_sha,
                commit_message,
                ..
            } => {
                let cur = current_sha.as_deref().map(|s| &s[..s.len().min(7)]).unwrap_or("none");
                let lat = &latest_sha[..latest_sha.len().min(7)];
                let msg = commit_message
                    .map(|m| format!(" — {m}"))
                    .unwrap_or_default();
                Ok(format!(
                    "Update available for built-in plugins ({} @ {}): {} -> {}{msg}\n",
                    repo.repo_slug(),
                    repo.branch,
                    cur,
                    lat
                ))
            }
            BuiltinUpdateCheck::UpToDate { commit_sha, .. } => {
                let short = &commit_sha[..commit_sha.len().min(7)];
                Ok(format!(
                    "Built-in plugins are up to date ({} @ {} @ {short})\n",
                    repo.repo_slug(),
                    repo.branch
                ))
            }
        }
    }
}

fn cmd_plugins_update_builtin(args: &[String]) -> Result<String, CliError> {
    let opts = parse_plugin_args(args)?;
    let mut cfg = PluginConfig::load_from(&opts.config_path);
    let report = if let Some(local_dir) = opts.from_local.as_deref() {
        sync_builtin_plugins_from_local_dir(local_dir, &opts.plugins_dir, &mut cfg)
            .map_err(|e| CliError::exec(e.to_string()))?
    } else {
        let repo = resolve_builtin_repo(&opts)?;
        update_builtin_plugins(&opts.plugins_dir, &mut cfg, &repo)
            .map_err(|e| CliError::exec(e.to_string()))?
    };
    cfg.save_to(&opts.config_path)
        .map_err(|e| CliError::exec(e.to_string()))?;

    if opts.as_json {
        let payload = serde_json::json!({
            "ok": true,
            "builtin_plugins_dir": builtin_plugins_dir(&opts.plugins_dir).display().to_string(),
            "report": report,
        });
        serde_json::to_string_pretty(&payload).map_err(|e| CliError::parse(e.to_string()))
    } else {
        let sha = report.state.short_sha().unwrap_or("local");
        Ok(format!(
            "Synced {} built-in plugin(s) into {} (@{sha}; +{} added, ~{} updated, -{} removed)\n",
            report.installed.len(),
            builtin_plugins_dir(&opts.plugins_dir).display(),
            report.added_ids.len(),
            report.updated_ids.len(),
            report.removed_ids.len(),
        ))
    }
}

fn cmd_plugins_install(args: &[String]) -> Result<String, CliError> {
    let opts = parse_plugin_args(args)?;
    let src = opts.positionals.first().ok_or_else(|| {
        CliError::usage("Missing `<path.py|path.zip|dir>` for `plugins install`")
    })?;
    let mut cfg = PluginConfig::load_from(&opts.config_path);
    let installed = install_plugin_from_path(
        std::path::Path::new(src),
        &opts.plugins_dir,
        &mut cfg,
    )
    .map_err(|e| CliError::exec(e.to_string()))?;
    cfg.save_to(&opts.config_path)
        .map_err(|e| CliError::exec(e.to_string()))?;

    if opts.as_json {
        let payload = serde_json::json!({
            "ok": true,
            "installed": installed,
        });
        serde_json::to_string_pretty(&payload).map_err(|e| CliError::parse(e.to_string()))
    } else {
        Ok(format!(
            "Installed add-on `{}` ({}) v{} into {}\n",
            installed.manifest.name,
            installed.manifest.id,
            installed.manifest.version,
            installed.source.install_path().display()
        ))
    }
}

fn cmd_plugins_toggle(args: &[String], enabled: bool) -> Result<String, CliError> {
    let opts = parse_plugin_args(args)?;
    let id = opts
        .positionals
        .first()
        .ok_or_else(|| CliError::usage("Missing `<plugin-id>`"))?;
    let mut cfg = PluginConfig::load_from(&opts.config_path);
    let plugins = discover_plugins(&opts.plugins_dir, &cfg);
    let Some(found) = plugins
        .iter()
        .find(|p| p.manifest.id.eq_ignore_ascii_case(id))
    else {
        return Err(CliError::not_found(format!(
            "Installed plugin `{id}` not found"
        )));
    };
    let canonical_id = found.manifest.id.clone();
    cfg.set_enabled(&canonical_id, enabled);
    cfg.save_to(&opts.config_path)
        .map_err(|e| CliError::exec(e.to_string()))?;

    if opts.as_json {
        let payload = serde_json::json!({
            "ok": true,
            "id": canonical_id,
            "enabled": enabled,
        });
        serde_json::to_string_pretty(&payload).map_err(|e| CliError::parse(e.to_string()))
    } else {
        let verb = if enabled { "Enabled" } else { "Disabled" };
        Ok(format!("{verb} add-on `{canonical_id}`\n"))
    }
}

fn cmd_plugins_remove(args: &[String]) -> Result<String, CliError> {
    let opts = parse_plugin_args(args)?;
    let id = opts
        .positionals
        .first()
        .ok_or_else(|| CliError::usage("Missing `<plugin-id>` for `plugins remove`"))?;
    let mut cfg = PluginConfig::load_from(&opts.config_path);
    remove_plugin(id, &opts.plugins_dir, &mut cfg).map_err(|e| CliError::exec(e.to_string()))?;
    cfg.save_to(&opts.config_path)
        .map_err(|e| CliError::exec(e.to_string()))?;

    if opts.as_json {
        let payload = serde_json::json!({
            "ok": true,
            "removed": id,
        });
        serde_json::to_string_pretty(&payload).map_err(|e| CliError::parse(e.to_string()))
    } else {
        Ok(format!("Removed add-on `{id}`\n"))
    }
}

fn cmd_plugins_check(args: &[String]) -> Result<String, CliError> {
    let opts = parse_plugin_args(args)?;
    let cfg = PluginConfig::load_from(&opts.config_path);
    let interp = detect_python(opts.python_override.as_deref().or(cfg.python_path.as_deref()))
        .map_err(|e| CliError::exec(e.to_string()))?;
    let plugins = discover_plugins(&opts.plugins_dir, &cfg);
    let runtime_dir = opts
        .config_path
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."))
        .join("runtime")
        .join("python");

    let mut worker = PythonWorker::start_with_dirs(
        &interp,
        &runtime_dir,
        &opts.models_dir,
        cfg.max_loaded_models,
    )
    .map_err(|e| CliError::exec(e.to_string()))?;

    let health = worker.health().map_err(|e| CliError::exec(e.to_string()))?;
    let sync = worker
        .sync_plugins(
            &plugins,
            &opts.models_dir,
            &BTreeMap::new(),
            cfg.max_loaded_models,
        )
        .map_err(|e| CliError::exec(e.to_string()))?;
    worker.shutdown();

    if opts.as_json {
        let payload = serde_json::json!({
            "ok": true,
            "python": interp,
            "health": health,
            "sync": sync,
        });
        serde_json::to_string_pretty(&payload).map_err(|e| CliError::parse(e.to_string()))
    } else {
        let obj_suffix = if sync.objects.is_empty() {
            String::new()
        } else {
            format!(", {} object(s)", sync.objects.len())
        };
        Ok(format!(
            "Python {} ({}) — worker v{} OK: {} plugin(s), {} node(s), {} tool(s){}, {} error(s)\n",
            interp.version,
            interp.executable,
            health.worker_version,
            sync.loaded_plugins.len(),
            sync.nodes.len(),
            sync.tools.len(),
            obj_suffix,
            sync.errors.len()
        ))
    }
}

fn cmd_plugins_run(args: &[String]) -> Result<String, CliError> {
    let opts = parse_plugin_args(args)?;
    let target_id = opts
        .positionals
        .first()
        .ok_or_else(|| CliError::usage("Missing `<node-or-tool-id>` for `plugins run`"))?;

    let inputs: serde_json::Value = match &opts.inputs_json {
        Some(raw) => serde_json::from_str(raw)
            .map_err(|e| CliError::parse(format!("Invalid `--inputs` JSON: {e}")))?,
        None => serde_json::json!({}),
    };
    let params: serde_json::Value = match &opts.params_json {
        Some(raw) => serde_json::from_str(raw)
            .map_err(|e| CliError::parse(format!("Invalid `--params` JSON: {e}")))?,
        None => serde_json::json!({}),
    };

    let cfg = PluginConfig::load_from(&opts.config_path);
    let interp = detect_python(opts.python_override.as_deref().or(cfg.python_path.as_deref()))
        .map_err(|e| CliError::exec(e.to_string()))?;
    let plugins = discover_plugins(&opts.plugins_dir, &cfg);
    let runtime_dir = opts
        .config_path
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."))
        .join("runtime")
        .join("python");

    let mut worker = PythonWorker::start_with_dirs(
        &interp,
        &runtime_dir,
        &opts.models_dir,
        cfg.max_loaded_models,
    )
    .map_err(|e| CliError::exec(e.to_string()))?;
    let _ = worker
        .sync_plugins(
            &plugins,
            &opts.models_dir,
            &BTreeMap::new(),
            cfg.max_loaded_models,
        )
        .map_err(|e| CliError::exec(e.to_string()))?;

    let res = if opts.as_script {
        worker
            .execute_script(target_id, serde_json::json!({}), inputs, params, None, |_| {})
            .map(|r| serde_json::json!({ "outputs": r.outputs, "commands": r.commands }))
    } else if opts.as_object {
        worker.execute_object(target_id, inputs, params, None, |_| {})
    } else if opts.as_tool {
        worker.execute_tool(target_id, inputs, params, None, |_| {})
    } else {
        worker.execute_node(target_id, inputs, params, None, |_| {})
    };
    worker.shutdown();

    let outputs = res.map_err(|e| CliError::exec(e.to_string()))?;
    if opts.as_json {
        let kind = if opts.as_script {
            "script"
        } else if opts.as_object {
            "object"
        } else if opts.as_tool {
            "tool"
        } else {
            "node"
        };
        let payload = serde_json::json!({
            "ok": true,
            "target_id": target_id,
            "kind": kind,
            "outputs": outputs,
        });
        serde_json::to_string_pretty(&payload).map_err(|e| CliError::parse(e.to_string()))
    } else {
        serde_json::to_string_pretty(&outputs).map_err(|e| CliError::parse(e.to_string()))
    }
}

fn cmd_plugins_run_script(args: &[String]) -> Result<String, CliError> {
    use duckx_core::{
        Command, FsPolicy, SaveOptions, Session, Vec2, build_session_snapshot, save_duckx_to_path,
    };

    let opts = parse_plugin_args(args)?;
    let script_id = opts
        .positionals
        .first()
        .ok_or_else(|| CliError::usage("Missing `<script-id>` for `plugins run-script`"))?;
    let file_path = opts
        .positionals
        .get(1)
        .map(PathBuf::from)
        .ok_or_else(|| CliError::usage("Missing `<file.duckx>` for `plugins run-script`"))?;

    let fs_policy = if opts.no_fs {
        FsPolicy::Disabled
    } else if let Some(dir) = opts.allow_dirs.first() {
        FsPolicy::AllowDir(dir.clone())
    } else {
        FsPolicy::Unrestricted
    };
    let safe_in = fs_policy
        .check_read(&file_path)
        .map_err(CliError::sandbox)?;
    let loaded = crate::load_package_for_mutation(&safe_in, opts.allow_recovery)?;
    let mut session = Session::new(Vec2::new(1280.0, 720.0));
    session.replace_document(loaded.document);
    session.select_set(loaded.selection);
    let saved_view = loaded.view.and_then(|v| match v {
        duckx_core::LoadedView::WorldCenter(sv) => Some(sv),
        _ => None,
    });

    let params: serde_json::Value = match &opts.params_json {
        Some(raw) => serde_json::from_str(raw)
            .map_err(|e| CliError::parse(format!("Invalid `--params` JSON: {e}")))?,
        None => serde_json::json!({}),
    };
    let snapshot = build_session_snapshot(&session, true);

    let cfg = PluginConfig::load_from(&opts.config_path);
    let interp = detect_python(opts.python_override.as_deref().or(cfg.python_path.as_deref()))
        .map_err(|e| CliError::exec(e.to_string()))?;
    let plugins = discover_plugins(&opts.plugins_dir, &cfg);
    let runtime_dir = opts
        .config_path
        .parent()
        .unwrap_or_else(|| std::path::Path::new("."))
        .join("runtime")
        .join("python");

    let mut worker = PythonWorker::start_with_dirs(
        &interp,
        &runtime_dir,
        &opts.models_dir,
        cfg.max_loaded_models,
    )
    .map_err(|e| CliError::exec(e.to_string()))?;
    let _ = worker
        .sync_plugins(
            &plugins,
            &opts.models_dir,
            &BTreeMap::new(),
            cfg.max_loaded_models,
        )
        .map_err(|e| CliError::exec(e.to_string()))?;
    let exec_res = worker.execute_script(
        script_id,
        snapshot,
        serde_json::json!({}),
        params,
        None,
        |_| {},
    );
    worker.shutdown();
    let script_out = exec_res.map_err(|e| CliError::exec(e.to_string()))?;

    let mut commands = Vec::with_capacity(script_out.commands.len());
    for (idx, raw) in script_out.commands.iter().enumerate() {
        let cmd: Command = serde_json::from_value(raw.clone())
            .map_err(|e| CliError::parse(format!("Invalid command #{idx} from script: {e}")))?;
        commands.push(cmd);
    }
    let command_results = if commands.is_empty() {
        Vec::new()
    } else {
        session
            .dispatch_batch_atomic_with_policy(
                commands,
                Some(format!("Script: {script_id}")),
                &fs_policy,
            )
            .map_err(CliError::exec)?
    };

    let target_out = opts.out_path.as_deref().unwrap_or(&safe_in);
    let safe_out = fs_policy
        .check_write(target_out)
        .map_err(CliError::sandbox)?;
    if !command_results.is_empty() || opts.out_path.is_some() {
        let save_opts = SaveOptions {
            view: saved_view,
            selection: session.selection().iter().collect(),
            app_name: Some("duckx-cli".to_string()),
            app_version: Some(env!("CARGO_PKG_VERSION").to_string()),
        };
        crate::backup_existing_file_best_effort(&safe_out);
        save_duckx_to_path(&safe_out, session.document(), save_opts)
            .map_err(|e| CliError::io(format!("Failed to save `{}`: {e}", safe_out.display())))?;
    }

    let payload = serde_json::json!({
        "ok": true,
        "script_id": script_id,
        "applied_commands": command_results.len(),
        "command_results": command_results,
        "outputs": script_out.outputs,
        "file": safe_out.display().to_string(),
    });
    serde_json::to_string_pretty(&payload).map_err(|e| CliError::parse(e.to_string()))
}

fn cmd_plugins_runtime(args: &[String]) -> Result<String, CliError> {
    let opts = parse_plugin_args(args)?;
    let mut cfg = PluginConfig::load_from(&opts.config_path);
    if let Some(py) = opts.python_override.clone() {
        cfg.python_path = Some(py);
    }
    if opts.reinstall_torch {
        let interp = detect_python(opts.python_override.as_deref().or(cfg.python_path.as_deref()))
            .map_err(|e| CliError::exec(e.to_string()))?;
        let msg = reinstall_torch_backend(&interp, opts.backend, |line| {
            if !opts.as_json {
                eprintln!("{line}");
            }
        })
        .map_err(|e| CliError::exec(e.to_string()))?;
        return if opts.as_json {
            let payload = serde_json::json!({
                "ok": true,
                "message": msg,
                "python": interp,
                "backend": opts.backend.as_str(),
            });
            serde_json::to_string_pretty(&payload).map_err(|e| CliError::parse(e.to_string()))
        } else {
            Ok(msg)
        };
    }
    let plugins = discover_plugins(&opts.plugins_dir, &cfg);
    let report = inspect_runtime_health(&cfg, &plugins, &BTreeMap::new(), opts.check_updates);
    if opts.as_json {
        let payload = serde_json::json!({
            "ok": true,
            "summary": report.summary_line(),
            "runtime": report,
        });
        serde_json::to_string_pretty(&payload).map_err(|e| CliError::parse(e.to_string()))
    } else {
        let mut lines = vec![report.summary_line()];
        if let Some(err) = report.error.as_deref() {
            lines.push(format!("  Error: {err}"));
        }
        lines.push(format!(
            "  Packages ({}): {} missing/outdated, {} update(s)",
            report.packages.len(),
            report.missing_specs().len(),
            report.outdated_specs().len()
        ));
        for pkg in &report.packages {
            lines.push(format!(
                "    - {} ({}) [{:?}]",
                pkg.spec,
                pkg.installed_version.as_deref().unwrap_or("not installed"),
                pkg.status
            ));
        }
        Ok(lines.join("\n"))
    }
}

fn cmd_plugins_setup_venv(args: &[String]) -> Result<String, CliError> {
    let opts = parse_plugin_args(args)?;
    let venv_dir = opts.venv_override.unwrap_or_else(managed_venv_dir);
    let interp = setup_managed_venv(opts.python_override.as_deref(), &venv_dir, |line| {
        if !opts.as_json {
            eprintln!("{line}");
        }
    })
    .map_err(|e| CliError::exec(e.to_string()))?;

    if opts.as_json {
        let payload = serde_json::json!({
            "ok": true,
            "venv_dir": venv_dir.display().to_string(),
            "python": interp,
        });
        serde_json::to_string_pretty(&payload).map_err(|e| CliError::parse(e.to_string()))
    } else {
        Ok(format!(
            "Managed Python {} venv ready at {} ({})",
            interp.version,
            venv_dir.display(),
            interp.executable
        ))
    }
}

fn cmd_plugins_install_deps(args: &[String]) -> Result<String, CliError> {
    let opts = parse_plugin_args(args)?;
    let mut cfg = PluginConfig::load_from(&opts.config_path);
    if let Some(py) = opts.python_override.clone() {
        cfg.python_path = Some(py);
    }
    if opts.reinstall_torch {
        let interp = detect_python(opts.python_override.as_deref().or(cfg.python_path.as_deref()))
            .map_err(|e| CliError::exec(e.to_string()))?;
        let msg = reinstall_torch_backend(&interp, opts.backend, |line| {
            if !opts.as_json {
                eprintln!("{line}");
            }
        })
        .map_err(|e| CliError::exec(e.to_string()))?;
        return if opts.as_json {
            let payload = serde_json::json!({
                "ok": true,
                "message": msg,
                "python": interp,
                "backend": opts.backend.as_str(),
            });
            serde_json::to_string_pretty(&payload).map_err(|e| CliError::parse(e.to_string()))
        } else {
            Ok(msg)
        };
    }
    let plugins = discover_plugins(&opts.plugins_dir, &cfg);
    let mut specs = Vec::new();
    if opts.install_all {
        for p in &plugins {
            specs.extend(p.manifest.requirements.clone());
        }
    } else if let Some(target_id) = opts.positionals.first() {
        let Some(plugin) = plugins
            .iter()
            .find(|p| p.manifest.id.eq_ignore_ascii_case(target_id))
        else {
            return Err(CliError::not_found(format!(
                "No installed plugin with id `{target_id}`"
            )));
        };
        specs.extend(plugin.manifest.requirements.clone());
    } else {
        return Err(CliError::usage(
            "Provide <plugin-id> or `--all` for `plugins install-deps`",
        ));
    }

    let interp = detect_python(opts.python_override.as_deref().or(cfg.python_path.as_deref()))
        .map_err(|e| CliError::exec(e.to_string()))?;
    let msg = install_requirements(&interp, &specs, opts.backend, opts.upgrade, |line| {
        if !opts.as_json {
            eprintln!("{line}");
        }
    })
    .map_err(|e| CliError::exec(e.to_string()))?;

    if opts.as_json {
        let payload = serde_json::json!({
            "ok": true,
            "message": msg,
            "python": interp,
            "backend": opts.backend.as_str(),
            "upgrade": opts.upgrade,
            "specs": specs,
        });
        serde_json::to_string_pretty(&payload).map_err(|e| CliError::parse(e.to_string()))
    } else {
        Ok(msg)
    }
}

/// Bridges `duckx_render::CustomNodeExecutor` to `SharedPythonWorker` for headless `render-node`.
#[cfg(feature = "render")]
pub(crate) struct CliPythonNodeExecutor {
    worker: std::sync::Arc<duckx_services::plugins::SharedPythonWorker>,
}

#[cfg(feature = "render")]
impl CliPythonNodeExecutor {
    pub(crate) fn new(
        plugins_dir: Option<PathBuf>,
        models_dir: Option<PathBuf>,
    ) -> Self {
        let paths = AppPaths::resolve();
        let plugins_dir = plugins_dir.unwrap_or_else(|| paths.plugins_dir());
        let models_dir = models_dir.unwrap_or_else(|| paths.models_dir());
        let config_path = plugins_dir
            .parent()
            .map(|p| p.join("plugins_config.json"))
            .unwrap_or_else(|| paths.plugins_config_path());
        let runtime_dir = plugins_dir
            .parent()
            .map(|p| p.join("runtime").join("python"))
            .unwrap_or_else(|| paths.python_runtime_dir());
        let extra_model_paths = duckx_services::ai::AiConfig::load().extra_model_paths;
        Self {
            worker: std::sync::Arc::new(duckx_services::plugins::SharedPythonWorker::new(
                plugins_dir,
                config_path,
                runtime_dir,
                models_dir,
                extra_model_paths,
            )),
        }
    }

    pub(crate) fn shutdown(&self) {
        self.worker.shutdown();
    }
}

#[cfg(feature = "render")]
impl duckx_render::CustomNodeExecutor for CliPythonNodeExecutor {
    fn evaluate(
        &self,
        input: duckx_render::CustomNodeEvalInput<'_>,
    ) -> Result<Vec<(duckx_core::SocketKey, std::sync::Arc<duckx_render::DecodedImage>)>, String> {
        let vals = self.evaluate_hybrid(input)?;
        Ok(vals
            .into_iter()
            .filter_map(|(k, v)| match v {
                duckx_render::CustomSocketValue::Image(img) => Some((k, img)),
                _ => None,
            })
            .collect())
    }

    fn evaluate_hybrid(
        &self,
        input: duckx_render::CustomNodeEvalInput<'_>,
    ) -> Result<Vec<(duckx_core::SocketKey, duckx_render::CustomSocketValue)>, String> {
        let mut temp_files: Vec<PathBuf> = Vec::new();
        let mut json_inputs = serde_json::Map::new();
        for (sock, val) in input.values {
            let key = sock.as_str().to_string();
            match val {
                duckx_render::CustomSocketValue::Image(img) => {
                    let bytes = duckx_render::encode_decoded_asset(img)?;
                    let ext = if img.extra_channels.is_empty() {
                        "png"
                    } else {
                        "tif"
                    };
                    let tmp = std::env::temp_dir().join(format!(
                        "duckx-cli-in-{}-{key}-{}.{ext}",
                        std::process::id(),
                        std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .unwrap_or_default()
                            .as_nanos()
                    ));
                    std::fs::write(&tmp, bytes)
                        .map_err(|e| format!("Failed writing plugin input image: {e}"))?;
                    json_inputs.insert(key, serde_json::json!(tmp.display().to_string()));
                    temp_files.push(tmp);
                }
                duckx_render::CustomSocketValue::Handle(id) => {
                    json_inputs.insert(key, serde_json::json!(id));
                }
                duckx_render::CustomSocketValue::Text(s) => {
                    json_inputs.insert(key, serde_json::json!(s));
                }
                duckx_render::CustomSocketValue::Number(n) => {
                    json_inputs.insert(key, serde_json::json!(n));
                }
                duckx_render::CustomSocketValue::Bool(b) => {
                    json_inputs.insert(key, serde_json::json!(b));
                }
                duckx_render::CustomSocketValue::Json(v) => {
                    json_inputs.insert(key, v.clone());
                }
            }
        }

        let exec_res = self.worker.execute_node(
            &input.data.type_id,
            serde_json::Value::Object(json_inputs),
            input.data.params.clone(),
            None,
            |_| {},
        );
        for tmp in temp_files {
            let _ = std::fs::remove_file(tmp);
        }
        let raw = exec_res.map_err(|e| e.to_string())?;
        let Some(obj) = raw.as_object() else {
            return Ok(Vec::new());
        };
        let mut out = Vec::new();
        for def in input
            .data
            .sockets
            .iter()
            .filter(|d| d.dir == duckx_core::SocketDir::Out)
        {
            let Some(val) = obj.get(def.key.as_str()) else {
                continue;
            };
            let converted = match def.ty {
                duckx_core::SocketType::Image => {
                    let path_str = val.as_str().ok_or_else(|| {
                        format!("Plugin image output `{}` must be a file path", def.key.as_str())
                    })?;
                    let bytes = std::fs::read(path_str).map_err(|e| {
                        format!("Failed reading plugin output image `{path_str}`: {e}")
                    })?;
                    let decoded = duckx_render::decode_image_bytes(&bytes).map_err(|e| {
                        format!("Failed decoding plugin output image `{path_str}`: {e}")
                    })?;
                    duckx_render::CustomSocketValue::Image(std::sync::Arc::new(decoded))
                }
                duckx_core::SocketType::Handle => {
                    let id = val.as_str().ok_or_else(|| {
                        format!("Plugin handle output `{}` must be a string", def.key.as_str())
                    })?;
                    duckx_render::CustomSocketValue::Handle(id.to_string())
                }
                duckx_core::SocketType::Text => duckx_render::CustomSocketValue::Text(
                    val.as_str()
                        .map(ToString::to_string)
                        .unwrap_or_else(|| val.to_string()),
                ),
                duckx_core::SocketType::Number => {
                    duckx_render::CustomSocketValue::Number(val.as_f64().unwrap_or(0.0) as f32)
                }
                duckx_core::SocketType::Bool => {
                    duckx_render::CustomSocketValue::Bool(val.as_bool().unwrap_or(false))
                }
                _ => duckx_render::CustomSocketValue::Json(val.clone()),
            };
            out.push((def.key, converted));
        }
        Ok(out)
    }

    fn model_fingerprint(&self, category: &str, relative_path: &str) -> Option<u64> {
        self.worker.model_file_fingerprint(category, relative_path)
    }

    fn runtime_epoch(&self) -> u64 {
        self.worker.runtime_epoch()
    }
}
