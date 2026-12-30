struct MoverGlobals {
    camera_pos: vec2<f32>,
    zoom: f32,
    sprite_count: u32,
    screen_size: vec2<f32>,
    trail_count: u32,
    time: f32,
    shader_params: array<vec4<f32>, 512>,
}

// Per-instance attributes (instanced vertex buffer, divisor = 1).
// Field names MUST match `MoverInstanceGpu` in mover_renderer.rs.
struct MoverInstance {
    world_pos: vec2<f32>,
    size: f32,
    rotation: f32,
    color: vec4<f32>,
    uv_rect: vec4<f32>,
    height: f32,
    fx: f32,
}

var<uniform> globals: MoverGlobals;
var sprite_atlas: texture_2d<f32>;
var sprite_sampler: sampler;

fn world_to_clip(world: vec2<f32>) -> vec4<f32> {
    let screen = world * globals.zoom + globals.camera_pos;
    let ndc = vec2(
        screen.x / globals.screen_size.x * 2.0 - 1.0,
        1.0 - screen.y / globals.screen_size.y * 2.0,
    );
    return vec4(ndc, 0.0, 1.0);
}

struct SpriteVertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    // Quad-local -1..1 for the radial reentry glow centred on the warhead.
    @location(2) local: vec2<f32>,
    // x: reentry intensity, y: on-screen sprite size in px (LOD for the shock ring).
    @location(3) fx: vec2<f32>,
}

@vertex
fn vs_main(@builtin(vertex_index) vi: u32, inst: MoverInstance) -> SpriteVertexOutput {
    var out: SpriteVertexOutput;
    let corners = array<vec2<f32>, 6>(
        vec2(-0.5, -0.5),
        vec2(0.5, -0.5),
        vec2(0.5, 0.5),
        vec2(-0.5, -0.5),
        vec2(0.5, 0.5),
        vec2(-0.5, 0.5),
    );
    let local = corners[vi];
    let c = cos(inst.rotation * globals.shader_params[__MOVER_ROTATION_SCALE__].x);
    let s = sin(inst.rotation * globals.shader_params[__MOVER_ROTATION_SCALE__].x);
    let rotated = vec2(
        local.x * c - local.y * s,
        local.x * s + local.y * c,
    );
    let size_screen = inst.size * globals.zoom * globals.shader_params[__MOVER_SPRITE_SCALE__].x;
    let offset = rotated * size_screen;
    let world = inst.world_pos
        + vec2(offset.x / globals.zoom, (offset.y - inst.height * globals.zoom) / globals.zoom);
    out.clip_position = world_to_clip(world);
    let uv_local = local + vec2(0.5, 0.5);
    out.uv = mix(inst.uv_rect.xy, inst.uv_rect.zw, uv_local);
    out.color = inst.color * globals.shader_params[__MOVER_SPRITE_TINT__] * vec4<f32>(1.0, 1.0, 1.0, globals.shader_params[__MOVER_SPRITE_OPACITY__].x);
    out.local = local * 2.0;
    out.fx = vec2<f32>(
        select(inst.fx, inst.fx * globals.shader_params[__MOVER_NUKE_GLOW__].x, inst.fx > 0.0),
        size_screen,
    );
    return out;
}

