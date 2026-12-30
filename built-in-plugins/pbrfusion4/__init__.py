"""PBRFusion4 — built-in depth/normal add-on with user-supplied weights.

Duckx Canvas never downloads model weights automatically. Click the info (`i`)
icon on a PBRFusion4 node header for the Hugging Face source, accepted
extensions, and example filename.
"""

from __future__ import annotations

import sys
from pathlib import Path
from typing import Any, Tuple

import duckx  # Auto-injected by Duckx Canvas (no `pip install` required)

_ADDON_DIR = Path(__file__).resolve().parent
if str(_ADDON_DIR) not in sys.path:
    sys.path.insert(0, str(_ADDON_DIR))

duckx_info = {
    "id": "duckx.pbrfusion4",
    "name": "PBRFusion4",
    "version": (1, 0, 0),
    "author": "Duckx Canvas",
    "category": "AI",
    "description": (
        "Generate depth and normal maps from images with PBRFusion4. "
        "Uses user-supplied local weights (Apache-2.0)."
    ),
}

PBRFUSION4_SOURCE_URL = "https://huggingface.co/NightRaven109/PBRFusion4"
PBRFUSION4_EXAMPLE_FILES = ["PBRFusion4.safetensors"]
DEVICE_OPTIONS = ["auto", "cuda", "mps", "cpu"]
PRECISION_OPTIONS = ["fp16", "bf16", "fp32"]
HANDLE_TAG = "PBRFUSION4"

_WEIGHTS_HINT = (
    "Apache-2.0. Download PBRFusion4.safetensors manually from "
    "NightRaven109/PBRFusion4 and place it in models/custom/ "
    "or a Shared extra models folder (for example PBRFusion4/PBRFusion4.safetensors). "
    "Duckx never auto-downloads model weights. "
    "GPU with at least 8 GB VRAM is recommended."
)


def _require_ml_deps() -> Tuple[Any, Any, Any, Any]:
    missing = []
    try:
        import torch
    except ImportError:
        torch = None
        missing.append("torch")
    try:
        import diffusers  # noqa: F401
    except ImportError:
        missing.append("diffusers")
    try:
        import transformers  # noqa: F401
    except ImportError:
        missing.append("transformers")
    try:
        import safetensors  # noqa: F401
    except ImportError:
        missing.append("safetensors")
    try:
        from PIL import Image
    except ImportError:
        Image = None
        missing.append("pillow")
    try:
        import numpy as np
    except ImportError:
        np = None
        missing.append("numpy")
    try:
        import cv2
    except ImportError:
        cv2 = None
        missing.append("opencv-python-headless")

    if missing:
        raise RuntimeError(
            "PBRFusion4 requires Python packages that are not installed "
            f"in the active Python runtime: {', '.join(missing)}.\n"
            "Install them in Settings → Add-ons → Runtime (Install Deps)."
        )
    return torch, Image, np, cv2


def _resolve_device(device_choice: str, torch_mod: Any) -> Any:
    choice = str(device_choice or "auto").strip().lower()
    if choice == "cuda":
        if not torch_mod.cuda.is_available():
            raise RuntimeError("CUDA was requested, but torch.cuda.is_available() is False.")
        return torch_mod.device("cuda")
    if choice == "mps":
        if not (hasattr(torch_mod.backends, "mps") and torch_mod.backends.mps.is_available()):
            raise RuntimeError("MPS was requested, but torch.backends.mps.is_available() is False.")
        return torch_mod.device("mps")
    if choice == "cpu":
        return torch_mod.device("cpu")
    if torch_mod.cuda.is_available():
        return torch_mod.device("cuda")
    if hasattr(torch_mod.backends, "mps") and torch_mod.backends.mps.is_available():
        return torch_mod.device("mps")
    return torch_mod.device("cpu")


def _resolve_dtype(precision: str, device: Any, torch_mod: Any) -> Any:
    if device.type == "cpu":
        return torch_mod.float32
    prec = str(precision or "fp16").strip().lower()
    if prec == "bf16":
        return torch_mod.bfloat16
    if prec == "fp32":
        return torch_mod.float32
    return torch_mod.float16


def _resolve_weights(ctx: duckx.Context, weights_name: str) -> Path:
    raw = str(weights_name or "").strip()
    if not raw:
        raise FileNotFoundError(
            "No PBRFusion4 weights selected. Download PBRFusion4.safetensors and place it in "
            "models/custom/ or a Shared extra models folder."
        )
    last_error: Exception | None = None
    for category in ("custom", "diffusion_models"):
        try:
            return ctx.resolve_model(category, raw)
        except FileNotFoundError as err:
            last_error = err
    raise FileNotFoundError(str(last_error) if last_error else f"Model `{raw}` not found.")


