// Pass 1: Complete 9-Stage Scene-Linear 16-bit Float Develop Shader (Rgba16Float -> Rgba16Float)
//
// Shared identically between real-time zero-copy preview and full-resolution export.
// Operates strictly in scene-linear working space (no display gamma applied here) and
// matches `nokt-color::evaluate_develop_linear_at_uv` pixel-for-pixel.

struct MaskUniforms {
    // [kind (0=Linear, 1=Radial, 2=Luma), enabled (0/1), inverted (0/1), opacity (0..1)]
    header: vec4<f32>,
    // Linear: [start_x, start_y, end_x, end_y]; Radial: [cx, cy, rx, ry]; Luma: [min, max, 0, 0]
    geom_a: vec4<f32>,
    // [feather (0..1), 0, 0, 0]
    geom_b: vec4<f32>,
    // [exp_gain (2^ev), contrast_slope, highlights (-1..1), shadows (-1..1)]
    adj_tone: vec4<f32>,
    // [wb_r, wb_g, wb_b, saturation (-1..1)]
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

@group(0) @binding(0)
var src_texture: texture_2d<f32>;

@group(0) @binding(1)
var<storage, read> uniforms: DevelopUniforms;
@group(0) @binding(2) var optical_sampler: sampler;
@group(0) @binding(3) var lut_texture: texture_2d<f32>;
// Aliases the immutable source unless the optional linear correction pass ran.
@group(0) @binding(4) var detail_source: texture_2d<f32>;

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
const MIDDLE_GRAY: f32 = 0.18;

// WGSL-safe smoothstep supporting both ascending (e0 < e1) and descending (e0 > e1) edges.
fn safe_smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    if abs(e1 - e0) <= 1e-6 {
        return select(0.0, 1.0, x >= e1);
    }
    let t = clamp((x - e0) / (e1 - e0), 0.0, 1.0);
    return t * t * (3.0 - 2.0 * t);
}

fn linear_luma(rgb: vec3<f32>) -> f32 {
    return dot(rgb, LUMA_WEIGHTS);
}

fn rgb_hue_deg_and_sat(rgb: vec3<f32>) -> vec2<f32> {
    let max_c = max(rgb.r, max(rgb.g, rgb.b));
    let min_c = min(rgb.r, min(rgb.g, rgb.b));
    let delta = max_c - min_c;
    if max_c <= 1e-6 || delta <= 1e-6 {
        return vec2<f32>(0.0, 0.0);
    }
    let sat = clamp(delta / max_c, 0.0, 1.0);
    var hue: f32 = 0.0;
    if abs(max_c - rgb.r) <= 1e-7 {
        let seg = (rgb.g - rgb.b) / delta;
        hue = seg - 6.0 * floor(seg / 6.0);
    } else if abs(max_c - rgb.g) <= 1e-7 {
        hue = (rgb.b - rgb.r) / delta + 2.0;
    } else {
        hue = (rgb.r - rgb.g) / delta + 4.0;
    }
    hue = hue * 60.0;
    if hue < 0.0 {
        hue = hue + 360.0;
    }
    return vec2<f32>(hue, sat);
}

// Match nokt-color grading/hsl.rs, including the red/magenta wrap.
fn hsl_adjustment(hue: f32) -> vec3<f32> {
    let centers = array<f32, 8>(0.0, 30.0, 60.0, 120.0, 180.0, 225.0, 275.0, 320.0);
    var sum = vec3<f32>(0.0);
    var total = 0.0;
    for (var i = 0u; i < 8u; i++) {
        let d = abs(hue - centers[i]);
        let x = min(d, 360.0 - d) / 70.0;
        let t = max(1.0 - x*x, 0.0);
        let w = t*t*t;
        sum += uniforms.hsl_bands[i].xyz * w;
        total += w;
    }
    return sum / total;
}

fn luminance_weight(rgb: vec3<f32>) -> f32 {
    let diff = rgb - rgb.gbr;
    let chroma_sq = 0.5 * dot(diff, diff);
    let half_mean = max(rgb.r + rgb.g + rgb.b, 0.0) / 6.0;
    return chroma_sq / max(chroma_sq + half_mean * half_mean, 1e-12);
}

fn rotate_hue_linear(rgb: vec3<f32>, angle_rad: f32) -> vec3<f32> {
    if abs(angle_rad) <= 1e-6 {
        return rgb;
    }
    let c = cos(angle_rad);
    let s = sin(angle_rad);
    let k = vec3<f32>(0.57735027);
    let rotated = rgb * c + cross(k, rgb) * s + k * dot(k, rgb) * (1.0 - c);
    return max(rotated, vec3<f32>(0.0));
}

fn sample_curve_lut(x: f32) -> f32 {
    let scaled = clamp(x, 0.0, 1.0) * 255.0;
    let i0 = min(u32(floor(scaled)), 255u);
    let i1 = min(i0 + 1u, 255u);
    let frac = scaled - f32(i0);
    let v0 = uniforms.curve_lut[i0 >> 2u][i0 & 3u];
    let v1 = uniforms.curve_lut[i1 >> 2u][i1 & 3u];
    return v0 + (v1 - v0) * frac;
}

fn apply_tone_curve_channel(linear_val: f32) -> f32 {
    let v = max(linear_val, 0.0);
    let top_slope = uniforms.grading_flags.w;
    let white_linear = uniforms.split_meta.z;
    if v > 1.0 {
        return max(white_linear + (v - 1.0) * top_slope, 0.0);
    }
    let perceptual = pow(v, 1.0 / 2.2);
    let mapped = max(sample_curve_lut(perceptual), 0.0);
    return pow(mapped, 2.2);
}

