# Adapted from EnVision-Research/Lotus and Night1099/COMFYUI-PBRFusion4.
# Licensed under the Apache License, Version 2.0.
# Modified for Duckx Canvas: packed-safetensors loading and Lotus-D inference
# without ComfyUI or automatic weight downloads.
#
# You may obtain a copy of the License at
# http://www.apache.org/licenses/LICENSE-2.0

"""Load a packed PBRFusion4 checkpoint and run Lotus-D depth inference."""

from __future__ import annotations

import json
import tempfile
from dataclasses import dataclass
from pathlib import Path
from typing import Any, Dict, Tuple


REQUIRED_METADATA = (
    "unet/config.json",
    "vae/config.json",
    "text_encoder/config.json",
)


@dataclass
class LotusBundle:
    vae: Any
    text_encoder: Any
    tokenizer: Any
    unet: Any
    image_processor: Any
    device: Any
    dtype: Any
    tokenizer_dir: Any


def _require_metadata(metadata: Dict[str, str], path: Path) -> None:
    missing = [key for key in REQUIRED_METADATA if key not in metadata]
    if missing:
        raise ValueError(
            f"`{path.name}` is not a packed PBRFusion4 checkpoint "
            f"(missing metadata: {', '.join(missing)}). "
            "Download PBRFusion4.safetensors from "
            "https://huggingface.co/NightRaven109/PBRFusion4."
        )


def _strip_prefix(state: Dict[str, Any], prefix: str) -> Dict[str, Any]:
    return {key[len(prefix) :]: value for key, value in state.items() if key.startswith(prefix)}


def _config_dict(raw: str) -> Dict[str, Any]:
    data = json.loads(raw)
    if not isinstance(data, dict):
        raise ValueError("Checkpoint config metadata must be a JSON object.")
    return data


def load_packed_checkpoint(path: Path, device: Any, dtype: Any) -> LotusBundle:
    """Reconstruct Lotus-D modules from a single packed `.safetensors` file."""
    from diffusers import AutoencoderKL, UNet2DConditionModel
    from diffusers.image_processor import VaeImageProcessor
    from safetensors import safe_open
    from safetensors.torch import load_file
    from transformers import CLIPTextConfig, CLIPTextModel, CLIPTokenizer

    path = Path(path)
    with safe_open(str(path), framework="pt") as handle:
        metadata = dict(handle.metadata() or {})
    _require_metadata(metadata, path)

    weights = load_file(str(path), device="cpu")
    unet_sd = _strip_prefix(weights, "unet.")
    vae_sd = _strip_prefix(weights, "vae.")
    te_sd = _strip_prefix(weights, "text_encoder.")
    del weights
    if not unet_sd or not vae_sd or not te_sd:
        raise ValueError(
            f"`{path.name}` is missing packed `unet.`, `vae.`, or `text_encoder.` weights."
        )

    unet = UNet2DConditionModel.from_config(_config_dict(metadata["unet/config.json"]))
    unet.load_state_dict(unet_sd, strict=True)
    del unet_sd

    vae = AutoencoderKL.from_config(_config_dict(metadata["vae/config.json"]))
    vae.load_state_dict(vae_sd, strict=True)
    del vae_sd

    te_config = CLIPTextConfig.from_dict(_config_dict(metadata["text_encoder/config.json"]))
    text_encoder = CLIPTextModel(te_config)
    model_keys = set(text_encoder.state_dict())
    if any(key.startswith("text_model.") for key in te_sd) and not any(
        key.startswith("text_model.") for key in model_keys
    ):
        te_sd = {
            (key[len("text_model.") :] if key.startswith("text_model.") else key): value
            for key, value in te_sd.items()
        }
    text_encoder.load_state_dict(te_sd, strict=True)
    del te_sd

    tokenizer_files = {
        key.split("/", 1)[1]: value
        for key, value in metadata.items()
        if key.startswith("tokenizer/") and "/" in key
    }
    if not tokenizer_files:
        raise ValueError(f"`{path.name}` is missing packed tokenizer metadata.")
    tokenizer_dir = tempfile.TemporaryDirectory(prefix="duckx_pbrfusion4_tok_")
    for filename, content in tokenizer_files.items():
        Path(tokenizer_dir.name, filename).write_text(content, encoding="utf-8")
    tokenizer = CLIPTokenizer.from_pretrained(tokenizer_dir.name)

    unet = unet.to(device=device, dtype=dtype).eval()
    vae = vae.to(device=device, dtype=dtype).eval()
    text_encoder = text_encoder.to(device=device, dtype=dtype).eval()
    scale = 2 ** (len(vae.config.block_out_channels) - 1)
    image_processor = VaeImageProcessor(vae_scale_factor=scale)

    return LotusBundle(
        vae=vae,
        text_encoder=text_encoder,
        tokenizer=tokenizer,
        unet=unet,
        image_processor=image_processor,
        device=device,
        dtype=dtype,
        tokenizer_dir=tokenizer_dir,
    )