def _weights_param(*, optional_if_wired: bool) -> dict:
    hint = _WEIGHTS_HINT
    if optional_if_wired:
        hint = (
            "Optional if a Load PBRFusion4 node is wired to the Model socket. " + _WEIGHTS_HINT
        )
    return duckx.ModelFile(
        "weights",
        label="PBRFusion4 Weights",
        category="custom",
        extensions=["safetensors"],
        source_url=PBRFUSION4_SOURCE_URL,
        example_files=PBRFUSION4_EXAMPLE_FILES,
        hint=hint,
    )


def _load_pbrfusion4_cached(
    ctx: duckx.Context,
    weights_name: str,
    device_choice: str,
    precision: str,
) -> Any:
    from lotus_runtime import load_packed_checkpoint

    torch, _, _, _ = _require_ml_deps()
    weights_path = _resolve_weights(ctx, weights_name)
    device = _resolve_device(device_choice, torch)
    dtype = _resolve_dtype(precision, device, torch)
    stat = weights_path.stat()
    cache_key = (
        f"pbrfusion4:{weights_path}:{stat.st_size}:{stat.st_mtime_ns}:{device}:{dtype}"
    )

    def _loader() -> Any:
        ctx.log(f"Loading PBRFusion4 from {weights_path.name} ({device}, {dtype})")
        return load_packed_checkpoint(weights_path, device, dtype)

    return ctx.load_cached(
        cache_key,
        _loader,
        loader_kind="pbrfusion4",
        device=str(device),
        size_bytes=stat.st_size,
    )


def _save_rgb(path: Path, rgb_u8: Any, image_mod: Any) -> None:
    image_mod.fromarray(rgb_u8, mode="RGB").save(path, format="PNG")


def _predict_depth_u8(
    ctx: duckx.Context,
    bundle: Any,
    rgb_u8: Any,
    optimize: bool,
    image_mod: Any,
    np_mod: Any,
    cv2_mod: Any,
) -> Any:
    import torch
    from lotus_runtime import infer_depth_rgb, prepare_rgb_tensor

    prepared, (orig_h, orig_w) = prepare_rgb_tensor(
        rgb_u8, optimize=optimize, np_mod=np_mod, cv2_mod=cv2_mod
    )
    tensor = torch.from_numpy(prepared).permute(2, 0, 1).unsqueeze(0)
    tensor = tensor / 127.5 - 1.0
    ctx.check_cancelled()
    pred = infer_depth_rgb(bundle, tensor)
    depth = pred.mean(axis=-1)
    depth_u8 = normalize_depth_preview(depth, np_mod)
    if optimize and (depth_u8.shape[1] != orig_w or depth_u8.shape[0] != orig_h):
        depth_img = image_mod.fromarray(depth_u8, mode="L")
        depth_img = depth_img.resize((orig_w, orig_h), resample=image_mod.LANCZOS)
        depth_u8 = np_mod.asarray(depth_img, dtype=np_mod.uint8)
    return depth_u8


def normalize_depth_preview(depth: Any, np_mod: Any) -> Any:
    data = np_mod.asarray(depth, dtype=np_mod.float32)
    lo = float(data.min())
    hi = float(data.max())
    if hi - lo < 1e-6:
        return np_mod.zeros(data.shape, dtype=np_mod.uint8)
    return ((data - lo) / (hi - lo) * 255.0).clip(0, 255).astype(np_mod.uint8)


class LoadPBRFusion4(duckx.Node):
    """Loads user-supplied PBRFusion4 weights into VRAM."""

    id = "duckx.pbrfusion4.load_model"
    title = "Load PBRFusion4"
    category = "AI/PBR"
    description = (
        "Loads user-supplied PBRFusion4 weights from models/custom/ "
        "or a Shared extra models folder."
    )
    outputs = [duckx.HandleOut("model", tag=HANDLE_TAG)]
    params = [
        _weights_param(optional_if_wired=False),
        duckx.Enum("device", DEVICE_OPTIONS, label="Device", default="auto"),
        duckx.Enum("precision", PRECISION_OPTIONS, label="Precision", default="fp16"),
    ]

    def run(
        self,
        ctx: duckx.Context,
        weights: str = "",
        device: str = "auto",
        precision: str = "fp16",
    ):
        ctx.progress(0.15, "Loading PBRFusion4 weights")
        bundle = _load_pbrfusion4_cached(ctx, weights, device, precision)
        handle_id = ctx.put_handle(HANDLE_TAG, bundle)
        ctx.progress(1.0, "PBRFusion4 ready")
        return {"model": handle_id}