fn mask_word(index: u32) -> f32 {
    return bitcast<f32>(uniforms.mask_data[index]);
}

// Each 16-capsule block starts with a conservative UV bounding box. Signed
// radii allow paint, erase and repaint in the original gesture order.
fn brush_alpha(uv: vec2<f32>, m: MaskUniforms) -> f32 {
    let scale = vec2<f32>(uniforms.mask_meta.y, 1.0);
    let n = u32(m.geom_a.y);
    let inner = 1.0 - max(m.geom_b.x, 0.02);
    var alpha = 0.0;
    for (var start = 0u; start < n; start += 16u) {
        let block = u32(m.adj_detail.w) + start * 5u + (start / 16u) * 4u;
        if uv.x < mask_word(block) || uv.y < mask_word(block+1u)
            || uv.x > mask_word(block+2u) || uv.y > mask_word(block+3u) {
            continue;
        }
        for (var j = 0u; j < min(16u, n-start); j++) {
            let i = block + 4u + j*5u;
            let a = vec2<f32>(mask_word(i), mask_word(i+1u));
            let b = vec2<f32>(mask_word(i+2u), mask_word(i+3u));
            let radius = mask_word(i+4u);
            let delta = (b - a) * scale;
            let p = (uv - a) * scale;
            let offset = p - delta * clamp(dot(p, delta) / max(dot(delta, delta), 1e-9), 0.0, 1.0);
            let paint = 1.0 - safe_smoothstep(inner, 1.0, length(offset) / abs(radius));
            alpha = select(max(alpha, paint), min(alpha, 1.0-paint), radius < 0.0);
        }
    }
    return alpha;
}

fn matte_pixel(m: MaskUniforms, x: u32, y: u32) -> f32 {
    let i = y * u32(m.geom_a.x) + x;
    let word = uniforms.mask_data[u32(m.adj_detail.w) + (i >> 2u)];
    return f32((word >> ((i & 3u) * 8u)) & 255u) / 255.0;
}

fn semantic_alpha(uv: vec2<f32>, m: MaskUniforms) -> f32 {
    let p = clamp(uv*m.geom_a.xy - 0.5, vec2<f32>(0.0), m.geom_a.xy - 1.0);
    let lo = vec2<u32>(floor(p));
    let hi = vec2<u32>(ceil(p));
    let f = fract(p);
    return mix(mix(matte_pixel(m,lo.x,lo.y),matte_pixel(m,hi.x,lo.y),f.x),
               mix(matte_pixel(m,lo.x,hi.y),matte_pixel(m,hi.x,hi.y),f.x), f.y);
}

fn eval_mask_alpha(uv: vec2<f32>, luma: f32, source: vec3<f32>, m: MaskUniforms) -> f32 {
    if m.header.y < 0.5 || m.header.w <= 1e-5 {
        return 0.0;
    }
    let kind = m.header.x;
    var raw: f32 = 0.0;

    if kind < 0.5 {
        // Linear Gradient from geom_a.xy to geom_a.zw
        let a = m.geom_a.xy;
        let ab = m.geom_a.zw - a;
        let len_sq = dot(ab, ab);
        if len_sq <= 1e-6 {
            raw = 1.0;
        } else {
            let proj = clamp(dot(uv - a, ab) / len_sq, 0.0, 1.0);
            raw = 1.0 - (proj * proj * (3.0 - 2.0 * proj));
        }
    } else if kind < 1.5 {
        // Isotropic Rotated Elliptical Radial Gradient (true Euclidean rotation in pixel space)
        let a = max(uniforms.mask_meta.y, 0.01);
        let px = (uv.x - m.geom_a.x) * a;
        let py = uv.y - m.geom_a.y;
        let cos_t = m.geom_b.y;
        let sin_t = m.geom_b.z;
        let lx = px * cos_t + py * sin_t;
        let ly = -px * sin_t + py * cos_t;
        let radii = max(vec2<f32>(m.geom_a.z * a, m.geom_a.w), vec2<f32>(1e-4));
        let d = length(vec2<f32>(lx, ly) / radii);
        let feather = clamp(m.geom_b.x, 0.02, 1.0);
        let inner = 1.0 - feather;
        raw = 1.0 - safe_smoothstep(inner, 1.0, d);
    } else if kind > 4.5 {
        raw = semantic_alpha(uv, m);
    } else if kind > 3.5 {
        var distance_ratio: f32;
        let picked = max(m.geom_a.xyz, vec3<f32>(0.0));
        let picked_sum = picked.x + picked.y + picked.z;
        let c = max(source, vec3<f32>(0.0));
        let c_sum = c.x + c.y + c.z;
        if picked_sum <= 1e-6 || c_sum <= 1e-6 {
            distance_ratio = 1e6;
        } else {
            distance_ratio = length(c / c_sum - picked / picked_sum) / max(m.geom_a.w, 1e-4);
        }
        raw = 1.0 - safe_smoothstep(1.0-max(m.geom_b.x,0.02),1.0,distance_ratio);
    } else if kind > 2.5 {
        raw = brush_alpha(uv, m);
    } else {
        // Perceptual Luminance Range Mask
        let l = max(luma, 0.0);
        let t = clamp(l / (l + MIDDLE_GRAY), 0.0, 1.0);
        let lo = m.geom_a.x;
        let hi = m.geom_a.y;
        let f = max(m.geom_b.x * 0.35, 0.01);
        let in_lo = select(safe_smoothstep(lo - f, lo + f, t), 1.0, lo <= 0.001);
        let in_hi = select(1.0 - safe_smoothstep(hi - f, hi + f, t), 1.0, hi >= 0.999);
        raw = clamp(in_lo * in_hi, 0.0, 1.0);
    }

    if m.header.z > 0.5 {
        raw = 1.0 - raw;
    }
    return clamp(raw * m.header.w, 0.0, 1.0);
}

