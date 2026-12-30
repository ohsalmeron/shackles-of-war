// Dual Kawase bloom passes for PostProcessRenderer.
// Encodes sqrt(rgb * 0.25) into 8-bit Rgba8Unorm bloom buffers (4x HDR headroom, minimal dark banding).

struct BloomGlobals {
    texel_size: vec2<f32>,
    threshold: f32,
    knee: f32,
    radius: f32,
    is_unorm_source: f32,
    _pad0: f32,
    _pad1: f32,
}

var<uniform> bloom: BloomGlobals;
var src_texture: texture_2d<f32>;
var src_sampler: sampler;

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

fn sample_scene(uv: vec2<f32>) -> vec3<f32> {
    let c = textureSampleLevel(src_texture, src_sampler, clamp(uv, vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).rgb;
    if bloom.is_unorm_source > 0.5 {
        return srgb_to_linear(c);
    }
    return max(c, vec3<f32>(0.0));
}

fn sample_bloom(uv: vec2<f32>) -> vec3<f32> {
    let c = max(textureSampleLevel(src_texture, src_sampler, clamp(uv, vec2<f32>(0.0), vec2<f32>(1.0)), 0.0).rgb, vec3<f32>(0.0));
    return (c * c) * 4.0;
}

fn encode_bloom(rgb: vec3<f32>) -> vec4<f32> {
    return vec4<f32>(sqrt(clamp(rgb, vec3<f32>(0.0), vec3<f32>(4.0)) * 0.25), 1.0);
}

fn soft_threshold(color: vec3<f32>) -> vec3<f32> {
    let peak = max(color.r, max(color.g, color.b));
    let luma = dot(color, vec3<f32>(0.2126, 0.7152, 0.0722));
    // Threshold in perceptual sRGB space so SDR highlights, flashes, and glowing borders extract cleanly.
    let br = pow(max(max(luma, peak * 0.95), 0.0), 1.0 / 2.2);
    let knee = max(bloom.knee, 0.02);
    let thr = bloom.threshold;
    let weight = smoothstep(thr - knee, thr + knee, br);
    let excess = max(br - thr + knee, 0.0) / max(1.0 - thr + knee, 0.15);
    return max(color * weight * clamp(0.65 + excess * 0.95, 0.0, 2.2), vec3<f32>(0.0));
}

@fragment
fn fs_prefilter_down(in: VertexOutput) -> @location(0) vec4<f32> {
    let d = bloom.texel_size * max(bloom.radius, 0.25);
    let c0 = sample_scene(in.uv) * 0.5;
    let c1 = sample_scene(in.uv + vec2<f32>(-d.x, -d.y)) * 0.125;
    let c2 = sample_scene(in.uv + vec2<f32>( d.x, -d.y)) * 0.125;
    let c3 = sample_scene(in.uv + vec2<f32>(-d.x,  d.y)) * 0.125;
    let c4 = sample_scene(in.uv + vec2<f32>( d.x,  d.y)) * 0.125;
    let lit = soft_threshold(c0 + c1 + c2 + c3 + c4);
    return encode_bloom(lit);
}

@fragment
fn fs_down(in: VertexOutput) -> @location(0) vec4<f32> {
    let d = bloom.texel_size * max(bloom.radius, 0.25);
    var sum = sample_bloom(in.uv) * 0.5;
    sum += sample_bloom(in.uv + vec2<f32>(-d.x, -d.y)) * 0.125;
    sum += sample_bloom(in.uv + vec2<f32>( d.x, -d.y)) * 0.125;
    sum += sample_bloom(in.uv + vec2<f32>(-d.x,  d.y)) * 0.125;
    sum += sample_bloom(in.uv + vec2<f32>( d.x,  d.y)) * 0.125;
    return encode_bloom(sum);
}

@fragment
fn fs_up(in: VertexOutput) -> @location(0) vec4<f32> {
    let d = bloom.texel_size * max(bloom.radius, 0.25);
    var sum = vec3<f32>(0.0);
    sum += sample_bloom(in.uv + vec2<f32>(-d.x * 2.0, 0.0)) * (1.0 / 12.0);
    sum += sample_bloom(in.uv + vec2<f32>(-d.x,  d.y)) * (1.0 / 6.0);
    sum += sample_bloom(in.uv + vec2<f32>(0.0,  d.y * 2.0)) * (1.0 / 12.0);
    sum += sample_bloom(in.uv + vec2<f32>( d.x,  d.y)) * (1.0 / 6.0);
    sum += sample_bloom(in.uv + vec2<f32>( d.x * 2.0, 0.0)) * (1.0 / 12.0);
    sum += sample_bloom(in.uv + vec2<f32>( d.x, -d.y)) * (1.0 / 6.0);
    sum += sample_bloom(in.uv + vec2<f32>(0.0, -d.y * 2.0)) * (1.0 / 12.0);
    sum += sample_bloom(in.uv + vec2<f32>(-d.x, -d.y)) * (1.0 / 6.0);
    return encode_bloom(sum);
}
