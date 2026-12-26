"""Hello Plugin — minimal class-based Python Add-on for Duckx Canvas.

Zero external dependencies (pure Python 3 stdlib).
Everything lives in this single Python file:
  - `duckx_info` declares add-on metadata.
  - Subclasses of `duckx.Node`, `duckx.Tool`, and (future) `duckx.Object`.
  - `main(addon: duckx.Addon)` registers them via `addon.add(...)`.
  - `if __name__ == "__main__": duckx.app(main)` lets you inspect/test standalone.
"""

import struct
import zlib
from pathlib import Path

import duckx  # Auto-injected by Duckx Canvas (no `pip install` required)

duckx_info = {
    "id": "demo.hello_plugin",
    "name": "Hello Plugin",
    "version": (1, 0, 0),
    "author": "Duckx Canvas",
    "category": "Examples",
    "description": "Minimal add-on demonstrating duckx.Node, duckx.Tool, and (future) duckx.Object.",
    "capabilities": ["greeting", "ocr"],
}

_PALETTES = {
    "sunset": ((255, 94, 98), (255, 195, 113)),
    "ocean": ((33, 147, 176), (109, 213, 237)),
    "forest": ((19, 78, 94), (113, 178, 128)),
}


def _write_rgba_png(path: Path, width: int, height: int, rgba: bytes) -> None:
    """Minimal pure-stdlib PNG encoder (so this example needs zero pip packages)."""

    def _chunk(tag: bytes, data: bytes) -> bytes:
        crc = zlib.crc32(tag + data) & 0xFFFFFFFF
        return struct.pack(">I", len(data)) + tag + data + struct.pack(">I", crc)

    stride = width * 4
    rows = bytearray()
    for y in range(height):
        rows.append(0)  # PNG filter type 0 (None)
        rows.extend(rgba[y * stride : (y + 1) * stride])

    ihdr = struct.pack(">IIBBBBB", width, height, 8, 6, 0, 0, 0)
    png = (
        b"\x89PNG\r\n\x1a\n"
        + _chunk(b"IHDR", ihdr)
        + _chunk(b"IDAT", zlib.compress(bytes(rows)))
        + _chunk(b"IEND", b"")
    )
    path.write_bytes(png)


# ---------------------------------------------------------------------------
# 1. Canvas Nodes (duckx.Node)
# ---------------------------------------------------------------------------


# `category` supports `/` separators for nested Add-ons submenus (e.g. "Examples/Color").


class HelloPalette(duckx.Node):
    """Creates a cached color palette object and outputs an opaque MODEL handle."""

    id = "demo.hello.palette"
    title = "Hello Palette"
    category = "Examples/Color"
    outputs = [duckx.HandleOut("model", tag="MODEL")]
    params = [
        duckx.Enum("theme", ["sunset", "ocean", "forest"], label="Theme", default="sunset"),
    ]

    def run(self, ctx: duckx.Context, theme: str = "sunset"):
        ctx.progress(0.3, f"Preparing `{theme}` palette")

        # `ctx.load_cached` keeps heavy models warm in worker memory/VRAM across runs
        # and automatically evicts via LRU or when the user clicks "Unload All VRAM".
        palette = ctx.load_cached(
            f"hello_palette:{theme}",
            lambda: {"theme": theme, "stops": _PALETTES.get(theme, _PALETTES["sunset"])},
            loader_kind="palette",
            device="cpu",
        )

        handle_id = ctx.put_handle("MODEL", palette)
        ctx.progress(1.0, "Palette ready")
        return {"model": handle_id}


class HelloGradient(duckx.Node):
    """Renders a smooth PNG gradient using the upstream MODEL palette handle."""

    id = "demo.hello.gradient"
    title = "Hello Gradient"
    category = "Examples/Image"
    inputs = [duckx.HandleIn("model", tag="MODEL")]
    outputs = [duckx.ImageOut("image")]
    params = [
        duckx.Int("width", label="Width", default=256, min=16, max=1024),
        duckx.Int("height", label="Height", default=256, min=16, max=1024),
    ]

    def run(
        self,
        ctx: duckx.Context,
        model: str = "",
        width: int = 256,
        height: int = 256,
    ):
        width = max(16, min(1024, int(width)))
        height = max(16, min(1024, int(height)))

        if model:
            palette = ctx.get_handle(model, expected_tag="MODEL")
            c0, c1 = palette["stops"]
            theme_name = palette["theme"]
        else:
            c0, c1 = _PALETTES["sunset"]
            theme_name = "sunset"

        ctx.progress(0.2, f"Rendering {width}x{height} `{theme_name}` gradient")
        buf = bytearray(width * height * 4)
        denom = max(1, width - 1)
        for y in range(height):
            if y % 32 == 0:
                ctx.check_cancelled()
                ctx.progress(0.2 + 0.7 * (y / height), f"Row {y}/{height}")
            row_off = y * width * 4
            for x in range(width):
                t = x / denom
                px = row_off + x * 4
                buf[px] = int(c0[0] + (c1[0] - c0[0]) * t)
                buf[px + 1] = int(c0[1] + (c1[1] - c0[1]) * t)
                buf[px + 2] = int(c0[2] + (c1[2] - c0[2]) * t)
                buf[px + 3] = 255

        out_path = ctx.temp_file(".png")
        _write_rgba_png(out_path, width, height, bytes(buf))
        ctx.progress(1.0, "Done")
        return {"image": str(out_path)}