// Signed linear sRGB retains wide-gamut colours. Rotate and scale Oklab
// chroma at fixed lightness only when a colour control is engaged.
fn perceptual_mix(rgb: vec3<f32>, angle: f32, scale: f32) -> vec3<f32> {
    let lms = vec3<f32>(
        dot(rgb, vec3<f32>(0.41222146, 0.53633255, 0.051445995)),
        dot(rgb, vec3<f32>(0.2119035, 0.6806995, 0.10739696)),
        dot(rgb, vec3<f32>(0.08830246, 0.28171885, 0.6299787)));
    let v = sign(lms) * pow(abs(lms), vec3<f32>(1.0 / 3.0));
    let light = dot(v, vec3<f32>(0.21045426, 0.7936178, -0.004072047));
    let a = dot(v, vec3<f32>(1.9779985, -2.4285922, 0.4505937));
    let b = dot(v, vec3<f32>(0.025904037, 0.78277177, -0.80867577));
    let u = (a * cos(angle) - b * sin(angle)) * scale;
    let w = (a * sin(angle) + b * cos(angle)) * scale;
    let t = vec3<f32>(light + 0.39633778*u + 0.21580376*w,
        light - 0.105561346*u - 0.06385417*w, light - 0.08948418*u - 1.2914855*w);
    let c = t*t*t;
    return vec3<f32>(
        dot(c, vec3<f32>(4.0767417, -3.3077116, 0.23096994)),
        dot(c, vec3<f32>(-1.268438, 2.6097574, -0.3413194)),
        dot(c, vec3<f32>(-0.0041960863, -0.7034186, 1.7076147)));
}

fn luma_contrast(rgb: vec3<f32>, pivot: f32, slope: f32) -> vec3<f32> {
    return rgb * pow(max(linear_luma(rgb), 1e-6) / pivot, slope - 1.0);
}

fn apply_local_mask_layer(rgb: vec3<f32>, coord: vec2<i32>, m: MaskUniforms, alpha: f32) -> vec3<f32> {
    if alpha <= 1e-5 {
        return rgb;
    }

    let wide = uniforms.mask_meta.z > 0.5;
    let lower_bound = vec3<f32>(select(0.0, -65504.0, wide));
    var delta = 0.0;
    if any(abs(m.adj_detail.xyz) > vec3<f32>(1e-6)) {
        let center = source_tap_luma(coord);
        delta = finishing_luma(coord, center, m.adj_detail.xyz) - center;
    }
    var local = max((rgb + vec3<f32>(delta)) * m.adj_color.xyz * m.adj_tone.x, lower_bound);

    let highlights = m.adj_tone.z;
    let shadows = m.adj_tone.w;
    let whites = m.adj_range.x;
    let blacks = m.adj_range.y;
    if abs(highlights) > 1e-6 || abs(shadows) > 1e-6 || abs(whites) > 1e-6 || abs(blacks) > 1e-6 {
        let luma = max(linear_luma(local), 0.0);
        let t = clamp(luma / (luma + MIDDLE_GRAY), 0.0, 1.0);
        let w_shd = safe_smoothstep(0.58, 0.05, t);
        let w_hgh = safe_smoothstep(0.42, 0.92, t);
        let w_blk = safe_smoothstep(0.38, 0.0, t);
        let w_wht = safe_smoothstep(0.25, 0.98, t);
        let gain = exp2(shadows * 1.6 * w_shd + highlights * 1.8 * w_hgh
            + whites * 1.2 * w_wht + blacks * 1.6 * w_blk);
        let toe = max(blacks,0.0) * 0.012 * w_blk * w_blk;
        local = max(local * gain + vec3<f32>(toe), lower_bound);
    }

    let slope = m.adj_tone.y;
    if abs(slope - 1.0) > 1e-6 {
        if wide {
            local = luma_contrast(local, MIDDLE_GRAY, slope);
        } else {
            let r = select(0.0, MIDDLE_GRAY * pow(local.r / MIDDLE_GRAY, slope), local.r > 0.0);
            let g = select(0.0, MIDDLE_GRAY * pow(local.g / MIDDLE_GRAY, slope), local.g > 0.0);
            let b = select(0.0, MIDDLE_GRAY * pow(local.b / MIDDLE_GRAY, slope), local.b > 0.0);
            local = vec3<f32>(r, g, b);
        }
    }

    if abs(m.adj_range.z) > 1e-6 {
        local = max(perceptual_mix(local, m.adj_range.z, 1.0), lower_bound);
    }
    let sat = m.adj_color.w;
    if abs(sat) > 1e-6 {
        let luma = linear_luma(local);
        let scale = max(1.0 + sat, 0.0);
        local = max(mix(vec3<f32>(luma), local, scale), lower_bound);
    }

    return max(mix(rgb, local, alpha), lower_bound);
}

