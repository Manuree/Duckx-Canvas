"""Duckx Canvas Out-of-Process Python Add-on Sidecar Worker.

Pure Python 3.9+ standard library server speaking authenticated loopback HTTP + NDJSON streaming
to `duckx-services::plugins::worker`.

Security & Lifecycle:
- Binds strictly to `127.0.0.1:0` (OS-assigned ephemeral port).
- Requires `Authorization: Bearer <token>` on every endpoint.
- Watches `--parent-pid` on a background thread and shuts down automatically if the parent dies.
"""

from __future__ import annotations

import argparse
import ctypes
import importlib.util
import inspect
import json
import os
import sys
import tempfile
import threading
import traceback
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from pathlib import Path
from typing import Any, Dict, List, Optional, Tuple


# Ensure the materialized runtime directory containing `duckx/__init__.py` is importable.
_SCRIPT_DIR = Path(__file__).resolve().parent
if str(_SCRIPT_DIR) not in sys.path:
    sys.path.insert(0, str(_SCRIPT_DIR))

import duckx  # noqa: E402


WORKER_VERSION = "1.0.0"


def _pid_is_alive(pid: int) -> bool:
    if pid <= 0:
        return True
    if os.name == "nt":
        try:
            PROCESS_QUERY_LIMITED_INFORMATION = 0x1000
            STILL_ACTIVE = 259
            kernel32 = ctypes.windll.kernel32
            handle = kernel32.OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, False, int(pid))
            if not handle:
                return False
            try:
                exit_code = ctypes.c_ulong()
                if not kernel32.GetExitCodeProcess(handle, ctypes.byref(exit_code)):
                    return False
                return exit_code.value == STILL_ACTIVE
            finally:
                kernel32.CloseHandle(handle)
        except Exception:
            return True
    else:
        try:
            os.kill(pid, 0)
            return True
        except ProcessLookupError:
            return False
        except PermissionError:
            return True
        except Exception:
            return True


