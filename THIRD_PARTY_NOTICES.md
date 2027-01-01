# Third-Party Notices and License Compliance

Nokt's own source code is dual-licensed under the **MIT License** ([LICENSE-MIT](LICENSE-MIT)) or the **Apache License, Version 2.0** ([LICENSE-APACHE](LICENSE-APACHE)), at your option.

Compiled Nokt binaries, embedded repository data assets, optional external codec subprocesses, and optional offline ONNX models include or interact with third-party software subject to their own licenses listed below. **Anyone redistributing compiled binaries or optional codec packs must comply with all applicable obligations in this document.**

---

## 1. Embedded Repository Assets & Project-Owned Art

### Third-Party Embedded Assets

These third-party files are included directly in the Nokt repository and distributed with Nokt releases:

| Asset | Path in Repo | Upstream Source | License |
| :--- | :--- | :--- | :--- |
| **Lensfun Camera & Lens Database** (37 XML files) | `crates/nokt-raw/data/*.xml` | [lensfun/lensfun](https://github.com/lensfun/lensfun/tree/87f8212fb2378b23f40b02cb9c826894970ebb3a/data/db) (commit `87f8212fb2378b23f40b02cb9c826894970ebb3a`) | **CC BY-SA 3.0 Unported** — full text in [`crates/nokt-raw/data/COPYING.CC_BY-SA_3.0`](crates/nokt-raw/data/COPYING.CC_BY-SA_3.0) |
| **Lucide Icons** (17 SVG files: `ChevronLeft`, `ChevronRight`, `CircleDashed`, `Columns2`, `Eye`, `FileImage`, `FolderOpen`, `Maximize2`, `Palette`, `PanelBottom`, `PanelRight`, `Redo2`, `RotateCcw`, `Settings`, `Spline`, `Sun`, `Undo2`) | `crates/nokt-app/ui/icons/*.svg` | [lucide-icons/lucide](https://github.com/lucide-icons/lucide) | **ISC** — full text in [`crates/nokt-app/ui/icons/LICENSE`](crates/nokt-app/ui/icons/LICENSE) |
| **Feather Icons** (upstream base for 2 derived Lucide icons: `ChevronLeft.svg`, `ChevronRight.svg`) | `crates/nokt-app/ui/icons/Chevron*.svg` | [feathericons/feather](https://github.com/feathericons/feather) | **MIT** — full text in [`crates/nokt-app/ui/icons/LICENSE`](crates/nokt-app/ui/icons/LICENSE) |

> **Lensfun note**: Nokt embeds the unmodified XML database files as data under CC BY-SA 3.0 Unported. The distortion, TCA, and vignetting math parser in `nokt-raw` and `nokt-color` is an independent clean-room implementation.

### Project-Owned & Programmatically Generated Visual Assets

The following visual assets were created or mathematically generated specifically for Nokt (not sourced from third-party icon packs or stock libraries) and are distributed alongside Nokt's source code under **MIT OR Apache-2.0**:

- Application icons: `crates/nokt-app/ui/icons/Nokt.svg`, `crates/nokt-app/assets/Nokt.png`, `crates/nokt-app/assets/Nokt.ico`, `crates/nokt-app/assets/Nokt.icns`
- Color grading wheel backdrop (512×512 mathematical HSV color wheel): `crates/nokt-app/ui/icons/GradingWheel.png`
- Minimal geometric UI glyphs (10 SVG files): `BatchChevron.svg`, `Check.svg`, `Close.svg`, `Detail.svg`, `Disclosure.svg`, `Maximize.svg`, `Minimize.svg`, `Restore.svg`, `ViewOptions.svg`, `Workspaces.svg`

---

## 2. Compiled Rust Dependencies (Notable Copyleft / Special Terms)

All **666** third-party crates in `Cargo.lock` have been audited via `cargo metadata --format-version 1`. Only **two** direct dependency groups carry non-permissive or special binary-distribution terms:

| Crate | Version | SPDX License | Official Nokt Binary Compliance |
| :--- | :--- | :--- | :--- |
| **`slint`** / **`slint-build`** / **`slint-macros`** / **`i-slint-*`** (14 crates) | `1.19.1` | `GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR LicenseRef-Slint-Software-3.0` | Official desktop releases distribute Slint under the **Slint Royalty-free Desktop, Mobile, and Web Applications License v2.0** (verbatim text in [`licenses/Slint-Royalty-free-2.0.md`](licenses/Slint-Royalty-free-2.0.md), bundled in every release). Attribution is provided via **both** the in-app `AboutSlint` widget (`Settings → General → About & Licenses`) and the official **Made with Slint** badge in `README.md`. Nokt's own source code remains `MIT OR Apache-2.0`; downstream builders may alternatively choose `GPL-3.0-only` or a commercial Slint license. See [Slint Licensing](https://slint.dev/docs/slint/guide/license/). |
| **`rawler`** | `0.8.0` | `LGPL-2.1` | Statically linked into `nokt-app` (`nokt-raw` L2). Upstream: [dnglab/dnglab](https://github.com/dnglab/dnglab) (Copyright © Daniel Vogelbacher, Pedro Côrte-Real, Dave Coffin & contributors). Binary distributions satisfy **LGPL-2.1 §6** by: (1) bundling the full verbatim license in [`licenses/LGPL-2.1.txt`](licenses/LGPL-2.1.txt) (`licenses/rawler-LGPL-2.1.txt` in release packages), (2) displaying prominent notice and copyright attribution in this file and in-app (`Settings → General → About & Licenses`), and (3) offering Nokt's complete corresponding source code, `Cargo.lock`, and build instructions from the same release site so any recipient can modify `rawler` and relink `Nokt` (§6a / §6d). |

### Full Direct Workspace Crate Inventory

| Crate | Version | License |
| :--- | :--- | :--- |
| `base64` | 0.22.1 | `MIT OR Apache-2.0` |
| `bytemuck` | 1.25.2 | `Zlib OR Apache-2.0 OR MIT` |
| `crc32fast` | 1.5.6 | `MIT OR Apache-2.0` |
| `embed-resource` (build-only) | 3.0.9 | `MIT` |
| `fs2` | 0.4.3 | `MIT OR Apache-2.0` |
| `half` | 2.7.1 | `MIT OR Apache-2.0` |
| `image` | 0.25.10 | `MIT OR Apache-2.0` |
| `kamadak-exif` | 0.6.2 | `BSD-2-Clause` |
| `keyring` | 3.6.3 | `MIT OR Apache-2.0` |
| `lru` | 0.19.2 | `MIT` |
| `moxcms` | 0.8.2 | `BSD-3-Clause OR Apache-2.0` |
| `ort` (dynamic loader only) | 2.0.0-rc.15 | `MIT OR Apache-2.0` |
| `pollster` | 1.0.3 | `MIT OR Apache-2.0` |
| `rawler` | 0.8.0 | `LGPL-2.1` |
| `rfd` | 0.18.0 | `MIT` |
| `roxmltree` | 0.21.3 | `MIT OR Apache-2.0` |
| `rustls` | 0.23.49 | `Apache-2.0 OR ISC OR MIT` |
| `rustls-platform-verifier` | 0.7.1 | `MIT OR Apache-2.0` |
| `serde` | 1.0.230 | `MIT OR Apache-2.0` |
| `serde_json` | 1.0.157 | `MIT OR Apache-2.0` |
| `slint` / `slint-build` | 1.19.1 | `GPL-3.0-only OR LicenseRef-Slint-Royalty-free-2.0 OR LicenseRef-Slint-Software-3.0` |
| `tempfile` | 3.27.0 | `MIT OR Apache-2.0` |
| `thiserror` | 2.0.21 | `MIT OR Apache-2.0` |
| `tiff` | 0.11.3 | `MIT` |
| `tracing` / `tracing-subscriber` | 0.1.45 / 0.3.24 | `MIT` |
| `trash` | 5.4.2 | `MIT` |
| `url` | 2.5.9 | `MIT OR Apache-2.0` |
| `wgpu` | 30.0.2 | `MIT OR Apache-2.0` |
| `winsafe` (Windows) | 0.0.29 | `MIT` |

> **Transitive dependency audit**: All remaining 651 transitive crates in `Cargo.lock` are permissively licensed (`MIT`, `Apache-2.0`, `BSD-2-Clause`, `BSD-3-Clause`, `ISC`, `Zlib`, `0BSD`, `BSL-1.0`, `CC0-1.0`, `Unlicense`, plus `Unicode-3.0` across 27 Unicode/ICU4X crates, `CDLA-Permissive-2.0` for `webpki-root-certs 1.0.12`, and `Apache-2.0 AND ISC` for `ring 0.17.14`). `r-efi 7.2.0` is triple-licensed `MIT OR Apache-2.0 OR LGPL-2.1-or-later` and used under `MIT`/`Apache-2.0`. Re-verify at any time via `cargo metadata --format-version 1`.

---

## 3. Optional External Codec Subprocess Tools (Not in Git; Excluded from Default Packages)

Nokt invokes optional external command-line tools (`dcraw_emu`, `magick`, `heif-enc`) strictly over isolated OS subprocess boundaries (`crates/nokt-raw/src/codec.rs`) for LibRaw RAW fallback and HEIC/AVIF/JPEG XL support.

- These binaries are **never committed to Git**.
- Nokt's default Windows/macOS release packaging scripts (`tools/packaging/package-windows.ps1`, `package-macos.sh`) **exclude `codecs/` by default** and run automated staging assertions before archiving to ensure default packages never include external codecs or AI models.
- Users may install them locally via `tools/setup-codecs.ps1` (Windows) or Homebrew (macOS).
- If a distributor explicitly enables codec bundling (`-IncludeCodecs` / `--include-codecs`), the bundled `codecs/` directory includes **strong copyleft (`GPL-2.0-or-later`)** and **weak copyleft (`LGPL-2.1` / `LGPL-3.0`)** components from [`tools/windows-codecs.json`](tools/windows-codecs.json) (or macOS Homebrew), and the distributor **must** supply all required license texts, copyright notices, and corresponding source code (or written offer) for those components:

### Copyleft / Weak-Copyleft Codec Components (`tools/windows-codecs.json`)

| Component | Files | License | Upstream / Source Pin |
| :--- | :--- | :--- | :--- |
| **x265** | `libx265-224.dll` | **`GPL-2.0-or-later`** | [MulticoreWare/x265](https://bitbucket.org/multicoreware/x265_git) (MSYS2 `mingw-w64-ucrt-x86_64-x265` 4.4-1) |
| **x264** | `libx264-165.dll` | **`GPL-2.0-or-later`** | [VideoLAN/x264](https://code.videolan.org/videolan/x264) (MSYS2 `mingw-w64-ucrt-x86_64-libx264` 0.165.r3222) |
| **JBIG-KIT** | `libjbig-0.dll` | **`GPL-2.0-or-later`** | [JBIG-KIT](https://www.cl.cam.ac.uk/~mgk25/jbigkit/) (MSYS2 `mingw-w64-ucrt-x86_64-jbigkit` 2.2-1) |
| **LibRaw** | `dcraw_emu.exe`, `libraw.dll` | **`LGPL-2.1-only OR CDDL-1.0`** | [LibRaw/LibRaw](https://github.com/LibRaw/LibRaw/commit/b2065d21f2fa40c732d7b2eccb04ddf097366659) (`LICENSE.LGPL` and `LICENSE.CDDL` copied into `codecs/`) |
| **libheif** | `heif-enc.exe`, `libheif.dll` | **`LGPL-3.0-or-later`** (library) / `MIT` (CLI) | [strukturag/libheif](https://github.com/strukturag/libheif) (MSYS2 `mingw-w64-ucrt-x86_64-libheif` 1.23.7-3) |
| **libde265** | `libde265-0.dll` | **`LGPL-3.0-or-later`** | [strukturag/libde265](https://github.com/strukturag/libde265) (MSYS2 `mingw-w64-ucrt-x86_64-libde265` 1.1.3-2) |
| **GCC Runtime** | `libgcc_s_seh-1.dll`, `libstdc++-6.dll` | `GPL-3.0-or-later WITH GCC-exception-3.1` | [GNU GCC](https://gcc.gnu.org/) (MSYS2 `libgcc` / `libstdc++` 16.2.0-9) |

### Permissive / Other Codec Components (`tools/windows-codecs.json`)

| Component | Files | License |
| :--- | :--- | :--- |
| **ImageMagick** (7.1.2-39) | `magick.exe` | `ImageMagick` (Apache-2.0 compatible) |
| **AOM (libaom)** | `libaom.dll` | `BSD-2-Clause` |
| **dav1d** | `libdav1d-7.dll` | `BSD-2-Clause` |
| **rav1e** | `librav1e.dll` | `BSD-2-Clause` |
| **SVT-AV1** | `libSvtAv1Enc-4.dll` | `BSD-3-Clause-Clear` |
| **Kvazaar** | `libkvazaar-7.dll` | `BSD-3-Clause` |
| **OpenH264** | `libopenh264-8.dll` | `BSD-2-Clause` |
| **OpenJPEG** | `libopenjp2-7.dll` | `BSD-2-Clause` |
| **OpenJPH** | `libopenjph-0.33.dll` | `BSD-2-Clause` |
| **libjpeg-turbo** | `libjpeg-8.dll` | `IJG AND BSD-3-Clause AND Zlib` |
| **libpng** | `libpng16-16.dll` | `libpng-2.0` |
| **libtiff** | `libtiff-6.dll` | `libtiff` |
| **libwebp** | `libwebp-7.dll`, `libwebpmux-3.dll`, `libsharpyuv-0.dll` | `BSD-3-Clause` |
| **Brotli** | `libbrotli*.dll` | `MIT` |
| **libdeflate** | `libdeflate.dll` | `MIT` |
| **LERC** | `libLerc.dll` | `Apache-2.0` |
| **Crypto++** | `libcryptopp.dll` | `BSL-1.0` |
| **winpthreads** | `libwinpthread-1.dll` | `MIT AND BSD-3-Clause-Clear` |
| **zlib** | `zlib1.dll`, `libz-1.dll` | `Zlib` |
| **zstd** | `libzstd.dll` | `BSD-3-Clause OR GPL-2.0-only` (used under `BSD-3-Clause`) |
| **XZ Utils** | `liblzma-5.dll` | `0BSD` |

> **Patent notice**: HEVC/H.265 (`x265`, `kvazaar`, `libde265`) and H.264 (`x264`, `openh264`) codecs may be subject to third-party patent licensing depending on jurisdiction and distribution model. Distributors are responsible for assessing patent obligations before redistributing HEVC/AVC encoders or decoders.

---

## 4. Optional User-Installed Offline ONNX Models & Runtime (Not Bundled)

Nokt dynamically loads `onnxruntime` at runtime via `ort` (`load-dynamic`) only when the user installs optional offline models. Neither ONNX Runtime binaries nor model weights are included in this repository or in default release packages (enforced by automated packaging checks).

| Component | Expected Files | Standalone License | Notes |
| :--- | :--- | :--- | :--- |
| **ONNX Runtime** | `onnxruntime.dll` / `libonnxruntime.dylib` | `MIT` | [microsoft/onnxruntime](https://github.com/microsoft/onnxruntime/blob/main/LICENSE) (API 24+ required) |
| **U²-Net / rembg** | `u2netp.onnx` | `Apache-2.0` (U²-Net) / `MIT` (rembg) | See [ADR 0034](docs/adr/0034-offline-semantic-selections.md) for verified SHA-256 |
| **SkySeg** | `skyseg.onnx` | `MIT` | See [ADR 0034](docs/adr/0034-offline-semantic-selections.md) for verified SHA-256 |
| **Nokt Grade** | Local research bundle | No public license granted | No weights are distributed. The source license covers Nokt’s inference and UI code only. See [ADR 0050](docs/adr/0050-private-grade-and-model-integrity.md). |
