# Privacy Policy — Nokt

**Nokt is local-first, offline-by-default, and collects zero telemetry.**

This document states exactly what data Nokt reads, stores locally, and — only when you explicitly invoke a remote AI endpoint — transmits over the network.

---

## 1. Zero Telemetry & Zero Analytics

- Nokt contains **no analytics, crash telemetry, tracking pixels, license phone-home, or automatic update beacons**.
- All core darkroom capabilities — RAW/image decoding, 16-bit scene-linear GPU grading, 32-layer masking, retouching, Lensfun optics, soft proofing, library culling, and batch export — operate **100% offline**.

---

## 2. Local Data & Original Photo Protection

- **Read-only originals**: Source photos on your disk or memory cards are opened strictly read-only and are never modified or overwritten.
- **Local storage only**: Preferences, workspaces, shortcuts, monitor ICC profiles, export presets, model paths, and non-destructive Sidecar v14 edits are stored locally inside your OS application data directory (`%APPDATA%\Nokt\` on Windows; `~/Library/Application Support/Nokt/` on macOS) using atomic temp-file + `fsync` + rename writes.
- **Privacy-safe exports by default**: Exported files strip GPS coordinates by default (you must explicitly opt in per export to retain GPS) and never copy proprietary camera MakerNotes.
- **Safe deletion**: Deleting rejected photos moves them to your OS Recycle Bin / Trash only after listing visible target paths and requiring explicit confirmation; Nokt never silently permanently deletes files if Trash fails.

---

## 3. Offline AI vs. Optional Online AI Assistant

| Feature | Network Access | Details |
| :--- | :--- | :--- |
| Local research grading, if already installed | None | No downloads or model uploads. Inference runs in-process via ONNX Runtime. |
| **Semantic Selections** (Subject / Sky / Background) | **None (100% offline)** | Runs strictly in-process via `u2netp.onnx` / `skyseg.onnx`. |
| **AI Assistant (Local LLM: Ollama / LM Studio)** | **Loopback only** (`127.0.0.1` / `localhost` / `[::1]`) | Never leaves your machine. |
| **AI Assistant (Remote Cloud LLM Endpoint)** | **On demand only** | Initiated solely when you manually configure a remote provider and click Send / Diagnose / Test / Refresh Models. |

### Exact Data Sent to a Third-Party Cloud LLM Endpoint

When (and **only** when) you send a request to a remote third-party endpoint in **AI Assistant**:

- **Sent**:
  - A **resized sRGB JPEG preview** of the current cropped composition (`512`, `768` [default], or `1024` px long edge) — **omitted completely** in *Telemetry-only* mode.
  - **CPU luminance/color telemetry statistics** and current open non-destructive grading parameters (exposure, WB numbers, curves, HSL, color grading, editable proposal masks).
  - **Your text prompt** and bounded plain-text conversation history (prior images are never re-sent).
  - **Optional 4 exposure EXIF fields** (`ISO`, shutter speed, aperture, focal length) — **OFF by default**; only sent if enabled in **Settings → AI Engine → Global Privacy & Defaults**.
- **Never Sent**:
  - Original RAW files or full-resolution images.
  - GPS coordinates, shooting location, photographer/author tags, camera serial numbers, or vendor MakerNotes.
  - Local file paths, folder trees, other photos, or historical sidecar snapshots.
  - Cropped-out image regions, pre-existing user masks, `.cube` LUT files, or camera calibration matrices.

### Transport & Credential Protections

- **First-send confirmation**: Sending a photo to a remote host requires explicit confirmation bound to the photo, endpoint, model, privacy switches, and snapshot size; changing any privacy switch invalidates pending requests.
- **HTTPS enforcement**: Non-loopback endpoints require HTTPS verified against OS root certificates; authenticated model-list URLs must share the same origin as the endpoint.
- **OS credential vault**: API keys are stored in Windows Credential Manager or macOS Keychain — never written in plaintext config files and stripped when duplicating profiles.

For full AI model & runtime privacy documentation, see [docs/ai-models.md](docs/ai-models.md).
