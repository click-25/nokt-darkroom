# Security Policy

## Security Model & Hardening Guarantees

Nokt handles untrusted media files, optional local binaries, and optional remote AI endpoints. Its core security invariants include:

- **Memory safety**: Workspace-wide `#![forbid(unsafe_code)]` across all handwritten production crates (`L0–L5`).
- **Original media integrity**: Source photos are opened strictly read-only; export refuses to overwrite source files.
- **No dynamic code loading from photo directories**: Neither external codec tools (`dcraw_emu`, `magick`, `heif-enc`) nor `onnxruntime` dynamic libraries are ever loaded from user photo directories; codecs are resolved only from strict absolute-path allowlists.
- **Model integrity**. Nokt checks pinned semantic model hashes before installation and session creation. For private Grade bundles, local manifests detect inconsistent files but cannot establish their origin. Use a trusted source for models and runtime libraries.
- **Network & credential isolation**: Remote AI endpoints require HTTPS verified via OS root certificates (`rustls-platform-verifier`), model-list discovery enforces same-origin auth boundaries, local HTTP is restricted strictly to loopback addresses, and API secrets live in the OS credential store (Windows Credential Manager / macOS Keychain).

---

## Supported Versions

During the pre-1.0 development phase, security fixes are applied to the latest release on the `main` branch.

| Version | Supported |
| :--- | :--- |
| `main` / latest `0.1.x` | Yes |
| Older snapshots | No |

---

## Reporting a Vulnerability

**Please do not report security vulnerabilities through public GitHub Issues.**

If you discover a security vulnerability (for example: path traversal, arbitrary command/library execution, credential leakage, parser crash/DoS on malformed RAW/ICC/Sidecar files, or unexpected outbound data transmission):

1. Use [GitHub Private Vulnerability Reporting](https://github.com/click-25/nokt-darkroom/security/advisories/new) to send a confidential report.
2. Include:
   - Affected version / commit SHA and OS / architecture
   - Clear reproduction steps or minimal sanitized proof-of-concept file
   - Potential security impact and any suggested mitigation

### What to Expect

- **Acknowledgement**: Within **72 hours** of receiving your report.
- **Triage & fix timeline**: Confirmed issues are prioritized based on severity, patched with regression tests, and coordinated for disclosure after a fix is available.
- **Credit**: Reporters are credited in release notes unless they prefer to remain anonymous.
