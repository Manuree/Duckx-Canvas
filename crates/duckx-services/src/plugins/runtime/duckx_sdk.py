"""Duckx Canvas Python Add-on SDK (`import duckx`).

Auto-injected into `sys.path` by the Duckx Canvas sidecar worker — addon authors
never need to `pip install duckx`.

Recommended class-based + `main(addon)` style (`plugins/hello_plugin/__init__.py` or `.py`):

    import duckx

    duckx_info = {
        "id": "demo.hello_ai",
        "name": "Hello AI",
        "version": (1, 0, 0),
        "author": "Duckx",
        "category": "AI",
    }

    class EchoNode(duckx.Node):
        id = "demo.echo"
        title = "Echo Text"
        inputs = [duckx.TextIn("text")]
        outputs = [duckx.TextOut("text")]
        params = [duckx.String("prefix", label="Prefix", default="Hello: ")]

        def run(self, ctx: duckx.Context, text: str = "", prefix: str = "Hello: "):
            ctx.progress(0.5, "Formatting...")
            return {"text": f"{prefix}{text}"}

    def main(addon: duckx.Addon):
        addon.add(EchoNode)

    if __name__ == "__main__":
        duckx.app(main)
"""

from __future__ import annotations

import argparse
import gc
import json
import os
import re
import sys
import tempfile
import threading
import time
import uuid
from collections import OrderedDict
from dataclasses import dataclass, field
from pathlib import Path
from typing import Any, Callable, Dict, List, Optional, Sequence, Tuple


class CancelledError(Exception):
    """Raised by `ctx.check_cancelled()` when the user cancels a running job."""


# ---------------------------------------------------------------------------
# Socket & Parameter Schema Builders (matching duckx-core serde JSON)
# ---------------------------------------------------------------------------

def Socket(
    key: str,
    ty: str,
    dir: str,
    *,
    multi: bool = False,
    mask: bool = False,
    handle_tag: Optional[str] = None,
) -> Dict[str, Any]:
    """Low-level socket definition matching `duckx_core::SocketDef`."""
    d: Dict[str, Any] = {
        "key": str(key),
        "ty": str(ty).lower(),
        "dir": str(dir).lower(),
    }
    if multi:
        d["multi"] = True
    if mask:
        d["mask"] = True
    if handle_tag:
        d["handle_tag"] = str(handle_tag).strip().upper()
    return d


def ImageIn(key: str = "image", *, multi: bool = False) -> Dict[str, Any]:
    return Socket(key, "image", "in", multi=multi)


def ImageOut(key: str = "image") -> Dict[str, Any]:
    return Socket(key, "image", "out")


def NumberIn(key: str = "value", *, mask: bool = False) -> Dict[str, Any]:
    return Socket(key, "number", "in", mask=mask)


def NumberOut(key: str = "value") -> Dict[str, Any]:
    return Socket(key, "number", "out")


def TextIn(key: str = "text") -> Dict[str, Any]:
    return Socket(key, "text", "in")


def TextOut(key: str = "text") -> Dict[str, Any]:
    return Socket(key, "text", "out")


def BoolIn(key: str = "flag") -> Dict[str, Any]:
    return Socket(key, "bool", "in")


def BoolOut(key: str = "flag") -> Dict[str, Any]:
    return Socket(key, "bool", "out")


def ColorIn(key: str = "color") -> Dict[str, Any]:
    return Socket(key, "color", "in")


def ColorOut(key: str = "color") -> Dict[str, Any]:
    return Socket(key, "color", "out")


def HandleIn(key: str, *, tag: Optional[str] = None, multi: bool = False) -> Dict[str, Any]:
    """Typed opaque handle input (e.g. `tag="MODEL"`, `"CLIP"`, `"VAE"`, `"LATENT"`)."""
    return Socket(key, "handle", "in", multi=multi, handle_tag=tag)


def HandleOut(key: str, *, tag: Optional[str] = None) -> Dict[str, Any]:
    """Typed opaque handle output (e.g. `tag="MODEL"`, `"CLIP"`, `"VAE"`, `"LATENT"`)."""
    return Socket(key, "handle", "out", handle_tag=tag)


def Vec2In(key: str = "vector", *, mask: bool = False) -> Dict[str, Any]:
    return Socket(key, "vec2", "in", mask=mask)


def Vec2Out(key: str = "vector") -> Dict[str, Any]:
    return Socket(key, "vec2", "out")


def PathIn(key: str = "path") -> Dict[str, Any]:
    return Socket(key, "path", "in")


def PathOut(key: str = "path") -> Dict[str, Any]:
    return Socket(key, "path", "out")


def ObjectIn(key: str = "object") -> Dict[str, Any]:
    return Socket(key, "object", "in")


def ObjectOut(key: str = "object") -> Dict[str, Any]:
    return Socket(key, "object", "out")


def StyleIn(key: str = "style") -> Dict[str, Any]:
    return Socket(key, "style", "in")


def StyleOut(key: str = "style") -> Dict[str, Any]:
    return Socket(key, "style", "out")


def Float(
    key: str,
    *,
    label: Optional[str] = None,
    default: float = 0.0,
    min: float = 0.0,
    max: float = 1.0,
    step: float = 0.05,
) -> Dict[str, Any]:
    return {
        "key": key,
        "label": label or key.replace("_", " ").title(),
        "kind": {"type": "float", "min": float(min), "max": float(max), "step": float(step)},
        "default": float(default),
    }


def Int(
    key: str,
    *,
    label: Optional[str] = None,
    default: int = 0,
    min: int = 0,
    max: int = 100,
) -> Dict[str, Any]:
    return {
        "key": key,
        "label": label or key.replace("_", " ").title(),
        "kind": {"type": "int", "min": int(min), "max": int(max)},
        "default": int(default),
    }


def Bool(
    key: str,
    *,
    label: Optional[str] = None,
    default: bool = False,
) -> Dict[str, Any]:
    return {
        "key": key,
        "label": label or key.replace("_", " ").title(),
        "kind": {"type": "bool"},
        "default": bool(default),
    }


def String(
    key: str,
    *,
    label: Optional[str] = None,
    default: str = "",
) -> Dict[str, Any]:
    return {
        "key": key,
        "label": label or key.replace("_", " ").title(),
        "kind": {"type": "string"},
        "default": str(default),
    }


def Enum(
    key: str,
    options: Sequence[str],
    *,
    label: Optional[str] = None,
    default: Optional[str] = None,
) -> Dict[str, Any]:
    opts = [str(o) for o in options]
    chosen = default if default is not None else (opts[0] if opts else "")
    return {
        "key": key,
        "label": label or key.replace("_", " ").title(),
        "kind": {"type": "enum", "options": opts},
        "default": str(chosen),
    }


def Color(
    key: str,
    *,
    label: Optional[str] = None,
    default: Sequence[int] = (255, 255, 255),
) -> Dict[str, Any]:
    rgb = [int(c) for c in list(default)[:3]]
    while len(rgb) < 3:
        rgb.append(255)
    return {
        "key": key,
        "label": label or key.replace("_", " ").title(),
        "kind": {"type": "color"},
        "default": rgb,
    }


def ModelFile(
    key: str = "model",
    *,
    category: str = "checkpoints",
    extensions: Optional[Sequence[str]] = None,
    source_url: Optional[str] = None,
    example_files: Optional[Sequence[str]] = None,
    hint: Optional[str] = None,
    label: Optional[str] = None,
    default: str = "",
) -> Dict[str, Any]:
    """Local model weight dropdown populated from `models/<category>/` & `extra_model_paths`."""
    kind: Dict[str, Any] = {"type": "model_file", "category": str(category).lower()}
    if extensions:
        kind["extensions"] = [str(e).lstrip(".").lower() for e in extensions]
    if source_url:
        src = str(source_url).strip()
        if src:
            kind["source_url"] = src
    if example_files:
        examples = [str(f).strip() for f in example_files if str(f).strip()]
        if examples:
            kind["example_files"] = examples
    if hint:
        h = str(hint).strip()
        if h:
            kind["hint"] = h
    return {
        "key": key,
        "label": label or key.replace("_", " ").title(),
        "kind": kind,
        "default": str(default),
    }


# ---------------------------------------------------------------------------
# Model LRU Cache & Opaque Handle Store (VRAM Lifecycle Manager)
# ---------------------------------------------------------------------------

