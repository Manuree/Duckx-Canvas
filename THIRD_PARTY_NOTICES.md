# Third-Party Notices

Duckx Canvas uses the third-party works listed below. Each remains under its own license.
Release packages must include this file plus the full license texts referenced here.

> Status: v0.5.0 workspace active. Direct Rust crate entries and key transitive geometry crates
> are verified against `Cargo.lock` (use [`cargo-about`](https://github.com/EmbarkStudios/cargo-about)
> to generate a full transitive attribution bundle for release packages). Asset entries are maintained by hand.

## 1. Assets

| Work | License | Source | Shipped as | License text |
|------|---------|--------|------------|--------------|
| Tabler Icons `3.52.0` | MIT | [tabler/tabler-icons](https://github.com/tabler/tabler-icons) | Fetched at build time (`scripts/fetch-icons.ps1`), embedded in release binary | `assets/icons/tabler/LICENSE` (fetched) |
| CaskaydiaMono Nerd Font Mono | SIL OFL 1.1 | [ryanoasis/nerd-fonts](https://github.com/ryanoasis/nerd-fonts) (patched [Cascadia Code](https://github.com/microsoft/cascadia-code)) | Bundled monospace font (`assets/fonts/CaskaydiaMono/*.ttf`, code blocks & ASCII Artboard) | `assets/fonts/CaskaydiaMono/OFL.txt` |
| Google Sans | SIL OFL 1.1 | Google Fonts | Bundled UI font (`assets/fonts/Google_Sans/*.ttf`, includes Thai glyphs) | `assets/fonts/Google_Sans/OFL.txt` |
| Catppuccin Mocha palette | MIT | [catppuccin/catppuccin](https://github.com/catppuccin/catppuccin) | Theme preset colors | MIT notice below |

### Not redistributable — do not bundle
| Work | Reason | Action |
|------|--------|--------|
| **Courier New** (`Courier New.ttf` in legacy `assets/fonts/`) | Proprietary (Monotype / Microsoft) | Do **not** port. Reference it only as a system font name; bundle an OFL monospace (e.g. CaskaydiaMono) as the fallback. |
| Arial | Proprietary | System font name only. |

## 2. Rust Crates (verified against `Cargo.lock`)

| Crate | Purpose | License |
|-------|---------|---------|
| `gpui`, `gpui_platform` | UI and GPU windowing framework (Zed Industries) | Apache-2.0 |
| `lyon_path`, `lyon_tessellation` | 2D vector path tessellation | MIT OR Apache-2.0 |
| `kurbo` (`0.13.1`) | 2D Bézier curve kernel (`duckx-geom`, `duckx-pathops`) | Apache-2.0 OR MIT |
| `linesweeper` (`0.5.0`), `polycool` (`0.4.0`) | Curve-preserving path booleans (`duckx-pathops`) | MIT OR Apache-2.0 |
| `i_overlay` (`9.2.1`) | Polygon boolean fallback (`duckx-pathops`) | MIT OR Apache-2.0 |
| `i_float`, `i_shape`, `i_tree`, `i_key_sort` | Transitive dependencies of `i_overlay` | MIT |
| `resvg` (`0.50.0`) | SVG rendering and rasterization | Apache-2.0 OR MIT |
| `cosmic-text` (`0.19.0`) | Multi-line text layout & shaping | MIT OR Apache-2.0 |
| `swash` (`0.2.10`) | Font introspection & glyph outline extraction | Apache-2.0 OR MIT |
| `image` (`0.25.10`), `weezl` | Multi-format image decode/encode | MIT OR Apache-2.0 |
| `exr` (`1.74.3`) | OpenEXR image support | BSD-3-Clause |
| `tiff` (`0.11.3`) | TIFF image decoding/encoding | MIT |
| `emojis` (`0.9.1`) | Emoji lookup and metadata (`Assets` panel) | (MIT OR Apache-2.0) AND Unicode-3.0 |
| `ocrs`, `rten` | On-device OCR (`duckx-services`) | MIT OR Apache-2.0 |
| `reqwest` | HTTP client (AI providers & update checks) | MIT OR Apache-2.0 |
| `rstar` | R*-tree spatial index (`duckx-core`) | MIT OR Apache-2.0 |
| `indexmap` | Deterministic ordered map/set (`duckx-core`) | Apache-2.0 OR MIT |
| `serde`, `serde_json`, `chrono`, `anyhow`, `log`, `env_logger`, `futures`, `smallvec`, `sha2`, `semver`, `flate2`, `tar`, `tempfile`, `unicode-segmentation` | Core serialization, hashing, async, compression, text & CLI utilities | MIT OR Apache-2.0 |
| `self-replace` | In-app executable replacement (updater) | Apache-2.0 |
| `zip` | `.duckx` archive & updater package reading/writing | MIT |
| `windows-sys` (`0.101.0`) | Win32 bindings (Windows target) | MIT OR Apache-2.0 |
| `raw-window-handle` | Window handle interop (Windows target) | MIT OR Apache-2.0 OR Zlib |
| `winresource` | Windows executable icon/metadata (build-dep) | MIT |
| `opendefocus` (`0.3.4`) | Depth of Field node (GPU lens blur). Source: <https://github.com/opendefocus/opendefocus> | EUPL-1.2 |

OCR model files downloaded at runtime by `ocrs` keep their own license (check before bundling).

## 3. License Texts

### MIT — Catppuccin
```
MIT License

Copyright (c) 2021 Catppuccin

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

### EUPL-1.2 — opendefocus

`opendefocus` 0.3.4 is copyleft under EUPL-1.2. `circle-of-confusion` and `bokeh-creator` ship inside that project under the same license. Distributing a binary which links the crate means that derivative is distributed under EUPL-1.2 or a license in the EUPL appendix (GPL, AGPL, LGPL, MPL, EPL, and the others named there). MIT and Apache-2.0 are not in that appendix. `wgpu` stays under its own license. The upstream text is the [LICENSE](https://github.com/opendefocus/opendefocus/blob/main/LICENSE) file in that repository.

Other full texts (Tabler MIT, SIL OFL 1.1, Apache-2.0) are shipped alongside the assets/crates they cover; the release packaging step collects them into `licenses/`.
