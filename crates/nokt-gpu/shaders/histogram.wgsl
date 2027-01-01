// Compute Pass: VRAM Closed-Loop 256-bin R/G/B/Luma Histogram
//
// Consumes the scene-linear Rgba16Float graded texture directly in GPU memory without
// any CPU readback during interactive preview.
//
// Buffer layout (1024 x u32):
//   [  0..256 ) Red channel bins
//   [256..512 ) Green channel bins
//   [512..768 ) Blue channel bins
//   [768..1024) Rec.709 Luma bins

@group(0) @binding(0)
var graded_texture: texture_2d<f32>;

@group(0) @binding(1)
var<storage, read_write> histogram_bins: array<atomic<u32>, 1024>;

fn linear_to_srgb_bin(v: f32) -> u32 {
    let c = clamp(v, 0.0, 1.0);
    let srgb = select(1.055 * pow(c, 1.0 / 2.4) - 0.055, c * 12.92, c <= 0.0031308);
    return u32(clamp(srgb * 255.0 + 0.5, 0.0, 255.0));
}

@compute @workgroup_size(16, 16, 1)
fn cs_histogram(@builtin(global_invocation_id) gid: vec3<u32>) {
    let dims = textureDimensions(graded_texture);
    if gid.x >= dims.x || gid.y >= dims.y {
        return;
    }

    let px = textureLoad(graded_texture, vec2<i32>(gid.xy), 0);
    let luma = 0.2126 * max(px.r, 0.0) + 0.7152 * max(px.g, 0.0) + 0.0722 * max(px.b, 0.0);

    let r_bin = linear_to_srgb_bin(px.r);
    let g_bin = linear_to_srgb_bin(px.g);
    let b_bin = linear_to_srgb_bin(px.b);
    let l_bin = linear_to_srgb_bin(luma);

    atomicAdd(&histogram_bins[r_bin], 1u);
    atomicAdd(&histogram_bins[256u + g_bin], 1u);
    atomicAdd(&histogram_bins[512u + b_bin], 1u);
    atomicAdd(&histogram_bins[768u + l_bin], 1u);
}
