// Pass 3: Zero-Copy GPU Histogram Renderer (VRAM Storage Buffer -> Rgba8Unorm Texture)
//
// Renders the 256-bin R/G/B/Luma compute histogram directly on the GPU into a lightweight
// display texture imported via `slint::Image::try_from(wgpu::Texture)` — strictly zero CPU readback.

struct HistogramDrawUniforms {
    // x = total_pixels, y = texture width, z = texture height, w = light background
    params: vec4<f32>,
}

@group(0) @binding(0)
var<storage, read> histogram_bins: array<u32, 1024>;

@group(0) @binding(1)
var<uniform> draw_uniforms: HistogramDrawUniforms;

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

fn sample_smoothed_height(channel_offset: u32, bin: u32, total_pixels: f32) -> f32 {
    let prev_bin = select(bin - 1u, 0u, bin == 0u);
    let next_bin = select(bin + 1u, 255u, bin >= 255u);

    let c0 = f32(histogram_bins[channel_offset + prev_bin]);
    let c1 = f32(histogram_bins[channel_offset + bin]);
    let c2 = f32(histogram_bins[channel_offset + next_bin]);
    let smoothed = 0.25 * c0 + 0.50 * c1 + 0.25 * c2;

    // Perceptual log compression anchored to average bin density so spikes never crush midtones.
    let ref_scale = max(total_pixels / 44.0, 1.0);
    let normalized = log2(1.0 + (smoothed / ref_scale) * 14.0) / log2(15.0);
    return clamp(normalized * 0.92, 0.0, 0.96);
}

// On white, adding light would clip every channel. Interpolate the eight possible
// overlaps so the result is independent of draw order, including at antialiased edges.
fn light_fills(paper: vec3<f32>, rgb: vec3<f32>) -> vec3<f32> {
    let red = vec3<f32>(0.90, 0.35, 0.34);
    let green = vec3<f32>(0.20, 0.66, 0.40);
    let blue = vec3<f32>(0.27, 0.51, 0.90);
    let yellow = vec3<f32>(0.84, 0.60, 0.12);
    let magenta = vec3<f32>(0.69, 0.40, 0.77);
    let cyan = vec3<f32>(0.13, 0.62, 0.69);
    let neutral = vec3<f32>(0.44, 0.48, 0.54);
    let rg = mix(mix(paper, red, rgb.r), mix(green, yellow, rgb.r), rgb.g);
    let rgb_all = mix(mix(blue, magenta, rgb.r), mix(cyan, neutral, rgb.r), rgb.g);
    return mix(rg, rgb_all, rgb.b);
}

@fragment
fn fs_draw_histogram(in: VertexOut) -> @location(0) vec4<f32> {
    let total_pixels = max(draw_uniforms.params.x, 1.0);
    let tex_w = max(draw_uniforms.params.y, 1.0);
    let tex_h = max(draw_uniforms.params.z, 1.0);

    let u = clamp(in.position.x / tex_w, 0.0, 1.0);
    // y=0 at bottom of graph, y=1 at top of graph.
    let y_norm = clamp(1.0 - (in.position.y / tex_h), 0.0, 1.0);
    let bin = min(u32(u * 256.0), 255u);

    let light = draw_uniforms.params.w > 0.5;
    var col = select(vec3<f32>(0.129, 0.129, 0.125), vec3<f32>(1.0), light);
    let guide = select(vec3<f32>(0.012, 0.012, 0.011), vec3<f32>(-0.045), light);
    let px_x = in.position.x;
    let px_y = in.position.y;

    // 4 vertical zone guides (20%, 40%, 60%, 80%)
    for (var i: u32 = 1u; i <= 4u; i = i + 1u) {
        let gx = f32(i) * 0.2 * tex_w;
        if abs(px_x - gx) < 0.65 {
            col += guide;
        }
    }
    // 2 horizontal guides (33%, 66%)
    if abs(px_y - tex_h * 0.33) < 0.6 || abs(px_y - tex_h * 0.66) < 0.6 {
        col += guide;
    }

    let h_r = sample_smoothed_height(0u, bin, total_pixels);
    let h_g = sample_smoothed_height(256u, bin, total_pixels);
    let h_b = sample_smoothed_height(512u, bin, total_pixels);
    let h_l = sample_smoothed_height(768u, bin, total_pixels);

    let aa = 1.2 / tex_h;
    let fill_r = 1.0 - smoothstep(h_r - aa, h_r + aa, y_norm);
    let fill_g = 1.0 - smoothstep(h_g - aa, h_g + aa, y_norm);
    let fill_b = 1.0 - smoothstep(h_b - aa, h_b + aa, y_norm);
    let fill_l = 1.0 - smoothstep(h_l - aa, h_l + aa, y_norm);

    // Subtle vertical gradient falloff inside fills for clean darkroom legibility.
    let shade = 0.55 + 0.45 * clamp(y_norm / 0.85, 0.0, 1.0);

    if light {
        let ink = light_fills(col, vec3<f32>(fill_r, fill_g, fill_b));
        col = mix(col, ink, 0.55 + 0.4 * shade);
        col = mix(col, vec3<f32>(0.17, 0.20, 0.25), fill_l * 0.16);
    } else {
        col = col + vec3<f32>(0.68, 0.16, 0.16) * (fill_r * 0.52 * shade);
        col = col + vec3<f32>(0.16, 0.62, 0.30) * (fill_g * 0.52 * shade);
        col = col + vec3<f32>(0.18, 0.42, 0.78) * (fill_b * 0.56 * shade);
        col = col + vec3<f32>(0.24, 0.25, 0.28) * (fill_l * 0.25);
    }

    // Crisp monochrome Luma ridge stroke.
    let stroke_w = 1.35 / tex_h;
    let luma_stroke = 1.0 - smoothstep(0.0, stroke_w, abs(y_norm - h_l));
    if h_l > 0.005 {
        let ridge = select(vec3<f32>(0.85, 0.88, 0.93), vec3<f32>(0.08, 0.10, 0.14), light);
        col = mix(col, ridge, luma_stroke * select(0.85, 1.0, light));
    }

    // Subtle clipping wall highlight when extreme shadows (bin 0) or highlights (bin 255) clip.
    if bin == 0u && y_norm > 0.88 && f32(histogram_bins[768u]) > total_pixels * 0.015 {
        col = select(mix(col, vec3<f32>(0.36, 0.62, 0.92), 0.7), vec3<f32>(0.07, 0.29, 0.77), light);
    }
    if bin == 255u && y_norm > 0.88 && f32(histogram_bins[768u + 255u]) > total_pixels * 0.015 {
        col = select(mix(col, vec3<f32>(0.92, 0.38, 0.32), 0.7), vec3<f32>(0.80, 0.14, 0.10), light);
    }

    return vec4<f32>(clamp(col, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}