def _encode_empty_prompt(bundle: LotusBundle) -> Any:
    tokenizer = bundle.tokenizer
    text_inputs = tokenizer(
        "",
        padding="do_not_pad",
        max_length=tokenizer.model_max_length,
        truncation=True,
        return_tensors="pt",
    )
    attention_mask = None
    if getattr(bundle.text_encoder.config, "use_attention_mask", False):
        attention_mask = text_inputs.attention_mask.to(bundle.device)
    prompt_embeds = bundle.text_encoder(
        text_inputs.input_ids.to(bundle.device),
        attention_mask=attention_mask,
    )[0]
    return prompt_embeds.to(dtype=bundle.dtype, device=bundle.device)


def infer_depth_rgb(bundle: LotusBundle, rgb_nchw: Any) -> Any:
    """Run one Lotus-D step. `rgb_nchw` is float in [-1, 1], shape (1, 3, H, W)."""
    import torch

    prompt_embeds = _encode_empty_prompt(bundle)
    task_emb = torch.tensor([1, 0], dtype=torch.float32, device=bundle.device).unsqueeze(0)
    task_emb = torch.cat([torch.sin(task_emb), torch.cos(task_emb)], dim=-1)
    timestep = torch.tensor([999], device=bundle.device, dtype=torch.long)

    rgb = rgb_nchw.to(device=bundle.device, dtype=bundle.dtype)
    with torch.no_grad():
        rgb_latents = bundle.vae.encode(rgb).latent_dist.sample()
        rgb_latents = rgb_latents * bundle.vae.config.scaling_factor
        pred = bundle.unet(
            rgb_latents,
            timestep[0],
            encoder_hidden_states=prompt_embeds,
            return_dict=False,
            class_labels=task_emb.to(dtype=bundle.dtype),
        )[0]
        decoded = bundle.vae.decode(
            pred / bundle.vae.config.scaling_factor,
            return_dict=False,
        )[0]
    images = bundle.image_processor.postprocess(
        decoded,
        output_type="np",
        do_denormalize=[True],
    )
    return images[0]


def prepare_rgb_tensor(
    rgb_u8: Any,
    *,
    optimize: bool,
    np_mod: Any,
    cv2_mod: Any,
) -> Tuple[Any, Tuple[int, int]]:
    """Return float32 HWC RGB in 0..255 and the original (height, width)."""
    original_h, original_w = rgb_u8.shape[:2]
    image = rgb_u8.astype(np_mod.float32)
    if optimize:
        max_side = max(image.shape[:2])
        min_side = min(image.shape[:2])
        if max_side > 1024:
            scale = 1024.0 / float(max_side)
        elif min_side < 384:
            scale = 384.0 / float(min_side)
        else:
            scale = 1.0
        if scale != 1.0:
            new_w = max(8, int(image.shape[1] * scale))
            new_h = max(8, int(image.shape[0] * scale))
            image = cv2_mod.resize(image, (new_w, new_h), interpolation=cv2_mod.INTER_LINEAR)
    return image, (original_h, original_w)
