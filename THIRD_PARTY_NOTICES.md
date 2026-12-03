# Third-Party Notices

Duckx Canvas uses the third-party works listed below. Each remains under its own license.
Release packages must include this file plus the full license texts referenced here.

> Status: pre-code. Rust crate entries are the **planned** stack (from `README.md`) and must be
> regenerated from `Cargo.lock` with [`cargo-about`](https://github.com/EmbarkStudios/cargo-about)
> once the workspace exists. Asset entries are maintained by hand.

## 1. Assets

| Work | License | Source | Shipped as | License text |
|------|---------|--------|------------|--------------|
| Tabler Icons `3.52.0` | MIT | [tabler/tabler-icons](https://github.com/tabler/tabler-icons) | Fetched at build time (`scripts/fetch-icons.ps1`), embedded in release binary | `assets/icons/tabler/LICENSE` (fetched) |
| CaskaydiaMono Nerd Font Mono | SIL OFL 1.1 | [ryanoasis/nerd-fonts](https://github.com/ryanoasis/nerd-fonts) (patched [Cascadia Code](https://github.com/microsoft/cascadia-code)) | Bundled monospace font (`assets/fonts/CaskaydiaMono/*.ttf`, code blocks & ASCII Artboard) | `assets/fonts/CaskaydiaMono/OFL.txt` |
| Google Sans | SIL OFL 1.1 | Google Fonts | Bundled UI font (`assets/fonts/Google_Sans/*.ttf`) | `assets/fonts/Google_Sans/OFL.txt` |
| Kanit *(planned, Thai)* | SIL OFL 1.1 | [cadsondemak/kanit](https://github.com/cadsondemak/kanit) | Bundled font | `assets/fonts/Kanit/OFL.txt` |
| Catppuccin Mocha palette | MIT | [catppuccin/catppuccin](https://github.com/catppuccin/catppuccin) | Theme preset colors | MIT notice below |

### Not redistributable — do not bundle
| Work | Reason | Action |
|------|--------|--------|
| **Courier New** (`Courier New.ttf` in legacy `assets/fonts/`) | Proprietary (Monotype / Microsoft) | Do **not** port. Reference it only as a system font name; bundle an OFL monospace (e.g. CaskaydiaMono) as the fallback. |
| Arial | Proprietary | System font name only. |

## 2. Rust Crates (planned — verify against `Cargo.lock`)

| Crate | Purpose | License |
|-------|---------|---------|
| `gpui` (Zed Industries) | UI framework | Apache-2.0 |
| `lyon` | Path tessellation | MIT OR Apache-2.0 |
| `image` | Image decode/encode | MIT OR Apache-2.0 |
| `photon-rs` | Image processing / blend modes | Apache-2.0 |
| `ocrs`, `rten` | On-device OCR | MIT OR Apache-2.0 |
| `ollama-rs` | Ollama client | MIT |
| `reqwest` | HTTP client | MIT OR Apache-2.0 |
| `rfd` | Native file dialogs | MIT |
| `windows-sys` | Win32 bindings | MIT OR Apache-2.0 |
| `serde`, `serde_json` | Serialization | MIT OR Apache-2.0 |
| `zip` | `.duckx` package | MIT |
| `linesweeper` 0.5.0 | Curve-preserving path booleans (`duckx-pathops`) | MIT OR Apache-2.0 |
| `polycool` 0.4.0 | Transitive dependency of `linesweeper` | MIT OR Apache-2.0 |
| `i_overlay` 9.2.1 | Polygon boolean fallback (`duckx-pathops`) | MIT OR Apache-2.0 |
| `i_float` 5.0.0 | Transitive dependency of `i_overlay` | MIT |
| `i_shape` 5.0.0 | Transitive dependency of `i_overlay` | MIT |
| `i_tree` 0.20.0 | Transitive dependency of `i_overlay` | MIT |
| `i_key_sort` 0.12.0 | Transitive dependency of `i_overlay` | MIT |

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

Other full texts (Tabler MIT, SIL OFL 1.1, Apache-2.0) are shipped alongside the assets/crates they cover; the release packaging step collects them into `licenses/`.