// Match nokt_color::detail. Sample colour planes before mixing channels
// (including monochrome). Clamp taps to the image rather than sampling black.
fn shifted_channel(coord: vec2<i32>, shift: vec2<f32>, channel: u32) -> f32 {
    // Match the CPU reference even on hardware with 8-bit subtexel weights.
    let offset = round(shift * 256.0) / 256.0;
    let uv = (vec2<f32>(coord) + 0.5 + offset) / vec2<f32>(textureDimensions(src_texture));
    return textureSampleLevel(src_texture, optical_sampler, uv, 0.0)[channel];
}

fn align_channels(coord: vec2<i32>, rgb: vec3<f32>) -> vec3<f32> {
    let offset = vec2<f32>(coord) + 0.5 - vec2<f32>(textureDimensions(src_texture)) * 0.5;
    var v = rgb;
    var delta = uniforms.optics.xy;
    let red = uniforms.lens_profile[0];
    if red.w > 0.0 {
        let blue = uniforms.lens_profile[1];
        let size = textureDimensions(src_texture);
        let r = length(offset) * 2.0 * red.w / f32(min(size.x, size.y));
        delta += vec2<f32>(red.x + r*(red.y + red.z*r), blue.x + r*(blue.y + blue.z*r));
    }
    if delta.x != 0.0 { v.r = shifted_channel(coord, offset * delta.x, 0u); }
    if delta.y != 0.0 { v.b = shifted_channel(coord, offset * delta.y, 2u); }
    return v;
}

// Stage 0: work on the immutable aligned source before any WB, exposure or detail.
fn aligned_tap(pos: vec2<i32>) -> vec3<f32> {
    let p = clamp(pos, vec2<i32>(0), vec2<i32>(textureDimensions(src_texture)) - 1);
    return align_channels(p, textureLoad(src_texture, p, 0).rgb);
}

fn fringe_chroma(c: vec3<f32>) -> vec2<f32> {
    return max(vec2<f32>(min(c.r, c.b) - c.g, c.g - max(c.r, c.b)), vec2<f32>(0.0));
}

fn suppress_fringe(coord: vec2<i32>, rgb: vec3<f32>) -> vec3<f32> {
    let excess = fringe_chroma(rgb);
    let idx = select(0u, 1u, excess.y > 0.0);
    let amount = uniforms.correction[idx];
    if amount == 0.0 || excess[idx] <= 1e-6 { return rgb; }
    let y = linear_luma(rgb);
    let offsets = array<vec2<i32>,4>(vec2<i32>(-1,0),vec2<i32>(1,0),vec2<i32>(0,-1),vec2<i32>(0,1));
    var avg = 0.0;
    var delta = 0.0;
    for (var i = 0u; i < 4u; i++) {
        let n = aligned_tap(coord + offsets[i]);
        avg += fringe_chroma(n)[idx] * 0.25;
        delta = max(delta, abs(linear_luma(n) - y));
    }
    let edge = smoothstep(0.12, 0.55, delta / (abs(y) + 0.04));
    let peak = smoothstep(0.08, 0.50, 1.0 - avg / excess[idx]);
    return mix(rgb, vec3<f32>(y), amount * edge * peak);
}

fn heal_offset(center: vec2<i32>, offset: vec2<i32>, radius: f32) -> vec3<f32> {
    let d = 0.70710677;
    let ring = array<vec2<f32>,8>(
        vec2<f32>(1,0), vec2<f32>(-1,0), vec2<f32>(0,1), vec2<f32>(0,-1),
        vec2<f32>(d,d), vec2<f32>(-d,d), vec2<f32>(d,-d), vec2<f32>(-d,-d));
    var shift = vec3<f32>(0.0);
    for (var i = 0u; i < 8u; i++) {
        let p = center + vec2<i32>(round(ring[i] * radius));
        shift += (aligned_tap(p) - aligned_tap(p + offset)) * 0.125;
    }
    return shift;
}

fn optical_sample(coord: vec2<i32>, rgb: vec3<f32>) -> vec3<f32> {
    var result = align_channels(coord, rgb);
    if any(uniforms.correction.xy > vec2<f32>(0.0)) {
        result = suppress_fringe(coord, result);
    }
    let count = min(u32(uniforms.correction.z), 64u);
    let dims = vec2<f32>(textureDimensions(src_texture));
    for (var i = 0u; i < count; i++) {
        let anchors = uniforms.repairs[i][0];
        let settings = uniforms.repairs[i][1];
        let delta = vec2<f32>(coord) + 0.5 - anchors.xy * dims;
        let r = max(settings.x * dims.y, 0.5);
        if dot(delta, delta) >= r*r || settings.z <= 0.0 { continue; }
        let offset = vec2<i32>(round((anchors.zw - anchors.xy) * dims));
        var donor = aligned_tap(coord + offset);
        if settings.w > 0.5 {
            donor += heal_offset(vec2<i32>(floor(anchors.xy * dims)), offset, max(r+1.0,2.0));
        }
        let alpha = settings.z * (1.0 - smoothstep(1.0-max(settings.y,0.001), 1.0, length(delta)/r));
        result = mix(result, donor, alpha);
    }
    return result;
}

// Calculate repairs and fringe suppression once, including for every later filter tap.
@fragment
fn fs_correct_source(in: VertexOut) -> @location(0) vec4<f32> {
    let pos = vec2<i32>(in.position.xy);
    let pixel = textureLoad(src_texture, pos, 0);
    let rgb = clamp(optical_sample(pos, pixel.rgb), vec3<f32>(-65504.0), vec3<f32>(65504.0));
    return vec4<f32>(rgb, pixel.a);
}

