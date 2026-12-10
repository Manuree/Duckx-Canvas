# Third-Party Notices

Duckx Canvas itself is licensed under the **Mozilla Public License 2.0** (MPL-2.0); see [`LICENSE`](LICENSE).
Duckx Canvas also uses the third-party works listed below. Each remains under its own license, and none of them is
relicensed by the MPL-2.0.

Release packages must include this file plus the full license texts referenced here. Adding these notice files to the
Windows zip (`duckx-canvas-windows-x64.zip`) is planned for **v0.5.4**; the current packaging script does not add them.

## Contents

1. [Assets](#1-assets) (icons, fonts, theme colors)
2. [Rust crates in the shipped Windows build](#2-rust-crates-in-the-shipped-windows-build)
3. [Runtime downloads (OCR models)](#3-runtime-downloads-ocr-models)
4. [Full license texts](#4-full-license-texts)
   - Catppuccin (MIT)
   - EUPL-1.2 (opendefocus)

## 1. Assets

| Work | License | Source | Shipped as | License text |
|------|---------|--------|------------|--------------|
| Tabler Icons `3.52.0` | MIT | [tabler/tabler-icons](https://github.com/tabler/tabler-icons) | Fetched at build time (`scripts/fetch-icons.ps1`, not committed); copied into the release zip as files under `assets/icons/tabler/` and loaded from disk at runtime | `assets/icons/tabler/LICENSE` (fetched) |
| CaskaydiaMono Nerd Font Mono | SIL OFL 1.1 | [ryanoasis/nerd-fonts](https://github.com/ryanoasis/nerd-fonts) v3.4.0 (patched [Cascadia Code](https://github.com/microsoft/cascadia-code)) | Bundled monospace font (`assets/fonts/CaskaydiaMono/*.ttf`, code blocks & ASCII Artboard) | `assets/fonts/CaskaydiaMono/OFL.txt` |
| Google Sans | SIL OFL 1.1 | [googlefonts/googlesans](https://github.com/googlefonts/googlesans) (Google Fonts) | Bundled UI font (`assets/fonts/Google_Sans/*.ttf`, includes Thai glyphs) | `assets/fonts/Google_Sans/OFL.txt` |
| Catppuccin Mocha palette | MIT | [catppuccin/catppuccin](https://github.com/catppuccin/catppuccin) | Theme preset colors | MIT notice below |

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
`zed-industries/zed` at the pinned revision; all of them are Apache-2.0. It contains **394 third-party crate versions**.
The Duckx workspace crates are not listed: they are Duckx Canvas itself (MPL-2.0).

Configuration: [`about.toml`](about.toml), template: [`about.hbs`](about.hbs). Full license texts: [`THIRD_PARTY_LICENSES.md`](THIRD_PARTY_LICENSES.md).

### Notes on specific crates

- **`opendefocus` 0.3.4, `bokeh-creator` 0.2.1, `circle-of-confusion` 0.3.1** (Depth of Field node) are **EUPL-1.2**.
  EUPL-1.2 is a copyleft license. See [section 4](#eupl-12--opendefocus) and the full text there.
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
| `bit-set` | 0.10.0 | `Apache-2.0 OR MIT` | [repo](https://github.com/contain-rs/bit-set) |
| `bit-vec` | 0.9.1 | `Apache-2.0 OR MIT` | [repo](https://github.com/contain-rs/bit-vec) |
| `bit_field` | 0.10.4 | `MIT OR Apache-2.0` | [repo](https://github.com/phil-opp/rust-bit-field) |
| `bitflags` | 2.13.2 | `MIT OR Apache-2.0` | [repo](https://github.com/bitflags/bitflags) |
| `block-buffer` | 0.12.1 | `MIT OR Apache-2.0` | [repo](https://github.com/RustCrypto/utils) |
| `bokeh-creator` | 0.2.1 | `EUPL-1.2` | [repo](https://github.com/opendefocus/opendefocus) |
| `bumpalo` | 3.20.4 | `MIT OR Apache-2.0` | [repo](https://github.com/fitzgen/bumpalo) |
| `bytemuck` | 1.25.2 | `Zlib OR Apache-2.0 OR MIT` | [repo](https://github.com/Lokathor/bytemuck) |
| `bytemuck_derive` | 1.12.1 | `Zlib OR Apache-2.0 OR MIT` | [repo](https://github.com/Lokathor/bytemuck) |
| `byteorder` | 1.5.1 | `Unlicense OR MIT` | [repo](https://github.com/BurntSushi/byteorder) |
| `byteorder-lite` | 0.1.0 | `Unlicense OR MIT` | [repo](https://github.com/image-rs/byteorder-lite) |
| `bytes` | 1.12.2 | `MIT` | [repo](https://github.com/tokio-rs/bytes) |
| `cfg-if` | 1.0.5 | `MIT OR Apache-2.0` | [repo](https://github.com/rust-lang/cfg-if) |
| `chrono` | 0.4.45 | `MIT OR Apache-2.0` | [repo](https://github.com/chronotope/chrono) |
| `circle-of-confusion` | 0.3.1 | `EUPL-1.2` | [repo](https://github.com/opendefocus/opendefocus) |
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
| `glam` | 0.34.3 | `MIT OR Apache-2.0` | [repo](https://github.com/bitshifter/glam-rs) |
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
| `matrixmultiply` | 0.3.11 | `MIT OR Apache-2.0` | [repo](https://github.com/bluss/matrixmultiply/) |
| `memchr` | 2.8.4 | `Unlicense OR MIT` | [repo](https://github.com/BurntSushi/memchr) |
| `memmap2` | 0.9.12 | `MIT OR Apache-2.0` | [repo](https://github.com/RazrFalcon/memmap2-rs) |
| `miniz_oxide` | 0.8.9 | `MIT OR Zlib OR Apache-2.0` | [repo](https://github.com/Frommi/miniz_oxide/tree/master/miniz_oxide) |
| `miniz_oxide` | 0.9.1 | `MIT OR Zlib OR Apache-2.0` | [repo](https://github.com/Frommi/miniz_oxide/tree/master/miniz_oxide) |
| `mio` | 1.2.5 | `MIT` | [repo](https://github.com/tokio-rs/mio) |
| `moxcms` | 0.8.1 | `BSD-3-Clause OR Apache-2.0` | [repo](https://github.com/awxkee/moxcms.git) |
| `multiversion` | 0.8.1 | `MIT OR Apache-2.0` | [repo](https://github.com/calebzulawski/multiversion) |
| `multiversion-macros` | 0.8.1 | `MIT OR Apache-2.0` | [repo](https://github.com/calebzulawski/multiversion) |
| `naga` | 30.0.2 | `MIT OR Apache-2.0` | [repo](https://github.com/gfx-rs/wgpu) |
| `naga-types` | 30.0.2 | `MIT OR Apache-2.0` | [repo](https://github.com/gfx-rs/wgpu) |
| `ndarray` | 0.17.2 | `MIT OR Apache-2.0` | [repo](https://github.com/rust-ndarray/ndarray) |
| `num-complex` | 0.4.6 | `MIT OR Apache-2.0` | [repo](https://github.com/rust-num/num-complex) |
| `num-integer` | 0.1.47 | `MIT OR Apache-2.0` | [repo](https://github.com/rust-num/num-integer) |
| `num-traits` | 0.2.19 | `MIT OR Apache-2.0` | [repo](https://github.com/rust-num/num-traits) |
| `num_cpus` | 1.17.0 | `MIT OR Apache-2.0` | [repo](https://github.com/seanmonstar/num_cpus) |
| `ocrs` | 0.14.0 | `MIT OR Apache-2.0` | [repo](https://github.com/robertknight/ocrs) |
| `once_cell` | 1.21.4 | `MIT OR Apache-2.0` | [repo](https://github.com/matklad/once_cell) |
| `once_cell_polyfill` | 1.70.2 | `MIT OR Apache-2.0` | [repo](https://github.com/polyfill-rs/once_cell_polyfill) |
| `opendefocus` | 0.3.4 | `EUPL-1.2` | [repo](https://github.com/opendefocus/opendefocus) |
| `ordered-float` | 5.5.1 | `MIT` | [repo](https://github.com/reem/rust-ordered-float) |
| `parking` | 2.2.1 | `Apache-2.0 OR MIT` | [repo](https://github.com/smol-rs/parking) |
| `parking_lot` | 0.12.5 | `MIT OR Apache-2.0` | [repo](https://github.com/Amanieu/parking_lot) |
| `parking_lot_core` | 0.9.12 | `MIT OR Apache-2.0` | [repo](https://github.com/Amanieu/parking_lot) |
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
| `rangemap` | 1.9.0 | `MIT OR Apache-2.0` | [repo](https://github.com/jeffparsons/rangemap) |
| `raw-window-handle` | 0.6.2 | `MIT OR Apache-2.0 OR Zlib` | [repo](https://github.com/rust-windowing/raw-window-handle) |
| `rawpointer` | 0.2.1 | `MIT OR Apache-2.0` | [repo](https://github.com/bluss/rawpointer/) |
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
| `wgpu` | 30.0.2 | `MIT OR Apache-2.0` | [repo](https://github.com/gfx-rs/wgpu) |
| `wgpu-core` | 30.0.2 | `MIT OR Apache-2.0` | [repo](https://github.com/gfx-rs/wgpu) |
| `wgpu-core-deps-windows-linux-android` | 30.0.2 | `MIT OR Apache-2.0` | [repo](https://github.com/gfx-rs/wgpu) |
| `wgpu-hal` | 30.0.2 | `MIT OR Apache-2.0` | [repo](https://github.com/gfx-rs/wgpu) |
| `wgpu-naga-bridge` | 30.0.2 | `MIT OR Apache-2.0` | [repo](https://github.com/gfx-rs/wgpu) |
| `wgpu-types` | 30.0.2 | `MIT OR Apache-2.0` | [repo](https://github.com/gfx-rs/wgpu) |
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

## 3. Runtime downloads (OCR models)

The OCR feature (`ocrs` / `rten`, both MIT OR Apache-2.0) downloads two model files (`text-detection.rten`, `text-recognition.rten`)
from `https://ocrs-models.s3-accelerate.amazonaws.com/` on first use. These models are licensed **CC BY-SA 4.0**
(they were trained on the HierText dataset, CC BY-SA 4.0; see [robertknight/ocrs-models LICENSE.md](https://github.com/robertknight/ocrs-models/blob/main/LICENSE.md)).
**They are not bundled** in the repository or the release zip; they are downloaded by the app when OCR is used.
Suggested attribution if the models are ever redistributed: "Ocrs models (https://github.com/robertknight/ocrs-models), trained on the
HierText dataset by Google Research. Licensed under CC BY-SA 4.0."

## 4. Full license texts

- **Crates:** all full license texts for the crates in section 2 are in [`THIRD_PARTY_LICENSES.md`](THIRD_PARTY_LICENSES.md) (generated).
- **Fonts:** the SIL OFL 1.1 text is in `assets/fonts/Google_Sans/OFL.txt` and `assets/fonts/CaskaydiaMono/OFL.txt`.
- **Tabler Icons:** MIT, in `assets/icons/tabler/LICENSE` (fetched at build time).
- **Duckx Canvas itself:** MPL-2.0, in [`LICENSE`](LICENSE).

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

`opendefocus` 0.3.4 is copyleft under EUPL-1.2. `bokeh-creator` 0.2.1 and `circle-of-confusion` 0.3.1 are part of the same project and
use the same license. The EUPL's appendix lists the licenses that are compatible with it, including GPL v2 and v3, AGPL v3, LGPL v2.1
and v3, and MPL v2. Duckx Canvas is distributed under MPL-2.0, which is on that list. MIT, Apache-2.0 and proprietary licenses are
not on it. `wgpu` and the other dependencies of `opendefocus` stay under their own licenses. Source:
<https://github.com/opendefocus/opendefocus>.

The full EUPL-1.2 text follows (official English text from the European Commission,
<https://joinup.ec.europa.eu/collection/eupl/eupl-text-eupl-12>; identical to the `LICENSE` file of the opendefocus repository):

```text
                      EUROPEAN UNION PUBLIC LICENCE v. 1.2
                      EUPL © the European Union 2007, 2016

This European Union Public Licence (the ‘EUPL’) applies to the Work (as defined
below) which is provided under the terms of this Licence. Any use of the Work,
other than as authorised under this Licence is prohibited (to the extent such
use is covered by a right of the copyright holder of the Work).

The Work is provided under the terms of this Licence when the Licensor (as
defined below) has placed the following notice immediately following the
copyright notice for the Work:

        Licensed under the EUPL

or has expressed by any other means his willingness to license under the EUPL.

1. Definitions

In this Licence, the following terms have the following meaning:

- ‘The Licence’: this Licence.

- ‘The Original Work’: the work or software distributed or communicated by the
  Licensor under this Licence, available as Source Code and also as Executable
  Code as the case may be.

- ‘Derivative Works’: the works or software that could be created by the
  Licensee, based upon the Original Work or modifications thereof. This Licence
  does not define the extent of modification or dependence on the Original Work
  required in order to classify a work as a Derivative Work; this extent is
  determined by copyright law applicable in the country mentioned in Article 15.

- ‘The Work’: the Original Work or its Derivative Works.

- ‘The Source Code’: the human-readable form of the Work which is the most
  convenient for people to study and modify.

- ‘The Executable Code’: any code which has generally been compiled and which is
  meant to be interpreted by a computer as a program.

- ‘The Licensor’: the natural or legal person that distributes or communicates
  the Work under the Licence.

- ‘Contributor(s)’: any natural or legal person who modifies the Work under the
  Licence, or otherwise contributes to the creation of a Derivative Work.

- ‘The Licensee’ or ‘You’: any natural or legal person who makes any usage of
  the Work under the terms of the Licence.

- ‘Distribution’ or ‘Communication’: any act of selling, giving, lending,
  renting, distributing, communicating, transmitting, or otherwise making
  available, online or offline, copies of the Work or providing access to its
  essential functionalities at the disposal of any other natural or legal
  person.

2. Scope of the rights granted by the Licence

The Licensor hereby grants You a worldwide, royalty-free, non-exclusive,
sublicensable licence to do the following, for the duration of copyright vested
in the Original Work:

- use the Work in any circumstance and for all usage,
- reproduce the Work,
- modify the Work, and make Derivative Works based upon the Work,
- communicate to the public, including the right to make available or display
  the Work or copies thereof to the public and perform publicly, as the case may
  be, the Work,
- distribute the Work or copies thereof,
- lend and rent the Work or copies thereof,
- sublicense rights in the Work or copies thereof.

Those rights can be exercised on any media, supports and formats, whether now
known or later invented, as far as the applicable law permits so.

In the countries where moral rights apply, the Licensor waives his right to
exercise his moral right to the extent allowed by law in order to make effective
the licence of the economic rights here above listed.

The Licensor grants to the Licensee royalty-free, non-exclusive usage rights to
any patents held by the Licensor, to the extent necessary to make use of the
rights granted on the Work under this Licence.

3. Communication of the Source Code

The Licensor may provide the Work either in its Source Code form, or as
Executable Code. If the Work is provided as Executable Code, the Licensor
provides in addition a machine-readable copy of the Source Code of the Work
along with each copy of the Work that the Licensor distributes or indicates, in
a notice following the copyright notice attached to the Work, a repository where
the Source Code is easily and freely accessible for as long as the Licensor
continues to distribute or communicate the Work.

4. Limitations on copyright

Nothing in this Licence is intended to deprive the Licensee of the benefits from
any exception or limitation to the exclusive rights of the rights owners in the
Work, of the exhaustion of those rights or of other applicable limitations
thereto.

5. Obligations of the Licensee

The grant of the rights mentioned above is subject to some restrictions and
obligations imposed on the Licensee. Those obligations are the following:

Attribution right: The Licensee shall keep intact all copyright, patent or
trademarks notices and all notices that refer to the Licence and to the
disclaimer of warranties. The Licensee must include a copy of such notices and a
copy of the Licence with every copy of the Work he/she distributes or
communicates. The Licensee must cause any Derivative Work to carry prominent
notices stating that the Work has been modified and the date of modification.

Copyleft clause: If the Licensee distributes or communicates copies of the
Original Works or Derivative Works, this Distribution or Communication will be
done under the terms of this Licence or of a later version of this Licence
unless the Original Work is expressly distributed only under this version of the
Licence — for example by communicating ‘EUPL v. 1.2 only’. The Licensee
(becoming Licensor) cannot offer or impose any additional terms or conditions on
the Work or Derivative Work that alter or restrict the terms of the Licence.

Compatibility clause: If the Licensee Distributes or Communicates Derivative
Works or copies thereof based upon both the Work and another work licensed under
a Compatible Licence, this Distribution or Communication can be done under the
terms of this Compatible Licence. For the sake of this clause, ‘Compatible
Licence’ refers to the licences listed in the appendix attached to this Licence.
Should the Licensee's obligations under the Compatible Licence conflict with
his/her obligations under this Licence, the obligations of the Compatible
Licence shall prevail.

Provision of Source Code: When distributing or communicating copies of the Work,
the Licensee will provide a machine-readable copy of the Source Code or indicate
a repository where this Source will be easily and freely available for as long
as the Licensee continues to distribute or communicate the Work.

Legal Protection: This Licence does not grant permission to use the trade names,
trademarks, service marks, or names of the Licensor, except as required for
reasonable and customary use in describing the origin of the Work and
reproducing the content of the copyright notice.

6. Chain of Authorship

The original Licensor warrants that the copyright in the Original Work granted
hereunder is owned by him/her or licensed to him/her and that he/she has the
power and authority to grant the Licence.

Each Contributor warrants that the copyright in the modifications he/she brings
to the Work are owned by him/her or licensed to him/her and that he/she has the
power and authority to grant the Licence.

Each time You accept the Licence, the original Licensor and subsequent
Contributors grant You a licence to their contributions to the Work, under the
terms of this Licence.

7. Disclaimer of Warranty

The Work is a work in progress, which is continuously improved by numerous
Contributors. It is not a finished work and may therefore contain defects or
‘bugs’ inherent to this type of development.

For the above reason, the Work is provided under the Licence on an ‘as is’ basis
and without warranties of any kind concerning the Work, including without
limitation merchantability, fitness for a particular purpose, absence of defects
or errors, accuracy, non-infringement of intellectual property rights other than
copyright as stated in Article 6 of this Licence.

This disclaimer of warranty is an essential part of the Licence and a condition
for the grant of any rights to the Work.

8. Disclaimer of Liability

Except in the cases of wilful misconduct or damages directly caused to natural
persons, the Licensor will in no event be liable for any direct or indirect,
material or moral, damages of any kind, arising out of the Licence or of the use
of the Work, including without limitation, damages for loss of goodwill, work
stoppage, computer failure or malfunction, loss of data or any commercial
damage, even if the Licensor has been advised of the possibility of such damage.
However, the Licensor will be liable under statutory product liability laws as
far such laws apply to the Work.

9. Additional agreements

While distributing the Work, You may choose to conclude an additional agreement,
defining obligations or services consistent with this Licence. However, if
accepting obligations, You may act only on your own behalf and on your sole
responsibility, not on behalf of the original Licensor or any other Contributor,
and only if You agree to indemnify, defend, and hold each Contributor harmless
for any liability incurred by, or claims asserted against such Contributor by
the fact You have accepted any warranty or additional liability.

10. Acceptance of the Licence

The provisions of this Licence can be accepted by clicking on an icon ‘I agree’
placed under the bottom of a window displaying the text of this Licence or by
affirming consent in any other similar way, in accordance with the rules of
applicable law. Clicking on that icon indicates your clear and irrevocable
acceptance of this Licence and all of its terms and conditions.

Similarly, you irrevocably accept this Licence and all of its terms and
conditions by exercising any rights granted to You by Article 2 of this Licence,
such as the use of the Work, the creation by You of a Derivative Work or the
Distribution or Communication by You of the Work or copies thereof.

11. Information to the public

In case of any Distribution or Communication of the Work by means of electronic
communication by You (for example, by offering to download the Work from a
remote location) the distribution channel or media (for example, a website) must
at least provide to the public the information requested by the applicable law
regarding the Licensor, the Licence and the way it may be accessible, concluded,
stored and reproduced by the Licensee.

12. Termination of the Licence

The Licence and the rights granted hereunder will terminate automatically upon
any breach by the Licensee of the terms of the Licence.

Such a termination will not terminate the licences of any person who has
received the Work from the Licensee under the Licence, provided such persons
remain in full compliance with the Licence.

13. Miscellaneous

Without prejudice of Article 9 above, the Licence represents the complete
agreement between the Parties as to the Work.

If any provision of the Licence is invalid or unenforceable under applicable
law, this will not affect the validity or enforceability of the Licence as a
whole. Such provision will be construed or reformed so as necessary to make it
valid and enforceable.

The European Commission may publish other linguistic versions or new versions of
this Licence or updated versions of the Appendix, so far this is required and
reasonable, without reducing the scope of the rights granted by the Licence. New
versions of the Licence will be published with a unique version number.

All linguistic versions of this Licence, approved by the European Commission,
have identical value. Parties can take advantage of the linguistic version of
their choice.

14. Jurisdiction

Without prejudice to specific agreement between parties,

- any litigation resulting from the interpretation of this License, arising
  between the European Union institutions, bodies, offices or agencies, as a
  Licensor, and any Licensee, will be subject to the jurisdiction of the Court
  of Justice of the European Union, as laid down in article 272 of the Treaty on
  the Functioning of the European Union,

- any litigation arising between other parties and resulting from the
  interpretation of this License, will be subject to the exclusive jurisdiction
  of the competent court where the Licensor resides or conducts its primary
  business.

15. Applicable Law

Without prejudice to specific agreement between parties,

- this Licence shall be governed by the law of the European Union Member State
  where the Licensor has his seat, resides or has his registered office,

- this licence shall be governed by Belgian law if the Licensor has no seat,
  residence or registered office inside a European Union Member State.

Appendix

‘Compatible Licences’ according to Article 5 EUPL are:

- GNU General Public License (GPL) v. 2, v. 3
- GNU Affero General Public License (AGPL) v. 3
- Open Software License (OSL) v. 2.1, v. 3.0
- Eclipse Public License (EPL) v. 1.0
- CeCILL v. 2.0, v. 2.1
- Mozilla Public Licence (MPL) v. 2
- GNU Lesser General Public Licence (LGPL) v. 2.1, v. 3
- Creative Commons Attribution-ShareAlike v. 3.0 Unported (CC BY-SA 3.0) for
  works other than software
- European Union Public Licence (EUPL) v. 1.1, v. 1.2
- Québec Free and Open-Source Licence — Reciprocity (LiLiQ-R) or Strong
  Reciprocity (LiLiQ-R+).

The European Commission may update this Appendix to later versions of the above
licences without producing a new version of the EUPL, as long as they provide
the rights granted in Article 2 of this Licence and protect the covered Source
Code from exclusive appropriation.

All other changes or additions to this Appendix require the production of a new
EUPL version.
```