class _WorkerState:
    def __init__(self, *, token: str, models_dir: str, max_loaded_models: int) -> None:
        self.token = token
        self.models_dir = models_dir
        self.extra_model_paths: Dict[str, List[str]] = {}
        self.temp_dir = Path(tempfile.gettempdir()) / f"duckx-worker-ipc-{os.getpid()}"
        self.model_cache = duckx.ModelCache(max_entries=max_loaded_models)
        self.handle_store = duckx.HandleStore()
        self._plugin_lock = threading.Lock()
        self._loaded_modules: Dict[str, Any] = {}
        self._loaded_addons: Dict[str, duckx.Addon] = {}
        self._plugin_errors: Dict[str, str] = {}
        self._jobs_lock = threading.Lock()
        self._active_jobs: Dict[str, threading.Event] = {}
        self.shutdown_requested = threading.Event()

    def _unload_plugin_locked(self, plugin_id: str) -> None:
        addon = self._loaded_addons.pop(plugin_id, None)
        if addon is not None and callable(addon.on_unload):
            try:
                addon.on_unload()
            except Exception:
                pass
        self._loaded_modules.pop(plugin_id, None)
        duckx._REGISTRY.clear_plugin(plugin_id)

    def sync_plugins(
        self,
        plugins: List[Dict[str, Any]],
        *,
        models_dir: Optional[str] = None,
        extra_model_paths: Optional[Dict[str, List[str]]] = None,
        max_loaded_models: Optional[int] = None,
    ) -> Dict[str, Any]:
        if models_dir:
            self.models_dir = models_dir
        if extra_model_paths is not None:
            self.extra_model_paths = extra_model_paths
        if max_loaded_models is not None:
            self.model_cache.set_max_entries(max_loaded_models)

        with self._plugin_lock:
            # Cleanly unregister previous plugin modules (supports Blender-style hot reload!).
            for old_id in list(self._loaded_modules.keys()):
                self._unload_plugin_locked(old_id)
            self._plugin_errors.clear()

            for item in plugins:
                pid = str(item.get("id", "")).strip()
                entry_path = Path(str(item.get("entry", "")))
                if not pid or not entry_path.is_file():
                    if pid:
                        self._plugin_errors[pid] = f"Entry file not found: {entry_path}"
                    continue

                duckx._REGISTRY.current_plugin_id = pid
                try:
                    mod_name = f"duckx_addon_{pid.replace('.', '_').replace('-', '_')}"
                    parent_dir = str(entry_path.parent)
                    is_pkg = entry_path.name == "__init__.py"
                    if is_pkg:
                        spec = importlib.util.spec_from_file_location(
                            mod_name,
                            str(entry_path),
                            submodule_search_locations=[parent_dir],
                        )
                    else:
                        if parent_dir not in sys.path:
                            sys.path.insert(0, parent_dir)
                        spec = importlib.util.spec_from_file_location(mod_name, str(entry_path))
                    if spec is None or spec.loader is None:
                        raise ImportError(f"Could not create module spec for {entry_path}")
                    module = importlib.util.module_from_spec(spec)
                    sys.modules[mod_name] = module
                    spec.loader.exec_module(module)
                    main_fn = getattr(module, "main", None)
                    if not callable(main_fn):
                        raise RuntimeError(
                            f"Add-on `{pid}` must define `def main(addon: duckx.Addon):`"
                        )
                    addon = duckx.Addon(
                        plugin_id=pid,
                        info=getattr(module, "duckx_info", None) or {},
                    )
                    main_fn(addon)
                    self._loaded_addons[pid] = addon
                    self._loaded_modules[pid] = module
                except Exception as exc:
                    self._loaded_addons.pop(pid, None)
                    duckx._REGISTRY.clear_plugin(pid)
                    self._plugin_errors[pid] = f"{type(exc).__name__}: {exc}"
                finally:
                    duckx._REGISTRY.current_plugin_id = ""

            nodes = [r.schema for r in duckx._REGISTRY.nodes.values()]
            tools = [r.schema for r in duckx._REGISTRY.tools.values()]
            objects = [r.schema for r in duckx._REGISTRY.objects.values()]
            scripts = [r.schema for r in duckx._REGISTRY.scripts.values()]
            event_hooks = [r.schema for r in duckx._REGISTRY.event_hooks.values()]
            importers = [r.schema for r in duckx._REGISTRY.importers.values()]
            exporters = [r.schema for r in duckx._REGISTRY.exporters.values()]
            ui_bundle = {
                "panels": [v[1] for v in duckx._REGISTRY.ui_panels.values()],
                "toolbar_tools": [v[1] for v in duckx._REGISTRY.ui_toolbar_tools.values()],
                "object_bar_items": [v[1] for v in duckx._REGISTRY.ui_object_bars.values()],
                "context_menu_items": [v[1] for v in duckx._REGISTRY.ui_context_menus.values()],
                "modals": [v[1] for v in duckx._REGISTRY.ui_modals.values()],
                "keybindings": [v[1] for v in duckx._REGISTRY.ui_keybindings.values()],
            }
            return {
                "loaded_plugins": sorted(self._loaded_modules.keys()),
                "errors": dict(self._plugin_errors),
                "nodes": nodes,
                "tools": tools,
                "objects": objects,
                "scripts": scripts,
                "event_hooks": event_hooks,
                "importers": importers,
                "exporters": exporters,
                "ui": ui_bundle,
            }

    def shutdown_all(self) -> None:
        with self._plugin_lock:
            for old_id in list(self._loaded_modules.keys()):
                self._unload_plugin_locked(old_id)
        self.model_cache.unload(None)
        self.handle_store.clear()
        self.shutdown_requested.set()

    def register_job(self, job_id: str) -> threading.Event:
        ev = threading.Event()
        with self._jobs_lock:
            self._active_jobs[job_id] = ev
        return ev

    def finish_job(self, job_id: str) -> None:
        with self._jobs_lock:
            self._active_jobs.pop(job_id, None)

    def cancel_job(self, job_id: str) -> bool:
        with self._jobs_lock:
            ev = self._active_jobs.get(job_id)
            if ev is not None:
                ev.set()
                return True
        return False


def _invoke_plugin_callable(
    fn: Any,
    ctx: duckx.Context,
    inputs: Dict[str, Any],
    params: Dict[str, Any],
) -> Any:
    """Calls a plugin function ergonomically: passes matching kwargs (inputs + params) cleanly."""
    merged: Dict[str, Any] = {}
    merged.update(params or {})
    merged.update(inputs or {})

    sig = inspect.signature(fn)
    param_list = list(sig.parameters.values())
    has_var_kw = any(p.kind == inspect.Parameter.VAR_KEYWORD for p in param_list)

    # First positional param is `ctx` if present.
    args: List[Any] = []
    kw_params = param_list
    if param_list and param_list[0].kind in (
        inspect.Parameter.POSITIONAL_ONLY,
        inspect.Parameter.POSITIONAL_OR_KEYWORD,
    ):
        args.append(ctx)
        kw_params = param_list[1:]

    if has_var_kw:
        kwargs = dict(merged)
    else:
        accepted = {p.name for p in kw_params}
        kwargs = {k: v for k, v in merged.items() if k in accepted}

    return fn(*args, **kwargs)