def _release_gpu_memory() -> None:
    gc.collect()
    try:
        import sys
        if "torch" in sys.modules:
            torch = sys.modules["torch"]
            if hasattr(torch, "cuda") and torch.cuda.is_available():
                torch.cuda.empty_cache()
            if hasattr(torch, "mps") and hasattr(torch.mps, "empty_cache"):
                torch.mps.empty_cache()
    except Exception:
        pass


@dataclass
class _CachedModelEntry:
    key: str
    value: Any
    loader_kind: str = "custom"
    device: str = "cpu"
    size_bytes: int = 0
    loaded_at: float = field(default_factory=time.time)
    last_used: float = field(default_factory=time.time)


class ModelCache:
    """Thread-safe LRU cache for loaded AI models with automatic VRAM/RAM cleanup."""

    def __init__(self, max_entries: int = 2) -> None:
        self._lock = threading.Lock()
        self._max_entries = max(1, int(max_entries))
        self._entries: "OrderedDict[str, _CachedModelEntry]" = OrderedDict()

    def set_max_entries(self, max_entries: int) -> None:
        with self._lock:
            self._max_entries = max(1, int(max_entries))
            self._evict_overflow_locked()

    def get_or_load(
        self,
        key: str,
        loader: Callable[[], Any],
        *,
        loader_kind: str = "custom",
        device: str = "auto",
        size_bytes: int = 0,
    ) -> Any:
        with self._lock:
            entry = self._entries.get(key)
            if entry is not None:
                entry.last_used = time.time()
                self._entries.move_to_end(key)
                return entry.value

        # Run potentially expensive load outside the lock so health/cancel remain responsive.
        loaded = loader()
        now = time.time()
        with self._lock:
            self._entries[key] = _CachedModelEntry(
                key=key,
                value=loaded,
                loader_kind=loader_kind,
                device=device,
                size_bytes=int(size_bytes),
                loaded_at=now,
                last_used=now,
            )
            self._entries.move_to_end(key)
            self._evict_overflow_locked()
        return loaded

    def unload(self, key: Optional[str] = None) -> int:
        evicted = []
        with self._lock:
            if key is None:
                evicted = list(self._entries.values())
                self._entries.clear()
            else:
                entry = self._entries.pop(key, None)
                if entry is not None:
                    evicted.append(entry)
        for item in evicted:
            self._dispose_value(item.value)
        if evicted:
            _release_gpu_memory()
        return len(evicted)

    def snapshot(self) -> List[Dict[str, Any]]:
        with self._lock:
            return [
                {
                    "key": e.key,
                    "loader_kind": e.loader_kind,
                    "device": e.device,
                    "size_bytes": e.size_bytes,
                    "loaded_at": e.loaded_at,
                    "last_used": e.last_used,
                }
                for e in self._entries.values()
            ]

    def _evict_overflow_locked(self) -> None:
        evicted = []
        while len(self._entries) > self._max_entries:
            _, oldest = self._entries.popitem(last=False)
            evicted.append(oldest)
        if evicted:
            for item in evicted:
                self._dispose_value(item.value)
            _release_gpu_memory()

    @staticmethod
    def _dispose_value(val: Any) -> None:
        try:
            unload_fn = getattr(val, "unload", None)
            if callable(unload_fn):
                unload_fn()
        except Exception:
            pass


@dataclass
class _HandleRecord:
    handle_id: str
    tag: str
    value: Any
    created_at: float = field(default_factory=time.time)


class HandleStore:
    """In-memory opaque handle table for `SocketType::Handle` values (`MODEL`, `VAE`, `LATENT`)."""

    def __init__(self, max_handles: int = 128) -> None:
        self._lock = threading.Lock()
        self._max_handles = max(16, int(max_handles))
        self._handles: "OrderedDict[str, _HandleRecord]" = OrderedDict()

    def put(self, tag: str, value: Any) -> str:
        norm_tag = str(tag or "HANDLE").strip().upper()
        hid = f"handle:{norm_tag}:{uuid.uuid4().hex[:12]}"
        with self._lock:
            self._handles[hid] = _HandleRecord(handle_id=hid, tag=norm_tag, value=value)
            self._handles.move_to_end(hid)
            while len(self._handles) > self._max_handles:
                self._handles.popitem(last=False)
        return hid

    def get(self, handle_id: str, expected_tag: Optional[str] = None) -> Any:
        with self._lock:
            rec = self._handles.get(handle_id)
            if rec is None:
                raise KeyError(f"Unknown or evicted handle `{handle_id}`")
            if expected_tag and rec.tag != expected_tag.strip().upper():
                raise TypeError(
                    f"Handle `{handle_id}` has tag `{rec.tag}`, expected `{expected_tag.upper()}`"
                )
            self._handles.move_to_end(handle_id)
            return rec.value

    def clear(self) -> int:
        with self._lock:
            n = len(self._handles)
            self._handles.clear()
        if n:
            _release_gpu_memory()
        return n

    def count(self) -> int:
        with self._lock:
            return len(self._handles)


def _normalize_model_category(category: str) -> str:
    """Normalizes a model category name/alias identically to Rust `ModelCategory::parse`."""
    token = str(category or "").strip().lower()
    if token == "ocr":
        return "ocr"
    if token in ("checkpoint", "checkpoints"):
        return "checkpoints"
    if token in ("diffusion_models", "diffusion-models", "diffusion", "unet", "unets"):
        return "diffusion_models"
    if token in ("vae", "vaes"):
        return "vae"
    if token in ("lora", "loras"):
        return "loras"
    if token in ("upscale", "upscalers", "esrgan"):
        return "upscale"
    if token in ("vlm", "vision", "multimodal"):
        return "vlm"
    if token in ("embedding", "embeddings"):
        return "embeddings"
    return "custom"


# ---------------------------------------------------------------------------
# Read-only Session / Document Snapshot Wrapper (Task 7: Scripting API)
# ---------------------------------------------------------------------------

class DocumentView:
    """Read-only view over a serialized `duckx_core::build_session_snapshot` payload."""

    def __init__(self, snapshot: Optional[Dict[str, Any]] = None) -> None:
        raw = dict(snapshot or {})
        doc = raw.get("document") if isinstance(raw.get("document"), dict) else {}
        self._raw = raw
        self._doc = doc

    @property
    def raw(self) -> Dict[str, Any]:
        return self._raw

    @property
    def epoch(self) -> int:
        return int(self._raw.get("epoch", 0) or 0)

    @property
    def dirty(self) -> bool:
        return bool(self._raw.get("dirty", False))

    @property
    def can_undo(self) -> bool:
        return bool(self._raw.get("can_undo", False))

    @property
    def can_redo(self) -> bool:
        return bool(self._raw.get("can_redo", False))

    @property
    def selection(self) -> List[str]:
        sel = self._raw.get("selection")
        return list(sel) if isinstance(sel, list) else []

    @property
    def isolated_group(self) -> Optional[str]:
        val = self._raw.get("isolated_group")
        return str(val) if isinstance(val, str) and val else None

    @property
    def viewport(self) -> Dict[str, Any]:
        vp = self._raw.get("viewport")
        return dict(vp) if isinstance(vp, dict) else {}

    @property
    def meta(self) -> Dict[str, Any]:
        m = self._doc.get("meta")
        return dict(m) if isinstance(m, dict) else {}

    @property
    def items(self) -> List[Dict[str, Any]]:
        its = self._doc.get("items")
        return list(its) if isinstance(its, list) else []

    @property
    def objects(self) -> List[Dict[str, Any]]:
        return self.items

    @property
    def wires(self) -> List[Dict[str, Any]]:
        ws = self._doc.get("wires")
        return list(ws) if isinstance(ws, list) else []

    @property
    def flows(self) -> List[Dict[str, Any]]:
        fs = self._doc.get("flows")
        return list(fs) if isinstance(fs, list) else []

    @property
    def selected_objects(self) -> List[Dict[str, Any]]:
        sel_set = set(self.selection)
        return [item for item in self.items if item.get("key") in sel_set]

    def get(self, key_or_name: str) -> Optional[Dict[str, Any]]:
        target = str(key_or_name or "")
        for item in self.items:
            if item.get("key") == target:
                return item
        for item in self.items:
            if item.get("name") == target:
                return item
        return None

    def query(
        self,
        *,
        kind: Optional[str] = None,
        name: Optional[str] = None,
        parent: Optional[str] = None,
    ) -> List[Dict[str, Any]]:
        out: List[Dict[str, Any]] = []
        needle = name.lower() if name else None
        for item in self.items:
            if kind is not None and item.get("kind") != kind:
                continue
            if needle is not None and needle not in str(item.get("name", "")).lower():
                continue
            if parent is not None:
                if parent == "root":
                    if item.get("parent_key") is not None:
                        continue
                elif item.get("parent_key") != parent:
                    continue
            out.append(item)
        return out

    def meta_of(self, key: str) -> Dict[str, Any]:
        item = self.get(key)
        if not item:
            return {}
        m = item.get("meta")
        return dict(m) if isinstance(m, dict) else {}