fn source_tap_luma(pos: vec2<i32>) -> f32 {
    let limit = vec2<i32>(textureDimensions(src_texture)) - vec2<i32>(1);
    let p = clamp(pos, vec2<i32>(0), limit);
    return linear_luma(textureLoad(detail_source, p, 0).rgb);
}

fn finishing_luma(coord: vec2<i32>, center_luma: f32, settings: vec3<f32>) -> f32 {
    let clarity = settings.x;
    let texture = settings.y;
    let dehaze = settings.z;
    if abs(clarity) <= 1e-6 && abs(texture) <= 1e-6 && abs(dehaze) <= 1e-6 {
        return center_luma;
    }
    var result = center_luma;
    if abs(texture) > 1e-6 {
        var sum = 0.0;
        sum += source_tap_luma(coord + vec2<i32>(2, 0));
        sum += source_tap_luma(coord + vec2<i32>(0, 2));
        sum += source_tap_luma(coord + vec2<i32>(-2, 0));
        sum += source_tap_luma(coord + vec2<i32>(0, -2));
        sum += source_tap_luma(coord + vec2<i32>(2, 2));
        sum += source_tap_luma(coord + vec2<i32>(-2, 2));
        sum += source_tap_luma(coord + vec2<i32>(2, -2));
        sum += source_tap_luma(coord + vec2<i32>(-2, -2));
        result += (result - sum / 8.0) * texture * 0.8;
    }
    if abs(clarity) > 1e-6 || abs(dehaze) > 1e-6 {
        let dims = vec2<i32>(textureDimensions(src_texture));
        let radius = i32(clamp(f32(min(dims.x, dims.y)) / 64.0, 4.0, 64.0));
        var sum = 0.0;
        var dark = max(result, 0.0);
        var v = source_tap_luma(coord + vec2<i32>(radius, 0));
        sum += v; dark = min(dark, v);
        v = source_tap_luma(coord + vec2<i32>(0, radius));
        sum += v; dark = min(dark, v);
        v = source_tap_luma(coord + vec2<i32>(-radius, 0));
        sum += v; dark = min(dark, v);
        v = source_tap_luma(coord + vec2<i32>(0, -radius));
        sum += v; dark = min(dark, v);
        v = source_tap_luma(coord + vec2<i32>(radius, radius));
        sum += v; dark = min(dark, v);
        v = source_tap_luma(coord + vec2<i32>(-radius, radius));
        sum += v; dark = min(dark, v);
        v = source_tap_luma(coord + vec2<i32>(radius, -radius));
        sum += v; dark = min(dark, v);
        v = source_tap_luma(coord + vec2<i32>(-radius, -radius));
        sum += v; dark = min(dark, v);
        let blur = sum / 8.0;
        if abs(clarity) > 1e-6 {
            let positive = max(result, 0.0);
            let t = clamp(positive / (positive + 0.18), 0.0, 1.0);
            let mid = 4.0 * t * (1.0 - t);
            result += (result - blur) * clarity * 1.5 * mid;
        }
        if abs(dehaze) > 1e-6 {
            let veil = (0.04 + 0.25 * clamp(dark, 0.0, 1.0)) * max(dehaze, 0.0);
            let gain = max(1.0 + 0.3 * dehaze, 0.1);
            result = (result - veil) * gain + max(-dehaze, 0.0) * 0.08;
        }
    }
    return result;
}

// Feature order and shared MLP weights follow nokt_color::detail::learned_luma.
fn learned_luma(y: f32, base: f32, scale: f32, stats: vec3<f32>) -> f32 {
    let mean = stats.x / stats.z;
    let features = vec4<f32>(min(abs(mean)/scale, 4.0), min(sqrt(stats.y/stats.z)/scale, 4.0),
                             abs(base-y)/scale, 1.0);
    var z = uniforms.denoiser[5].x;
    for (var k = 0; k < 4; k++) {
        z += max(dot(uniforms.denoiser[k], features), 0.0) * uniforms.denoiser[4][k];
    }
    return mix(base, y+mean, 1.0 / (1.0 + exp(-z)));
}