// Mode encoded in `in.fx.x`:
//   > 0.0            : nuke reentry glow (scaled by __MOVER_NUKE_GLOW__)
//  -1.5 < x < -0.5   : era ship smart team-color shading (tints bright neutral sails/stripes)
// -9.5 <= x <= -1.5  : procedural SDF warship projectile head (era = round(-x - 2.0))
//  < -9.5            : procedural warship muzzle flash burst (warm < -10.5 -> cyan Future)
fn shade_sprite(in: SpriteVertexOutput) -> vec4<f32> {
    let fx = in.fx.x;

    // Procedural muzzle flash burst at firing warship's bow.
    if fx < -9.5 {
        let p = in.local;
        let d = length(vec2<f32>(p.x * 1.15, p.y));
        let is_future = fx < -10.5;
        let core = exp(-d * d * 7.5);
        let halo = exp(-d * d * 2.8) * 0.72;
        let a = clamp((core + halo) * in.color.a, 0.0, 1.0);
        if a < 0.005 {
            discard;
        }
        let col_core = select(vec3<f32>(1.0, 0.98, 0.85), vec3<f32>(0.88, 0.99, 1.0), is_future);
        let col_edge = select(vec3<f32>(1.0, 0.56, 0.14), vec3<f32>(0.18, 0.78, 1.0), is_future);
        let rgb = mix(col_edge, col_core, clamp(core * 1.15, 0.0, 1.0));
        return vec4<f32>(rgb, a);
    }

    // Procedural SDF warship ordnance head (-y is forward nose, +y is tail).
    if fx <= -1.5 {
        let era = i32(clamp(round(-fx - 2.0), 0.0, 7.0));
        let p = in.local;
        if era <= 2 {
            // Ancient / Classical / Medieval: fiery pitch bolt / flaming shot.
            let flicker = 0.88 + 0.12 * sin(globals.time * 36.0 + p.y * 5.0);
            let d = length(vec2<f32>(p.x * 1.45, p.y * 0.9 + 0.08));
            let core = (1.0 - smoothstep(0.14, 0.42, d)) * flicker;
            let halo = exp(-d * d * 3.6) * 0.85;
            let wake_d = length(vec2<f32>(p.x * 1.9, max(0.0, -p.y + 0.15) * 2.5 + max(0.0, p.y - 0.1) * 0.72));
            let tail = exp(-wake_d * wake_d * 3.8) * 0.65 * flicker;
            let a = clamp(max(core, max(halo, tail)) * in.color.a, 0.0, 1.0);
            if a < 0.005 { discard; }
            let rgb = mix(vec3<f32>(0.98, 0.30, 0.05), vec3<f32>(1.0, 0.95, 0.65), clamp(core * 1.1 + halo * 0.35, 0.0, 1.0));
            return vec4<f32>(rgb, a);
        }
        if era <= 4 {
            // Renaissance / Industrial: heavy hot-iron cannonball with ember corona.
            let d = length(vec2<f32>(p.x, p.y + 0.06));
            let body = 1.0 - smoothstep(0.38, 0.46, d);
            let rim = exp(-pow((d - 0.40) * 6.5, 2.0)) * 0.85;
            let spark_d = length(vec2<f32>(p.x * 1.65, max(0.0, -p.y) * 2.4 + max(0.0, p.y) * 0.85));
            let corona = exp(-spark_d * spark_d * 3.4) * 0.65;
            let spec = exp(-pow(length(p - vec2<f32>(-0.14, -0.18)) * 4.5, 2.0)) * body;
            let iron = vec3<f32>(0.16, 0.15, 0.17) + vec3<f32>(0.36, 0.34, 0.32) * spec;
            let fire = mix(vec3<f32>(0.96, 0.38, 0.06), vec3<f32>(1.0, 0.82, 0.36), rim);
            let glow_a = clamp(max(rim, corona), 0.0, 1.0);
            let a = clamp(max(body, glow_a * 0.9) * in.color.a, 0.0, 1.0);
            if a < 0.005 { discard; }
            let rgb = mix(fire, iron, body * (1.0 - rim * 0.55));
            return vec4<f32>(rgb, a);
        }
        if era <= 6 {
            // Atomic / Modern: supersonic white-gold artillery tracer lance.
            let d = length(vec2<f32>(p.x * 2.45, p.y * 0.86));
            let core = exp(-d * d * 9.5);
            let lance = 1.0 - smoothstep(0.18, 0.52, d);
            let glow = exp(-d * d * 2.7) * 0.78;
            let a = clamp(max(lance, glow) * in.color.a, 0.0, 1.0);
            if a < 0.005 { discard; }
            let rgb = mix(vec3<f32>(1.0, 0.62, 0.18), vec3<f32>(1.0, 0.98, 0.88), clamp(core * 1.2 + lance * 0.4, 0.0, 1.0));
            return vec4<f32>(rgb, a);
        }
        // Future: electric cyan-white plasma railgun bolt.
        let pulse = 0.90 + 0.10 * sin(globals.time * 45.0);
        let d = length(vec2<f32>(p.x * 3.0, p.y * 0.78));
        let core = exp(-d * d * 12.0) * pulse;
        let aura = exp(-d * d * 2.8) * 0.88;
        let a = clamp(max(core * 1.15, aura) * in.color.a, 0.0, 1.0);
        if a < 0.005 { discard; }
        let rgb = mix(vec3<f32>(0.08, 0.74, 1.0), vec3<f32>(0.92, 1.0, 1.0), clamp(core * 1.35, 0.0, 1.0));
        return vec4<f32>(rgb, a);
    }

    let tex = textureSample(sprite_atlas, sprite_sampler, in.uv);

    // Smart team-color shading for Supercell/Pixar era ships: tints crisp white sails,
    // banners, shields & hull stripes to the player's color while preserving painted wood,
    // bronze/gold cargo, dark steel, and cyan sci-fi accents.
    if fx < -0.5 && fx > -1.5 {
        let cmax = max(tex.r, max(tex.g, tex.b));
        let cmin = min(tex.r, min(tex.g, tex.b));
        let sat = (cmax - cmin) / max(cmax, 0.001);
        let white_mask = (1.0 - smoothstep(0.14, 0.36, sat)) * smoothstep(0.28, 0.62, cmax);
        let steel_mask = (1.0 - smoothstep(0.12, 0.32, sat)) * smoothstep(0.12, 0.35, cmax) * (1.0 - white_mask);
        let team_lit = mix(
            in.color.rgb * (0.35 + 0.85 * cmax),
            vec3<f32>(1.0),
            pow(cmax, 4.0) * 0.25,
        );
        var rgb = mix(tex.rgb, team_lit, white_mask * 0.90 + steel_mask * 0.28);
        rgb = mix(rgb, rgb * (0.85 + 0.25 * in.color.rgb) + in.color.rgb * 0.08, 0.32);
        return vec4<f32>(rgb, tex.a * in.color.a);
    }

    var c = tex * in.color;
    if fx > 0.0 {
        let d = length(in.local);
        let detail = smoothstep(10.0, 24.0, in.fx.y);
        let flicker = 0.85 + 0.15 * sin(globals.time * 40.0);
        let glow = exp(-d * d * 3.0) * fx * flicker;
        let ring_t = (d - 0.82) * 9.0;
        let ring = exp(-ring_t * ring_t) * fx * detail;
        let heat = vec3<f32>(1.0, 0.62, 0.25) * (glow * 0.6)
            + vec3<f32>(1.0, 0.90, 0.70) * (ring * 0.5);
        let ga = clamp(glow * 0.55 + ring * 0.45, 0.0, 1.0) * fx;
        c = vec4<f32>(c.rgb + heat * (1.0 - c.a), max(c.a, ga));
    }
    return c;
}

@fragment
fn fs_main(in: SpriteVertexOutput) -> @location(0) vec4<f32> {
    return shade_sprite(in);
}

// WebGL canvas is a plain UNORM surface (no hardware linear->sRGB encode), so
// encode here to match the native sRGB swapchain. Selected by surface format at
// pipeline creation — same contract as map.wgsl. Alpha stays linear.
@fragment
fn fs_main_srgb(in: SpriteVertexOutput) -> @location(0) vec4<f32> {
    let c = shade_sprite(in);
    return vec4<f32>(pow(max(c.rgb, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.2)), c.a);
}

