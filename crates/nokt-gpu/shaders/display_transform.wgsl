// Pass 2: Display Output Transform (ODT) + Before/After Split Compare + Non-Polluting Ruby Mask Overlay
//
// Final exit pass ONLY: converts scene-linear Rgba16Float into display-referred sRGB
// (IEC 61966-2-1). Pixel-exact ruby-red mask coverage renders strictly here so it NEVER
// contaminates Rgba16Float graded pixels or the Compute Histogram.
// Crisp HiDPI vector geometry handles (ellipse/gradient lines & resize knobs) are rendered
// in Slint's native vector UI layer at full display resolution for zero aliasing.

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

struct DisplayUniforms {
    matrix: vec4<f32>,
    perspective: vec4<f32>,
    radial: vec4<f32>,
    radius: vec4<f32>,
    output_mode: vec4<f32>,
    // x = compare_mode (0=After, 1=Split, 2=Before)
    // y = split_pos (0..1)
    // z = active_mask_slot (0 = none, 1..32 = mask index 0..31)
    // w = overlay_mode (0 = off, 1 = guides only, 2 = ruby mask overlay + guides)
    params: vec4<f32>,
}

@group(0) @binding(0)
var graded_texture: texture_2d<f32>;

@group(0) @binding(1)
var before_texture: texture_2d<f32>;

@group(0) @binding(2)
var<uniform> display_uniforms: DisplayUniforms;

@group(0) @binding(3)
var<storage, read> develop_uniforms: DevelopUniforms;

struct Monitor {
    matrix: array<vec4<f32>,3>,
    curves: array<vec4<f32>,512>,
    cube: array<vec4<f32>,35937>,
}
@group(0) @binding(4) var<storage,read> monitor: Monitor;

fn cube_at(p: vec3<u32>) -> vec4<f32> {
    return monitor.cube[p.x + 33u * (p.y + 33u * p.z)];
}

fn proof_color(wide: vec3<f32>) -> vec3<f32> {
    let p = sqrt(clamp(wide, vec3<f32>(0.0), vec3<f32>(1.0))) * 32.0;
    let a = vec3<u32>(floor(p));
    let b = vec3<u32>(ceil(p));
    let f = fract(p);
    let lo = mix(mix(cube_at(a), cube_at(vec3<u32>(b.x,a.yz)),f.x),
                 mix(cube_at(vec3<u32>(a.x,b.y,a.z)),cube_at(vec3<u32>(b.xy,a.z)),f.x),f.y);
    let hi = mix(mix(cube_at(vec3<u32>(a.xy,b.z)),cube_at(vec3<u32>(b.x,a.y,b.z)),f.x),
                 mix(cube_at(vec3<u32>(a.x,b.yz)),cube_at(b),f.x),f.y);
    let sample = mix(lo,hi,f.z);
    if monitor.matrix[1].w > 0.5 && (sample.w > 0.035 || any(wide < vec3<f32>(0.0)) || any(wide > vec3<f32>(1.0))) {
        return vec3<f32>(1.0,0.0,0.75);
    }
    return sample.rgb;
}

// Independent AI baseline developed texture (proposal.base through develop.wgsl).
// A 1x1 placeholder is bound whenever AI comparison is inactive so no full-size VRAM is used.
@group(0) @binding(5)
var ai_base_texture: texture_2d<f32>;

@group(0) @binding(6)
var coverage_texture: texture_2d<f32>;

fn target_linear(v: vec3<f32>) -> vec3<f32> {
    if display_uniforms.output_mode.y > 0.5 || monitor.matrix[0].w > 1.5 {
        return vec3<f32>(0.822462*v.r + 0.177538*v.g,
                         0.0331942*v.r + 0.9668058*v.g,
                         0.0170826*v.r + 0.0723974*v.g + 0.91052*v.b);
    }
    if monitor.matrix[0].w > 0.5 {
        return vec3<f32>(dot(monitor.matrix[0].xyz,v),dot(monitor.matrix[1].xyz,v),dot(monitor.matrix[2].xyz,v));
    }
    return v;
}

fn encode_channel(v: f32, channel: u32) -> f32 {
    if monitor.matrix[0].w < 0.5 { return linear_to_srgb_channel(v); }
    let x = sqrt(clamp(v,0.0,1.0)) * 511.0;
    let i = u32(x);
    return mix(monitor.curves[i][channel],monitor.curves[min(i+1u,511u)][channel],fract(x));
}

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

