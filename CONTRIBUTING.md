# Contributing to Nokt

Thank you for your interest in contributing to **Nokt**! Whether you are reporting a bug, adding camera/RAW compatibility feedback, improving documentation, or submitting a pull request, please review our engineering discipline below before making changes.

---

## 1. Engineering Constitution (`AGENTS.md`)

All code contributions **must** follow [AGENTS.md](AGENTS.md), which is enforced by both compiler boundaries and automated tests:

1. **Strict 6-Layer Unidirectional Architecture**:
   ```text
   L5: nokt-app    ──▶ L4 (nokt-state), L3 (nokt-gpu), L1 (nokt-color), L0 (nokt-types), slint
   L4: nokt-state  ──▶ L2 (nokt-raw), L2 (nokt-ai), L1 (nokt-color), L0 (nokt-types)
   L3: nokt-gpu    ──▶ L1 (nokt-color), L0 (nokt-types), wgpu
   L2: nokt-raw    ──▶ L1 (nokt-color), L0 (nokt-types)
   L2: nokt-ai     ──▶ L1 (nokt-color), L0 (nokt-types)
   L1: nokt-color  ──▶ L0 (nokt-types)
   L0: nokt-types  ──▶ lightweight serde data only
   ```
   - `L0–L4` must **never** depend on `slint`.
   - `nokt-app` (L5) is a pure UI shell and must **never** depend directly on `nokt-ai` or contain image/color/decoding logic.
   - `nokt-state` (L4) must remain 100% testable without a window or GPU (`wgpu`-free, `slint`-free).
2. **Zero `unsafe` & Zero Panic Shortcuts**:
   - `#![forbid(unsafe_code)]` across all handwritten crates/modules.
   - `clippy::unwrap_used`, `clippy::expect_used`, `clippy::todo`, `clippy::unimplemented`, and `clippy::dbg_macro` are denied in production code. Propagate errors with typed `thiserror` enums.
3. **Zero-Copy VRAM & Single Source of Truth**:
   - Interactive preview and compute histograms stay in GPU VRAM (`Rgba16Float`) with zero CPU readback.
   - Preview and full-resolution export share the same WGSL shaders (`develop.wgsl` and `display_transform.wgsl`).
4. **Original Photos Always Read-Only**:
   - Never write to or modify source photo files. Persist configuration and sidecars atomically (`temp file → sync_all() → persist()`).
5. **Automated Code-Size Guard (`AGENTS.md` §7)**:
   - Handwritten production files (`.rs`, `.slint`, `.wgsl`, excluding `#[cfg(test)]`): **<= 500 lines**.
   - Individual Slint components: **<= 300 lines**.
   - Numbered slice filenames (`*_1.rs`, `*_part2.rs`) are rejected. Split by responsibility instead of expanding allowlists.
6. **Slint UI Discipline (`AGENTS.md` §8)**:
   - Use semantic tokens from `crates/nokt-app/ui/theme.slint` (`Palette`, `TypeScale`, `Metrics`) and shared widgets from `controls.slint` / `slider.slint`.
   - Maintain bilingual (`zh-CN` / `en`) strings, keyboard focus indicators, modal key isolation, and verify layouts at 960×640 and standard sizes.

---

## 2. Development Setup & Required Checks

Requires **Rust 1.95+** (Edition 2024) on Windows 10/11 (DX12/Vulkan) or macOS 12+ (Metal).

```powershell
# Run locally
cargo run -p nokt-app

# Mandatory pre-PR gates (must all pass cleanly — matches CI)
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
```

---

## 3. Architectural Changes (ADRs)

Any change that introduces a new dependency, modifies the rendering pipeline, alters the Sidecar schema, or introduces a major subsystem **must** include a concise Architecture Decision Record under `docs/adr/NNNN-*.md`.

---

## 4. Licensing & Clean Assets

- Nokt's source code is dual-licensed under **MIT OR Apache-2.0**. By submitting a PR, you agree to license your contribution under both MIT and Apache-2.0.
- **Never commit** personal photos, RAW files, datasets, ONNX model weights, ONNX Runtime binaries, external GPL codecs, or secrets/keys (see `.gitignore` and [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md)).