fn spatial_filter(coord: vec2<i32>, center: vec3<f32>) -> vec3<f32> {
    let noise = uniforms.noise.xy;
    let sharp = uniforms.sharpen;
    if all(noise == vec2<f32>(0.0)) && sharp.x == 0.0
        && all(abs(uniforms.finishing.xyz) <= vec3<f32>(1e-6)) { return center; }
    let limit = vec2<i32>(textureDimensions(src_texture)) - 1;
    let y = linear_luma(center);
    let scale = 0.012 + 0.14 * sqrt(max(y,0.0));
    let strength = max(noise, vec2<f32>(0.12)) * scale;
    var weights = vec2<f32>(1.0);
    var stats = vec3<f32>(0.0, 0.0, 1.0);
    var denoised_y = y;
    var chroma = center - y;
    var low = y;
    var high = y;
    var blur_sum = y;
    var blur_weight = 1.0;
    let reach = select(2, 3, sharp.x > 0.0);
    for (var j = -reach; j <= reach; j++) {
        for (var i = -reach; i <= reach; i++) {
            if i == 0 && j == 0 { continue; }
            let pos = clamp(coord + vec2<i32>(i,j), vec2<i32>(0), limit);
            let pixel = textureLoad(detail_source, pos, 0);
            let v = pixel.rgb;
            let l = linear_luma(v);
            let r2 = f32(i*i+j*j);
            let delta = (l-y) / strength;
            let spatial = select(0.0, exp2(-0.45 * r2), max(abs(i),abs(j)) <= 2);
            let alpha = clamp(pixel.a,0.0,1.0);
            if spatial > 0.0 {
                stats += alpha * vec3<f32>(l-y, (l-y)*(l-y), 1.0);
            }
            let w = spatial * alpha / (1.0 + vec2<f32>(4.0,1.0) * delta * delta);
            weights += w;
            denoised_y += l * w.x;
            chroma += (v-l) * w.y;
            low = min(low,l);
            high = max(high,l);
            let gaussian = exp2(-0.7213475 * r2 / (sharp.y * sharp.y)) * clamp(pixel.a,0.0,1.0);
            blur_sum += gaussian * l;
            blur_weight += gaussian;
        }
    }
    var result_y = y;
    if noise.x > 0.0 {
        result_y = mix(y, learned_luma(y, denoised_y / weights.x, strength.x, stats), noise.x);
    }
    let result_chroma = mix(center-y, chroma/weights.y, noise.y);
    let edge = (high-low) / scale;
    let mask = mix(1.0, smoothstep(0.4, 2.6, edge), sharp.w);
    let residual = result_y - blur_sum / blur_weight;
    let texture_weight = mix(smoothstep(0.0, 0.45, abs(residual)/scale), 1.0, sharp.z);
    result_y = clamp(result_y + sharp.x * mask * texture_weight * residual,
                     low - 0.2*(high-low), high + 0.2*(high-low));
    result_y = finishing_luma(coord, result_y, uniforms.finishing.xyz);
    return result_chroma + result_y;
}

fn lut_fetch(r: i32, g: i32, b: i32, n: i32) -> vec3<f32> {
    return textureLoad(lut_texture, vec2<i32>(r, b * n + g), 0).rgb;
}

fn apply_lut(rgb: vec3<f32>) -> vec3<f32> {
    if uniforms.lut.y < 0.5 || uniforms.lut.x <= 1e-5 {
        return rgb;
    }
    let n = i32(textureDimensions(lut_texture).x);
    let scale = f32(max(n - 1, 1));
    let c = clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0)) * scale;
    let lo = vec3<i32>(i32(floor(c.x)), i32(floor(c.y)), i32(floor(c.z)));
    let hi = min(lo + vec3<i32>(1), vec3<i32>(n - 1));
    let f = c - vec3<f32>(lo);
    let c000 = lut_fetch(lo.x, lo.y, lo.z, n);
    let c100 = lut_fetch(hi.x, lo.y, lo.z, n);
    let c010 = lut_fetch(lo.x, hi.y, lo.z, n);
    let c110 = lut_fetch(hi.x, hi.y, lo.z, n);
    let c001 = lut_fetch(lo.x, lo.y, hi.z, n);
    let c101 = lut_fetch(hi.x, lo.y, hi.z, n);
    let c011 = lut_fetch(lo.x, hi.y, hi.z, n);
    let c111 = lut_fetch(hi.x, hi.y, hi.z, n);
    let x00 = mix(c000, c100, f.x);
    let x10 = mix(c010, c110, f.x);
    let x01 = mix(c001, c101, f.x);
    let x11 = mix(c011, c111, f.x);
    let y0 = mix(x00, x10, f.y);
    let y1 = mix(x01, x11, f.y);
    return mix(rgb, mix(y0, y1, f.z), clamp(uniforms.lut.x, 0.0, 1.0));
}

// Stage 9: a stable two-scale noise field in source UV, never screen position or frame time.
fn grain_lattice(x: u32, y: u32) -> f32 {
    let k = x * 1597334677u ^ y * 3812015801u;
    var h = (k ^ (k >> 16u)) * 2246822519u;
    h = (h ^ (h >> 13u)) * 3266489917u;
    return f32((h ^ (h >> 16u)) & 65535u) * (2.0 / 65535.0) - 1.0;
}

fn grain_noise(p: vec2<f32>) -> f32 {
    let q = vec2<u32>(p);
    let t = smoothstep(vec2<f32>(0.0), vec2<f32>(1.0), fract(p));
    let a = mix(grain_lattice(q.x,q.y), grain_lattice(q.x+1u,q.y), t.x);
    let b = mix(grain_lattice(q.x,q.y+1u), grain_lattice(q.x+1u,q.y+1u), t.x);
    return mix(a, b, t.y);
}

fn film_finish(color: vec3<f32>, uv: vec2<f32>) -> vec3<f32> {
    var rgb = color;
    let grain = uniforms.grain;
    let vignette = uniforms.grading_flags.y;
    if abs(vignette) > 1e-6 {
        let shape = uniforms.vignette_shape;
        let center = uv*2.0 - 1.0;
        let sq = center * center;
        let aspect2 = grain.w * grain.w;
        let circular = (sq.x * aspect2 + sq.y) / min(aspect2,1.0);
        let adjusted = select(circular, max(sq.x,sq.y), shape.z < 0.0);
        let r2 = mix(sq.x + sq.y, adjusted, abs(shape.z));
        rgb *= exp2(vignette * 1.6 * smoothstep(shape.x, shape.y, r2));
    }
    if grain.x > 0.0 {
        let p = uv * vec2<f32>(grain.w, 1.0) * grain.y;
        let fine = grain_noise(p * 2.0 + vec2<f32>(17.0,41.0));
        let value = grain_noise(p) + fine * grain.z * 1.5;
        let light = clamp(linear_luma(rgb), 0.0, 1.0);
        rgb += vec3<f32>(value * grain.x * 0.16 * sqrt(light * (1.0 - light)));
    }
    return rgb;
}