def _make_handler(state: _WorkerState, server_ref: List[Optional[ThreadingHTTPServer]]):
    class Handler(BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"

        def log_message(self, format: str, *args: Any) -> None:
            # Keep stdout reserved for the startup handshake; emit errors to stderr only.
            pass

        def _check_auth(self) -> bool:
            auth = self.headers.get("Authorization", "")
            expected = f"Bearer {state.token}"
            if auth != expected:
                self._send_json(401, {"error": "Unauthorized"})
                return False
            return True

        def _read_json(self) -> Dict[str, Any]:
            length = int(self.headers.get("Content-Length", "0") or "0")
            if length <= 0:
                return {}
            raw = self.rfile.read(length)
            return json.loads(raw.decode("utf-8"))

        def _send_json(self, code: int, payload: Dict[str, Any]) -> None:
            body = json.dumps(payload).encode("utf-8")
            self.send_response(code)
            self.send_header("Content-Type", "application/json")
            self.send_header("Content-Length", str(len(body)))
            self.send_header("Connection", "close")
            self.end_headers()
            self.wfile.write(body)

        def do_GET(self) -> None:
            if not self._check_auth():
                return
            if self.path == "/v1/health":
                self._send_json(
                    200,
                    {
                        "status": "ok",
                        "worker_version": WORKER_VERSION,
                        "python_version": sys.version.split()[0],
                        "pid": os.getpid(),
                        "loaded_plugins": len(state._loaded_modules),
                        "loaded_models": len(state.model_cache.snapshot()),
                        "active_handles": state.handle_store.count(),
                    },
                )
                return
            if self.path == "/v1/models/loaded":
                self._send_json(
                    200,
                    {
                        "models": state.model_cache.snapshot(),
                        "active_handles": state.handle_store.count(),
                    },
                )
                return
            self._send_json(404, {"error": f"Unknown endpoint {self.path}"})

        def do_POST(self) -> None:
            if not self._check_auth():
                return
            try:
                body = self._read_json()
            except Exception as exc:
                self._send_json(400, {"error": f"Invalid JSON body: {exc}"})
                return

            if self.path == "/v1/plugins/sync":
                res = state.sync_plugins(
                    body.get("plugins", []),
                    models_dir=body.get("models_dir"),
                    extra_model_paths=body.get("extra_model_paths"),
                    max_loaded_models=body.get("max_loaded_models"),
                )
                self._send_json(200, res)
                return

            if self.path == "/v1/cancel":
                job_id = str(body.get("job_id", ""))
                cancelled = state.cancel_job(job_id)
                self._send_json(200, {"job_id": job_id, "cancelled": cancelled})
                return

            if self.path == "/v1/models/unload":
                key = body.get("key")
                clear_handles = bool(body.get("clear_handles", key is None))
                evicted = state.model_cache.unload(key)
                cleared_handles = state.handle_store.clear() if clear_handles else 0
                self._send_json(
                    200,
                    {"evicted_models": evicted, "cleared_handles": cleared_handles},
                )
                return

            if self.path == "/v1/shutdown":
                state.shutdown_all()
                self._send_json(200, {"status": "shutting_down"})
                srv = server_ref[0]
                if srv is not None:
                    threading.Thread(target=srv.shutdown, daemon=True).start()
                return

            if self.path == "/v1/execute":
                self._handle_execute(body)
                return

            self._send_json(404, {"error": f"Unknown endpoint {self.path}"})

        def _handle_execute(self, body: Dict[str, Any]) -> None:
            kind = str(body.get("kind", "node"))
            target_id = str(body.get("target_id", "")).strip()
            job_id = str(body.get("job_id") or f"job-{os.getpid()}")
            inputs = body.get("inputs") or {}
            params = body.get("params") or {}
            doc_snapshot = body.get("doc_snapshot")

            fn = None
            if kind == "node":
                rec = duckx._REGISTRY.nodes.get(target_id)
                if rec is not None:
                    fn = rec.fn
            elif kind == "tool":
                rec = duckx._REGISTRY.tools.get(target_id)
                if rec is None:
                    # Also allow lookup by capability name (e.g. target_id="ocr")
                    for cand in duckx._REGISTRY.tools.values():
                        if cand.schema.get("capability") == target_id.lower():
                            rec = cand
                            break
                if rec is not None:
                    fn = rec.fn
            elif kind == "object":
                rec = duckx._REGISTRY.objects.get(target_id)
                if rec is not None:
                    fn = rec.fn
            elif kind == "script":
                rec = duckx._REGISTRY.scripts.get(target_id)
                if rec is not None:
                    fn = rec.fn
            elif kind == "event_hook":
                rec = duckx._REGISTRY.event_hooks.get(target_id)
                if rec is not None:
                    fn = rec.fn
            elif kind == "importer":
                rec = duckx._REGISTRY.importers.get(target_id)
                if rec is not None:
                    fn = rec.fn
            elif kind == "exporter":
                rec = duckx._REGISTRY.exporters.get(target_id)
                if rec is not None:
                    fn = rec.fn
            elif kind == "ui_event":
                entry = duckx._REGISTRY.ui_handlers.get(target_id)
                if entry is not None:
                    fn = entry[1]

            if fn is None:
                self._send_json(404, {"error": f"Unknown plugin {kind} `{target_id}`"})
                return

            # Stream NDJSON events directly over HTTP/1.1 connection-close body.
            self.send_response(200)
            self.send_header("Content-Type", "application/x-ndjson")
            self.send_header("Connection", "close")
            self.end_headers()

            write_lock = threading.Lock()

            def emit(event: Dict[str, Any]) -> None:
                line = (json.dumps(event) + "\n").encode("utf-8")
                with write_lock:
                    try:
                        self.wfile.write(line)
                        self.wfile.flush()
                    except Exception:
                        pass

            cancel_ev = state.register_job(job_id)
            ctx = duckx.Context(
                job_id=job_id,
                cancel_event=cancel_ev,
                emit_event=emit,
                model_cache=state.model_cache,
                handle_store=state.handle_store,
                models_dir=state.models_dir,
                extra_model_paths=state.extra_model_paths,
                temp_dir=str(state.temp_dir),
                doc_snapshot=doc_snapshot if isinstance(doc_snapshot, dict) else None,
            )
            try:
                result = _invoke_plugin_callable(fn, ctx, inputs, params)
                if result is None:
                    outputs: Dict[str, Any] = {}
                elif isinstance(result, dict):
                    outputs = result
                else:
                    outputs = {"result": result}
                commands: List[Dict[str, Any]] = list(ctx._queued_commands)
                returned_cmds = outputs.get("commands")
                if isinstance(returned_cmds, list):
                    for cmd in returned_cmds:
                        if isinstance(cmd, dict):
                            commands.append(cmd)
                ev: Dict[str, Any] = {"event": "result", "outputs": outputs}
                if commands:
                    ev["commands"] = commands
                emit(ev)
            except duckx.CancelledError:
                emit({"event": "cancelled"})
            except Exception as exc:
                emit(
                    {
                        "event": "error",
                        "message": f"{type(exc).__name__}: {exc}",
                        "traceback": traceback.format_exc(),
                    }
                )
            finally:
                state.finish_job(job_id)

    return Handler


def main(argv: Optional[List[str]] = None) -> int:
    parser = argparse.ArgumentParser(description="Duckx Canvas Python Add-on Sidecar Worker")
    parser.add_argument("--token", required=True)
    parser.add_argument("--parent-pid", type=int, default=0)
    parser.add_argument("--models-dir", default="")
    parser.add_argument("--max-loaded-models", type=int, default=2)
    args = parser.parse_args(argv)

    state = _WorkerState(
        token=args.token,
        models_dir=args.models_dir,
        max_loaded_models=args.max_loaded_models,
    )
    server_ref: List[Optional[ThreadingHTTPServer]] = [None]
    server = ThreadingHTTPServer(("127.0.0.1", 0), _make_handler(state, server_ref))
    server.daemon_threads = True
    server_ref[0] = server
    port = server.server_address[1]

    # Watchdog thread: exits cleanly if parent Duckx process terminates unexpectedly.
    if args.parent_pid > 0:
        def _watchdog() -> None:
            while not state.shutdown_requested.wait(1.5):
                if not _pid_is_alive(args.parent_pid):
                    state.shutdown_all()
                    try:
                        server.shutdown()
                    except Exception:
                        pass
                    return

        threading.Thread(target=_watchdog, daemon=True).start()

    handshake = {
        "status": "ready",
        "port": port,
        "pid": os.getpid(),
        "python": sys.version.split()[0],
        "worker_version": WORKER_VERSION,
    }
    sys.stdout.write(json.dumps(handshake) + "\n")
    sys.stdout.flush()

    try:
        server.serve_forever(poll_interval=0.25)
    except KeyboardInterrupt:
        pass
    finally:
        state.shutdown_all()
        server.server_close()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