# ---------------------------------------------------------------------------
# Execution Context passed to every duckx.Node, duckx.Tool, and duckx.Script
# ---------------------------------------------------------------------------

class Context:
    """Runtime execution context passed as the first argument to plugin functions."""

    def __init__(
        self,
        *,
        job_id: str,
        cancel_event: threading.Event,
        emit_event: Callable[[Dict[str, Any]], None],
        model_cache: ModelCache,
        handle_store: HandleStore,
        models_dir: str,
        extra_model_paths: Optional[Dict[str, List[str]]] = None,
        temp_dir: str = "",
        doc_snapshot: Optional[Dict[str, Any]] = None,
    ) -> None:
        self.job_id = job_id
        self._cancel_event = cancel_event
        self._emit = emit_event
        self._model_cache = model_cache
        self._handle_store = handle_store
        self.models_dir = Path(models_dir) if models_dir else Path(".")
        self.extra_model_paths = extra_model_paths or {}
        self.temp_dir = Path(temp_dir) if temp_dir else Path(".")
        self.doc: DocumentView = DocumentView(doc_snapshot)
        self._queued_commands: List[Dict[str, Any]] = []

    @property
    def commands(self) -> List[Dict[str, Any]]:
        """Read-only copy of queued `duckx_core::Command` dicts."""
        return list(self._queued_commands)

    def exec(self, commands: Any) -> "Context":
        """Queues one `duckx_core::Command` dict or a list of command dicts.

        Applied atomically by the host as a single undo step when the script/tool returns.
        """
        if isinstance(commands, dict):
            self._queued_commands.append(dict(commands))
        elif isinstance(commands, (list, tuple)):
            for cmd in commands:
                if not isinstance(cmd, dict):
                    raise TypeError(f"ctx.exec() command entries must be dicts; got {type(cmd).__name__}")
                self._queued_commands.append(dict(cmd))
        else:
            raise TypeError(f"ctx.exec() expects a dict or list of dicts; got {type(commands).__name__}")
        return self

    def add_rect(
        self,
        name: str = "Rect",
        *,
        x: float = 0.0,
        y: float = 0.0,
        width: float = 160.0,
        height: float = 100.0,
        corner_radius: float = 0.0,
        fill: Optional[Dict[str, float]] = None,
        parent_key: Optional[str] = None,
        as_ref: Optional[str] = None,
    ) -> "Context":
        cmd: Dict[str, Any] = {
            "cmd": "add_rect",
            "name": name,
            "x": float(x),
            "y": float(y),
            "width": float(width),
            "height": float(height),
            "corner_radius": float(corner_radius),
        }
        if fill is not None:
            cmd["fill"] = fill
        if parent_key is not None:
            cmd["parent_key"] = parent_key
        if as_ref is not None:
            cmd["as"] = as_ref
        return self.exec(cmd)

    def add_text(
        self,
        text: str,
        *,
        name: Optional[str] = None,
        x: float = 0.0,
        y: float = 0.0,
        width: float = 240.0,
        font_size: float = 16.0,
        color: Optional[Dict[str, float]] = None,
        parent_key: Optional[str] = None,
        as_ref: Optional[str] = None,
    ) -> "Context":
        cmd: Dict[str, Any] = {
            "cmd": "add_text",
            "name": name or (text[:24] if text else "Text"),
            "text": str(text),
            "x": float(x),
            "y": float(y),
            "width": float(width),
            "font_size": float(font_size),
        }
        if color is not None:
            cmd["color"] = color
        if parent_key is not None:
            cmd["parent_key"] = parent_key
        if as_ref is not None:
            cmd["as"] = as_ref
        return self.exec(cmd)

    def patch(self, key: str, patch: Dict[str, Any]) -> "Context":
        return self.exec({"cmd": "patch_object", "key": str(key), "patch": dict(patch)})

    def delete(self, keys: Sequence[str]) -> "Context":
        return self.exec({"cmd": "delete_by_keys", "keys": [str(k) for k in keys]})

    def select(self, keys: Sequence[str]) -> "Context":
        return self.exec({"cmd": "select_by_keys", "keys": [str(k) for k in keys]})

    def set_meta(self, key: str, meta_key: str, value: Any) -> "Context":
        return self.exec({"cmd": "set_object_meta", "key": str(key), "meta_key": str(meta_key), "value": value})

    def set_doc_meta(self, meta_key: str, value: Any) -> "Context":
        return self.exec({"cmd": "set_document_meta", "meta_key": str(meta_key), "value": value})

    @property
    def is_cancelled(self) -> bool:
        return self._cancel_event.is_set()

    def check_cancelled(self) -> None:
        if self._cancel_event.is_set():
            raise CancelledError("Cancelled by Duckx Canvas")

    def progress(self, fraction: float, stage: str = "") -> None:
        self.check_cancelled()
        clamped = max(0.0, min(1.0, float(fraction)))
        self._emit({"event": "progress", "progress": clamped, "stage": str(stage)})

    def preview(self, image_path: str) -> None:
        self.check_cancelled()
        self._emit({"event": "preview", "path": str(image_path)})

    def log(self, message: str) -> None:
        self._emit({"event": "log", "message": str(message)})

    def resolve_model(self, category: str, relative_or_abs: str) -> Path:
        """Resolves a model weight path inside `models/<category>/` or `extra_model_paths`."""
        raw = str(relative_or_abs or "").strip()
        if not raw:
            raise FileNotFoundError(f"No model selected for category `{category}`")
        direct = Path(raw)
        if direct.is_absolute() and direct.is_file():
            return direct
        raw_cat = str(category or "").strip().lower()
        norm_cat = _normalize_model_category(raw_cat)

        raw_posix = raw.replace("\\", "/").lstrip("./")
        rel_candidates: List[str] = [raw_posix]
        for prefix in (f"{raw_cat}/", f"{norm_cat}/"):
            if prefix != "/" and raw_posix.lower().startswith(prefix):
                stripped = raw_posix[len(prefix) :]
                if stripped and stripped not in rel_candidates:
                    rel_candidates.append(stripped)

        candidates: List[Path] = []
        cats_to_check: List[str] = []
        if raw_cat:
            cats_to_check.append(raw_cat)
        if norm_cat not in cats_to_check:
            cats_to_check.append(norm_cat)

        for cat_dir in cats_to_check:
            for rel in rel_candidates:
                candidates.append(self.models_dir / cat_dir / rel)
        candidates.append(self.models_dir / raw_posix)

        root_keys = {"all", "root", "base", "models"}
        for extra_key, extra_roots in self.extra_model_paths.items():
            key_lower = str(extra_key or "").strip().lower()
            is_root_key = key_lower in root_keys
            key_matches = is_root_key or key_lower == raw_cat or _normalize_model_category(key_lower) == norm_cat
            for extra_root in extra_roots:
                root_path = Path(extra_root)
                has_cat_subdir = (root_path / norm_cat).is_dir() or (
                    bool(raw_cat) and (root_path / raw_cat).is_dir()
                )
                if not key_matches and not has_cat_subdir:
                    continue
                if is_root_key or has_cat_subdir:
                    for cat_dir in cats_to_check:
                        for rel in rel_candidates:
                            candidates.append(root_path / cat_dir / rel)
                for rel in rel_candidates:
                    candidates.append(root_path / rel)

        for cand in candidates:
            if cand.is_file():
                return cand
        searched = ", ".join(f"`{self.models_dir / c}`" for c in cats_to_check)
        raise FileNotFoundError(
            f"Model `{raw}` not found in {searched} or extra_model_paths"
        )

    def load_cached(
        self,
        key: str,
        loader: Callable[[], Any],
        *,
        loader_kind: str = "custom",
        device: str = "auto",
        size_bytes: int = 0,
    ) -> Any:
        """Loads a model once and keeps it warm in the worker's LRU VRAM/RAM cache."""
        self.check_cancelled()
        return self._model_cache.get_or_load(
            key,
            loader,
            loader_kind=loader_kind,
            device=device,
            size_bytes=size_bytes,
        )

    def put_handle(self, tag: str, value: Any) -> str:
        """Stores an in-memory object (weights, tokenizer, latent) and returns an opaque handle ID."""
        return self._handle_store.put(tag, value)

    def get_handle(self, handle_id: str, expected_tag: Optional[str] = None) -> Any:
        """Retrieves an in-memory object from an opaque handle ID passed over a `Handle` socket."""
        return self._handle_store.get(handle_id, expected_tag=expected_tag)

    def temp_file(self, suffix: str = ".png") -> Path:
        """Allocates a unique temporary file path for binary/image IPC output."""
        self.temp_dir.mkdir(parents=True, exist_ok=True)
        return self.temp_dir / f"{self.job_id}-{uuid.uuid4().hex[:8]}{suffix}"


