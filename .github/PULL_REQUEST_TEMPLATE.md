## Summary

<!-- Briefly describe what this pull request changes and why. -->

Closes #

## Verification

- [ ] `cargo fmt --all -- --check`
- [ ] `cargo clippy --workspace --all-targets -- -D warnings`
- [ ] `cargo test --workspace` (including `code_size_guard` and `ui_theme`)

## Engineering Discipline Checklist (`AGENTS.md`)

- [ ] Preserves strict 6-layer unidirectional dependencies (`L0–L4` free of `slint`; `nokt-app` does not depend on `nokt-ai`)
- [ ] Zero `unsafe` code and zero `unwrap()` / `expect()` / `todo!()` in production code
- [ ] Production files `<= 500` lines and Slint components `<= 300` lines (no unjustified allowlist expansion)
- [ ] Original photos remain strictly read-only; config/sidecar writes remain atomic (`temp → fsync → rename`)
- [ ] No personal photos, RAW fixtures, ONNX weights, external codecs, or secrets included
- [ ] Added or updated `docs/adr/NNNN-*.md` if changing architecture, pipeline, dependencies, or schemas
- [ ] If UI changed: verified `theme.slint` tokens, bilingual `zh-CN` / `en` strings, and 960×640 layout (note any untested platforms/states below)

## Notes / Untested Scope

<!-- List platforms or hardware states not manually verified (e.g., macOS Metal, multi-monitor ICC). -->
