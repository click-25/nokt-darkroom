# 0011 — Photo organization, snapshots and channel tools

Sidecar v8 stores stars, favorite/reject and edit snapshots beside the current edit.
Versions 1 through 7 default to an empty library, empty channel curves and no brush data.
The cancellable folder scan reads sidecars so grid filters work before opening each photo.
Selection and batch targets retain original file indices. History is session-local.
Snapshots store EditParams only, preventing recursive snapshots and changes to ratings.

User presets are named JSON files with schema version 1. The state layer uses workspace
serde and serde_json to serialize the existing global grade subset. Saving uses a synced
temporary file and no-clobber persistence. Camera, crop, optics, masks and WB stay local.

The shared uniform block grows to 14128 bytes. RGB piecewise-linear curves use 256 samples
per channel after the tone curve, preserving signed values and HDR outside [0,1].
Each brush stores up to 128 normalized line segments, evaluated in aspect-correct source
space. Color distance uses normalized positive source RGB before edits. Both are mirrored
in the CPU reference and the GPU overlay. The WB picker inverts the existing relative
temperature and tint gains on a 3×3 decoded linear preview sample using the geometry warp.
No texture readback or new display transform is involved.