struct DevelopOutput {
    @location(0) linear: vec4<f32>,
    @location(1) coverage: f32,
}

@fragment
fn fs_develop_linear(in: VertexOut) -> DevelopOutput {
    let coord = vec2<i32>(in.position.xy);
    let dims = vec2<f32>(textureDimensions(src_texture));
    let uv = (vec2<f32>(coord) + vec2<f32>(0.5)) / max(dims, vec2<f32>(1.0));
    let src = textureLoad(src_texture, coord, 0);

    // Stage 1: White Balance & Exposure (Scene-Linear)
    let wide = uniforms.mask_meta.z > 0.5;
    let lower_bound = vec3<f32>(select(0.0, -65504.0, wide));
    var input = textureLoad(detail_source, coord, 0).rgb;
    if any(uniforms.noise.xy > vec2<f32>(0.0)) || uniforms.sharpen.x > 0.0
        || any(abs(uniforms.finishing.xyz) > vec3<f32>(1e-6)) {
        input = spatial_filter(coord, input);
    }
    let distance = (uv * 2.0 - 1.0) * dims;
    let r2_lens = dot(distance,distance) / dot(dims,dims);
    let k = uniforms.lens_profile[2];
    let t = r2_lens * k.w;
    let illumination = 1.0 + t*(k.x + t*(k.y + t*k.z));
    let light_gain = exp2(uniforms.optics.z * r2_lens * r2_lens) / clamp(illumination,0.125,2.0);
    var rgb = max(input * light_gain * uniforms.wb_and_exposure.xyz * uniforms.wb_and_exposure.w, lower_bound);

    // Stage 2: HDR Light Recovery (Highlights, Shadows, Whites, Blacks)
    let highlights = uniforms.tone_basic.z;
    let shadows = uniforms.tone_basic.w;
    let whites = uniforms.tone_range.x;
    let blacks = uniforms.tone_range.y;
    if abs(highlights) > 1e-6 || abs(shadows) > 1e-6 || abs(whites) > 1e-6 || abs(blacks) > 1e-6 {
        let luma = max(linear_luma(rgb), 0.0);
        let t = clamp(luma / (luma + MIDDLE_GRAY), 0.0, 1.0);
        let w_shd = safe_smoothstep(0.58, 0.05, t);
        let w_hgh = safe_smoothstep(0.42, 0.92, t);
        let w_wht = safe_smoothstep(0.25, 0.98, t);
        let w_blk = safe_smoothstep(0.38, 0.0, t);

        let total_ev =
            shadows * 1.8 * w_shd +
            highlights * 2.0 * w_hgh +
            whites * 1.2 * w_wht +
            blacks * 1.6 * w_blk;
        let gain = exp2(total_ev);
        let toe_lift = select(0.0, blacks * 0.012 * w_blk * w_blk, blacks > 0.0);
        rgb = max(rgb * gain + vec3<f32>(toe_lift), lower_bound);
    }

    // Stage 3: Scene-Linear Contrast around 18% Middle Gray
    let slope = uniforms.tone_basic.x;
    let pivot = uniforms.tone_basic.y;
    if abs(slope - 1.0) > 1e-6 {
        if wide {
            rgb = luma_contrast(rgb, pivot, slope);
        } else {
            let r = select(0.0, pivot * pow(rgb.r / pivot, slope), rgb.r > 0.0);
            let g = select(0.0, pivot * pow(rgb.g / pivot, slope), rgb.g > 0.0);
            let b = select(0.0, pivot * pow(rgb.b / pivot, slope), rgb.b > 0.0);
            rgb = vec3<f32>(r, g, b);
        }
    }

    // Stage 4: Monotone Cubic Tone Curve (256-entry LUT + HDR extrapolation)
    if uniforms.grading_flags.z > 0.5 {
        if wide {
            let y = max(linear_luma(rgb), 0.0);
            let black = apply_tone_curve_channel(0.0);
            let gain = (apply_tone_curve_channel(y) - black) / max(y, 1e-6);
            rgb = vec3<f32>(black) + rgb * gain;
        } else {
            rgb = vec3<f32>(
                apply_tone_curve_channel(rgb.r),
                apply_tone_curve_channel(rgb.g),
                apply_tone_curve_channel(rgb.b),
            );
        }
    }

    if uniforms.channels[0].w > 0.5 {
        for (var c = 0u; c < 3u; c++) {
            if rgb[c] >= 0.0 && rgb[c] < 1.0 {
                let t = rgb[c] * 255.0;
                let i = min(u32(t),254u);
                rgb[c] = mix(uniforms.channels[i][c],uniforms.channels[i+1u][c],t-f32(i));
            }
        }
    }
    // Stage 5: 8-Band HSL Color Mixer
    if uniforms.split_meta.y > 0.5 {
        let hs = rgb_hue_deg_and_sat(rgb);
        let hue_deg = hs.x;
        let sat = hs.y;
        let chroma_mask = safe_smoothstep(0.02, 0.14, sat);

        if sat > 0.0 {
            let adjustment = hsl_adjustment(hue_deg);
            let hue_rad = adjustment.x * chroma_mask;
            let sat_delta = adjustment.y * chroma_mask;
            let lum_delta = adjustment.z * luminance_weight(rgb);

            if wide {
                if abs(hue_rad) > 1e-6 || abs(sat_delta) > 1e-6 {
                    rgb = perceptual_mix(rgb, hue_rad, max(1.0 + sat_delta, 0.0));
                }
            } else {
                if abs(hue_rad) > 1e-6 {
                    rgb = rotate_hue_linear(rgb, hue_rad);
                }
                if abs(sat_delta) > 1e-6 {
                    let luma = linear_luma(rgb);
                    let scale = max(1.0 + sat_delta, 0.0);
                    rgb = max(mix(vec3<f32>(luma), rgb, scale), lower_bound);
                }
            }
            if abs(lum_delta) > 1e-6 {
                let lum_gain = exp2(lum_delta * 1.2);
                rgb = max(rgb * lum_gain, lower_bound);
            }
        }
    }

    // Stage 6: Smart Vibrance, Global Saturation & Monochrome (B&W)
    let vibrance = uniforms.tone_range.z;
    let saturation = uniforms.tone_range.w;
    if abs(vibrance) > 1e-6 || abs(saturation) > 1e-6 {
        let hs = rgb_hue_deg_and_sat(rgb);
        let hue_deg = hs.x;
        let sat = hs.y;
        let skin_diff = abs(hue_deg - 28.0);
        let skin_dist = min(skin_diff, 360.0 - skin_diff);
        let skin_weight = safe_smoothstep(26.0, 6.0, skin_dist);
        let skin_protect = 1.0 - 0.55 * skin_weight;
        let vib_scale = max(1.0 + vibrance * (1.0 - sat) * skin_protect, 0.0);
        let total_sat = max((1.0 + saturation) * vib_scale, 0.0);
        let luma = linear_luma(rgb);
        if wide {
            rgb = perceptual_mix(rgb, 0.0, total_sat);
        } else {
            rgb = max(mix(vec3<f32>(luma), rgb, total_sat), lower_bound);
        }
    }

    if uniforms.grading_flags.x > 0.5 {
        let bw = max(linear_luma(rgb), 0.0);
        rgb = vec3<f32>(bw, bw, bw);
    }

    // Stage 7: Three-Way Split Toning / Color Grading
    let shd_strength = uniforms.split_shadows.w;
    let hgh_strength = uniforms.split_highlights.w;
    let mid_strength = uniforms.split_midtones.w;
    let shd_lum = uniforms.split_luminance.x;
    let mid_lum = uniforms.split_luminance.y;
    let hgh_lum = uniforms.split_luminance.z;
    if shd_strength > 1e-5 || mid_strength > 1e-5 || hgh_strength > 1e-5
        || abs(shd_lum) > 1e-6 || abs(mid_lum) > 1e-6 || abs(hgh_lum) > 1e-6 {
        let luma = max(linear_luma(rgb), 0.0);
        let t = clamp(luma / (luma + MIDDLE_GRAY), 0.0, 1.0);
        let split_pivot = uniforms.split_meta.x;
        let shd_w = safe_smoothstep(min(split_pivot + 0.25, 1.0), max(split_pivot - 0.25, 0.0), t);
        let hgh_w = safe_smoothstep(max(split_pivot - 0.25, 0.0), min(split_pivot + 0.25, 1.0), t);
        let mid_w = 1.0 - abs(shd_w - hgh_w);
        let lum_gain = exp2(shd_lum * shd_w + mid_lum * mid_w + hgh_lum * hgh_w);

        let s_mult = mix(vec3<f32>(1.0), uniforms.split_shadows.xyz, shd_w * shd_strength);
        let m_mult = mix(vec3<f32>(1.0), uniforms.split_midtones.xyz, mid_w * mid_strength);
        let h_mult = mix(vec3<f32>(1.0), uniforms.split_highlights.xyz, hgh_w * hgh_strength);
        rgb = max(rgb * s_mult * m_mult * h_mult * lum_gain, lower_bound);
    }

    // Stage 8: Combine coverage before applying any local grading in a group.
    let mask_count = min(u32(round(uniforms.mask_meta.x)), 32u);
    let selected = u32(uniforms.mask_meta.w);
    var overlay = 0.0;
    var index = 0u;
    while index < mask_count {
        let start = index;
        var base = uniforms.masks[index];
        let opacity = base.header.w;
        base.header.w = 1.0;
        let luma = linear_luma(rgb);
        var alpha = eval_mask_alpha(uv, luma, src.rgb, base);
        index++;
        while index < mask_count {
            let operand = uniforms.masks[index];
            let op = operand.adj_range.w;
            if op < 0.5 { break; }
            if operand.header.y > 0.5 {
                let value = eval_mask_alpha(uv, luma, src.rgb, operand);
                if op < 1.5 { alpha = max(alpha,value); }
                else if op < 2.5 { alpha = max(alpha-value,0.0); }
                else { alpha = min(alpha,value); }
            }
            index++;
        }
        if base.header.y > 0.5 {
            alpha *= opacity;
            if selected > start && selected <= index { overlay = alpha; }
            rgb = apply_local_mask_layer(rgb, coord, base, alpha);
        }
    }
    rgb = apply_lut(rgb);

    rgb = film_finish(rgb, uv);

    return DevelopOutput(vec4<f32>(clamp(rgb, lower_bound, vec3<f32>(65504.0)), src.a), overlay);
}