# ---------------------------------------------------------------------------
# Helpers for class-based Add-on declarations
# ---------------------------------------------------------------------------

def _snake_case(name: str) -> str:
    s1 = re.sub(r"(.)([A-Z][a-z]+)", r"\1_\2", str(name))
    return re.sub(r"([a-z0-9])([A-Z])", r"\1_\2", s1).lower().strip("_")


def _human_title(name: str) -> str:
    return _snake_case(name).replace("_", " ").title()


def _flatten_items(items: Sequence[Any]) -> List[Any]:
    out: List[Any] = []
    for item in items:
        if isinstance(item, (list, tuple)):
            out.extend(_flatten_items(item))
        else:
            out.append(item)
    return out


# ---------------------------------------------------------------------------
# Class-based Add-on API (`duckx.Node`, `duckx.Tool`, `duckx.Object`, `duckx.Addon`)
# ---------------------------------------------------------------------------

class Node:
    """Base class for a Duckx Canvas node declared in Python.

    `category` supports `/` separators for nested submenus in the Add-ons menu
    (e.g. `"AI/Upscale"`, `"Examples/Color"`).
    """

    id: str = ""
    title: str = ""
    category: str = "AI"
    description: str = ""
    schema_version: int = 1
    inputs: Sequence[Dict[str, Any]] = ()
    outputs: Sequence[Dict[str, Any]] = ()
    sockets: Sequence[Dict[str, Any]] = ()
    params: Sequence[Dict[str, Any]] = ()

    @classmethod
    def schema(cls, plugin_id: str = "") -> Dict[str, Any]:
        raw_id = str(getattr(cls, "id", "") or "").strip()
        if raw_id:
            type_id = raw_id
        else:
            slug = _snake_case(cls.__name__)
            type_id = f"{plugin_id}.{slug}" if plugin_id else slug

        title = str(getattr(cls, "title", "") or "").strip() or _human_title(cls.__name__)
        category = str(getattr(cls, "category", "") or "AI").strip() or "AI"
        description = str(getattr(cls, "description", "") or "").strip() or (cls.__doc__ or "").strip()

        all_sockets: List[Dict[str, Any]] = []
        all_sockets.extend(list(getattr(cls, "sockets", ()) or ()))
        all_sockets.extend(list(getattr(cls, "inputs", ()) or ()))
        all_sockets.extend(list(getattr(cls, "outputs", ()) or ()))

        param_list = list(getattr(cls, "params", ()) or ())
        defaults = {p["key"]: p.get("default") for p in param_list if isinstance(p, dict) and "key" in p}
        return {
            "type_id": type_id,
            "title": title,
            "category": category,
            "description": description,
            "schema_version": int(getattr(cls, "schema_version", 1) or 1),
            "sockets": all_sockets,
            "param_defs": param_list,
            "default_params": defaults,
            "plugin_id": plugin_id,
        }

    def run(self, ctx: Context, **kwargs: Any) -> Any:
        raise NotImplementedError(f"{type(self).__name__}.run(ctx, ...) must be implemented")


class Tool:
    """Base class for a Duckx Canvas tool capability (e.g. `capability = 'ocr'`)."""

    id: str = ""
    capability: str = ""
    title: str = ""
    description: str = ""

    @classmethod
    def schema(cls, plugin_id: str = "") -> Dict[str, Any]:
        cap = str(getattr(cls, "capability", "") or "").strip().lower()
        if not cap:
            raise ValueError(f"Tool `{cls.__name__}` must define a non-empty `capability`")

        raw_id = str(getattr(cls, "id", "") or "").strip()
        if raw_id:
            tool_id = raw_id
        else:
            slug = _snake_case(cls.__name__)
            tool_id = f"{plugin_id}.{slug}" if plugin_id else slug

        title = str(getattr(cls, "title", "") or "").strip() or _human_title(cls.__name__)
        description = str(getattr(cls, "description", "") or "").strip() or (cls.__doc__ or "").strip()
        return {
            "id": tool_id,
            "capability": cap,
            "title": title,
            "description": description,
            "plugin_id": plugin_id,
        }

    def run(self, ctx: Context, **kwargs: Any) -> Any:
        raise NotImplementedError(f"{type(self).__name__}.run(ctx, ...) must be implemented")


class Script:
    """Base class for a Document & Canvas Scripting action (`ctx.doc` + `ctx.exec(...)`)."""

    id: str = ""
    title: str = ""
    category: str = "Scripts"
    description: str = ""
    needs_selection: bool = False
    full_snapshot: bool = True
    params: Sequence[Dict[str, Any]] = ()

    @classmethod
    def schema(cls, plugin_id: str = "") -> Dict[str, Any]:
        raw_id = str(getattr(cls, "id", "") or "").strip()
        if raw_id:
            script_id = raw_id
        else:
            slug = _snake_case(cls.__name__)
            script_id = f"{plugin_id}.{slug}" if plugin_id else slug

        title = str(getattr(cls, "title", "") or "").strip() or _human_title(cls.__name__)
        category = str(getattr(cls, "category", "") or "Scripts").strip() or "Scripts"
        description = str(getattr(cls, "description", "") or "").strip() or (cls.__doc__ or "").strip()
        param_list = list(getattr(cls, "params", ()) or ())
        defaults = {p["key"]: p.get("default") for p in param_list if isinstance(p, dict) and "key" in p}
        return {
            "id": script_id,
            "title": title,
            "category": category,
            "description": description,
            "needs_selection": bool(getattr(cls, "needs_selection", False)),
            "full_snapshot": bool(getattr(cls, "full_snapshot", True)),
            "param_defs": param_list,
            "default_params": defaults,
            "plugin_id": plugin_id,
        }

    def run(self, ctx: Context, **kwargs: Any) -> Any:
        raise NotImplementedError(f"{type(self).__name__}.run(ctx, ...) must be implemented")


class Importer:
    """Base class for a custom file format importer (`duckx.Importer`)."""

    id: str = ""
    title: str = ""
    extensions: Sequence[str] = ()
    mime_types: Sequence[str] = ()
    description: str = ""
    params: Sequence[Dict[str, Any]] = ()

    @classmethod
    def schema(cls, plugin_id: str = "") -> Dict[str, Any]:
        raw_id = str(getattr(cls, "id", "") or "").strip()
        imp_id = raw_id or (f"{plugin_id}.{_snake_case(cls.__name__)}" if plugin_id else _snake_case(cls.__name__))
        title = str(getattr(cls, "title", "") or "").strip() or _human_title(cls.__name__)
        exts = [str(e).strip().lstrip(".").lower() for e in (getattr(cls, "extensions", ()) or ()) if str(e).strip()]
        mimes = [str(m).strip().lower() for m in (getattr(cls, "mime_types", ()) or ()) if str(m).strip()]
        param_list = list(getattr(cls, "params", ()) or ())
        defaults = {p["key"]: p.get("default") for p in param_list if isinstance(p, dict) and "key" in p}
        return {
            "id": imp_id,
            "title": title,
            "extensions": exts,
            "mime_types": mimes,
            "description": str(getattr(cls, "description", "") or "").strip() or (cls.__doc__ or "").strip(),
            "param_defs": param_list,
            "default_params": defaults,
            "plugin_id": plugin_id,
        }

    def import_file(self, ctx: Context, path: str, **kwargs: Any) -> Any:
        raise NotImplementedError(f"{type(self).__name__}.import_file(ctx, path, ...) must be implemented")


