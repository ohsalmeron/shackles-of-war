// Unified fullscreen post-processing pass (curves, tone mapping, split-toning,
// 3D LUT strip, horizon haze, clarity sharpen, bloom composite, vignette, grain).

struct PostGlobals {
    screen_size: vec2<f32>,
    time: f32,
    tabletop: f32,
    is_unorm_source: f32,
    _pad0: f32,
    _pad1: f32,
    _pad2: f32,
    shader_params: array<vec4<f32>, 512>,
}

var<uniform> globals: PostGlobals;
var scene_texture: texture_2d<f32>;
var bloom_texture: texture_2d<f32>;
var lut_texture: texture_2d<f32>;
var linear_sampler: sampler;

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) uv: vec2<f32>,
};

@vertex
fn vs_main(@builtin(vertex_index) in_vertex_index: u32) -> VertexOutput {
    var out: VertexOutput;
    let x = f32((in_vertex_index & 1u) << 2u);
    let y = f32((in_vertex_index & 2u) << 1u);
    out.clip_position = vec4<f32>(x - 1.0, 1.0 - y, 0.0, 1.0);
    out.uv = vec2<f32>(x * 0.5, y * 0.5);
    return out;
}

fn srgb_to_linear_channel(c: f32) -> f32 {
    let v = max(c, 0.0);
    if v <= 0.04045 {
        return v / 12.92;
    }
    return v * (v * (v * 0.305306011 + 0.682171111) + 0.012522878);
}

fn srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(
        srgb_to_linear_channel(c.r),
        srgb_to_linear_channel(c.g),
        srgb_to_linear_channel(c.b)
    );
}

fn linear_to_srgb_channel(c: f32) -> f32 {
    let v = max(c, 0.0);
    if v <= 0.0031308 {
        return v * 12.92;
    }
    let s1 = sqrt(v);
    let s2 = sqrt(s1);
    let s3 = sqrt(s2);
    return clamp(0.662002687 * s1 + 0.684122060 * s2 - 0.323583601 * s3 - 0.0225411470 * v, 0.0, 1.0);
}

fn linear_to_srgb(c: vec3<f32>) -> vec3<f32> {
    return vec3<f32>(
        linear_to_srgb_channel(c.r),
        linear_to_srgb_channel(c.g),
        linear_to_srgb_channel(c.b)
    );
}

