# 0012 — Three-way grading, custom master curve, 3D LUT and clipping warnings

Sidecar schema advances to v9 and remains backward-compatible with v1 through v8. New fields
default safely when absent: `master_curve`, `lut_path`, `lut_intensity`, `Detail` clarity /
texture / dehaze, and the midtone tint plus per-zone luminance fields in `SplitToningParams`.

The master tone curve accepts up to 64 arbitrary normalized points and reuses the existing
Fritsch-Carlson monotone cubic LUT. An empty `master_curve` keeps the legacy five-zone tone
curve; editing a fast-zone slider or preset clears custom points, while editing the free curve
materializes the current five knots and resets the zone offsets.

Split toning becomes a three-way shadow/midtone/highlight tint with luminance offsets. The
shared uniform block grows to 14192 bytes. Midtone weights derive from the smooth crossover
between shadow and highlight weights; per-zone luminance applies an EV gain before vignette.

Clarity, texture and dehaze are linear-domain luminance filters mirrored in `nokt-color` and
`develop.wgsl`, sharing the optical tap sampling of the existing detail filter. They run only
when non-zero and never allocate per-frame GPU objects.

`.cube` 3D LUTs (sizes 2..=64, 0..1 domain) are parsed read-only into a bounded texture strip
and applied in scene-linear grading before vignette, blended by `lut_intensity`. LUT files are
cached during the cancellable folder scan and on manual import; sidecars store only the path.
Exports share the same LUT texture and immutable pipeline. Clipping warnings are a display-exit
only overlay (`J`): over-range pixels render red and crushed shadows blue without changing the
linear graded texture, histogram, or exported files.

No texture readback is added to the interactive path.