class Exporter:
    """Base class for a custom file format exporter (`duckx.Exporter`)."""

    id: str = ""
    title: str = ""
    extensions: Sequence[str] = ()
    mime_types: Sequence[str] = ()
    scope: str = "document"
    description: str = ""
    params: Sequence[Dict[str, Any]] = ()

    @classmethod
    def schema(cls, plugin_id: str = "") -> Dict[str, Any]:
        raw_id = str(getattr(cls, "id", "") or "").strip()
        exp_id = raw_id or (f"{plugin_id}.{_snake_case(cls.__name__)}" if plugin_id else _snake_case(cls.__name__))
        title = str(getattr(cls, "title", "") or "").strip() or _human_title(cls.__name__)
        exts = [str(e).strip().lstrip(".").lower() for e in (getattr(cls, "extensions", ()) or ()) if str(e).strip()]
        mimes = [str(m).strip().lower() for m in (getattr(cls, "mime_types", ()) or ()) if str(m).strip()]
        scope = str(getattr(cls, "scope", "document") or "document").strip().lower()
        if scope not in ("document", "selection", "image"):
            scope = "document"
        param_list = list(getattr(cls, "params", ()) or ())
        defaults = {p["key"]: p.get("default") for p in param_list if isinstance(p, dict) and "key" in p}
        return {
            "id": exp_id,
            "title": title,
            "extensions": exts,
            "mime_types": mimes,
            "scope": scope,
            "description": str(getattr(cls, "description", "") or "").strip() or (cls.__doc__ or "").strip(),
            "param_defs": param_list,
            "default_params": defaults,
            "plugin_id": plugin_id,
        }

    def export_file(self, ctx: Context, out_path: str, image_path: Optional[str] = None, **kwargs: Any) -> Any:
        raise NotImplementedError(f"{type(self).__name__}.export_file(ctx, out_path, ...) must be implemented")


# ---------------------------------------------------------------------------
# Declarative UI Extensions (Task 9: Panel, UiTool, ObjectBar, Menu, Modal, Keybinding)
# ---------------------------------------------------------------------------

class ui:
    """Namespace of declarative UI widget builders for `duckx.Panel`, `Modal`, and `ObjectBarWidget`."""

    @staticmethod
    def Label(text: str, *, muted: bool = False) -> Dict[str, Any]:
        return {"type": "label", "text": str(text), "muted": bool(muted)}

    @staticmethod
    def Button(action_id: str, label: str, *, icon: Optional[str] = None, variant: Optional[str] = None) -> Dict[str, Any]:
        d: Dict[str, Any] = {"type": "button", "action_id": str(action_id), "label": str(label)}
        if icon:
            d["icon"] = str(icon)
        if variant:
            d["variant"] = str(variant)
        return d

    @staticmethod
    def Toggle(key: str, label: str, *, default: bool = False) -> Dict[str, Any]:
        return {"type": "toggle", "key": str(key), "label": str(label), "default": bool(default)}

    @staticmethod
    def Number(key: str, label: str = "", *, icon: Optional[str] = None, min: float = 0.0, max: float = 100.0, step: float = 1.0, integer: bool = False, default: float = 0.0) -> Dict[str, Any]:
        d: Dict[str, Any] = {"type": "number", "key": str(key), "label": str(label), "min": float(min), "max": float(max), "step": float(step), "integer": bool(integer), "default": float(default)}
        if icon:
            d["icon"] = str(icon)
        return d

    @staticmethod
    def Slider(key: str, label: str, *, min: float = 0.0, max: float = 100.0, step: float = 1.0, default: float = 0.0) -> Dict[str, Any]:
        return {"type": "slider", "key": str(key), "label": str(label), "min": float(min), "max": float(max), "step": float(step), "default": float(default)}

    @staticmethod
    def TextInput(key: str, label: str, *, placeholder: Optional[str] = None, default: str = "") -> Dict[str, Any]:
        d: Dict[str, Any] = {"type": "text_input", "key": str(key), "label": str(label), "default": str(default)}
        if placeholder:
            d["placeholder"] = str(placeholder)
        return d

    @staticmethod
    def Select(key: str, label: str, options: Sequence[str], *, default: Optional[str] = None) -> Dict[str, Any]:
        opts = [str(o) for o in options]
        return {"type": "select", "key": str(key), "label": str(label), "options": opts, "default": str(default if default is not None else (opts[0] if opts else ""))}

    @staticmethod
    def Color(key: str, label: str, *, default: str = "#3b82f6") -> Dict[str, Any]:
        return {"type": "color", "key": str(key), "label": str(label), "default": str(default)}

    @staticmethod
    def Divider() -> Dict[str, Any]:
        return {"type": "divider"}

    @staticmethod
    def Row(*children: Dict[str, Any]) -> Dict[str, Any]:
        return {"type": "row", "children": list(children)}

    @staticmethod
    def Section(title: str, *children: Dict[str, Any], collapsible: bool = False) -> Dict[str, Any]:
        return {"type": "section", "title": str(title), "collapsible": bool(collapsible), "children": list(children)}


class Panel:
    """Floating Island Panel declared by an add-on."""
    id: str = ""
    title: str = ""
    icon: str = "puzzle"
    side: str = "right"
    width: float = 260.0
    widgets: Sequence[Dict[str, Any]] = ()

    @classmethod
    def schema(cls, plugin_id: str = "") -> Dict[str, Any]:
        pid = str(getattr(cls, "id", "") or "").strip() or (f"{plugin_id}.{_snake_case(cls.__name__)}" if plugin_id else _snake_case(cls.__name__))
        return {
            "id": pid,
            "title": str(getattr(cls, "title", "") or "").strip() or _human_title(cls.__name__),
            "icon": str(getattr(cls, "icon", "puzzle") or "puzzle"),
            "side": str(getattr(cls, "side", "right") or "right"),
            "width": float(getattr(cls, "width", 260.0) or 260.0),
            "widgets": list(getattr(cls, "widgets", ()) or ()),
            "plugin_id": plugin_id,
        }

    def on_event(self, ctx: Context, event: Dict[str, Any]) -> Any:
        return None


class UiTool:
    """Toolbar Tool extension (`mode`: `'action' | 'click_canvas' | 'box_draft'`)."""
    id: str = ""
    title: str = ""
    icon: str = "puzzle"
    shortcut: Optional[str] = None
    mode: str = "action"

    @classmethod
    def schema(cls, plugin_id: str = "") -> Dict[str, Any]:
        tid = str(getattr(cls, "id", "") or "").strip() or (f"{plugin_id}.{_snake_case(cls.__name__)}" if plugin_id else _snake_case(cls.__name__))
        d: Dict[str, Any] = {
            "id": tid,
            "title": str(getattr(cls, "title", "") or "").strip() or _human_title(cls.__name__),
            "icon": str(getattr(cls, "icon", "puzzle") or "puzzle"),
            "mode": str(getattr(cls, "mode", "action") or "action"),
            "plugin_id": plugin_id,
        }
        sc = getattr(cls, "shortcut", None)
        if sc:
            d["shortcut"] = str(sc)
        return d

    def on_event(self, ctx: Context, event: Dict[str, Any]) -> Any:
        return None


class ObjectBarWidget:
    """Compact ObjectBar widget extension."""
    id: str = ""
    target_kinds: Sequence[str] = ("*",)
    items: Sequence[Dict[str, Any]] = ()

    @classmethod
    def schema(cls, plugin_id: str = "") -> Dict[str, Any]:
        oid = str(getattr(cls, "id", "") or "").strip() or (f"{plugin_id}.{_snake_case(cls.__name__)}" if plugin_id else _snake_case(cls.__name__))
        return {
            "id": oid,
            "target_kinds": [str(k) for k in (getattr(cls, "target_kinds", ("*",)) or ("*",))],
            "items": list(getattr(cls, "items", ()) or ()),
            "plugin_id": plugin_id,
        }

    def on_event(self, ctx: Context, event: Dict[str, Any]) -> Any:
        return None


class MenuItem:
    """Context Menu entry extension."""
    id: str = ""
    label: str = ""
    icon: Optional[str] = "puzzle"
    target: str = "canvas"
    target_kinds: Sequence[str] = ()
    submenu: Optional[str] = None

    @classmethod
    def schema(cls, plugin_id: str = "") -> Dict[str, Any]:
        mid = str(getattr(cls, "id", "") or "").strip() or (f"{plugin_id}.{_snake_case(cls.__name__)}" if plugin_id else _snake_case(cls.__name__))
        d: Dict[str, Any] = {
            "id": mid,
            "label": str(getattr(cls, "label", "") or "").strip() or _human_title(cls.__name__),
            "target": str(getattr(cls, "target", "canvas") or "canvas"),
            "target_kinds": [str(k) for k in (getattr(cls, "target_kinds", ()) or ())],
            "plugin_id": plugin_id,
        }
        icon = getattr(cls, "icon", None)
        if icon:
            d["icon"] = str(icon)
        submenu = getattr(cls, "submenu", None)
        if submenu:
            d["submenu"] = str(submenu)
        return d

    def on_event(self, ctx: Context, event: Dict[str, Any]) -> Any:
        return None