fn sample_scene(uv: vec2<f32>) -> vec3<f32> {
    let c = textureSampleLevel(scene_texture, linear_sampler, clamp(uv, vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).rgb;
    if globals.is_unorm_source > 0.5 {
        return srgb_to_linear(c);
    }
    return max(c, vec3<f32>(0.0));
}

fn tonemap_aces(x: vec3<f32>) -> vec3<f32> {
    let a = 2.51;
    let b = 0.03;
    let c = 2.43;
    let d = 0.59;
    let e = 0.14;
    return clamp((x * (a * x + b)) / (x * (c * x + d) + e), vec3<f32>(0.0), vec3<f32>(1.0));
}

fn agx_default_contrast_approx(x: vec3<f32>) -> vec3<f32> {
    let x2 = x * x;
    let x4 = x2 * x2;
    return 15.5 * x4 * x2
        - 40.14 * x4 * x
        + 31.96 * x4
        - 6.868 * x2 * x
        + 0.4298 * x2
        + 0.1191 * x
        - 0.00232;
}

fn tonemap_agx_soft(color_in: vec3<f32>) -> vec3<f32> {
    // AgX inset matrix (column-major in WGSL)
    let agx_mat = mat3x3<f32>(
        vec3<f32>(0.84247906, 0.04232824, 0.04237565),
        vec3<f32>(0.0784336,  0.87846864, 0.0784336),
        vec3<f32>(0.07922375, 0.07916613, 0.87914297)
    );
    let agx_mat_inv = mat3x3<f32>(
        vec3<f32>( 1.1968790,  -0.05289685, -0.05297163),
        vec3<f32>(-0.09802088,  1.1519031,  -0.09804345),
        vec3<f32>(-0.09902974, -0.09896118,  1.1510737)
    );
    let min_ev = -12.47393;
    let max_ev = 4.026069;
    var color = max(agx_mat * max(color_in, vec3<f32>(0.0)), vec3<f32>(1e-6));
    color = clamp(log2(color), vec3<f32>(min_ev), vec3<f32>(max_ev));
    color = (color - min_ev) / (max_ev - min_ev);
    color = clamp(agx_default_contrast_approx(color), vec3<f32>(0.0), vec3<f32>(1.0));
    color = agx_mat_inv * color;
    color = pow(max(color, vec3<f32>(0.0)), vec3<f32>(2.2));
    // Gentle chroma restore so territory colors stay lively under AgX.
    let luma = dot(color, vec3<f32>(0.2126, 0.7152, 0.0722));
    return clamp(mix(vec3<f32>(luma), color, 1.12), vec3<f32>(0.0), vec3<f32>(1.0));
}

fn tonemap_pbr_neutral(color_in: vec3<f32>) -> vec3<f32> {
    let start_compression = 0.8 - 0.04;
    let desaturation = 0.15;
    var color = max(color_in, vec3<f32>(0.0));
    let x = min(color.r, min(color.g, color.b));
    let offset = select(0.04, x - 6.25 * x * x, x < 0.08);
    color = color - offset;
    let peak = max(color.r, max(color.g, color.b));
    if peak < start_compression {
        return clamp(color, vec3<f32>(0.0), vec3<f32>(1.0));
    }
    let d = 1.0 - start_compression;
    let new_peak = 1.0 - d * d / (peak + d - start_compression);
    color = color * (new_peak / max(peak, 0.0001));
    let g = 1.0 - 1.0 / (desaturation * (peak - new_peak) + 1.0);
    return clamp(mix(color, vec3<f32>(new_peak), g), vec3<f32>(0.0), vec3<f32>(1.0));
}

fn sample_lut_strip(srgb: vec3<f32>, preset: f32) -> vec3<f32> {
    let row = clamp(floor(preset + 0.5) - 1.0, 0.0, 3.0);
    let c = clamp(srgb, vec3<f32>(0.0), vec3<f32>(1.0));
    let blue = c.b * 15.0;
    let b0 = floor(blue);
    let b1 = min(b0 + 1.0, 15.0);
    let frac_b = blue - b0;
    let v = (row * 16.0 + 0.5 + c.g * 15.0) / 64.0;
    let u0 = (b0 * 16.0 + 0.5 + c.r * 15.0) / 256.0;
    let u1 = (b1 * 16.0 + 0.5 + c.r * 15.0) / 256.0;
    let col0 = textureSampleLevel(lut_texture, linear_sampler, vec2<f32>(u0, v), 0.0).rgb;
    let col1 = textureSampleLevel(lut_texture, linear_sampler, vec2<f32>(u1, v), 0.0).rgb;
    return mix(col0, col1, frac_b);
}

fn fritsch_tangent(dl: f32, dr: f32) -> f32 {
    if dl * dr <= 0.0 {
        return 0.0;
    }
    let m = 0.5 * (dl + dr);
    let lim = 3.0 * min(abs(dl), abs(dr));
    return clamp(m, -lim, lim);
}

fn eval_tone_curve(x_in: f32, y0: f32, y1: f32, y2: f32, y3: f32, y4: f32) -> f32 {
    let x = clamp(x_in, 0.0, 1.0);
    let d0 = (y1 - y0) * 4.0;
    let d1 = (y2 - y1) * 4.0;
    let d2 = (y3 - y2) * 4.0;
    let d3 = (y4 - y3) * 4.0;
    let m0 = d0;
    let m1 = fritsch_tangent(d0, d1);
    let m2 = fritsch_tangent(d1, d2);
    let m3 = fritsch_tangent(d2, d3);
    let m4 = d3;

    var ya = y0;
    var yb = y1;
    var ma = m0;
    var mb = m1;
    var t = x * 4.0;
    if x >= 0.75 {
        ya = y3;
        yb = y4;
        ma = m3;
        mb = m4;
        t = (x - 0.75) * 4.0;
    } else if x >= 0.5 {
        ya = y2;
        yb = y3;
        ma = m2;
        mb = m3;
        t = (x - 0.5) * 4.0;
    } else if x >= 0.25 {
        ya = y1;
        yb = y2;
        ma = m1;
        mb = m2;
        t = (x - 0.25) * 4.0;
    }
    let t2 = t * t;
    let t3 = t2 * t;
    let h00 = 2.0 * t3 - 3.0 * t2 + 1.0;
    let h10 = t3 - 2.0 * t2 + t;
    let h01 = -2.0 * t3 + 3.0 * t2;
    let h11 = t3 - t2;
    return clamp(h00 * ya + h10 * 0.25 * ma + h01 * yb + h11 * 0.25 * mb, 0.0, 1.0);
}

fn interleaved_gradient_noise(pos: vec2<f32>) -> f32 {
    return fract(52.9829189 * fract(dot(pos, vec2<f32>(0.06711056, 0.00583715))));
}

fn shade_post(in: VertexOutput) -> vec3<f32> {
    var color = sample_scene(in.uv);

    let split = globals.shader_params[__POST_SPLIT_COMPARE__].x;
    if split > 0.001 {
        let px = 1.5 / max(globals.screen_size.x, 1.0);
        if in.uv.x < split - px {
            return color;
        }
        if abs(in.uv.x - split) <= px {
            return vec3<f32>(0.95, 0.80, 0.40);
        }
    }

    // Clarity / CAS-lite sharpen (4-tap cardinal Laplacian, clamped to avoid halos).
    let sharpen = globals.shader_params[__POST_SHARPEN__].x;
    if sharpen > 0.001 {
        let texel = 1.0 / max(globals.screen_size, vec2<f32>(1.0));
        let avg = (
            sample_scene(in.uv + vec2<f32>( texel.x, 0.0)) +
            sample_scene(in.uv + vec2<f32>(-texel.x, 0.0)) +
            sample_scene(in.uv + vec2<f32>(0.0,  texel.y)) +
            sample_scene(in.uv + vec2<f32>(0.0, -texel.y))
        ) * 0.25;
        let detail = clamp(color - avg, vec3<f32>(-0.18), vec3<f32>(0.18));
        color = max(color + detail * (sharpen * 0.65), vec3<f32>(0.0));
    }

    // Atmospheric horizon haze (strongest on tabletop perspective, softer when flat).
    let haze_strength = globals.shader_params[__POST_HAZE_STRENGTH__].x;
    if haze_strength > 0.001 {
        let h = max(globals.shader_params[__POST_HAZE_HEIGHT__].x, 0.05);
        let t = 1.0 - smoothstep(0.0, h, in.uv.y);
        let tabletop_scale = mix(0.65, 1.0, globals.tabletop);
        let haze_color = srgb_to_linear(globals.shader_params[__POST_HAZE_COLOR__].rgb);
        color = mix(color, haze_color, clamp(t * t * haze_strength * tabletop_scale, 0.0, 0.85));
    }

    // Exposure
    let exposure = globals.shader_params[__POST_EXPOSURE__].x;
    if abs(exposure) > 0.0005 {
        color = color * exp2(exposure);
    }

    // Selective Dual Kawase bloom (undo sqrt + 4x headroom encoding) after exposure so EV doesn't amplify the halo.
    let bloom_strength = globals.shader_params[__POST_BLOOM_STRENGTH__].x;
    if bloom_strength > 0.001 {
        let raw_b = max(textureSampleLevel(bloom_texture, linear_sampler, in.uv, 0.0).rgb, vec3<f32>(0.0));
        let bloom_rgb = (raw_b * raw_b) * 4.0;
        let bloom_tint = srgb_to_linear(globals.shader_params[__POST_BLOOM_TINT__].rgb);
        color = color + bloom_rgb * bloom_tint * bloom_strength * (vec3<f32>(1.0) - min(color, vec3<f32>(0.9)) * 0.35);
    }

    // Soft highlight roll-off to tame specular/plastic peaks.
    let rolloff = globals.shader_params[__POST_HIGHLIGHT_ROLLOFF__].x;
    if rolloff > 0.001 {
        let knee = mix(1.0, 0.48, clamp(rolloff, 0.0, 1.0));
        let l = dot(color, vec3<f32>(0.2126, 0.7152, 0.0722));
        if l > knee {
            let excess = l - knee;
            let new_l = knee + excess / (1.0 + excess / max(1.0 - knee, 0.15));
            color = color * (new_l / max(l, 0.0001));
            let desat = clamp(excess * rolloff * 0.45, 0.0, 0.35);
            let warm_peak = vec3<f32>(new_l * 1.02, new_l, new_l * 0.96);
            color = mix(color, warm_peak, desat);
        }
    }

    // Temperature & Tint
    let temp = globals.shader_params[__POST_TEMPERATURE__].x;
    let tint = globals.shader_params[__POST_TINT__].x;
    if abs(temp) > 0.0005 || abs(tint) > 0.0005 {
        let wb = vec3<f32>(
            1.0 + temp * 0.18 + tint * 0.08,
            1.0 - tint * 0.12,
            1.0 - temp * 0.18 + tint * 0.08
        );
        color = max(color * wb, vec3<f32>(0.0));
    }

    // 5-point monotonic cubic Hermite tone curve (Blacks / Shadows / Midtones / Highlights / Whites)
    let c_blacks = globals.shader_params[__POST_CURVE_BLACKS__].x;
    let c_shadows = globals.shader_params[__POST_CURVE_SHADOWS__].x;
    let c_midtones = globals.shader_params[__POST_CURVE_MIDTONES__].x;
    let c_highlights = globals.shader_params[__POST_CURVE_HIGHLIGHTS__].x;
    let c_whites = globals.shader_params[__POST_CURVE_WHITES__].x;
    if abs(c_blacks) + abs(c_shadows) + abs(c_midtones) + abs(c_highlights) + abs(c_whites) > 0.001 {
        let y0 = c_blacks * 0.25;
        let y1 = clamp(0.25 + c_shadows * 0.32, 0.02, 0.65);
        let y2 = clamp(0.50 + c_midtones * 0.35, 0.12, 0.88);
        let y3 = clamp(0.75 + c_highlights * 0.32, 0.35, 0.98);
        let y4 = 1.0 + c_whites * 0.25;
        let srgb = linear_to_srgb(color);
        let per_ch = vec3<f32>(
            eval_tone_curve(srgb.r, y0, y1, y2, y3, y4),
            eval_tone_curve(srgb.g, y0, y1, y2, y3, y4),
            eval_tone_curve(srgb.b, y0, y1, y2, y3, y4)
        );
        let orig_l = max(dot(srgb, vec3<f32>(0.2126, 0.7152, 0.0722)), 1e-5);
        let curved_l = eval_tone_curve(orig_l, y0, y1, y2, y3, y4);
        let luma_scaled = clamp(srgb * (curved_l / orig_l), vec3<f32>(0.0), vec3<f32>(1.0));
        color = srgb_to_linear(mix(per_ch, luma_scaled, 0.35));
    }

    // Perceptual contrast around 0.5 pivot
    let contrast = globals.shader_params[__POST_CONTRAST__].x;
    if abs(contrast - 1.0) > 0.0005 {
        let p = linear_to_srgb(color);
        color = srgb_to_linear(clamp((p - 0.5) * contrast + 0.5, vec3<f32>(0.0), vec3<f32>(1.0)));
    }

    // Split-toning (cool shadows / warm highlights style)
    let shadow_strength = globals.shader_params[__POST_SHADOW_STRENGTH__].x;
    let highlight_strength = globals.shader_params[__POST_HIGHLIGHT_STRENGTH__].x;
    if shadow_strength > 0.001 || highlight_strength > 0.001 {
        let luma = dot(color, vec3<f32>(0.2126, 0.7152, 0.0722));
        let balance = globals.shader_params[__POST_BALANCE__].x;
        let mid = clamp(0.5 - balance * 0.35, 0.1, 0.9);
        let sh_w = (1.0 - smoothstep(0.0, mid, luma)) * shadow_strength * smoothstep(0.0, 0.08, luma);
        let hi_w = smoothstep(mid * 0.6, 1.0, luma) * highlight_strength;
        let sh_raw = srgb_to_linear(globals.shader_params[__POST_SHADOW_TINT__].rgb);
        let sh_l = dot(sh_raw, vec3<f32>(0.2126, 0.7152, 0.0722));
        let sh_norm = select(
            vec3<f32>(1.0),
            clamp(sh_raw / max(sh_l, 0.001), vec3<f32>(0.55), vec3<f32>(1.45)),
            sh_l > 0.001
        );
        let hi_tint = srgb_to_linear(globals.shader_params[__POST_HIGHLIGHT_TINT__].rgb);
        color = mix(color, color * mix(vec3<f32>(1.0), sh_norm, 0.55), clamp(sh_w, 0.0, 0.75));
        color = mix(color, color * mix(vec3<f32>(1.0), hi_tint * 1.15, 0.65), clamp(hi_w, 0.0, 0.75));
    }

    // Vibrance & Saturation
    let vibrance = globals.shader_params[__POST_VIBRANCE__].x;
    let saturation = globals.shader_params[__POST_SATURATION__].x;
    if abs(vibrance) > 0.0005 || abs(saturation - 1.0) > 0.0005 {
        let luma = dot(color, vec3<f32>(0.2126, 0.7152, 0.0722));
        let max_c = max(color.r, max(color.g, color.b));
        let min_c = min(color.r, min(color.g, color.b));
        let chroma = max_c - min_c;
        let sat_factor = max(0.0, saturation + vibrance * (1.0 - clamp(chroma, 0.0, 1.0)));
        color = max(mix(vec3<f32>(luma), color, sat_factor), vec3<f32>(0.0));
    }

    // Filmic tone mapping
    let tonemap = i32(round(globals.shader_params[__POST_TONEMAP__].x));
    if tonemap == 1 {
        color = tonemap_aces(color);
    } else if tonemap == 2 {
        color = tonemap_agx_soft(color);
    } else if tonemap == 3 {
        color = tonemap_pbr_neutral(color);
    } else {
        color = clamp(color, vec3<f32>(0.0), vec3<f32>(1.0));
    }

    // 3D LUT strip lookup (After Effects / DaVinci style color grade)
    let lut_preset = globals.shader_params[__POST_LUT_PRESET__].x;
    let lut_strength = globals.shader_params[__POST_LUT_STRENGTH__].x;
    if lut_preset >= 0.5 && lut_strength > 0.001 {
        let srgb = linear_to_srgb(color);
        let graded = srgb_to_linear(sample_lut_strip(srgb, lut_preset));
        color = mix(color, graded, clamp(lut_strength, 0.0, 1.0));
    }

    // Vignette
    let vig_strength = globals.shader_params[__POST_VIGNETTE_STRENGTH__].x;
    if vig_strength > 0.001 {
        let inner = globals.shader_params[__POST_VIGNETTE_INNER__].x;
        let outer = max(inner + 0.01, globals.shader_params[__POST_VIGNETTE_OUTER__].x);
        let d = length((in.uv - vec2<f32>(0.5)) * vec2<f32>(1.0, 0.92));
        let v = smoothstep(inner, outer, d);
        color = color * (1.0 - clamp(v * vig_strength, 0.0, 0.85));
    }

    // Film / paper grain (breaks 8-bit ocean banding and unifies sprites + map)
    let grain = globals.shader_params[__POST_GRAIN__].x;
    if grain > 0.0005 {
        let n = interleaved_gradient_noise(in.clip_position.xy + fract(globals.time) * vec2<f32>(47.0, 17.0)) - 0.5;
        color = clamp(color + vec3<f32>(n * grain * 0.35), vec3<f32>(0.0), vec3<f32>(1.0));
    }

    return clamp(color, vec3<f32>(0.0), vec3<f32>(1.0));
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    return vec4<f32>(shade_post(in), 1.0);
}

@fragment
fn fs_main_srgb(in: VertexOutput) -> @location(0) vec4<f32> {
    return vec4<f32>(linear_to_srgb(shade_post(in)), 1.0);
}
