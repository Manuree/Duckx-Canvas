# Adapted from Night1099/COMFYUI-PBRFusion4 post-processing.
# Licensed under the Apache License, Version 2.0.
# Modified for Duckx Canvas: NumPy/OpenCV helpers with no ComfyUI tensors on the graph.
#
# You may obtain a copy of the License at
# http://www.apache.org/licenses/LICENSE-2.0

"""Depth cleanup and normal-map helpers for the PBRFusion4 add-on."""

from __future__ import annotations

from typing import Any


def normalize_depth_u8(depth_u8: Any, np_mod: Any) -> Any:
    data = depth_u8.astype(np_mod.float32)
    lo = float(data.min())
    hi = float(data.max())
    if hi - lo < 1e-6:
        return np_mod.zeros_like(depth_u8, dtype=np_mod.uint8)
    scaled = (data - lo) / (hi - lo) * 255.0
    return scaled.clip(0, 255).astype(np_mod.uint8)


def image_intensity_rgb(rgb_u8: Any, cv2_mod: Any, np_mod: Any, gamma: float = 1.0) -> Any:
    hsv = cv2_mod.cvtColor(rgb_u8, cv2_mod.COLOR_RGB2HSV)
    value = hsv[:, :, 2].astype(np_mod.float32) / 255.0
    value = np_mod.power(value, float(gamma))
    gray = (value * 255.0).clip(0, 255).astype(np_mod.uint8)
    return cv2_mod.cvtColor(gray, cv2_mod.COLOR_GRAY2RGB)


def blend_rgb(base_rgb: Any, overlay_rgb: Any, factor: float, cv2_mod: Any, np_mod: Any) -> Any:
    blend = max(0.0, min(1.0, float(factor)))
    if base_rgb.shape[:2] != overlay_rgb.shape[:2]:
        overlay_rgb = cv2_mod.resize(
            overlay_rgb,
            (base_rgb.shape[1], base_rgb.shape[0]),
            interpolation=cv2_mod.INTER_LINEAR,
        )
    mixed = base_rgb.astype(np_mod.float32) * (1.0 - blend) + overlay_rgb.astype(np_mod.float32) * blend
    return mixed.clip(0, 255).astype(np_mod.uint8)


def normal_from_height_sobel(height_u8: Any, cv2_mod: Any, np_mod: Any, scale: float = 2.0) -> Any:
    height = height_u8.astype(np_mod.float32) / 255.0
    kernel_x = np_mod.array([[1, 0, -1], [2, 0, -2], [1, 0, -1]], dtype=np_mod.float32)
    kernel_y = np_mod.array([[1, 2, 1], [0, 0, 0], [-1, -2, -1]], dtype=np_mod.float32)
    grad_x = cv2_mod.filter2D(height, cv2_mod.CV_32F, kernel_x, borderType=cv2_mod.BORDER_REPLICATE)
    grad_y = cv2_mod.filter2D(height, cv2_mod.CV_32F, kernel_y, borderType=cv2_mod.BORDER_REPLICATE)
    # ComfyUI reference stores Sobel-X in R and Sobel-Y in G after an axis swap.
    nx = grad_x * float(scale)
    ny = grad_y * float(scale)
    nz = np_mod.ones_like(nx)
    normal = np_mod.stack([nx, ny, nz], axis=-1)
    length = np_mod.linalg.norm(normal, axis=-1, keepdims=True)
    normal = normal / np_mod.clip(length, 1e-6, None)
    display = ((np_mod.clip(normal, -1.0, 1.0) + 1.0) * 0.5 * 255.0).astype(np_mod.uint8)
    return display


def normal_from_scharr(
    rgb_u8: Any,
    cv2_mod: Any,
    np_mod: Any,
    scale_xy: float = 1.0,
    fix_black: bool = True,
) -> Any:
    data = rgb_u8.astype(np_mod.float32) / 255.0
    luma = data[:, :, :3].mean(axis=2)
    dx = cv2_mod.Scharr(luma, cv2_mod.CV_32F, 1, 0, borderType=cv2_mod.BORDER_REFLECT) * -1.0
    dy = cv2_mod.Scharr(luma, cv2_mod.CV_32F, 0, 1, borderType=cv2_mod.BORDER_REFLECT) * -1.0
    stacked = np_mod.stack([dx, dy, np_mod.ones_like(dx)], axis=-1)
    stacked[:, :, 0] *= float(scale_xy)
    stacked[:, :, 1] *= float(scale_xy)
    length = np_mod.linalg.norm(stacked, axis=-1, keepdims=True)
    encoded = stacked / np_mod.clip(length, 1e-6, None) / 2.0 + 0.5

    if fix_black:
        key = np_mod.clip(1.0 - encoded[:, :, 2] * 2.0, 0.0, 1.0)
        encoded[:, :, 0] += key * 0.5
        encoded[:, :, 1] += key * 0.5
        encoded[:, :, 2] += key

    decoded = encoded[:, :, :3] * 2.0 - 1.0
    length = np_mod.linalg.norm(decoded, axis=-1, keepdims=True)
    decoded = decoded / np_mod.clip(length, 1e-6, None)
    encoded = (decoded + 1.0) / 2.0
    return (encoded * 255.0).clip(0, 255).astype(np_mod.uint8)


def flip_normal_y(normal_rgb: Any, np_mod: Any) -> Any:
    flipped = np_mod.array(normal_rgb, copy=True)
    flipped[:, :, 1] = 255 - flipped[:, :, 1]
    return flipped


def gray_to_rgb(gray_u8: Any, cv2_mod: Any) -> Any:
    if gray_u8.ndim == 2:
        return cv2_mod.cvtColor(gray_u8, cv2_mod.COLOR_GRAY2RGB)
    return gray_u8