class Modal:
    """Declarative modal dialog extension."""
    id: str = ""
    title: str = ""
    width: float = 380.0
    confirm_label: str = "Apply"
    cancel_label: str = "Cancel"
    widgets: Sequence[Dict[str, Any]] = ()

    @classmethod
    def schema(cls, plugin_id: str = "") -> Dict[str, Any]:
        mid = str(getattr(cls, "id", "") or "").strip() or (f"{plugin_id}.{_snake_case(cls.__name__)}" if plugin_id else _snake_case(cls.__name__))
        return {
            "id": mid,
            "title": str(getattr(cls, "title", "") or "").strip() or _human_title(cls.__name__),
            "width": float(getattr(cls, "width", 380.0) or 380.0),
            "confirm_label": str(getattr(cls, "confirm_label", "Apply") or "Apply"),
            "cancel_label": str(getattr(cls, "cancel_label", "Cancel") or "Cancel"),
            "widgets": list(getattr(cls, "widgets", ()) or ()),
            "plugin_id": plugin_id,
        }

    def on_event(self, ctx: Context, event: Dict[str, Any]) -> Any:
        return None


class Keybinding:
    """Declarative keybinding extension."""
    id: str = ""
    keystroke: str = ""
    action_id: str = ""
    description: str = ""
    when: str = "canvas"

    @classmethod
    def schema(cls, plugin_id: str = "") -> Dict[str, Any]:
        kid = str(getattr(cls, "id", "") or "").strip() or (f"{plugin_id}.{_snake_case(cls.__name__)}" if plugin_id else _snake_case(cls.__name__))
        return {
            "id": kid,
            "keystroke": str(getattr(cls, "keystroke", "") or "").strip().lower(),
            "action_id": str(getattr(cls, "action_id", "") or kid).strip(),
            "description": str(getattr(cls, "description", "") or "").strip(),
            "when": str(getattr(cls, "when", "canvas") or "canvas").strip().lower(),
            "plugin_id": plugin_id,
        }

    def on_event(self, ctx: Context, event: Dict[str, Any]) -> Any:
        return None


class Object:
    """Base class for future custom Duckx Canvas Objects (preview/schema-only for now)."""

    id: str = ""
    title: str = ""
    category: str = "Custom"
    description: str = ""
    default_size: Tuple[float, float] = (240.0, 120.0)
    params: Sequence[Dict[str, Any]] = ()

    @classmethod
    def schema(cls, plugin_id: str = "") -> Dict[str, Any]:
        raw_id = str(getattr(cls, "id", "") or "").strip()
        if raw_id:
            type_id = raw_id
        else:
            slug = _snake_case(cls.__name__)
            type_id = f"{plugin_id}.{slug}" if plugin_id else slug

        title = str(getattr(cls, "title", "") or "").strip() or _human_title(cls.__name__)
        category = str(getattr(cls, "category", "") or "Custom").strip() or "Custom"
        description = str(getattr(cls, "description", "") or "").strip() or (cls.__doc__ or "").strip()

        raw_size = getattr(cls, "default_size", (240.0, 120.0))
        try:
            w, h = float(raw_size[0]), float(raw_size[1])
        except Exception:
            w, h = 240.0, 120.0

        param_list = list(getattr(cls, "params", ()) or ())
        defaults = {p["key"]: p.get("default") for p in param_list if isinstance(p, dict) and "key" in p}
        return {
            "type_id": type_id,
            "title": title,
            "category": category,
            "description": description,
            "default_size": [w, h],
            "param_defs": param_list,
            "default_params": defaults,
            "plugin_id": plugin_id,
            "experimental": False,
        }

    def render(self, ctx: Context, **kwargs: Any) -> Any:
        """Return an inline SVG string (`{"svg": "<svg ...>"}`), an SVG file path
        (`{"svg_path": "..."}`), or a raster image path (`{"image": "..."}` / `str`).
        Receives `width`, `height`, `content_scale`, and all declared `params` as kwargs.
        """
        return None


# ---------------------------------------------------------------------------
# Global Addon Registry (class-based Addon + legacy decorators)
# ---------------------------------------------------------------------------

@dataclass
class _RegisteredNode:
    schema: Dict[str, Any]
    fn: Callable[..., Any]
    plugin_id: str


@dataclass
class _RegisteredTool:
    schema: Dict[str, Any]
    fn: Callable[..., Any]
    plugin_id: str


@dataclass
class _RegisteredObject:
    schema: Dict[str, Any]
    fn: Callable[..., Any]
    plugin_id: str


@dataclass
class _RegisteredScript:
    schema: Dict[str, Any]
    fn: Callable[..., Any]
    plugin_id: str


@dataclass
class _RegisteredEventHook:
    schema: Dict[str, Any]
    fn: Callable[..., Any]
    plugin_id: str


@dataclass
class _RegisteredImporter:
    schema: Dict[str, Any]
    fn: Callable[..., Any]
    plugin_id: str


@dataclass
class _RegisteredExporter:
    schema: Dict[str, Any]
    fn: Callable[..., Any]
    plugin_id: str