# ---------------------------------------------------------------------------
# 2. Canvas / CLI Tools (duckx.Tool)
# ---------------------------------------------------------------------------


class HelloGreet(duckx.Tool):
    """Minimal tool showing how inputs and params arrive from Duckx."""

    id = "demo.hello.greet"
    capability = "greeting"
    title = "Hello Greeting Tool"

    def run(self, ctx: duckx.Context, name: str = "Duckx", excited: bool = True):
        ctx.progress(0.5, "Building greeting")
        suffix = "!" if excited else "."
        message = f"Hello, {name}{suffix}"
        ctx.log(f"HelloGreet produced: {message}")
        return {"message": message, "plugin": duckx_info["id"]}


class HelloOcr(duckx.Tool):
    """Example OCR tool invoked when Extract Text targets a LocalFile model."""

    id = "demo.hello.ocr"
    capability = "ocr"
    title = "Hello OCR Demo"

    def run(
        self,
        ctx: duckx.Context,
        image_path: str = "",
        mode: str = "plain",
        model_path: str = "",
    ):
        ctx.progress(0.4, "Inspecting input image")
        p = Path(image_path) if image_path else None
        size = p.stat().st_size if (p and p.is_file()) else 0
        model_name = Path(model_path).name if model_path else "none"
        text = f"[Hello OCR Demo] file={p.name if p else 'none'} ({size} B), mode={mode}, model={model_name}"
        ctx.progress(1.0, "Done")
        return {"text": text}


# ---------------------------------------------------------------------------
# 3. Custom Canvas Object (duckx.Object — future preview placeholder)
# ---------------------------------------------------------------------------


class HelloCard(duckx.Object):
    """Custom Canvas Object returning a clean inline SVG card."""

    id = "demo.hello.card"
    title = "Hello Card"
    category = "Examples"
    default_size = (240, 120)
    params = [
        duckx.String("label", label="Label", default="Hello Duckx"),
        duckx.Color("accent", label="Accent", default=(59, 130, 246)),
    ]

    def render(
        self,
        ctx: duckx.Context,
        label: str = "Hello Duckx",
        accent=(59, 130, 246),
        width: float = 240,
        height: float = 120,
    ):
        from html import escape

        w = max(24, int(round(float(width))))
        h = max(24, int(round(float(height))))
        r, g, b = (int(accent[0]), int(accent[1]), int(accent[2])) if isinstance(accent, (list, tuple)) and len(accent) >= 3 else (59, 130, 246)
        hex_accent = f"#{r:02x}{g:02x}{b:02x}"
        safe_label = escape(str(label or "Hello Duckx"))
        svg = (
            f'<svg xmlns="http://www.w3.org/2000/svg" width="{w}" height="{h}" viewBox="0 0 {w} {h}">'
            f'<rect x="1" y="1" width="{w - 2}" height="{h - 2}" rx="12" fill="#ffffff" stroke="{hex_accent}" stroke-width="2"/>'
            f'<rect x="1" y="1" width="{w - 2}" height="8" rx="4" fill="{hex_accent}"/>'
            f'<text x="{w / 2:.1f}" y="{h / 2 + 6:.1f}" font-family="sans-serif" font-size="16" font-weight="600" '
            f'fill="#111827" text-anchor="middle">{safe_label}</text>'
            f'</svg>'
        )
        return {"svg": svg}


# ---------------------------------------------------------------------------
# 4. Entry Point (Flet-style `main(addon)` + `duckx.app(main)`)
# ---------------------------------------------------------------------------


def main(addon: duckx.Addon):
    addon.add(
        HelloPalette,
        HelloGradient,
        HelloGreet,
        HelloOcr,
        HelloCard,
    )


if __name__ == "__main__":
    raise SystemExit(duckx.app(main))
