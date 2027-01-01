# Camera, RAW & Image Format Compatibility / 相机与格式兼容性列表

Nokt decodes all supported images into a unified **16-bit Scene-Linear RGBA (`Rgba16Float`)** working space and never modifies original files.

---

## 1. Supported File Formats

| Category | Extensions | Primary Decoder | Fallback / External Requirement | Color Space & Notes |
| :--- | :--- | :--- | :--- | :--- |
| **Standard Raster** | `.jpg`, `.jpeg`, `.png`, `.tif`, `.tiff`, `.webp` | Built-in pure Rust (`image` / `tiff`) | None (out of the box) | Embedded ICC profiles automatically converted via `moxcms` into scene-linear RGB; supports 8-bit & 16-bit PNG/TIFF. |
| **Camera RAW** | `.nef`, `.nrw`, `.dng`, `.arw`, `.sr2`, `.srf`, `.cr2`, `.crw`, `.cr3`, `.raf`, `.orf`, `.rw2`, `.pef`, `.srw`, `.iiq`, `.3fr`, `.mrw`, `.mos`, `.x3f` | Built-in pure Rust **`rawler` 0.8.0** | Optional local **`dcraw_emu`** (LibRaw) | `rawler` preserves >1.0 highlight headroom and As-Shot Kelvin anchors. When `rawler` encounters unsupported compression (e.g., Nikon HE / HE*), Nokt automatically falls back to local LibRaw if installed. |
| **Modern Formats** | `.heic`, `.heif`, `.avif`, `.jxl` | Optional external codec tools (`magick` / `heif-enc`) | Local `codecs/` or Homebrew | Single-frame decode, thumbnails, and SDR export through isolated OS subprocesses (`crates/nokt-raw/src/codec.rs`). |

---

## 2. Camera RAW Brands & Compression Notes

Nokt uses a two-tier RAW decoding architecture behind `nokt-raw::RawDecoder`:

1. **Tier 1 — Built-in Pure Rust (`rawler` 0.8.0)**:
   - Zero external binaries required; compiles with `opt-level = 3` even in dev builds.
   - Fast header-only embedded JPEG thumbnail extraction (`<= 512 KiB` read window) for instant SD-card / folder browsing.
   - Unclipped linear sensor pipeline preserving 14-bit highlight headroom above `1.0` into `Rgba16Float`.
2. **Tier 2 — Optional Local LibRaw Fallback (`dcraw_emu`)**:
   - Automatically invoked **only** when `rawler` returns `UnsupportedCompression` or fails to decode a camera format.
   - Outputs 16-bit linear TIFF via stdout (`-4 -w -o 1 -T -Z -`) without writing beside the original photo.

| Brand | Extensions | Built-in (`rawler`) | Notes & Known Caveats |
| :--- | :--- | :--- | :--- |
| **Nikon** | `.nef`, `.nrw` | Lossless compressed & uncompressed NEF/NRW | **Nikon High Efficiency (`HE` / `HE*`, Z8/Z9/Z6III/Zf)**: rejected cleanly by `rawler` with `UnsupportedCompression`; requires optional LibRaw (`dcraw_emu`) fallback built with LibRaw's HE support. Real-hardware HE/HE* verification is tracked on the [ROADMAP](ROADMAP.md). |
| **Adobe / Universal** | `.dng` | Standard linear & mosaic DNG | Broad support across Leica, Ricoh, Pentax, smartphones, and Adobe DNG Converter outputs. |
| **Sony** | `.arw`, `.sr2`, `.srf` | Standard compressed & uncompressed ARW | Supported via `rawler` with LibRaw fallback for newer proprietary modes. |
| **Canon** | `.cr2`, `.crw`, `.cr3` | CR2 / CRW / standard CR3 | For exotic/newest CR3 variants not yet covered by `rawler 0.8.0`, install optional LibRaw fallback. |
| **Fujifilm** | `.raf` | Standard & X-Trans RAF | Includes `FujiRotate` handling in the pure-Rust pipeline; LibRaw acts as fallback. |
| **OM System / Olympus** | `.orf` | Standard ORF | Supported via `rawler` + LibRaw fallback. |
| **Panasonic / Lumix** | `.rw2` | Standard RW2 | Supported via `rawler` + LibRaw fallback. |
| **Pentax / Ricoh** | `.pef`, `.dng` | Standard PEF & DNG | Supported via `rawler` + LibRaw fallback. |
| **Hasselblad / Phase One / Samsung / Minolta / Leaf / Sigma** | `.3fr`, `.iiq`, `.srw`, `.mrw`, `.mos`, `.x3f` | Best-effort via `rawler` | Automatically falls back to optional local `dcraw_emu` (LibRaw) if `rawler` cannot decode a specific body or mode. |

> Found a camera body or RAW compression mode that fails to decode? Open a **Camera / RAW Support** issue using our repository template with your camera model, firmware version, and compression setting.

---

## 3. Built-in Lens Correction Database (Lensfun)

Nokt embeds **37 unmodified Lensfun XML databases** (`crates/nokt-raw/data/*.xml`, licensed under `CC BY-SA 3.0 Unported`) covering:

- **579 camera bodies** across **23 camera maker entries**
- **1,170 lens profiles** for automatic EXIF-matched distortion, transverse chromatic aberration (TCA), and vignetting correction (shared identically between preview and export)

Included systems: Canon (SLR & RF/EF-M), Fujifilm X/GFX, Hasselblad, Leica (M/SL/R/S), Nikon (F & Z), OM System / Olympus, Panasonic (MFT & L-Mount), Pentax / Ricoh, Samsung, Sony (A & E), Konica Minolta, plus third-party lens catalogs for Sigma, Tamron, Tokina, Zeiss, Samyang, Schneider, Soligor, Vivitar, and classic USSR optics.

---

## 4. Export Formats & Color Spaces

| Export Format | Bit Depth | Embedded ICC | Metadata Options |
| :--- | :--- | :--- | :--- |
| **JPEG** | 8-bit (quality 50–100) | sRGB / Display P3 / Linear sRGB | Keep safe EXIF (GPS stripped by default) / Keep EXIF + GPS / Strip all EXIF |
| **PNG** | 8-bit & 16-bit | sRGB / Display P3 / Linear sRGB | Orientation normalized to `1` |
| **TIFF** | 16-bit | sRGB / Display P3 / Linear sRGB | Ideal archival / print handoff |
| **WebP** | Lossless 8-bit | sRGB / Display P3 / Linear sRGB | Web-ready lossless output |
| **HEIC / AVIF / JPEG XL** | SDR (via external codecs) | Standard SDR | Requires optional local `heif-enc` / `magick` |

---

## 5. Installing Optional External Codecs

Nokt searches **only** a strict absolute-path whitelist (`NOKT_CODEC_DIR` → `<exe>/codecs/` → macOS `/opt/homebrew/bin` & `/usr/local/bin`) and **never** loads executables from photo folders.

- **Windows x64** (in *x64 Developer PowerShell* with MSVC, `nmake`, `curl`, `tar`):
  ```powershell
  .\tools\setup-codecs.ps1                 # target/debug/codecs
  .\tools\setup-codecs.ps1 -Profile release # target/release/codecs
  ```
- **macOS** (Homebrew):
  ```bash
  brew install imagemagick libheif libraw
  ```