class _AddonRegistry:
    def __init__(self) -> None:
        self._lock = threading.Lock()
        self.nodes: Dict[str, _RegisteredNode] = {}
        self.tools: Dict[str, _RegisteredTool] = {}
        self.objects: Dict[str, _RegisteredObject] = {}
        self.scripts: Dict[str, _RegisteredScript] = {}
        self.event_hooks: Dict[str, _RegisteredEventHook] = {}
        self.importers: Dict[str, _RegisteredImporter] = {}
        self.exporters: Dict[str, _RegisteredExporter] = {}
        self.ui_handlers: Dict[str, Tuple[str, Callable[..., Any]]] = {}
        self.ui_panels: Dict[str, Tuple[str, Dict[str, Any]]] = {}
        self.ui_toolbar_tools: Dict[str, Tuple[str, Dict[str, Any]]] = {}
        self.ui_object_bars: Dict[str, Tuple[str, Dict[str, Any]]] = {}
        self.ui_context_menus: Dict[str, Tuple[str, Dict[str, Any]]] = {}
        self.ui_modals: Dict[str, Tuple[str, Dict[str, Any]]] = {}
        self.ui_keybindings: Dict[str, Tuple[str, Dict[str, Any]]] = {}
        self.current_plugin_id: str = ""

    def clear_plugin(self, plugin_id: str) -> None:
        with self._lock:
            self.nodes = {k: v for k, v in self.nodes.items() if v.plugin_id != plugin_id}
            self.tools = {k: v for k, v in self.tools.items() if v.plugin_id != plugin_id}
            self.objects = {k: v for k, v in self.objects.items() if v.plugin_id != plugin_id}
            self.scripts = {k: v for k, v in self.scripts.items() if v.plugin_id != plugin_id}
            self.event_hooks = {k: v for k, v in self.event_hooks.items() if v.plugin_id != plugin_id}
            self.importers = {k: v for k, v in self.importers.items() if v.plugin_id != plugin_id}
            self.exporters = {k: v for k, v in self.exporters.items() if v.plugin_id != plugin_id}
            self.ui_handlers = {k: v for k, v in self.ui_handlers.items() if v[0] != plugin_id}
            self.ui_panels = {k: v for k, v in self.ui_panels.items() if v[0] != plugin_id}
            self.ui_toolbar_tools = {k: v for k, v in self.ui_toolbar_tools.items() if v[0] != plugin_id}
            self.ui_object_bars = {k: v for k, v in self.ui_object_bars.items() if v[0] != plugin_id}
            self.ui_context_menus = {k: v for k, v in self.ui_context_menus.items() if v[0] != plugin_id}
            self.ui_modals = {k: v for k, v in self.ui_modals.items() if v[0] != plugin_id}
            self.ui_keybindings = {k: v for k, v in self.ui_keybindings.items() if v[0] != plugin_id}

    def register_node(self, schema: Dict[str, Any], fn: Callable[..., Any]) -> None:
        type_id = str(schema["type_id"]).strip()
        if not type_id:
            raise ValueError("Node `id` / `type_id` cannot be empty")
        pid = self.current_plugin_id or schema.get("plugin_id", "")
        full = dict(schema)
        full["plugin_id"] = pid
        with self._lock:
            self.nodes[type_id] = _RegisteredNode(schema=full, fn=fn, plugin_id=pid)

    def unregister_node(self, type_id: str) -> None:
        with self._lock:
            self.nodes.pop(type_id, None)

    def register_tool(self, schema: Dict[str, Any], fn: Callable[..., Any]) -> None:
        tool_id = str(schema["id"]).strip()
        if not tool_id:
            raise ValueError("Tool `id` cannot be empty")
        pid = self.current_plugin_id or schema.get("plugin_id", "")
        full = dict(schema)
        full["plugin_id"] = pid
        with self._lock:
            self.tools[tool_id] = _RegisteredTool(schema=full, fn=fn, plugin_id=pid)

    def unregister_tool(self, tool_id: str) -> None:
        with self._lock:
            self.tools.pop(tool_id, None)

    def register_object(self, schema: Dict[str, Any], fn: Callable[..., Any]) -> None:
        type_id = str(schema["type_id"]).strip()
        if not type_id:
            raise ValueError("Object `id` / `type_id` cannot be empty")
        pid = self.current_plugin_id or schema.get("plugin_id", "")
        full = dict(schema)
        full["plugin_id"] = pid
        with self._lock:
            self.objects[type_id] = _RegisteredObject(schema=full, fn=fn, plugin_id=pid)

    def unregister_object(self, type_id: str) -> None:
        with self._lock:
            self.objects.pop(type_id, None)

    def register_script(self, schema: Dict[str, Any], fn: Callable[..., Any]) -> None:
        script_id = str(schema["id"]).strip()
        if not script_id:
            raise ValueError("Script `id` cannot be empty")
        pid = self.current_plugin_id or schema.get("plugin_id", "")
        full = dict(schema)
        full["plugin_id"] = pid
        with self._lock:
            self.scripts[script_id] = _RegisteredScript(schema=full, fn=fn, plugin_id=pid)

    def unregister_script(self, script_id: str) -> None:
        with self._lock:
            self.scripts.pop(script_id, None)

    def register_event_hook(self, schema: Dict[str, Any], fn: Callable[..., Any]) -> None:
        hook_id = str(schema["id"]).strip()
        if not hook_id:
            raise ValueError("Event hook `id` cannot be empty")
        pid = self.current_plugin_id or schema.get("plugin_id", "")
        full = dict(schema)
        full["plugin_id"] = pid
        with self._lock:
            self.event_hooks[hook_id] = _RegisteredEventHook(schema=full, fn=fn, plugin_id=pid)

    def register_importer(self, schema: Dict[str, Any], fn: Callable[..., Any]) -> None:
        imp_id = str(schema["id"]).strip()
        if not imp_id:
            raise ValueError("Importer `id` cannot be empty")
        pid = self.current_plugin_id or schema.get("plugin_id", "")
        full = dict(schema)
        full["plugin_id"] = pid
        with self._lock:
            self.importers[imp_id] = _RegisteredImporter(schema=full, fn=fn, plugin_id=pid)

    def register_exporter(self, schema: Dict[str, Any], fn: Callable[..., Any]) -> None:
        exp_id = str(schema["id"]).strip()
        if not exp_id:
            raise ValueError("Exporter `id` cannot be empty")
        pid = self.current_plugin_id or schema.get("plugin_id", "")
        full = dict(schema)
        full["plugin_id"] = pid
        with self._lock:
            self.exporters[exp_id] = _RegisteredExporter(schema=full, fn=fn, plugin_id=pid)


_REGISTRY = _AddonRegistry()


class Addon:
    """Flet-style add-on builder passed to `def main(addon: duckx.Addon):`."""

    def __init__(
        self,
        plugin_id: str = "",
        info: Optional[Dict[str, Any]] = None,
    ) -> None:
        self.id = str(plugin_id or "").strip()
        self.info: Dict[str, Any] = dict(info or {})
        self.nodes: List[Dict[str, Any]] = []
        self.tools: List[Dict[str, Any]] = []
        self.objects: List[Dict[str, Any]] = []
        self.scripts: List[Dict[str, Any]] = []
        self.event_hooks: List[Dict[str, Any]] = []
        self.importers: List[Dict[str, Any]] = []
        self.exporters: List[Dict[str, Any]] = []
        self.on_unload: Optional[Callable[[], None]] = None

    def on_event(
        self,
        events: Any,
        fn: Optional[Callable[..., Any]] = None,
        *,
        debounce_ms: int = 150,
        id: Optional[str] = None,
    ) -> Any:
        """Subscribes a callback to `SessionEvent` kinds (works as call or decorator).

        Supported event kinds: `"committed"`, `"undone"`, `"redone"`, `"selection_changed"`,
        `"document_replaced"`, or `"*"` for all events.
        """
        if isinstance(events, str):
            event_list = [events.strip().lower()]
        elif isinstance(events, (list, tuple, set)):
            event_list = [str(e).strip().lower() for e in events if str(e).strip()]
        else:
            raise TypeError("addon.on_event() expects a string or sequence of event kind strings")

        def _register(callback: Callable[..., Any]) -> Callable[..., Any]:
            hook_name = getattr(callback, "__name__", "hook")
            hook_id = str(id or f"{self.id}.{hook_name}" if self.id else hook_name).strip()
            schema = {
                "id": hook_id,
                "plugin_id": self.id,
                "events": event_list or ["*"],
                "debounce_ms": max(16, min(5000, int(debounce_ms))),
            }
            _REGISTRY.register_event_hook(schema, callback)
            self.event_hooks.append(schema)
            return callback

        if fn is not None:
            return _register(fn)
        return _register

    def add(self, *items: Any) -> "Addon":
        """Registers one or more `Node`, `Tool`, or `Object` subclasses/instances (or lists thereof)."""
        for item in _flatten_items(items):
            if isinstance(item, type) and issubclass(item, Node) and item is not Node:
                inst = item()
                schema = inst.schema(self.id)
                _REGISTRY.register_node(schema, inst.run)
                self.nodes.append(schema)
            elif isinstance(item, Node):
                schema = item.schema(self.id)
                _REGISTRY.register_node(schema, item.run)
                self.nodes.append(schema)
            elif isinstance(item, type) and issubclass(item, Tool) and item is not Tool:
                inst = item()
                schema = inst.schema(self.id)
                _REGISTRY.register_tool(schema, inst.run)
                self.tools.append(schema)
            elif isinstance(item, Tool):
                schema = item.schema(self.id)
                _REGISTRY.register_tool(schema, item.run)
                self.tools.append(schema)
            elif isinstance(item, type) and issubclass(item, Object) and item is not Object:
                inst = item()
                schema = inst.schema(self.id)
                _REGISTRY.register_object(schema, inst.render)
                self.objects.append(schema)
            elif isinstance(item, Object):
                schema = item.schema(self.id)
                _REGISTRY.register_object(schema, item.render)
                self.objects.append(schema)
            elif isinstance(item, type) and issubclass(item, Script) and item is not Script:
                inst = item()
                schema = inst.schema(self.id)
                _REGISTRY.register_script(schema, inst.run)
                self.scripts.append(schema)
            elif isinstance(item, Script):
                schema = item.schema(self.id)
                _REGISTRY.register_script(schema, item.run)
                self.scripts.append(schema)
            elif isinstance(item, type) and issubclass(item, Importer) and item is not Importer:
                inst = item()
                schema = inst.schema(self.id)
                _REGISTRY.register_importer(schema, inst.import_file)
                self.importers.append(schema)
            elif isinstance(item, Importer):
                schema = item.schema(self.id)
                _REGISTRY.register_importer(schema, item.import_file)
                self.importers.append(schema)
            elif isinstance(item, type) and issubclass(item, Exporter) and item is not Exporter:
                inst = item()
                schema = inst.schema(self.id)
                _REGISTRY.register_exporter(schema, inst.export_file)
                self.exporters.append(schema)
            elif isinstance(item, Exporter):
                schema = item.schema(self.id)
                _REGISTRY.register_exporter(schema, item.export_file)
                self.exporters.append(schema)
            elif (isinstance(item, type) and issubclass(item, Panel) and item is not Panel) or isinstance(item, Panel):
                inst = item() if isinstance(item, type) else item
                schema = inst.schema(self.id)
                _REGISTRY.ui_panels[schema["id"]] = (self.id, schema)
                _REGISTRY.ui_handlers[schema["id"]] = (self.id, inst.on_event)
            elif (isinstance(item, type) and issubclass(item, UiTool) and item is not UiTool) or isinstance(item, UiTool):
                inst = item() if isinstance(item, type) else item
                schema = inst.schema(self.id)
                _REGISTRY.ui_toolbar_tools[schema["id"]] = (self.id, schema)
                _REGISTRY.ui_handlers[schema["id"]] = (self.id, inst.on_event)
            elif (isinstance(item, type) and issubclass(item, ObjectBarWidget) and item is not ObjectBarWidget) or isinstance(item, ObjectBarWidget):
                inst = item() if isinstance(item, type) else item
                schema = inst.schema(self.id)
                _REGISTRY.ui_object_bars[schema["id"]] = (self.id, schema)
                _REGISTRY.ui_handlers[schema["id"]] = (self.id, inst.on_event)
            elif (isinstance(item, type) and issubclass(item, MenuItem) and item is not MenuItem) or isinstance(item, MenuItem):
                inst = item() if isinstance(item, type) else item
                schema = inst.schema(self.id)
                _REGISTRY.ui_context_menus[schema["id"]] = (self.id, schema)
                _REGISTRY.ui_handlers[schema["id"]] = (self.id, inst.on_event)
            elif (isinstance(item, type) and issubclass(item, Modal) and item is not Modal) or isinstance(item, Modal):
                inst = item() if isinstance(item, type) else item
                schema = inst.schema(self.id)
                _REGISTRY.ui_modals[schema["id"]] = (self.id, schema)
                _REGISTRY.ui_handlers[schema["id"]] = (self.id, inst.on_event)
            elif (isinstance(item, type) and issubclass(item, Keybinding) and item is not Keybinding) or isinstance(item, Keybinding):
                inst = item() if isinstance(item, type) else item
                schema = inst.schema(self.id)
                _REGISTRY.ui_keybindings[schema["id"]] = (self.id, schema)
                _REGISTRY.ui_handlers[schema["id"]] = (self.id, inst.on_event)
            else:
                raise TypeError(
                    "addon.add() expects a duckx extension subclass/instance; "
                    f"got {item!r}"
                )
        return self