const LUMA_WEIGHTS: vec3<f32> = vec3<f32>(0.2126, 0.7152, 0.0722);

fn safe_smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    if abs(e1 - e0) <= 1e-6 {
        return select(0.0, 1.0, x >= e1);
    }
    let t = clamp((x - e0) / (e1 - e0), 0.0, 1.0);
    return t * t * (3.0 - 2.0 * t);
}

// Mirrors nokt_color::rendering::render_display_linear. Keep the ungraded
// Before view linear, and the histogram upstream of the display transform.
fn render_profile(rgb: vec3<f32>, profile: vec4<f32>) -> vec3<f32> {
    if profile.x == 0.0 { return target_linear(rgb); }
    let y = dot(rgb, LUMA_WEIGHTS);
    if y <= 1e-7 { return vec3<f32>(0.0); }
    if develop_uniforms.camera_chroma[0].w > 0.5 { return camera_render(rgb, y); }
    let x = profile.x * pow(y, profile.y);
    let mapped = x / (1.0 + x);
    let warm = clamp((rgb.r - rgb.g) / y * 4.0, 0.0, 1.0)
        * clamp((rgb.g - rgb.b) / y * 5.0, 0.0, 1.0);
    let sat = 1.0 + (profile.z - 1.0) * (1.0 - profile.w * warm);
    let delta = (rgb - vec3<f32>(y)) * (mapped / y) * sat;
    return compress_gamut(mapped, delta);
}

fn compress_gamut(mapped: f32, source_delta: vec3<f32>) -> vec3<f32> {
    // Compress only after conversion so P3 can retain colours outside sRGB.
    let delta = target_linear(source_delta);
    let peak = max(max(delta.r, delta.g), delta.b);
    let trough = min(min(delta.r, delta.g), delta.b);
    let load = max(peak / max(1.0 - mapped, 1e-6), -trough / max(mapped, 1e-8));
    var scale = 1.0;
    if load > 0.82 {
        let excess = load - 0.82;
        scale = (0.82 + 0.18 * excess / (0.18 + excess)) / load;
    }
    return vec3<f32>(mapped) + delta * scale;
}

fn camera_luminance(y: f32) -> f32 {
    let pos = (log2(y) + 12.0) * 2.0;
    if pos < 0.0 { return develop_uniforms.camera_tone[0].x * y * 4096.0; }
    if pos >= 31.0 {
        return 1.0 - (1.0 - develop_uniforms.camera_tone[7].w) * exp2((31.0 - pos) * 0.5);
    }
    let i = u32(pos);
    let j = i + 1u;
    return mix(develop_uniforms.camera_tone[i >> 2u][i & 3u],
               develop_uniforms.camera_tone[j >> 2u][j & 3u], fract(pos));
}

fn camera_render(rgb: vec3<f32>, y: f32) -> vec3<f32> {
    let mapped = camera_luminance(y);
    let v = vec3<f32>(rgb.r / y - 1.0, rgb.b / y - 1.0, 1.0);
    let r = dot(develop_uniforms.camera_chroma[0].xyz, v);
    let b = dot(develop_uniforms.camera_chroma[1].xyz, v);
    let g = -(0.2126 * r + 0.0722 * b) / 0.7152;
    return compress_gamut(mapped, vec3<f32>(r, g, b) * mapped);
}

fn linear_to_srgb_channel(v: f32) -> f32 {
    let c = clamp(v, 0.0, 1.0);
    if c <= 0.0031308 {
        return c * 12.92;
    }
    return 1.055 * pow(c, 1.0 / 2.4) - 0.055;
}

// The display and TIFF paths interpolate in scene linear light before encoding.
fn fetch(tex: texture_2d<f32>, pos: vec2<f32>) -> vec4<f32> {
    let p = clamp(pos, vec2<f32>(0.0), vec2<f32>(textureDimensions(tex)) - 1.0);
    let lo = vec2<i32>(floor(p));
    let hi = vec2<i32>(ceil(p));
    let f = fract(p);
    let a = textureLoad(tex, lo, 0);
    if all(lo == hi) { return a; }
    return mix(mix(a, textureLoad(tex, vec2<i32>(hi.x, lo.y), 0), f.x),
               mix(textureLoad(tex, vec2<i32>(lo.x, hi.y), 0), textureLoad(tex, hi, 0), f.x), f.y);
}

