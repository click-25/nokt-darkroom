// Pass 4: Zero-Copy GPU Tone Curve Visualizer (VRAM Uniform LUT + Histogram -> Rgba8Unorm)
//
// Renders the monotone Fritsch-Carlson spline curve, 5 control knots, and faint background
// luma histogram silhouette directly on the GPU — strictly zero CPU readback.

struct MaskUniforms {
    header: vec4<f32>,
    geom_a: vec4<f32>,
    geom_b: vec4<f32>,
    adj_tone: vec4<f32>,
    adj_color: vec4<f32>,
    adj_range: vec4<f32>,
    adj_detail: vec4<f32>,
}

struct DevelopUniforms {
    wb_and_exposure: vec4<f32>,
    tone_basic: vec4<f32>,
    tone_range: vec4<f32>,
    grading_flags: vec4<f32>,
    split_shadows: vec4<f32>,
    split_highlights: vec4<f32>,
    split_midtones: vec4<f32>,
    split_luminance: vec4<f32>,
    split_meta: vec4<f32>,
    curve_knots_y: vec4<f32>,
    hsl_bands: array<vec4<f32>, 8>,
    curve_lut: array<vec4<f32>, 64>,
    mask_meta: vec4<f32>,
    masks: array<MaskUniforms, 32>,
    rendering: vec4<f32>,
    camera_tone: array<vec4<f32>, 8>,
    camera_chroma: array<vec4<f32>, 2>,
    noise: vec4<f32>,
    sharpen: vec4<f32>,
    optics: vec4<f32>,
    lens_profile: array<vec4<f32>,3>,
    finishing: vec4<f32>,
    lut: vec4<f32>,
    channels: array<vec4<f32>, 256>,
    denoiser: array<vec4<f32>, 6>,
    vignette_shape: vec4<f32>,
    grain: vec4<f32>,
    correction: vec4<f32>,
    repairs: array<array<vec4<f32>, 2>, 64>,
    mask_data: array<u32>,
}

struct CurveDrawUniforms {
    // x = total_pixels, y = texture width, z = texture height, w = reserved
    params: vec4<f32>,
}

@group(0) @binding(0)
var<storage, read> histogram_bins: array<u32, 1024>;

@group(0) @binding(1)
var<storage, read> develop_uniforms: DevelopUniforms;

@group(0) @binding(2)
var<uniform> draw_uniforms: CurveDrawUniforms;

struct VertexOut {
    @builtin(position) position: vec4<f32>,
}

@vertex
fn vs_fullscreen(@builtin(vertex_index) vertex_index: u32) -> VertexOut {
    let x = f32((vertex_index & 1u) << 2u) - 1.0;
    let y = f32((vertex_index & 2u) << 1u) - 1.0;
    var out: VertexOut;
    out.position = vec4<f32>(x, y, 0.0, 1.0);
    return out;
}

fn sample_curve_lut(x: f32) -> f32 {
    let scaled = clamp(x, 0.0, 1.0) * 255.0;
    let i0 = min(u32(floor(scaled)), 255u);
    let i1 = min(i0 + 1u, 255u);
    let frac = scaled - f32(i0);
    let v0 = develop_uniforms.curve_lut[i0 >> 2u][i0 & 3u];
    let v1 = develop_uniforms.curve_lut[i1 >> 2u][i1 & 3u];
    return v0 + (v1 - v0) * frac;
}

@fragment
fn fs_draw_curve(in: VertexOut) -> @location(0) vec4<f32> {
    let total_pixels = max(draw_uniforms.params.x, 1.0);
    let tex_w = max(draw_uniforms.params.y, 1.0);
    let tex_h = max(draw_uniforms.params.z, 1.0);

    let u = clamp(in.position.x / tex_w, 0.0, 1.0);
    let v = clamp(1.0 - (in.position.y / tex_h), 0.0, 1.0);

    // Calibrated darkroom backdrop
    var col = vec3<f32>(0.129, 0.129, 0.125);

    // 4x4 tonal zone gridlines
    for (var i: u32 = 1u; i <= 3u; i = i + 1u) {
        let f = f32(i) * 0.25;
        if abs(in.position.x - f * tex_w) < 0.6 || abs(in.position.y - f * tex_h) < 0.6 {
            col = col + vec3<f32>(0.045, 0.045, 0.042);
        }
    }

    // Subtle background Luma histogram silhouette
    let bin = min(u32(u * 256.0), 255u);
    let prev_b = select(bin - 1u, 0u, bin == 0u);
    let next_b = select(bin + 1u, 255u, bin >= 255u);
    let c = 0.25 * f32(histogram_bins[768u + prev_b])
        + 0.50 * f32(histogram_bins[768u + bin])
        + 0.25 * f32(histogram_bins[768u + next_b]);
    let ref_scale = max(total_pixels / 44.0, 1.0);
    let hist_h = clamp(log2(1.0 + (c / ref_scale) * 12.0) / log2(13.0) * 0.85, 0.0, 0.92);
    if v <= hist_h {
        col = col + vec3<f32>(0.065, 0.070, 0.085);
    }

    // Faint diagonal linear reference line (y = x)
    let diag_dist_px = abs((v - u) * min(tex_w, tex_h));
    if diag_dist_px < 0.9 {
        col = mix(col, vec3<f32>(0.24, 0.26, 0.32), 0.65);
    }

    // Anti-aliased monotone cubic tone curve stroke
    let curve_y = sample_curve_lut(u);
    let eps = 1.0 / tex_w;
    let dy_dx = (sample_curve_lut(min(u + eps, 1.0)) - sample_curve_lut(max(u - eps, 0.0))) / (2.0 * eps);
    let slope_corr = sqrt(1.0 + dy_dx * dy_dx * (tex_h / tex_w) * (tex_h / tex_w));
    let dist_px = abs(v - curve_y) * tex_h / max(slope_corr, 1.0);
    let stroke = 1.0 - smoothstep(0.6, 1.9, dist_px);
    col = mix(col, vec3<f32>(0.93, 0.92, 0.89), stroke);

    // Highlight the 5 control knots at x = [0.0, 0.25, 0.50, 0.75, 1.0]
    var knot_xs = array<f32, 5>(0.02, 0.25, 0.50, 0.75, 0.98);
    var knot_ys = array<f32, 5>(
        develop_uniforms.curve_knots_y.x,
        develop_uniforms.curve_knots_y.y,
        develop_uniforms.curve_knots_y.z,
        develop_uniforms.curve_knots_y.w,
        develop_uniforms.split_meta.w,
    );
    for (var k: u32 = 0u; k < 5u; k = k + 1u) {
        let kx = knot_xs[k] * tex_w;
        let ky = clamp(knot_ys[k], 0.03, 0.97) * tex_h;
        let dx = in.position.x - kx;
        let dy = (tex_h - in.position.y) - ky;
        let r = 0.5 * sqrt(dx * dx + dy * dy);
        if r < 4.2 {
            let dot_fill = 1.0 - smoothstep(2.2, 3.2, r);
            let ring = 1.0 - smoothstep(3.0, 4.2, r);
            col = mix(col, vec3<f32>(0.06, 0.07, 0.09), ring);
            let modified = abs(knot_ys[k] - f32(k) * 0.25) > 0.0001;
            let marker = select(vec3<f32>(0.93, 0.92, 0.89), vec3<f32>(1.0, 0.318, 0.224), modified);
            col = mix(col, marker, dot_fill);
        }
    }

    return vec4<f32>(clamp(col, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}