def _invoke_callable_standalone(
    fn: Callable[..., Any],
    ctx: Context,
    inputs: Dict[str, Any],
    params: Dict[str, Any],
) -> Any:
    import inspect

    merged: Dict[str, Any] = {}
    merged.update(params or {})
    merged.update(inputs or {})

    sig = inspect.signature(fn)
    param_list = list(sig.parameters.values())
    has_var_kw = any(p.kind == inspect.Parameter.VAR_KEYWORD for p in param_list)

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


def app(
    main_fn: Callable[[Addon], None],
    *,
    argv: Optional[Sequence[str]] = None,
) -> int:
    """Standalone Flet-style entry point for `if __name__ == "__main__": duckx.app(main)`.

    Supports inspecting registered schemas (`--json`) or smoke-testing a node/tool directly
    (`--run <id> [--tool] [--inputs <json>] [--params <json>] [--models-dir <dir>]`).
    """
    module = sys.modules.get(getattr(main_fn, "__module__", ""))
    info = dict(getattr(module, "duckx_info", None) or {})
    mod_file = getattr(module, "__file__", "") or ""
    fallback_id = Path(mod_file).stem if mod_file else "addon"
    plugin_id = str(info.get("id") or fallback_id).strip()

    parser = argparse.ArgumentParser(description=f"Duckx Add-on runner ({plugin_id})")
    parser.add_argument("--json", action="store_true", help="Print registered schemas as JSON")
    parser.add_argument("--run", dest="target_id", default=None, help="Run a registered node or tool ID")
    parser.add_argument("--tool", action="store_true", help="Treat --run target as a tool ID or capability")
    parser.add_argument("--inputs", default="{}", help="JSON object of input values for --run")
    parser.add_argument("--params", default="{}", help="JSON object of param values for --run")
    parser.add_argument("--models-dir", default="", help="Optional local models directory")
    args = parser.parse_args(list(argv) if argv is not None else None)

    prev_pid = _REGISTRY.current_plugin_id
    _REGISTRY.current_plugin_id = plugin_id
    _REGISTRY.clear_plugin(plugin_id)
    addon = Addon(plugin_id=plugin_id, info=info)
    try:
        main_fn(addon)

        if args.target_id:
            inputs = json.loads(args.inputs or "{}")
            params = json.loads(args.params or "{}")
            fn: Optional[Callable[..., Any]] = None
            if args.tool:
                rec = _REGISTRY.tools.get(args.target_id)
                if rec is None:
                    for cand in _REGISTRY.tools.values():
                        if cand.schema.get("capability") == args.target_id.lower():
                            rec = cand
                            break
                if rec is not None:
                    fn = rec.fn
            else:
                rec = _REGISTRY.nodes.get(args.target_id)
                if rec is not None:
                    fn = rec.fn
            if fn is None:
                kind = "tool" if args.tool else "node"
                print(f"Unknown {kind} `{args.target_id}`", file=sys.stderr)
                return 1

            def _emit(ev: Dict[str, Any]) -> None:
                kind_ev = ev.get("event")
                if kind_ev == "progress":
                    pct = int(round(float(ev.get("progress", 0.0)) * 100))
                    stage = ev.get("stage", "")
                    print(f"[{pct:3d}%] {stage}", file=sys.stderr)
                elif kind_ev == "log":
                    print(f"[log] {ev.get('message', '')}", file=sys.stderr)

            ctx = Context(
                job_id=f"local-{os.getpid()}",
                cancel_event=threading.Event(),
                emit_event=_emit,
                model_cache=ModelCache(max_entries=2),
                handle_store=HandleStore(),
                models_dir=args.models_dir,
                temp_dir=str(Path(tempfile.gettempdir()) / f"duckx-addon-dev-{os.getpid()}"),
            )
            result = _invoke_callable_standalone(fn, ctx, inputs, params)
            outputs = result if isinstance(result, dict) else ({} if result is None else {"result": result})
            print(json.dumps(outputs, indent=2, ensure_ascii=False))
            return 0

        if args.json:
            payload = {
                "id": plugin_id,
                "info": info,
                "nodes": addon.nodes,
                "tools": addon.tools,
                "objects": addon.objects,
            }
            print(json.dumps(payload, indent=2, ensure_ascii=False))
            return 0

        name = info.get("name") or plugin_id
        version = info.get("version", "")
        if isinstance(version, (tuple, list)):
            version = ".".join(str(v) for v in version)
        header = f"{name} ({plugin_id})" + (f" v{version}" if version else "")
        print(header)
        print(f"  Nodes   ({len(addon.nodes)}): " + ", ".join(n["type_id"] for n in addon.nodes))
        print(f"  Tools   ({len(addon.tools)}): " + ", ".join(t["id"] for t in addon.tools))
        print(f"  Objects ({len(addon.objects)}): " + ", ".join(o["type_id"] for o in addon.objects))
        return 0
    finally:
        if callable(addon.on_unload):
            try:
                addon.on_unload()
            except Exception:
                pass
        _REGISTRY.clear_plugin(plugin_id)
        _REGISTRY.current_plugin_id = prev_pid


__all__ = [
    "CancelledError",
    "Context",
    "DocumentView",
    "ModelCache",
    "HandleStore",
    "Socket",
    "ImageIn",
    "ImageOut",
    "NumberIn",
    "NumberOut",
    "TextIn",
    "TextOut",
    "BoolIn",
    "BoolOut",
    "ColorIn",
    "ColorOut",
    "HandleIn",
    "HandleOut",
    "Vec2In",
    "Vec2Out",
    "PathIn",
    "PathOut",
    "ObjectIn",
    "ObjectOut",
    "StyleIn",
    "StyleOut",
    "Float",
    "Int",
    "Bool",
    "String",
    "Enum",
    "Color",
    "ModelFile",
    "Node",
    "Tool",
    "Object",
    "Script",
    "Importer",
    "Exporter",
    "ui",
    "Panel",
    "UiTool",
    "ObjectBarWidget",
    "MenuItem",
    "Modal",
    "Keybinding",
    "Addon",
    "app",
]