class PBRFusion4Maps(duckx.Node):
    """Predicts depth and normal maps from an input image with PBRFusion4."""

    id = "duckx.pbrfusion4.maps"
    title = "PBRFusion4"
    category = "AI/PBR"
    description = (
        "Image-to-PBR depth and normal maps via PBRFusion4. "
        "Wire an optional Load PBRFusion4 handle or pick local weights directly."
    )
    inputs = [
        duckx.ImageIn("image"),
        duckx.HandleIn("model", tag=HANDLE_TAG),
    ]
    outputs = [
        duckx.ImageOut("depth"),
        duckx.ImageOut("depth_filtered"),
        duckx.ImageOut("normal"),
        duckx.ImageOut("normal_scharr"),
        duckx.ImageOut("intensity"),
    ]
    params = [
        _weights_param(optional_if_wired=True),
        duckx.Float("intensity_blend", label="Intensity Blend", default=0.30, min=0.0, max=1.0, step=0.05),
        duckx.Bool("opengl_normal", label="OpenGL Normal", default=False),
        duckx.Bool("optimize", label="Optimize Resolution", default=True),
        duckx.Int("bilateral_d", label="Bilateral Diameter", default=10, min=1, max=50),
        duckx.Float("bilateral_sigma_color", label="Bilateral Sigma Color", default=50.0, min=1.0, max=200.0, step=1.0),
        duckx.Float("bilateral_sigma_space", label="Bilateral Sigma Space", default=50.0, min=1.0, max=200.0, step=1.0),
        duckx.Float("scharr_scale_xy", label="Scharr Scale XY", default=1.0, min=0.1, max=10.0, step=0.1),
        duckx.Enum("device", DEVICE_OPTIONS, label="Device", default="auto"),
        duckx.Enum("precision", PRECISION_OPTIONS, label="Precision", default="fp16"),
    ]

    def run(
        self,
        ctx: duckx.Context,
        image: str = "",
        model: str = "",
        weights: str = "",
        intensity_blend: float = 0.30,
        opengl_normal: bool = False,
        optimize: bool = True,
        bilateral_d: int = 10,
        bilateral_sigma_color: float = 50.0,
        bilateral_sigma_space: float = 50.0,
        scharr_scale_xy: float = 1.0,
        device: str = "auto",
        precision: str = "fp16",
    ):
        from pbr_maps import (
            blend_rgb,
            flip_normal_y,
            gray_to_rgb,
            image_intensity_rgb,
            normal_from_height_sobel,
            normal_from_scharr,
        )

        if not image:
            raise ValueError("PBRFusion4 requires an input image connected to `image`.")
        in_path = Path(image)
        if not in_path.is_file():
            raise FileNotFoundError(f"Input image not found: {in_path}")

        _, image_mod, np_mod, cv2_mod = _require_ml_deps()
        ctx.progress(0.1, "Loading PBRFusion4 model")
        if model and str(model).startswith("handle:"):
            bundle = ctx.get_handle(model, expected_tag=HANDLE_TAG)
        else:
            bundle = _load_pbrfusion4_cached(ctx, weights, device, precision)

        ctx.check_cancelled()
        ctx.progress(0.25, "Preparing image")
        src = image_mod.open(in_path).convert("RGB")
        rgb_u8 = np_mod.asarray(src, dtype=np_mod.uint8)

        ctx.progress(0.45, "Running PBRFusion4 depth inference")
        depth_u8 = _predict_depth_u8(
            ctx, bundle, rgb_u8, bool(optimize), image_mod, np_mod, cv2_mod
        )

        ctx.check_cancelled()
        ctx.progress(0.75, "Building PBR maps")
        depth_filtered = cv2_mod.bilateralFilter(
            depth_u8,
            d=max(1, int(bilateral_d)),
            sigmaColor=float(bilateral_sigma_color),
            sigmaSpace=float(bilateral_sigma_space),
        )
        intensity = image_intensity_rgb(rgb_u8, cv2_mod, np_mod)

        blend = float(intensity_blend)
        if blend > 0.0:
            depth_rgb = gray_to_rgb(depth_filtered, cv2_mod)
            blended = blend_rgb(depth_rgb, intensity, blend, cv2_mod, np_mod)
            depth_for_normal = cv2_mod.cvtColor(blended, cv2_mod.COLOR_RGB2GRAY)
            scharr_input = blended
        else:
            depth_for_normal = depth_filtered
            scharr_input = gray_to_rgb(depth_filtered, cv2_mod)

        normal = normal_from_height_sobel(depth_for_normal, cv2_mod, np_mod, scale=2.0)
        scharr = normal_from_scharr(
            scharr_input, cv2_mod, np_mod, scale_xy=float(scharr_scale_xy)
        )
        if not bool(opengl_normal):
            normal = flip_normal_y(normal, np_mod)
            scharr = flip_normal_y(scharr, np_mod)

        outputs = {
            "depth": gray_to_rgb(depth_u8, cv2_mod),
            "depth_filtered": gray_to_rgb(depth_filtered, cv2_mod),
            "normal": normal,
            "normal_scharr": scharr,
            "intensity": intensity,
        }
        result = {}
        for key, array in outputs.items():
            out_path = ctx.temp_file(".png")
            _save_rgb(out_path, array, image_mod)
            result[key] = str(out_path)

        ctx.progress(1.0, "Done")
        return result


def main(addon: duckx.Addon) -> None:
    addon.add(PBRFusion4Maps, LoadPBRFusion4)


if __name__ == "__main__":
    raise SystemExit(duckx.app(main))
