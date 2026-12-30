# Third-Party Notices

Duckx Canvas itself is licensed under the **Apache License, Version 2.0** (Apache-2.0); see [`LICENSE`](LICENSE).
Duckx Canvas also uses the third-party works listed below. Each remains under its own license, and none of them is
relicensed by the Apache-2.0.

Release packages must include this file plus the full license texts referenced here. `scripts/package-windows.ps1`
bundles `LICENSE`, `THIRD_PARTY_NOTICES.md`, and `THIRD_PARTY_LICENSES.md` into both Windows release archives
(`duckx-canvas-windows-x64.zip` and `duckx-cli-windows-x64.zip`).

## Contents

1. [Assets](#1-assets) (icons, fonts, theme colors)
2. [Rust crates in the shipped Windows build](#2-rust-crates-in-the-shipped-windows-build)
3. [Runtime downloads & optional add-ons](#3-runtime-downloads--optional-add-ons) (OCR models, built-in AI add-ons)
4. [Full license texts](#4-full-license-texts)
   - Catppuccin (MIT)

## 1. Assets

| Work | License | Source | Shipped as | License text |
|------|---------|--------|------------|--------------|
| Tabler Icons `3.64.0` | MIT | [tabler/tabler-icons](https://github.com/tabler/tabler-icons) | Fetched at build time (`scripts/fetch-icons.ps1`, not committed); copied into the release zip as files under `assets/icons/tabler/` and loaded from disk at runtime | `assets/icons/tabler/LICENSE` (fetched) |
| CaskaydiaMono Nerd Font Mono | SIL OFL 1.1 | [ryanoasis/nerd-fonts](https://github.com/ryanoasis/nerd-fonts) v3.4.0 (patched [Cascadia Code](https://github.com/microsoft/cascadia-code)) | Bundled monospace font (`assets/fonts/CaskaydiaMono/*.ttf`, code blocks & ASCII Artboard) | `assets/fonts/CaskaydiaMono/OFL.txt` |
| Google Sans | SIL OFL 1.1 | [googlefonts/googlesans](https://github.com/googlefonts/googlesans) (Google Fonts) | Bundled UI font (`assets/fonts/Google_Sans/*.ttf`, includes Thai glyphs) | `assets/fonts/Google_Sans/OFL.txt` |
| Catppuccin Mocha palette | MIT | [catppuccin/catppuccin](https://github.com/catppuccin/catppuccin) | Theme preset colors | MIT notice below |
| OpenThai 2.2 OCR Text (`openthaiv2`) | Apache-2.0 | [iapp/OpenThai2.2-OCR-Text-20261127](https://huggingface.co/iapp/OpenThai2.2-OCR-Text-20261127) (Copyright iApp Technology; derived from PaddlePaddle `PP-OCRv6_tiny` & `th_PP-OCRv5_mobile_rec` character list) | Fetched at build time (`scripts/fetch-ocr-models.ps1`, not committed); bundled in the Windows release zip under `assets/models/ocr/{shared,openthaiv2}/` | `assets/models/ocr/openthaiv2/NOTICE` (fetched) & [`LICENSE`](LICENSE) (Apache-2.0) |
| PP-OCRv6 Tiny (`ppocrv6`) | Apache-2.0 | [PaddlePaddle/PP-OCRv6_tiny_det_onnx](https://huggingface.co/PaddlePaddle/PP-OCRv6_tiny_det_onnx), [PaddlePaddle/PP-OCRv6_tiny_rec_onnx](https://huggingface.co/PaddlePaddle/PP-OCRv6_tiny_rec_onnx) (Copyright PaddlePaddle Authors) | Fetched at build time (`scripts/fetch-ocr-models.ps1`, not committed); bundled in the Windows release zip under `assets/models/ocr/{shared,ppocrv6}/` | [`LICENSE`](LICENSE) (Apache-2.0) |

### Font notes

- **Google Sans** is under the SIL Open Font License 1.1 (Google moved Google Sans to the OFL in November 2025), with no
  Reserved Font Name. "Google" and "Google Sans" are trademarks of Google LLC; see the upstream
  [TRADEMARKS.txt](https://github.com/googlefonts/googlesans/blob/main/TRADEMARKS.txt). The bundled `OFL.txt` carries the
  upstream copyright line `Copyright 2025 The Google Sans Project Authors (https://github.com/googlefonts/googlesans)`.
- **CaskaydiaMono Nerd Font Mono** is Cascadia Code (SIL OFL 1.1) patched by Nerd Fonts. The bundled `OFL.txt` carries the
  upstream copyright line and Reserved Font Name statement:
  `Copyright (c) 2019 - Present, Microsoft Corporation, with Reserved Font Name Cascadia Code.`
  The font file in this repository is byte-identical to `CaskaydiaMonoNerdFontMono-Regular.ttf` in the Nerd Fonts v3.4.0
  `CascadiaMono.zip` release, and the copyright/RFN lines match the `LICENSE` shipped in that archive.
  The font is renamed "CaskaydiaMono NFM", so the Reserved Font Name "Cascadia Code" is not used as the primary font name.
- **Glyph sets added by Nerd Fonts.** Nerd Fonts patches icon glyphs into the font. Its own license audit
  ([license-audit.md, v3.4.0](https://github.com/ryanoasis/nerd-fonts/blob/v3.4.0/license-audit.md)) lists these glyph/icon sources
  and licenses:

  | Glyph / icon source | License (as stated by Nerd Fonts) |
  |---------------------|-----------------------------------|
  | Codicons | CC BY 4.0 |
  | Font Awesome (icons) | CC BY 4.0 |
  | Font Awesome Extension | MIT |
  | Devicons | MIT |
  | Octicons | MIT |
  | IEC Power Symbols | MIT |
  | Powerline Extra Symbols | MIT |
  | Original Source (Seti-UI, modified) | MIT |
  | Material Design Icons | Apache-2.0 |
  | Pomicons | SIL OFL 1.1 |
  | Weather Icons | SIL OFL 1.1 |
  | Powerline Symbols | "Free License" (as named by Nerd Fonts) |
  | Font Logos | "Unlicensed" (as named by Nerd Fonts) |

  Which of these sets are actually present in the bundled CaskaydiaMono file, and what "Unlicensed" / "Free License" mean in
  legal terms, is **not verified** here. CC BY 4.0 requires attribution; the table above and the upstream audit are the
  attribution reference. Nerd Fonts' own scripts are MIT.

### Not redistributable — do not bundle
| Work | Reason | Action |
|------|--------|--------|
| **Courier New** (`Courier New.ttf` in legacy `assets/fonts/`) | Proprietary (Monotype / Microsoft) | Do **not** port. Reference it only as a system font name; bundle an OFL monospace (e.g. CaskaydiaMono) as the fallback. |
| Arial | Proprietary | System font name only. |

## 2. Rust crates in the shipped Windows build

**Scope.** The list below is generated with [cargo-about](https://github.com/EmbarkStudios/cargo-about) from `Cargo.lock` for
`duckx-app-desktop` (the executable in the Windows release), target `x86_64-pc-windows-msvc`, **normal dependencies only**
(build-dependencies such as `winresource` and dev-dependencies are not shipped). It includes the GPUI crates pulled from
`zed-industries/zed` at the pinned revision; all of them are Apache-2.0. It contains **390 third-party crate versions**.
The Duckx workspace crates are not listed: they are Duckx Canvas itself (Apache-2.0).

Configuration: [`about.toml`](about.toml), template: [`about.hbs`](about.hbs). Full license texts: [`THIRD_PARTY_LICENSES.md`](THIRD_PARTY_LICENSES.md).

### Notes on specific crates

- **`self_cell` 1.3.0** is `Apache-2.0 OR GPL-2.0-only`. Duckx Canvas uses it under **Apache-2.0**.
- **`ryu` 1.0.23** is `Apache-2.0 OR BSL-1.0`. Duckx Canvas uses it under **Apache-2.0**.
- Where a crate offers a choice (`A OR B`), the permissive option is the one used.
- Some crate packages on crates.io do not contain a license file. For those, `THIRD_PARTY_LICENSES.md` contains the canonical
  SPDX license text (with placeholders such as `<year> <owner>` instead of the copyright line). The copyright holders are
  listed in each crate's repository (link in the "Source" column).

### All crates

| Crate | Version | License (declared) | Source |
|-------|---------|--------------------|--------|
| `accesskit` | 0.24.1 | `MIT OR Apache-2.0` | [repo](https://github.com/AccessKit/accesskit) |
| `accesskit_consumer` | 0.38.0 | `MIT OR Apache-2.0` | [repo](https://github.com/AccessKit/accesskit) |
| `accesskit_windows` | 0.34.0 | `MIT OR Apache-2.0` | [repo](https://github.com/AccessKit/accesskit) |
| `adler2` | 2.0.1 | `0BSD OR MIT OR Apache-2.0` | [repo](https://github.com/oyvindln/adler2) |
| `aho-corasick` | 1.1.5 | `Unlicense OR MIT` | [repo](https://github.com/BurntSushi/aho-corasick) |
| `allocator-api2` | 0.2.22 | `MIT OR Apache-2.0` | [repo](https://github.com/zakarumych/allocator-api2) |
| `anstream` | 1.0.1 | `MIT OR Apache-2.0` | [repo](https://github.com/rust-cli/anstyle.git) |
| `anstyle` | 1.0.15 | `MIT OR Apache-2.0` | [repo](https://github.com/rust-cli/anstyle.git) |
| `anstyle-parse` | 1.0.1 | `MIT OR Apache-2.0` | [repo](https://github.com/rust-cli/anstyle.git) |
| `anstyle-query` | 1.1.6 | `MIT OR Apache-2.0` | [repo](https://github.com/rust-cli/anstyle.git) |
| `anstyle-wincon` | 3.0.12 | `MIT OR Apache-2.0` | [repo](https://github.com/rust-cli/anstyle.git) |
| `anyhow` | 1.0.105 | `MIT OR Apache-2.0` | [repo](https://github.com/dtolnay/anyhow) |
| `arrayref` | 0.3.9 | `BSD-2-Clause` | [repo](https://github.com/droundy/arrayref) |
| `arrayvec` | 0.7.9 | `MIT OR Apache-2.0` | [repo](https://github.com/bluss/arrayvec) |
| `ash` | 0.38.0+1.3.281 | `MIT OR Apache-2.0` | [repo](https://github.com/ash-rs/ash) |
| `async-channel` | 2.5.0 | `Apache-2.0 OR MIT` | [repo](https://github.com/smol-rs/async-channel) |
| `async-task` | 4.8.0 | `Apache-2.0 OR MIT` | [repo](https://github.com/smol-rs/async-task) |
| `atomic-waker` | 1.1.2 | `Apache-2.0 OR MIT` | [repo](https://github.com/smol-rs/atomic-waker) |
| `aws-lc-rs` | 1.19.0 | `ISC AND (Apache-2.0 OR ISC)` | [repo](https://github.com/aws/aws-lc-rs) |
| `aws-lc-sys` | 0.47.0 | `ISC AND (Apache-2.0 OR ISC) AND Apache-2.0 AND MIT AND BSD-3-Clause AND (Apache-2.0 OR ISC OR MIT) AND (Apache-2.0 OR ISC OR MIT-0)` | [repo](https://github.com/aws/aws-lc-rs) |
| `backtrace` | 0.3.77 | `MIT OR Apache-2.0` | [repo](https://github.com/rust-lang/backtrace-rs) |
| `base64` | 0.23.1 | `MIT OR Apache-2.0` | [repo](https://github.com/marshallpierce/rust-base64) |
| `bit-set` | 0.11.1 | `Apache-2.0 OR MIT` | [repo](https://github.com/contain-rs/bit-vec) |
| `bit-vec` | 0.10.2 | `Apache-2.0 OR MIT` | [repo](https://github.com/contain-rs/bit-vec) |
| `bit_field` | 0.10.4 | `MIT OR Apache-2.0` | [repo](https://github.com/phil-opp/rust-bit-field) |
| `bitflags` | 2.13.2 | `MIT OR Apache-2.0` | [repo](https://github.com/bitflags/bitflags) |
| `block-buffer` | 0.12.1 | `MIT OR Apache-2.0` | [repo](https://github.com/RustCrypto/utils) |
| `bumpalo` | 3.20.4 | `MIT OR Apache-2.0` | [repo](https://github.com/fitzgen/bumpalo) |
| `bytemuck` | 1.25.2 | `Zlib OR Apache-2.0 OR MIT` | [repo](https://github.com/Lokathor/bytemuck) |
| `bytemuck_derive` | 1.12.1 | `Zlib OR Apache-2.0 OR MIT` | [repo](https://github.com/Lokathor/bytemuck) |
| `byteorder` | 1.5.1 | `Unlicense OR MIT` | [repo](https://github.com/BurntSushi/byteorder) |
| `byteorder-lite` | 0.1.0 | `Unlicense OR MIT` | [repo](https://github.com/image-rs/byteorder-lite) |
| `bytes` | 1.12.2 | `MIT` | [repo](https://github.com/tokio-rs/bytes) |
| `cfg-if` | 1.0.5 | `MIT OR Apache-2.0` | [repo](https://github.com/rust-lang/cfg-if) |
| `chrono` | 0.4.45 | `MIT OR Apache-2.0` | [repo](https://github.com/chronotope/chrono) |
| `codespan-reporting` | 0.13.1 | `Apache-2.0` | [repo](https://github.com/brendanzab/codespan) |
| `color_quant` | 1.1.0 | `MIT` | [repo](https://github.com/image-rs/color_quant.git) |
| `colorchoice` | 1.0.6 | `MIT OR Apache-2.0` | [repo](https://github.com/rust-cli/anstyle.git) |
| `concurrent-queue` | 2.5.0 | `Apache-2.0 OR MIT` | [repo](https://github.com/smol-rs/concurrent-queue) |
| `const-oid` | 0.10.3 | `Apache-2.0 OR MIT` | [repo](https://github.com/RustCrypto/formats) |
| `constant_time_eq` | 0.6.2 | `CC0-1.0 OR MIT-0 OR Apache-2.0` | [repo](https://codeberg.org/cesarb/constant_time_eq) |
| `convert_case` | 0.10.0 | `MIT` | [repo](https://github.com/rutrum/convert-case) |
| `core_maths` | 0.1.1 | `MIT` | [repo](https://github.com/robertbastian/core_maths) |
| `cosmic-text` | 0.19.0 | `MIT OR Apache-2.0` | [repo](https://github.com/pop-os/cosmic-text) |
| `cpufeatures` | 0.3.1 | `MIT OR Apache-2.0` | [repo](https://github.com/RustCrypto/utils) |
| `crc32fast` | 1.5.6 | `MIT OR Apache-2.0` | [repo](https://github.com/srijs/rust-crc32fast) |
| `crossbeam-deque` | 0.8.8 | `MIT OR Apache-2.0` | [repo](https://github.com/crossbeam-rs/crossbeam) |
| `crossbeam-epoch` | 0.9.21 | `MIT OR Apache-2.0` | [repo](https://github.com/crossbeam-rs/crossbeam) |
| `crossbeam-utils` | 0.8.23 | `MIT OR Apache-2.0` | [repo](https://github.com/crossbeam-rs/crossbeam) |
| `crypto-common` | 0.2.2 | `MIT OR Apache-2.0` | [repo](https://github.com/RustCrypto/traits) |
| `data-url` | 0.3.2 | `MIT OR Apache-2.0` | [repo](https://github.com/servo/rust-url) |
| `derive_more` | 2.1.1 | `MIT` | [repo](https://github.com/JelteF/derive_more) |
| `derive_more-impl` | 2.1.1 | `MIT` | [repo](https://github.com/JelteF/derive_more) |
| `derive_refineable` | 0.1.0 | `Apache-2.0` | [crates.io](https://crates.io/crates/derive_refineable) |
| `digest` | 0.11.3 | `MIT OR Apache-2.0` | [repo](https://github.com/RustCrypto/traits) |
| `displaydoc` | 0.2.7 | `MIT OR Apache-2.0` | [repo](https://github.com/yaahc/displaydoc) |
| `document-features` | 0.2.12 | `MIT OR Apache-2.0` | [repo](https://github.com/slint-ui/document-features) |
| `dunce` | 1.0.5 | `CC0-1.0 OR MIT-0 OR Apache-2.0` | [repo](https://gitlab.com/kornelski/dunce) |
| `dyn-clone` | 1.0.20 | `MIT OR Apache-2.0` | [repo](https://github.com/dtolnay/dyn-clone) |
| `either` | 1.19.0 | `MIT OR Apache-2.0` | [repo](https://github.com/rayon-rs/either) |
| `emojis` | 0.9.1 | `(MIT OR Apache-2.0) AND Unicode-3.0` | [repo](https://github.com/rossmacarthur/emojis) |
| `enumn` | 0.1.14 | `MIT OR Apache-2.0` | [repo](https://github.com/dtolnay/enumn) |
| `env_filter` | 2.1.0 | `MIT OR Apache-2.0` | [repo](https://github.com/rust-cli/env_logger) |
| `env_logger` | 0.11.12 | `MIT OR Apache-2.0` | [repo](https://github.com/rust-cli/env_logger) |
| `equivalent` | 1.0.3 | `Apache-2.0 OR MIT` | [repo](https://github.com/indexmap-rs/equivalent) |
| `etagere` | 0.2.15 | `MIT OR Apache-2.0` | [repo](https://github.com/nical/etagere) |
| `euclid` | 0.22.14 | `MIT OR Apache-2.0` | [repo](https://github.com/servo/euclid) |
| `event-listener` | 5.4.2 | `Apache-2.0 OR MIT` | [repo](https://github.com/smol-rs/event-listener) |
| `event-listener-strategy` | 0.5.4 | `Apache-2.0 OR MIT` | [repo](https://github.com/smol-rs/event-listener-strategy) |
| `exr` | 1.74.3 | `BSD-3-Clause` | [repo](https://github.com/johannesvollmer/exrs) |
| `fastrand` | 2.5.0 | `Apache-2.0 OR MIT` | [repo](https://github.com/smol-rs/fastrand) |
| `fax` | 0.2.7 | `MIT` | [repo](https://github.com/pdf-rs/fax) |
| `fdeflate` | 0.3.7 | `MIT OR Apache-2.0` | [repo](https://github.com/image-rs/fdeflate) |
| `filetime` | 0.2.30 | `MIT OR Apache-2.0` | [repo](https://github.com/alexcrichton/filetime) |
| `flatbuffers` | 25.12.19 | `Apache-2.0` | [repo](https://github.com/google/flatbuffers) |
| `flate2` | 1.1.11 | `MIT OR Apache-2.0` | [repo](https://github.com/rust-lang/flate2-rs) |
| `float-cmp` | 0.9.0 | `MIT` | [repo](https://github.com/mikedilger/float-cmp) |
| `float_next_after` | 1.0.0 | `MIT` | [repo](https://gitlab.com/bronsonbdevost/next_afterf) |
| `flume` | 0.12.0 | `Apache-2.0 OR MIT` | [repo](https://github.com/zesterer/flume) |
| `foldhash` | 0.2.0 | `Zlib` | [repo](https://github.com/orlp/foldhash) |
| `font-types` | 0.11.3 | `MIT OR Apache-2.0` | [repo](https://github.com/googlefonts/fontations) |
| `font-types` | 0.12.7 | `MIT OR Apache-2.0` | [repo](https://github.com/googlefonts/fontations) |
| `fontdb` | 0.23.0 | `MIT` | [repo](https://github.com/RazrFalcon/fontdb) |
| `fontdb` | 0.24.0 | `MIT` | [repo](https://github.com/RazrFalcon/fontdb) |
| `form_urlencoded` | 1.2.3 | `MIT OR Apache-2.0` | [repo](https://github.com/servo/rust-url) |
| `futures` | 0.3.34 | `MIT OR Apache-2.0` | [repo](https://github.com/rust-lang/futures-rs) |
| `futures-channel` | 0.3.34 | `MIT OR Apache-2.0` | [repo](https://github.com/rust-lang/futures-rs) |
| `futures-core` | 0.3.34 | `MIT OR Apache-2.0` | [repo](https://github.com/rust-lang/futures-rs) |
| `futures-executor` | 0.3.34 | `MIT OR Apache-2.0` | [repo](https://github.com/rust-lang/futures-rs) |
| `futures-io` | 0.3.34 | `MIT OR Apache-2.0` | [repo](https://github.com/rust-lang/futures-rs) |
| `futures-macro` | 0.3.34 | `MIT OR Apache-2.0` | [repo](https://github.com/rust-lang/futures-rs) |
| `futures-sink` | 0.3.34 | `MIT OR Apache-2.0` | [repo](https://github.com/rust-lang/futures-rs) |
| `futures-task` | 0.3.34 | `MIT OR Apache-2.0` | [repo](https://github.com/rust-lang/futures-rs) |
| `futures-util` | 0.3.34 | `MIT OR Apache-2.0` | [repo](https://github.com/rust-lang/futures-rs) |
| `getrandom` | 0.3.4 | `MIT OR Apache-2.0` | [repo](https://github.com/rust-random/getrandom) |
| `getrandom` | 0.4.3 | `MIT OR Apache-2.0` | [repo](https://github.com/rust-random/getrandom) |
| `gif` | 0.14.2 | `MIT OR Apache-2.0` | [repo](https://github.com/image-rs/image-gif) |
| `gpu-allocator` | 0.28.0 | `MIT OR Apache-2.0` | [repo](https://github.com/Traverse-Research/gpu-allocator) |
| `gpui` | 0.2.2 | `Apache-2.0` | [repo](https://github.com/zed-industries/zed) |
| `gpui_d3d11` | 0.1.0 | `Apache-2.0` | [crates.io](https://crates.io/crates/gpui_d3d11) |
| `gpui_macros` | 0.1.0 | `Apache-2.0` | [crates.io](https://crates.io/crates/gpui_macros) |
| `gpui_platform` | 0.1.0 | `Apache-2.0` | [crates.io](https://crates.io/crates/gpui_platform) |
| `gpui_shared_string` | 0.1.0 | `Apache-2.0` | [crates.io](https://crates.io/crates/gpui_shared_string) |
| `gpui_util` | 0.1.0 | `Apache-2.0` | [crates.io](https://crates.io/crates/gpui_util) |
| `gpui_windows` | 0.1.0 | `Apache-2.0` | [crates.io](https://crates.io/crates/gpui_windows) |
| `half` | 2.7.1 | `MIT OR Apache-2.0` | [repo](https://github.com/VoidStarKat/half-rs) |
| `harfrust` | 0.12.0 | `MIT` | [repo](https://github.com/harfbuzz/harfrust) |
| `harfrust` | 0.15.0 | `MIT` | [repo](https://github.com/harfbuzz/harfrust) |
| `harfrust` | 0.5.2 | `MIT` | [repo](https://github.com/harfbuzz/harfrust) |
| `hash32` | 0.3.1 | `MIT OR Apache-2.0` | [repo](https://github.com/japaric/hash32) |
| `hashbrown` | 0.16.1 | `MIT OR Apache-2.0` | [repo](https://github.com/rust-lang/hashbrown) |
| `hashbrown` | 0.17.2 | `MIT OR Apache-2.0` | [repo](https://github.com/rust-lang/hashbrown) |
| `heapless` | 0.9.4 | `MIT OR Apache-2.0` | [repo](https://github.com/rust-embedded/heapless) |
| `heck` | 0.5.0 | `MIT OR Apache-2.0` | [repo](https://github.com/withoutboats/heck) |
| `http` | 1.6.0 | `MIT OR Apache-2.0` | [repo](https://github.com/hyperium/http) |
| `http-body` | 1.1.0 | `MIT` | [repo](https://github.com/hyperium/http-body) |
| `http-body-util` | 0.1.5 | `MIT` | [repo](https://github.com/hyperium/http-body) |
| `http_client` | 0.1.0 | `Apache-2.0` | [crates.io](https://crates.io/crates/http_client) |
| `httparse` | 1.10.1 | `MIT OR Apache-2.0` | [repo](https://github.com/seanmonstar/httparse) |
| `hybrid-array` | 0.4.15 | `MIT OR Apache-2.0` | [repo](https://github.com/RustCrypto/hybrid-array) |
| `hyper` | 1.13.0 | `MIT` | [repo](https://github.com/hyperium/hyper) |
| `hyper-rustls` | 0.27.10 | `Apache-2.0 OR ISC OR MIT` | [repo](https://github.com/rustls/hyper-rustls) |
| `hyper-util` | 0.1.21 | `MIT` | [repo](https://github.com/hyperium/hyper-util) |
| `i_float` | 5.0.0 | `MIT` | [repo](https://github.com/iShape-Rust/iFloat) |
| `i_key_sort` | 0.12.0 | `MIT` | [repo](https://github.com/iShape-Rust/iKeySort) |
| `i_overlay` | 9.2.1 | `MIT OR Apache-2.0` | [repo](https://github.com/iShape-Rust/iOverlay) |
| `i_shape` | 5.0.0 | `MIT` | [repo](https://github.com/iShape-Rust/i_shape) |
| `i_tree` | 0.20.0 | `MIT` | [repo](https://github.com/iShape-Rust/iTree) |
| `icu_collections` | 2.4.0 | `Unicode-3.0` | [repo](https://github.com/unicode-org/icu4x) |
| `icu_locale_core` | 2.4.0 | `Unicode-3.0` | [repo](https://github.com/unicode-org/icu4x) |
| `icu_locale_fallback` | 2.4.0 | `Unicode-3.0` | [repo](https://github.com/unicode-org/icu4x) |
| `icu_locale_fallback_data` | 2.4.0 | `Unicode-3.0` | [repo](https://github.com/unicode-org/icu4x) |
| `icu_normalizer` | 2.4.0 | `Unicode-3.0` | [repo](https://github.com/unicode-org/icu4x) |
| `icu_normalizer_data` | 2.4.0 | `Unicode-3.0` | [repo](https://github.com/unicode-org/icu4x) |
| `icu_properties` | 2.4.0 | `Unicode-3.0` | [repo](https://github.com/unicode-org/icu4x) |
| `icu_properties_data` | 2.4.0 | `Unicode-3.0` | [repo](https://github.com/unicode-org/icu4x) |
| `icu_provider` | 2.4.0 | `Unicode-3.0` | [repo](https://github.com/unicode-org/icu4x) |
| `icu_segmenter` | 2.4.0 | `Unicode-3.0` | [repo](https://github.com/unicode-org/icu4x) |
| `icu_segmenter_data` | 2.4.0 | `Unicode-3.0` | [repo](https://github.com/unicode-org/icu4x) |
| `idna` | 1.1.0 | `MIT OR Apache-2.0` | [repo](https://github.com/servo/rust-url/) |
| `idna_adapter` | 1.2.2 | `Apache-2.0 OR MIT` | [repo](https://github.com/hsivonen/idna_adapter) |
| `image` | 0.25.10 | `MIT OR Apache-2.0` | [repo](https://github.com/image-rs/image) |
| `image-webp` | 0.2.5 | `MIT OR Apache-2.0` | [repo](https://github.com/image-rs/image-webp) |
| `imagesize` | 0.15.0 | `MIT` | [repo](https://github.com/Roughsketch/imagesize) |
| `indexmap` | 2.14.2 | `Apache-2.0 OR MIT` | [repo](https://github.com/indexmap-rs/indexmap) |
| `inventory` | 0.3.25 | `MIT OR Apache-2.0` | [repo](https://github.com/dtolnay/inventory) |
| `ipnet` | 2.12.3 | `MIT OR Apache-2.0` | [repo](https://github.com/krisprice/ipnet) |
| `is_terminal_polyfill` | 1.70.2 | `MIT OR Apache-2.0` | [repo](https://github.com/polyfill-rs/is_terminal_polyfill) |
| `itertools` | 0.14.0 | `MIT OR Apache-2.0` | [repo](https://github.com/rust-itertools/itertools) |
| `itoa` | 1.0.19 | `MIT OR Apache-2.0` | [repo](https://github.com/dtolnay/itoa) |
| `jiff` | 0.2.46 | `Unlicense OR MIT` | [repo](https://github.com/BurntSushi/jiff) |
| `jiff` | 1.1.0 | `Unlicense OR MIT` | [repo](https://github.com/BurntSushi/jiff) |
| `jiff-core` | 0.1.8 | `Unlicense OR MIT` | [repo](https://github.com/BurntSushi/jiff) |
| `jiff-core` | 1.1.0 | `Unlicense OR MIT` | [repo](https://github.com/BurntSushi/jiff) |
| `jiff-tzdb` | 0.1.10 | `Unlicense OR MIT` | [repo](https://github.com/BurntSushi/jiff) |
| `jiff-tzdb-platform` | 0.1.3 | `Unlicense OR MIT` | [repo](https://github.com/BurntSushi/jiff) |
| `kurbo` | 0.13.1 | `Apache-2.0 OR MIT` | [repo](https://github.com/linebender/kurbo) |
| `lebe` | 0.5.3 | `BSD-3-Clause` | [repo](https://github.com/johannesvollmer/lebe) |
| `libc` | 0.2.191 | `MIT OR Apache-2.0` | [repo](https://github.com/rust-lang/libc) |
| `libloading` | 0.8.9 | `ISC` | [repo](https://github.com/nagisa/rust_libloading/) |
| `libm` | 0.2.16 | `MIT` | [repo](https://github.com/rust-lang/compiler-builtins) |
| `linebender_resource_handle` | 0.1.1 | `Apache-2.0 OR MIT` | [repo](https://github.com/linebender/raw_resource_handle) |
| `linesweeper` | 0.5.0 | `MIT OR Apache-2.0` | [repo](https://github.com/jneem/linesweeper) |
| `litemap` | 0.8.3 | `Unicode-3.0` | [repo](https://github.com/unicode-org/icu4x) |
| `litrs` | 1.1.0 | `MIT OR Apache-2.0` | [repo](https://github.com/LukasKalbertodt/litrs) |
| `lock_api` | 0.4.14 | `MIT OR Apache-2.0` | [repo](https://github.com/Amanieu/parking_lot) |
| `log` | 0.4.35 | `MIT OR Apache-2.0` | [repo](https://github.com/rust-lang/log) |
| `lyon_geom` | 1.0.20 | `MIT OR Apache-2.0` | [repo](https://github.com/nical/lyon) |
| `lyon_path` | 1.0.19 | `MIT OR Apache-2.0` | [repo](https://github.com/nical/lyon) |
| `lyon_tessellation` | 1.0.23 | `MIT OR Apache-2.0` | [repo](https://github.com/nical/lyon) |
| `macro_rules_attribute` | 0.2.3 | `Apache-2.0 OR MIT OR Zlib` | [repo](https://github.com/danielhenrymantilla/macro_rules_attribute-rs) |
| `macro_rules_attribute-proc_macro` | 0.2.3 | `Apache-2.0 OR MIT OR Zlib` | [repo](https://github.com/danielhenrymantilla/macro_rules_attribute-rs) |
| `memchr` | 2.8.4 | `Unlicense OR MIT` | [repo](https://github.com/BurntSushi/memchr) |
| `memmap2` | 0.9.12 | `MIT OR Apache-2.0` | [repo](https://github.com/RazrFalcon/memmap2-rs) |
| `miniz_oxide` | 0.8.9 | `MIT OR Zlib OR Apache-2.0` | [repo](https://github.com/Frommi/miniz_oxide/tree/master/miniz_oxide) |
| `miniz_oxide` | 0.9.1 | `MIT OR Zlib OR Apache-2.0` | [repo](https://github.com/Frommi/miniz_oxide/tree/master/miniz_oxide) |
| `mio` | 1.2.5 | `MIT` | [repo](https://github.com/tokio-rs/mio) |
| `moxcms` | 0.8.1 | `BSD-3-Clause OR Apache-2.0` | [repo](https://github.com/awxkee/moxcms.git) |
| `multiversion` | 0.8.1 | `MIT OR Apache-2.0` | [repo](https://github.com/calebzulawski/multiversion) |
| `multiversion-macros` | 0.8.1 | `MIT OR Apache-2.0` | [repo](https://github.com/calebzulawski/multiversion) |
| `naga` | 30.0.0 | `MIT OR Apache-2.0` | [repo](https://github.com/gfx-rs/wgpu) |
| `naga-types` | 30.0.0 | `MIT OR Apache-2.0` | [repo](https://github.com/gfx-rs/wgpu) |
| `num-traits` | 0.2.19 | `MIT OR Apache-2.0` | [repo](https://github.com/rust-num/num-traits) |
| `num_cpus` | 1.17.0 | `MIT OR Apache-2.0` | [repo](https://github.com/seanmonstar/num_cpus) |
| `ocrs` | 0.14.0 | `MIT OR Apache-2.0` | [repo](https://github.com/robertknight/ocrs) |
| `once_cell` | 1.21.4 | `MIT OR Apache-2.0` | [repo](https://github.com/matklad/once_cell) |
| `once_cell_polyfill` | 1.70.2 | `MIT OR Apache-2.0` | [repo](https://github.com/polyfill-rs/once_cell_polyfill) |
| `ordered-float` | 5.5.1 | `MIT` | [repo](https://github.com/reem/rust-ordered-float) |
| `parking` | 2.2.1 | `Apache-2.0 OR MIT` | [repo](https://github.com/smol-rs/parking) |
| `parking_lot` | 0.12.5 | `MIT OR Apache-2.0` | [repo](https://github.com/Amanieu/parking_lot) |
| `parking_lot_core` | 0.9.12 | `MIT OR Apache-2.0` | [repo](https://github.com/Amanieu/parking_lot) |
| `pastey` | 0.2.3 | `MIT OR Apache-2.0` | [repo](https://github.com/as1100k/pastey) |
| `percent-encoding` | 2.3.2 | `MIT OR Apache-2.0` | [repo](https://github.com/servo/rust-url/) |
| `phf` | 0.13.1 | `MIT` | [repo](https://github.com/rust-phf/rust-phf) |
| `phf_shared` | 0.13.1 | `MIT` | [repo](https://github.com/rust-phf/rust-phf) |
| `pico-args` | 0.5.0 | `MIT` | [repo](https://github.com/RazrFalcon/pico-args) |
| `pin-project` | 1.2.0 | `Apache-2.0 OR MIT` | [repo](https://github.com/taiki-e/pin-project) |
| `pin-project-internal` | 1.2.0 | `Apache-2.0 OR MIT` | [repo](https://github.com/taiki-e/pin-project) |
| `pin-project-lite` | 0.2.19 | `Apache-2.0 OR MIT` | [repo](https://github.com/taiki-e/pin-project-lite) |
| `png` | 0.18.1 | `MIT OR Apache-2.0` | [repo](https://github.com/image-rs/image-png) |
| `pollster` | 0.4.0 | `Apache-2.0 OR MIT` | [repo](https://github.com/zesterer/pollster) |
| `polycool` | 0.4.0 | `MIT OR Apache-2.0` | [repo](https://github.com/linebender/kurbo) |
| `potential_utf` | 0.1.6 | `Unicode-3.0` | [repo](https://github.com/unicode-org/icu4x) |
| `ppv-lite86` | 0.2.21 | `MIT OR Apache-2.0` | [repo](https://github.com/cryptocorrosion/cryptocorrosion) |
| `presser` | 0.3.1 | `MIT OR Apache-2.0` | [repo](https://github.com/EmbarkStudios/presser) |
| `proc-macro2` | 1.0.107 | `MIT OR Apache-2.0` | [repo](https://github.com/dtolnay/proc-macro2) |
| `profiling` | 1.0.18 | `MIT OR Apache-2.0` | [repo](https://github.com/aclysma/profiling) |
| `profiling-procmacros` | 1.0.18 | `MIT OR Apache-2.0` | [repo](https://github.com/aclysma/profiling) |
| `pxfm` | 0.1.30 | `BSD-3-Clause OR Apache-2.0` | [repo](https://github.com/awxkee/pxfm) |
| `qoi` | 0.4.1 | `MIT OR Apache-2.0` | [repo](https://github.com/aldanor/qoi-rust) |
| `quick-error` | 2.0.1 | `MIT OR Apache-2.0` | [repo](http://github.com/tailhook/quick-error) |
| `quote` | 1.0.47 | `MIT OR Apache-2.0` | [repo](https://github.com/dtolnay/quote) |
| `rand` | 0.9.5 | `MIT OR Apache-2.0` | [repo](https://github.com/rust-random/rand) |
| `rand_chacha` | 0.9.0 | `MIT OR Apache-2.0` | [repo](https://github.com/rust-random/rand) |
| `rand_core` | 0.9.5 | `MIT OR Apache-2.0` | [repo](https://github.com/rust-random/rand) |
| `range-alloc` | 0.1.5 | `MIT OR Apache-2.0` | [repo](https://github.com/gfx-rs/range-alloc) |
| `rangemap` | 1.9.0 | `MIT OR Apache-2.0` | [repo](https://github.com/jeffparsons/rangemap) |
| `raw-window-handle` | 0.6.2 | `MIT OR Apache-2.0 OR Zlib` | [repo](https://github.com/rust-windowing/raw-window-handle) |
| `rayon` | 1.12.0 | `MIT OR Apache-2.0` | [repo](https://github.com/rayon-rs/rayon) |
| `rayon-core` | 1.13.0 | `MIT OR Apache-2.0` | [repo](https://github.com/rayon-rs/rayon) |
| `read-fonts` | 0.37.0 | `MIT OR Apache-2.0` | [repo](https://github.com/googlefonts/fontations) |
| `read-fonts` | 0.41.0 | `MIT OR Apache-2.0` | [repo](https://github.com/googlefonts/fontations) |
| `read-fonts` | 0.46.0 | `MIT OR Apache-2.0` | [repo](https://github.com/googlefonts/fontations) |
| `ref-cast` | 1.0.27 | `MIT OR Apache-2.0` | [repo](https://github.com/dtolnay/ref-cast) |
| `ref-cast-impl` | 1.0.27 | `MIT OR Apache-2.0` | [repo](https://github.com/dtolnay/ref-cast) |
| `refineable` | 0.1.0 | `Apache-2.0` | [crates.io](https://crates.io/crates/refineable) |
| `regex` | 1.13.2 | `MIT OR Apache-2.0` | [repo](https://github.com/rust-lang/regex) |
| `regex-automata` | 0.4.19 | `MIT OR Apache-2.0` | [repo](https://github.com/rust-lang/regex) |
| `regex-syntax` | 0.8.12 | `MIT OR Apache-2.0` | [repo](https://github.com/rust-lang/regex) |
| `renderdoc-sys` | 1.1.0 | `MIT OR Apache-2.0` | [repo](https://github.com/ebkalderon/renderdoc-rs) |
| `reqwest` | 0.13.5 | `MIT OR Apache-2.0` | [repo](https://github.com/seanmonstar/reqwest) |
| `resvg` | 0.49.0 | `Apache-2.0 OR MIT` | [repo](https://github.com/linebender/resvg) |
| `resvg` | 0.50.0 | `Apache-2.0 OR MIT` | [repo](https://github.com/linebender/resvg) |
| `rgb` | 0.8.53 | `MIT` | [repo](https://github.com/kornelski/rust-rgb) |
| `roxmltree` | 0.21.2 | `MIT OR Apache-2.0` | [repo](https://github.com/RazrFalcon/roxmltree) |
| `rstar` | 0.14.0 | `MIT OR Apache-2.0` | [repo](https://github.com/georust/rstar) |
| `rten` | 0.28.0 | `MIT OR Apache-2.0` | [repo](https://github.com/robertknight/rten) |
| `rten-base` | 0.28.0 | `MIT OR Apache-2.0` | [repo](https://github.com/robertknight/rten) |
| `rten-gemm` | 0.28.0 | `MIT OR Apache-2.0` | [repo](https://github.com/robertknight/rten) |
| `rten-imageproc` | 0.28.0 | `MIT OR Apache-2.0` | [repo](https://github.com/robertknight/rten) |
| `rten-model-file` | 0.28.0 | `MIT OR Apache-2.0` | [repo](https://github.com/robertknight/rten) |
| `rten-onnx` | 0.28.0 | `MIT OR Apache-2.0` | [repo](https://github.com/robertknight/rten) |
| `rten-parallel` | 0.28.0 | `MIT OR Apache-2.0` | [repo](https://github.com/robertknight/rten) |
| `rten-sequence` | 0.28.0 | `MIT OR Apache-2.0` | [repo](https://github.com/robertknight/rten) |
| `rten-shape-inference` | 0.28.0 | `MIT OR Apache-2.0` | [repo](https://github.com/robertknight/rten) |
| `rten-simd` | 0.28.0 | `MIT OR Apache-2.0` | [repo](https://github.com/robertknight/rten) |
| `rten-tensor` | 0.28.0 | `MIT OR Apache-2.0` | [repo](https://github.com/robertknight/rten) |
| `rten-vecmath` | 0.28.0 | `MIT OR Apache-2.0` | [repo](https://github.com/robertknight/rten) |
| `rustc-demangle` | 0.1.28 | `MIT OR Apache-2.0` | [repo](https://github.com/rust-lang/rustc-demangle) |
| `rustc-hash` | 1.1.0 | `Apache-2.0 OR MIT` | [repo](https://github.com/rust-lang-nursery/rustc-hash) |
| `rustc-hash` | 2.1.4 | `Apache-2.0 OR MIT` | [repo](https://github.com/rust-lang/rustc-hash) |
| `rustls` | 0.23.48 | `Apache-2.0 OR ISC OR MIT` | [repo](https://github.com/rustls/rustls) |
| `rustls-pki-types` | 1.16.0 | `MIT OR Apache-2.0` | [repo](https://github.com/rustls/pki-types) |
| `rustls-platform-verifier` | 0.7.1 | `MIT OR Apache-2.0` | [repo](https://github.com/rustls/rustls-platform-verifier) |
| `rustls-webpki` | 0.103.17 | `ISC` | [repo](https://github.com/rustls/webpki) |
| `ryu` | 1.0.23 | `Apache-2.0 OR BSL-1.0` | [repo](https://github.com/dtolnay/ryu) |
| `scheduler` | 0.1.0 | `Apache-2.0` | [crates.io](https://crates.io/crates/scheduler) |
| `schemars` | 1.2.3 | `MIT` | [repo](https://github.com/GREsau/schemars) |
| `schemars_derive` | 1.2.3 | `MIT` | [repo](https://github.com/GREsau/schemars) |
| `scopeguard` | 1.2.0 | `MIT OR Apache-2.0` | [repo](https://github.com/bluss/scopeguard) |
| `seahash` | 4.1.0 | `MIT` | [repo](https://gitlab.redox-os.org/redox-os/seahash) |
| `self-replace` | 1.5.1 | `Apache-2.0` | [repo](https://github.com/mitsuhiko/self-replace) |
| `self_cell` | 1.3.0 | `Apache-2.0 OR GPL-2.0-only` | [repo](https://github.com/Voultapher/self_cell) |
| `semver` | 1.0.28 | `MIT OR Apache-2.0` | [repo](https://github.com/dtolnay/semver) |
| `serde` | 1.0.229 | `MIT OR Apache-2.0` | [repo](https://github.com/serde-rs/serde) |
| `serde_core` | 1.0.229 | `MIT OR Apache-2.0` | [repo](https://github.com/serde-rs/serde) |
| `serde_derive` | 1.0.229 | `MIT OR Apache-2.0` | [repo](https://github.com/serde-rs/serde) |
| `serde_derive_internals` | 0.30.0 | `MIT OR Apache-2.0` | [repo](https://github.com/serde-rs/serde) |
| `serde_json` | 1.0.154 | `MIT OR Apache-2.0` | [repo](https://github.com/serde-rs/json) |
| `serde_urlencoded` | 0.7.1 | `MIT OR Apache-2.0` | [repo](https://github.com/nox/serde_urlencoded) |
| `sha1_smol` | 1.0.1 | `BSD-3-Clause` | [repo](https://github.com/mitsuhiko/sha1-smol) |
| `sha2` | 0.11.3 | `MIT OR Apache-2.0` | [repo](https://github.com/RustCrypto/hashes) |
| `simd-adler32` | 0.3.10 | `MIT` | [repo](https://github.com/mcountryman/simd-adler32) |
| `simplecss` | 0.2.2 | `Apache-2.0 OR MIT` | [repo](https://github.com/linebender/simplecss) |
| `siphasher` | 1.0.4 | `MIT OR Apache-2.0` | [repo](https://github.com/jedisct1/rust-siphash) |
| `skrifa` | 0.40.0 | `MIT OR Apache-2.0` | [repo](https://github.com/googlefonts/fontations) |
| `skrifa` | 0.44.0 | `MIT OR Apache-2.0` | [repo](https://github.com/googlefonts/fontations) |
| `skrifa` | 0.49.0 | `MIT OR Apache-2.0` | [repo](https://github.com/googlefonts/fontations) |
| `slab` | 0.4.12 | `MIT` | [repo](https://github.com/tokio-rs/slab) |
| `slotmap` | 1.1.1 | `Zlib` | [repo](https://github.com/orlp/slotmap) |
| `smallvec` | 1.16.6 | `MIT OR Apache-2.0` | [repo](https://github.com/smallvec/smallvec) |
| `smol_str` | 0.3.7 | `MIT OR Apache-2.0` | [repo](https://github.com/rust-lang/rust-analyzer/tree/master/lib/smol_str) |
| `socket2` | 0.6.5 | `MIT OR Apache-2.0` | [repo](https://github.com/rust-lang/socket2) |
| `spin` | 0.10.1 | `MIT` | [repo](https://github.com/mvdnes/spin-rs.git) |
| `spin` | 0.9.9 | `MIT` | [repo](https://github.com/mvdnes/spin-rs.git) |
| `spirv` | 0.4.0+sdk-1.4.341.0 | `Apache-2.0` | [repo](https://github.com/gfx-rs/rspirv) |
| `stable_deref_trait` | 1.2.1 | `MIT OR Apache-2.0` | [repo](https://github.com/storyyeller/stable_deref_trait) |
| `static_assertions` | 1.1.0 | `MIT OR Apache-2.0` | [repo](https://github.com/nvzqz/static-assertions-rs) |
| `strict-num` | 0.1.1 | `MIT` | [repo](https://github.com/RazrFalcon/strict-num) |
| `strum` | 0.28.0 | `MIT` | [repo](https://github.com/Peternator7/strum) |
| `strum_macros` | 0.28.0 | `MIT` | [repo](https://github.com/Peternator7/strum) |
| `subtle` | 2.6.1 | `BSD-3-Clause` | [repo](https://github.com/dalek-cryptography/subtle) |
| `sum_tree` | 0.1.0 | `Apache-2.0` | [crates.io](https://crates.io/crates/sum_tree) |
| `svg_fmt` | 0.4.5 | `MIT OR Apache-2.0` | [repo](https://github.com/nical/rust_debug) |
| `svgtypes` | 0.16.2 | `Apache-2.0 OR MIT` | [repo](https://github.com/linebender/svgtypes) |
| `swash` | 0.2.10 | `Apache-2.0 OR MIT` | [repo](https://github.com/dfrg/swash) |
| `syn` | 2.0.119 | `MIT OR Apache-2.0` | [repo](https://github.com/dtolnay/syn) |
| `syn` | 3.0.10 | `MIT OR Apache-2.0` | [repo](https://github.com/dtolnay/syn) |
| `sync_wrapper` | 1.0.3 | `Apache-2.0` | [repo](https://github.com/Actyx/sync_wrapper) |
| `synstructure` | 0.14.0 | `MIT` | [repo](https://github.com/mystor/synstructure) |
| `sys-locale` | 0.3.2 | `MIT OR Apache-2.0` | [repo](https://github.com/1Password/sys-locale) |
| `taffy` | 0.16.1 | `MIT` | [repo](https://github.com/DioxusLabs/taffy) |
| `tar` | 0.4.46 | `MIT OR Apache-2.0` | [repo](https://github.com/composefs/tar-rs) |
| `target-features` | 0.1.6 | `MIT OR Apache-2.0` | [repo](https://github.com/calebzulawski/target-features) |
| `tempfile` | 3.27.0 | `MIT OR Apache-2.0` | [repo](https://github.com/Stebalien/tempfile) |
| `thiserror` | 2.0.21 | `MIT OR Apache-2.0` | [repo](https://github.com/dtolnay/thiserror) |
| `thiserror-impl` | 2.0.21 | `MIT OR Apache-2.0` | [repo](https://github.com/dtolnay/thiserror) |
| `tiff` | 0.11.3 | `MIT` | [repo](https://github.com/image-rs/image-tiff) |
| `tiny-skia` | 0.12.0 | `BSD-3-Clause` | [repo](https://github.com/linebender/tiny-skia) |
| `tiny-skia-path` | 0.12.0 | `BSD-3-Clause` | [repo](https://github.com/linebender/tiny-skia/tree/master/path) |
| `tinystr` | 0.8.5 | `Unicode-3.0` | [repo](https://github.com/unicode-org/icu4x) |
| `tinyvec` | 1.13.3 | `Zlib OR Apache-2.0 OR MIT` | [repo](https://github.com/Lokathor/tinyvec) |
| `tokio` | 1.54.1 | `MIT` | [repo](https://github.com/tokio-rs/tokio) |
| `tokio-rustls` | 0.26.6 | `MIT OR Apache-2.0` | [repo](https://github.com/rustls/tokio-rustls) |
| `tower` | 0.5.3 | `MIT` | [repo](https://github.com/tower-rs/tower) |
| `tower-http` | 0.6.11 | `MIT` | [repo](https://github.com/tower-rs/tower-http) |
| `tower-layer` | 0.3.3 | `MIT` | [repo](https://github.com/tower-rs/tower) |
| `tower-service` | 0.3.3 | `MIT` | [repo](https://github.com/tower-rs/tower) |
| `tracing` | 0.1.44 | `MIT` | [repo](https://github.com/tokio-rs/tracing) |
| `tracing-core` | 0.1.36 | `MIT` | [repo](https://github.com/tokio-rs/tracing) |
| `try-lock` | 0.2.5 | `MIT` | [repo](https://github.com/seanmonstar/try-lock) |
| `ttf-parser` | 0.25.1 | `MIT OR Apache-2.0` | [repo](https://github.com/harfbuzz/ttf-parser) |
| `typed-path` | 0.13.0 | `MIT OR Apache-2.0` | [repo](https://github.com/chipsenkbeil/typed-path) |
| `typeid` | 1.0.3 | `MIT OR Apache-2.0` | [repo](https://github.com/dtolnay/typeid) |
| `typenum` | 1.20.1 | `MIT OR Apache-2.0` | [repo](https://github.com/paholg/typenum) |
| `unicode-bidi` | 0.3.18 | `MIT OR Apache-2.0` | [repo](https://github.com/servo/unicode-bidi) |
| `unicode-ident` | 1.0.27 | `(MIT OR Apache-2.0) AND Unicode-3.0` | [repo](https://github.com/dtolnay/unicode-ident) |
| `unicode-linebreak` | 0.1.5 | `Apache-2.0` | [repo](https://github.com/axelf4/unicode-linebreak) |
| `unicode-script` | 0.5.9 | `MIT OR Apache-2.0` | [repo](https://github.com/unicode-rs/unicode-script) |
| `unicode-segmentation` | 1.13.3 | `MIT OR Apache-2.0` | [repo](https://github.com/unicode-rs/unicode-segmentation) |
| `unicode-vo` | 0.1.0 | `MIT OR Apache-2.0` | [repo](https://github.com/RazrFalcon/unicode-vo) |
| `unicode-width` | 0.2.3 | `MIT OR Apache-2.0` | [repo](https://github.com/unicode-rs/unicode-width) |
| `untrusted` | 0.9.0 | `ISC` | [repo](https://github.com/briansmith/untrusted) |
| `url` | 2.5.9 | `MIT OR Apache-2.0` | [repo](https://github.com/servo/rust-url) |
| `usvg` | 0.49.0 | `Apache-2.0 OR MIT` | [repo](https://github.com/linebender/resvg) |
| `usvg` | 0.50.0 | `Apache-2.0 OR MIT` | [repo](https://github.com/linebender/resvg) |
| `utf8_iter` | 1.1.0 | `Apache-2.0 OR MIT` | [repo](https://github.com/hsivonen/utf8_iter) |
| `utf8parse` | 0.2.2 | `Apache-2.0 OR MIT` | [repo](https://github.com/alacritty/vte) |
| `utf_types` | 1.0.0 | `Apache-2.0 OR MIT` | [repo](https://github.com/hsivonen/utf_types) |
| `uuid` | 1.29.3 | `Apache-2.0 OR MIT` | [repo](https://github.com/uuid-rs/uuid) |
| `waker-fn` | 1.2.0 | `Apache-2.0 OR MIT` | [repo](https://github.com/smol-rs/waker-fn) |
| `want` | 0.3.2 | `MIT` | [repo](https://github.com/seanmonstar/want) |
| `web-time` | 1.1.0 | `MIT OR Apache-2.0` | [repo](https://github.com/daxpedda/web-time) |
| `weezl` | 0.1.12 | `MIT OR Apache-2.0` | [repo](https://github.com/image-rs/weezl) |
| `weezl` | 0.2.1 | `MIT OR Apache-2.0` | [repo](https://github.com/image-rs/weezl) |
| `wgpu` | 30.0.0 | `MIT OR Apache-2.0` | [repo](https://github.com/gfx-rs/wgpu) |
| `wgpu-core` | 30.0.0 | `MIT OR Apache-2.0` | [repo](https://github.com/gfx-rs/wgpu) |
| `wgpu-core-deps-windows` | 30.0.0 | `MIT OR Apache-2.0` | [repo](https://github.com/gfx-rs/wgpu) |
| `wgpu-hal` | 30.0.0 | `MIT OR Apache-2.0` | [repo](https://github.com/gfx-rs/wgpu) |
| `wgpu-naga-bridge` | 30.0.0 | `MIT OR Apache-2.0` | [repo](https://github.com/gfx-rs/wgpu) |
| `wgpu-sync` | 30.0.0 | `MIT OR Apache-2.0` | [repo](https://github.com/gfx-rs/wgpu) |
| `wgpu-types` | 30.0.0 | `MIT OR Apache-2.0` | [repo](https://github.com/gfx-rs/wgpu) |
| `which` | 8.0.7 | `MIT` | [repo](https://github.com/harryfei/which-rs.git) |
| `windows` | 0.62.2 | `MIT OR Apache-2.0` | [repo](https://github.com/microsoft/windows-rs) |
| `windows-collections` | 0.3.2 | `MIT OR Apache-2.0` | [repo](https://github.com/microsoft/windows-rs) |
| `windows-core` | 0.62.2 | `MIT OR Apache-2.0` | [repo](https://github.com/microsoft/windows-rs) |
| `windows-future` | 0.3.2 | `MIT OR Apache-2.0` | [repo](https://github.com/microsoft/windows-rs) |
| `windows-implement` | 0.60.2 | `MIT OR Apache-2.0` | [repo](https://github.com/microsoft/windows-rs) |
| `windows-interface` | 0.59.3 | `MIT OR Apache-2.0` | [repo](https://github.com/microsoft/windows-rs) |
| `windows-link` | 0.101.0 | `MIT OR Apache-2.0` | [repo](https://github.com/microsoft/windows-rs) |
| `windows-link` | 0.2.1 | `MIT OR Apache-2.0` | [repo](https://github.com/microsoft/windows-rs) |
| `windows-numerics` | 0.3.1 | `MIT OR Apache-2.0` | [repo](https://github.com/microsoft/windows-rs) |
| `windows-registry` | 0.6.1 | `MIT OR Apache-2.0` | [repo](https://github.com/microsoft/windows-rs) |
| `windows-result` | 0.4.1 | `MIT OR Apache-2.0` | [repo](https://github.com/microsoft/windows-rs) |
| `windows-strings` | 0.5.1 | `MIT OR Apache-2.0` | [repo](https://github.com/microsoft/windows-rs) |
| `windows-sys` | 0.101.0 | `MIT OR Apache-2.0` | [repo](https://github.com/microsoft/windows-rs) |
| `windows-sys` | 0.61.2 | `MIT OR Apache-2.0` | [repo](https://github.com/microsoft/windows-rs) |
| `windows-threading` | 0.2.1 | `MIT OR Apache-2.0` | [repo](https://github.com/microsoft/windows-rs) |
| `writeable` | 0.6.4 | `Unicode-3.0` | [repo](https://github.com/unicode-org/icu4x) |
| `xmlwriter` | 0.1.0 | `MIT` | [repo](https://github.com/RazrFalcon/xmlwriter) |
| `yazi` | 0.2.2 | `Apache-2.0 OR MIT` | [repo](https://github.com/dfrg/yazi) |
| `yoke` | 0.8.4 | `Unicode-3.0` | [repo](https://github.com/unicode-org/icu4x) |
| `yoke-derive` | 0.8.4 | `Unicode-3.0` | [repo](https://github.com/unicode-org/icu4x) |
| `zeno` | 0.3.3 | `Apache-2.0 OR MIT` | [repo](https://github.com/dfrg/zeno) |
| `zerocopy` | 0.8.66 | `BSD-2-Clause OR Apache-2.0 OR MIT` | [repo](https://github.com/google/zerocopy) |
| `zerocopy-derive` | 0.8.66 | `BSD-2-Clause OR Apache-2.0 OR MIT` | [repo](https://github.com/google/zerocopy) |
| `zerofrom` | 0.1.8 | `Unicode-3.0` | [repo](https://github.com/unicode-org/icu4x) |
| `zerofrom-derive` | 0.1.8 | `Unicode-3.0` | [repo](https://github.com/unicode-org/icu4x) |
| `zeroize` | 1.9.2 | `Apache-2.0 OR MIT` | [repo](https://github.com/RustCrypto/utils) |
| `zeroize_derive` | 1.5.0 | `Apache-2.0 OR MIT` | [repo](https://github.com/RustCrypto/utils) |
| `zerotrie` | 0.2.5 | `Unicode-3.0` | [repo](https://github.com/unicode-org/icu4x) |
| `zerovec` | 0.11.9 | `Unicode-3.0` | [repo](https://github.com/unicode-org/icu4x) |
| `zerovec-derive` | 0.11.7 | `Unicode-3.0` | [repo](https://github.com/unicode-org/icu4x) |
| `zip` | 9.9.0 | `MIT` | [repo](https://github.com/zip-rs/zip2) |
| `zlib-rs` | 0.6.9 | `Zlib` | [repo](https://github.com/trifectatechfoundation/zlib-rs) |
| `zmij` | 1.0.23 | `MIT` | [repo](https://github.com/dtolnay/zmij) |
| `zopfli` | 0.8.4 | `Apache-2.0` | [repo](https://github.com/zopfli-rs/zopfli) |
| `zune-core` | 0.5.4 | `MIT OR Apache-2.0 OR Zlib` | [repo](https://github.com/etemesi254/zune-image) |
| `zune-inflate` | 0.2.54 | `MIT OR Apache-2.0 OR Zlib` | [crates.io](https://crates.io/crates/zune-inflate) |
| `zune-jpeg` | 0.5.15 | `MIT OR Apache-2.0 OR Zlib` | [repo](https://github.com/etemesi254/zune-image/tree/dev/crates/zune-jpeg) |

## 3. Runtime downloads & optional add-ons

### OCR models

- **Built-in ONNX OCR models (`openthaiv2` & `ppocrv6`, Apache-2.0):** Executed purely in Rust via `rten`. Fetched at package time by `scripts/fetch-ocr-models.ps1` (not committed to Git) and bundled in the Windows release zip under `assets/models/ocr/`. Standalone CLI or dev builds without bundled assets download the same SHA256-verified files once into `models/ocr/` on first use.
  - **OpenThai 2.2 OCR Text** (`iapp/OpenThai2.2-OCR-Text-20261127`, Copyright iApp Technology, Apache-2.0) — includes `det.onnx` (unmodified `PP-OCRv6_tiny_det`), `rec.onnx` / `rec2.onnx` (fine-tunes of `PP-OCRv6_tiny_rec` with Thai classifier by iApp), `rec_dict.txt`, and upstream `NOTICE`.
  - **PP-OCRv6 Tiny** (`PaddlePaddle/PP-OCRv6_tiny_det_onnx` & `PP-OCRv6_tiny_rec_onnx`, Copyright PaddlePaddle Authors, Apache-2.0) — shares the byte-identical `det.onnx` with OpenThai 2.2 plus `rec.onnx` and `rec.yml`.
- **Legacy `ocrs` models (CC BY-SA 4.0):** The optional legacy `ocrs` engine (`ocrs` / `rten`, both MIT OR Apache-2.0) downloads two model files (`text-detection.rten`, `text-recognition.rten`)
from `https://ocrs-models.s3-accelerate.amazonaws.com/` on first use. These models are licensed **CC BY-SA 4.0**
(they were trained on the HierText dataset, CC BY-SA 4.0; see [robertknight/ocrs-models LICENSE.md](https://github.com/robertknight/ocrs-models/blob/main/LICENSE.md)).
**They are not bundled** in the repository or the release zip; they are downloaded by the app when OCR is used.
Suggested attribution if the models are ever redistributed: "Ocrs models (https://github.com/robertknight/ocrs-models), trained on the
HierText dataset by Google Research. Licensed under CC BY-SA 4.0."

### Built-in Python Add-ons & user-supplied AI models

- **PBRFusion4 built-in add-on (`built-in-plugins/pbrfusion4/`, Apache-2.0):** Ships Lotus-D inference and PBR map helpers adapted from [Night1099/COMFYUI-PBRFusion4](https://github.com/Night1099/COMFYUI-PBRFusion4) and [EnVision-Research/Lotus](https://github.com/EnVision-Research/Lotus). The Lotus pipeline is derived from Hugging Face Diffusers Stable Diffusion pipeline code (Apache-2.0). See `built-in-plugins/pbrfusion4/NOTICE`. **PBRFusion4 weights are not bundled** and are never auto-downloaded; users obtain `PBRFusion4.safetensors` from [NightRaven109/PBRFusion4](https://huggingface.co/NightRaven109/PBRFusion4) (Apache-2.0) and place it under `models/`.
- **User-supplied AI model weights** (e.g. `.safetensors`, `.ckpt`, `.pt`) are **not bundled** and **never auto-downloaded** by Duckx Canvas. Users obtain them manually from their upstream sources and place them under `models/`.
- **Optional Python packages** (declared by add-on `requirements.txt`, such as `torch`, `diffusers`, `safetensors`, `pillow`, `numpy`) are **not bundled** with the app and are installed into the user's local Python virtual environment only when triggered by the user.

## 4. Full license texts

- **Crates:** all full license texts for the crates in section 2 are in [`THIRD_PARTY_LICENSES.md`](THIRD_PARTY_LICENSES.md) (generated).
- **Fonts:** the SIL OFL 1.1 text is in `assets/fonts/Google_Sans/OFL.txt` and `assets/fonts/CaskaydiaMono/OFL.txt`.
- **Tabler Icons:** MIT, in `assets/icons/tabler/LICENSE` (fetched at build time).
- **Duckx Canvas itself:** Apache-2.0, in [`LICENSE`](LICENSE).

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