fn display_color(in: VertexOut) -> vec4<f32> {
    let src = vec2<f32>(textureDimensions(graded_texture));
    let d = display_uniforms;
    let dims = select(src, src.yx, d.perspective.w > 0.5);
    let q = (2.0 * in.position.xy / dims - 1.0) * d.perspective.z;
    let z = 1.0 + dot(q, d.perspective.xy);
    let p = vec2<f32>(dot(q,d.matrix.xy),dot(q,d.matrix.zw)) / z;
    let r = length(p*d.radius.xy);
    let m = p*d.radius.zw;
    let factor = 1.0 + dot(d.radial, vec4<f32>(r*r*r-1.0,r*r-1.0,r-1.0,dot(m,m)));
    let uv = (p * factor + 1.0)*0.5;
    var coord = uv * src - 0.5;
    if all(d.perspective.xy == vec2<f32>(0.0)) && d.perspective.z == 1.0 &&
       all(d.radial == vec4<f32>(0.0)) && (d.matrix.x == 0.0 || d.matrix.y == 0.0) {
        coord = round(coord);
    }
    let mode = display_uniforms.params.x;
    let split_pos = clamp(display_uniforms.params.y, 0.0, 1.0);

    let graded_px = fetch(graded_texture, coord);
    var linear_px = graded_px;
    var divider_alpha: f32 = 0.0;
    var show_on_pixel = true;
    // output_mode.w selects AI baseline (developed proposal.base) instead of the ungraded source.
    // Both sides of an AI comparison therefore share geometry and render_profile.
    let ai_baseline = display_uniforms.output_mode.w > 0.5;

    if mode >= 1.5 {
        if ai_baseline {
            linear_px = fetch(ai_base_texture, coord);
        } else {
            linear_px = fetch(before_texture, coord);
            show_on_pixel = false;
        }
    } else if mode >= 0.5 {
        let split_x = split_pos * dims.x;
        if in.position.x < split_x {
            if ai_baseline {
                linear_px = fetch(ai_base_texture, coord);
            } else {
                linear_px = fetch(before_texture, coord);
                show_on_pixel = false;
            }
        }
        let d_div = abs(in.position.x - split_x);
        divider_alpha = (1.0 - safe_smoothstep(0.35, 1.35, d_div)) * 0.80;
    }

    if d.output_mode.x > 0.5 { return graded_px; }
    let output_rgb = select(target_linear(linear_px.rgb), render_profile(linear_px.rgb, develop_uniforms.rendering), show_on_pixel);
    var srgb = vec3<f32>(
        encode_channel(output_rgb.r,0u),
        encode_channel(output_rgb.g,1u),
        encode_channel(output_rgb.b,2u),
    );

    if monitor.matrix[0].w > 1.5 { srgb = proof_color(output_rgb); }
    if display_uniforms.output_mode.z > 0.5 {
        if any(output_rgb > vec3<f32>(1.0)) {
            srgb = vec3<f32>(0.95, 0.17, 0.14);
        } else if all(output_rgb < vec3<f32>(0.002)) {
            srgb = vec3<f32>(0.18, 0.42, 0.95);
        }
    }

    // Warp coverage and photo identically. Neither alpha nor the histogram is modified.
    if show_on_pixel && develop_uniforms.mask_meta.w > 0.5 {
        let coverage = fetch(coverage_texture, coord).r;
        srgb = mix(srgb, vec3<f32>(0.90, 0.22, 0.26), coverage * 0.45);
    }

    if divider_alpha > 0.0 {
        srgb = mix(srgb, vec3<f32>(0.90, 0.92, 0.96), divider_alpha);
    }

    return vec4<f32>(srgb, clamp(linear_px.a, 0.0, 1.0));
}

@fragment
fn fs_display_srgb(in: VertexOut) -> @location(0) vec4<f32> {
    return display_color(in);
}

@fragment
fn fs_display16(in: VertexOut) -> @location(0) vec4<u32> {
    return vec4<u32>(round(clamp(display_color(in),vec4<f32>(0.0),vec4<f32>(1.0))*65535.0));
}
