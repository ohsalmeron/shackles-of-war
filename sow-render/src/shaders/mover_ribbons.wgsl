// Wide trails: the wake of a warship and the exhaust of a bomb.
// The CPU sends the line and, at every joint, how long ago the ship or bomb was there and how
// far behind it is now. Foam, smoke and flame all come from those two numbers.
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
// Field names MUST match `RibbonSegmentGpu` in mover_renderer.rs.
struct RibbonSegment {
    p0: vec2<f32>,
    p1: vec2<f32>,
    // Direction of the line at each end. Neighbours share it, so bends have no seams.
    t0: vec2<f32>,
    t1: vec2<f32>,
    // Seconds since the ship or bomb was at each end.
    age: vec2<f32>,
    // Pixels behind the head at each end.
    behind: vec2<f32>,
    color: vec4<f32>,
    // x: what leaves it, y: its sprite in pixels, z: grain of the foam or smoke in tiles,
    // w: flags, see DETAIL, MOVING and BURNING.
    look: vec4<f32>,
}

var<uniform> globals: MoverGlobals;

struct RibbonVertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) color: vec4<f32>,
    // x: pixels from the centre line, y: half-width in pixels, z: age, w: pixels behind the head.
    @location(1) shape: vec4<f32>,
    // xy: grains across the map, so foam and smoke stay where they were left and never swim.
    // z: how much the positive side of the ribbon faces the light.
    @location(2) grain: vec3<f32>,
    @location(3) look: vec4<f32>,
}

// What a ribbon paints: a colour that covers what is under it, and light added on top.
struct Paint {
    rgb: vec3<f32>,
    a: f32,
    light: vec3<f32>,
}

// Same order as `RibbonKind`.
const HYDROGEN: f32 = 2.0;
const MIRV: f32 = 3.0;
const WARHEAD: f32 = 4.0;

const DETAIL: u32 = 1u;
const MOVING: u32 = 2u;
const BURNING: u32 = 4u;

fn has(look: vec4<f32>, flag: u32) -> bool {
    return (u32(look.w + 0.5) & flag) != 0u;
}

// Same seconds as `RibbonKind::secs`.
fn lasts(kind: f32) -> f32 {
    if kind < 1.5 { return 2.6; }
    if kind < 2.5 { return 3.2; }
    if kind < 3.5 { return 2.8; }
    return 0.9;
}

fn ribbon_vertex(vi: u32, seg: RibbonSegment, half_w: vec2<f32>, sway: f32) -> RibbonVertexOutput {
    var out: RibbonVertexOutput;
    // (side of the line, end of the segment): two triangles.
    let corners = array<vec2<f32>, 6>(
        vec2(-1.0, 0.0),
        vec2(1.0, 0.0),
        vec2(1.0, 1.0),
        vec2(-1.0, 0.0),
        vec2(1.0, 1.0),
        vec2(-1.0, 1.0),
    );
    let corner = corners[vi];
    let along = mix(seg.t0, seg.t1, corner.y);
    let len = length(along);
    let tangent = select(vec2(1.0, 0.0), along / max(len, 1e-6), len > 1e-6);
    let normal = vec2(-tangent.y, tangent.x);
    let half = mix(half_w.x, half_w.y, corner.y) * globals.shader_params[__MOVER_TRAIL_WIDTH__].x;
    let line = mix(seg.p0, seg.p1, corner.y);
    // Wind leans on the smoke while there is any. It depends on the place alone, so
    // neighbours bend together.
    let old = clamp(mix(seg.age.x, seg.age.y, corner.y) / lasts(seg.look.x), 0.0, 1.0);
    let wind = sway * smoothstep(0.0, 0.5, old) * (1.0 - smoothstep(0.6, 1.0, old))
        * sin(dot(line / seg.look.z, vec2(0.41, 0.33)));
    let world = line + normal * (half * corner.x + wind) / globals.zoom;
    let screen = world * globals.zoom + globals.camera_pos;
    out.clip_position = vec4(
        screen.x / globals.screen_size.x * 2.0 - 1.0,
        1.0 - screen.y / globals.screen_size.y * 2.0,
        0.0,
        1.0,
    );
    out.color = seg.color * globals.shader_params[__MOVER_TRAIL_TINT__]
        * vec4<f32>(1.0, 1.0, 1.0, globals.shader_params[__MOVER_TRAIL_OPACITY__].x);
    out.shape = vec4(
        half * corner.x,
        half,
        mix(seg.age.x, seg.age.y, corner.y),
        mix(seg.behind.x, seg.behind.y, corner.y),
    );
    // The light of the board comes from the upper left.
    out.grain = vec3(world / seg.look.z, dot(normal, vec2(-0.55, -0.835)));
    out.look = seg.look;
    return out;
}

fn hash21(p_in: vec2<f32>) -> f32 {
    var p3 = fract(vec3<f32>(p_in.x, p_in.y, p_in.x) * 0.1031);
    p3 += dot(p3, p3.yzx + vec3<f32>(33.33));
    return fract((p3.x + p3.y) * p3.z);
}

// Repeats every 251 cells. Wrapping the cells keeps the hash exact on any map size: a driver may
// round `cell + 1` and the next `cell` differently, and that would cut the smoke along a line.
fn vnoise2(p: vec2<f32>) -> f32 {
    let cell = floor(p);
    let f = p - cell;
    let u = f * f * (3.0 - 2.0 * f);
    let i = cell - floor((cell + 0.5) / 251.0) * 251.0;
    let j = select(i + 1.0, vec2<f32>(0.0), i > vec2<f32>(249.5));
    let a = hash21(i);
    let b = hash21(vec2<f32>(j.x, i.y));
    let c = hash21(vec2<f32>(i.x, j.y));
    let d = hash21(j);
    return mix(mix(a, b, u.x), mix(c, d, u.x), u.y);
}

// Two octaves, each on its own slant so the grid behind the noise never shows. x: big, y: small.
fn grains(p: vec2<f32>, drift: vec2<f32>) -> vec2<f32> {
    let a = vec2<f32>(p.x * 0.80 - p.y * 0.60, p.x * 0.60 + p.y * 0.80);
    let b = vec2<f32>(p.x * 0.45 + p.y * 0.89, p.y * 0.45 - p.x * 0.89) * 2.3;
    return vec2<f32>(vnoise2(a), vnoise2(b + drift));
}

// Seconds for the noise that boils, or a still picture with reduced motion.
fn clock(look: vec4<f32>) -> f32 {
    return select(0.0, globals.time, has(look, MOVING));
}

fn cover(under: Paint, rgb: vec3<f32>, a: f32) -> Paint {
    let total = a + under.a * (1.0 - a);
    return Paint(
        (rgb * a + under.rgb * under.a * (1.0 - a)) / max(total, 1e-4),
        total,
        under.light * (1.0 - a),
    );
}

// ── Wake ────────────────────────────────────────────────────────────────

const WAKE_SECS: f32 = 2.6;

// Opens in a V from the bow. From afar the sea it covers is what limits it, not the ship.
fn wake_half_width(hull: f32, behind: f32) -> f32 {
    let open = min(1.05 * hull, 2.5 * globals.zoom);
    return 0.13 * hull + open * (1.0 - exp(-behind / (3.4 * hull)));
}

@vertex
fn vs_wake(@builtin(vertex_index) vi: u32, seg: RibbonSegment) -> RibbonVertexOutput {
    let hull = seg.look.y;
    let half_w = vec2(
        wake_half_width(hull, seg.behind.x),
        wake_half_width(hull, seg.behind.y),
    );
    return ribbon_vertex(vi, seg, half_w, 0.0);
}

fn shade_wake(in: RibbonVertexOutput) -> Paint {
    let hull = in.look.y;
    let half = max(in.shape.y, 0.5);
    let x = abs(in.shape.x) / half;
    // Hulls from the centre line and hulls behind the bow.
    let y = abs(in.shape.x) / hull;
    let d = in.shape.w / hull;
    let fresh = 1.0 - clamp(in.shape.z / WAKE_SECS, 0.0, 1.0);
    let team = in.color.rgb;
    let foam_rgb = mix(vec3<f32>(0.93, 0.98, 1.0), team, 0.16);

    if !has(in.look, DETAIL) {
        // From afar, or on low graphics: a soft streak of foam.
        let wash = 1.0 - smoothstep(0.05, 0.34, y);
        let streak = max(wash * 0.8, (1.0 - x) * 0.35) * fresh;
        return Paint(mix(foam_rgb, team, 0.3), streak, vec3<f32>(0.0));
    }

    // Foam lies on the water where it was churned, and slowly turns over.
    let t = clock(in.look);
    let n = grains(in.grain.xy, vec2<f32>(t * 0.35, -t * 0.25));
    let foam = clamp((n.x * 0.55 + n.y * 0.45 - 0.5) * 1.7 + 0.5, 0.0, 1.0);

    // Screw wash: white water under the stern that breaks into patches, thins and sinks.
    let lane = 0.15 + 0.030 * d + 0.05 * (n.x - 0.5);
    let across = 1.0 - smoothstep(0.30, 1.0, y / lane);
    let churn = across * fresh * exp(-max(d - 1.0, 0.0) * 0.10);
    let patches = smoothstep(0.86 - churn, 1.46 - churn, foam + 0.25 * across)
        * smoothstep(0.0, 0.22, churn);
    let wash = max(patches, churn * 0.45) * smoothstep(0.70, 1.0, d);

    // Bow wave: one clean crest along the hull that breaks up into the feathers behind.
    let rim = (x - 0.84) / 0.10;
    let bow = exp(-rim * rim) * exp(-d * 0.50) * smoothstep(0.0, 0.25, d);

    // Feathers: short crests that run out and back, each one behind and outside the last.
    let p = fract((d - 1.35 * y) * 1.20 + (n.x - 0.5) * 0.45);
    let crest = smoothstep(0.0, 0.14, p) * (1.0 - smoothstep(0.14, 0.55, p));
    let arm = smoothstep(0.50, 0.86, x) * (1.0 - smoothstep(0.88, 1.0, x));
    let spent = fresh * exp(-max(d - 1.0, 0.0) * 0.24);
    let feather = crest * arm * smoothstep(0.25, 0.75, foam + 0.45 * spent) * spent
        * smoothstep(0.3, 1.2, d);

    // Water pushed aside: the owner's colour in the trough, a dark slope behind every crest.
    let sheet = 0.24 * fresh * (1.0 - x * x) * exp(-d * 0.06) * smoothstep(0.0, 0.8, d);
    let slope = smoothstep(0.50, 0.95, p) * arm * 0.22 * spent;

    var out = Paint(team * 0.85, sheet, vec3<f32>(0.0));
    out = cover(out, vec3<f32>(0.005, 0.02, 0.05), slope);
    let white = clamp(wash * 0.92 + bow * 0.95 + feather * 0.85, 0.0, 1.0);
    return cover(out, foam_rgb, white * smoothstep(0.0, 0.35, fresh));
}

// ── Bomb ────────────────────────────────────────────────────────────────

fn smoke_half_width(kind: f32, size: f32, age: f32) -> f32 {
    let grown = sqrt(clamp(age / lasts(kind), 0.0, 1.0));
    if kind > WARHEAD - 0.5 {
        return size * (0.36 + 0.06 * grown);
    }
    let heavy = select(1.0, 1.20, kind > HYDROGEN - 0.5 && kind < HYDROGEN + 0.5);
    return heavy * (0.42 * size + (0.28 * size + 0.20 * globals.zoom) * grown);
}

@vertex
fn vs_smoke(@builtin(vertex_index) vi: u32, seg: RibbonSegment) -> RibbonVertexOutput {
    let kind = seg.look.x;
    let size = seg.look.y;
    var half_w = vec2(
        smoke_half_width(kind, size, seg.age.x),
        smoke_half_width(kind, size, seg.age.y),
    );
    // Once the smoke is gone only the thin line of the flight remains.
    if seg.age.y >= lasts(kind) - 1e-3 {
        half_w = vec2(max(0.10 * size, 1.6));
    }
    return ribbon_vertex(vi, seg, half_w, select(0.0, 0.16 * size, has(seg.look, DETAIL)));
}

// One flame: y across, h from the nozzle (0) to the tip (1). x: its body, y: its white-hot core.
fn flame_at(y: f32, h: f32, width: f32) -> vec2<f32> {
    if h < -0.12 || h > 1.0 {
        return vec2<f32>(0.0);
    }
    let up = max(h, 0.0);
    // Swells out of the nozzle and closes to a point.
    let w = width * (0.62 + 1.5 * sqrt(up)) * pow(1.0 - up, 0.85) + 0.004;
    let e = y / w;
    let on = smoothstep(-0.12, 0.0, h);
    return vec2<f32>(exp(-e * e * 1.6) * on * smoothstep(1.0, 0.55, h),
        exp(-e * e * 4.2) * on * pow(1.0 - up, 1.2));
}

fn shade_smoke(in: RibbonVertexOutput) -> Paint {
    let kind = in.look.x;
    let size = in.look.y;
    let half = max(in.shape.y, 0.5);
    let y = in.shape.x;
    let x = y / half;
    let secs = lasts(kind);
    let age = in.shape.z / secs;
    let fuel = in.color.rgb;
    let time = clock(in.look);
    // The bomb covers the first pixels of its own trail.
    let d = (in.shape.w - 0.38 * size) / size;
    let detail = has(in.look, DETAIL);

    // Line of the flight, all the way back to the silo.
    let line_w = max(0.040 * size, 0.75);
    let line = exp(-y * y / (line_w * line_w)) * smoothstep(0.4, 0.95, age)
        * (0.16 + 0.26 * exp(-max(in.shape.z - secs, 0.0) * 0.22));
    var out = Paint(mix(vec3<f32>(0.86, 0.87, 0.90), fuel, 0.12), line, vec3<f32>(0.0));

    var puff = 0.5;
    if detail && age < 1.0 {
        // Puffs hang in the air where they were left and boil slowly.
        puff = dot(grains(in.grain.xy, vec2<f32>(time * 0.55, -time * 0.4)), vec2<f32>(0.62, 0.38));
    }
    if age < 1.0 {
        // The column starts as thin as the nozzle and fills out behind the flame.
        let r = x / mix(0.42, 0.96, smoothstep(-0.2, 1.7, d));
        let round = 1.0 - r * r;
        let mass = round + (puff - 0.5) * 1.15 * smoothstep(1.0, 0.72, abs(x)) - 0.66 * age;
        var thick = 0.88;
        var pale = vec3<f32>(0.80, 0.77, 0.73);
        var dark = vec3<f32>(0.115, 0.100, 0.100);
        if kind > WARHEAD - 0.5 {
            thick = 0.50;
        } else if kind > MIRV - 0.5 {
            pale = vec3<f32>(0.78, 0.74, 0.70);
        } else if kind > HYDROGEN - 0.5 {
            thick = 0.94;
            pale = vec3<f32>(0.76, 0.83, 0.92);
            dark = vec3<f32>(0.085, 0.110, 0.165);
        }
        let old = 1.0 - age;
        let smoke = smoothstep(0.06, 0.46, mass) * pow(old, 1.15) * thick * smoothstep(-0.2, 0.7, d);
        // A round column lit from the upper left, dark underneath, glowing near the flame.
        let lit = clamp(0.50 + 0.52 * r * in.grain.z + (puff - 0.5) * 1.05, 0.0, 1.0);
        let heat = exp(-max(d, 0.0) * 0.62);
        out = cover(out, mix(dark, pale, lit * lit * (3.0 - 2.0 * lit)), smoke);
        out.light += fuel * smoke * heat * (0.15 + 0.75 * puff) * max(round, 0.0);
    }

    if has(in.look, BURNING) {
        let flicker = 1.0 + 0.07 * sin(time * 47.0) + 0.05 * sin(time * 29.0);
        // The hot gas licks to the sides as it leaves the nozzle behind.
        let lick = y / size + (puff - 0.5) * 0.16 * smoothstep(0.2, 1.6, d);
        var fire = vec2<f32>(0.0);
        var hot = vec3<f32>(1.0, 0.93, 0.74);
        if kind > WARHEAD - 0.5 {
            // Falling back through the air: a white-hot sheath that burns out behind it.
            fire = flame_at(lick, (d + 0.25) / 2.5, 0.115);
        } else if kind > MIRV - 0.5 {
            // Three engines whose exhausts wind around each other.
            let turn = d * 3.2 - time * 7.0;
            for (var i = 0; i < 3; i++) {
                let at = 0.17 * sin(turn + f32(i) * 2.0944) * (1.0 - 0.25 * d);
                fire = max(fire, flame_at(lick - at, d / (2.3 * flicker), 0.072));
            }
            hot = vec3<f32>(1.0, 0.95, 0.80);
        } else {
            let reach = select(2.2, 2.7, kind > HYDROGEN - 0.5) * flicker;
            fire = flame_at(lick, d / reach, 0.140);
            // Shock diamonds in the core.
            let node = fract(d * 2.6) - 0.5;
            fire.y *= 0.70 + 0.80 * exp(-node * node * 22.0)
                * globals.shader_params[__MOVER_TRAIL_REENTRY__].x;
        }
        if kind > HYDROGEN - 0.5 && kind < HYDROGEN + 0.5 {
            hot = vec3<f32>(0.86, 0.96, 1.0);
            if detail && d > 0.0 {
                // Two strands of blue light that wind down the column.
                let turn = d * 3.1 - time * 5.0;
                let swing = 0.27 * smoothstep(0.0, 0.8, d);
                let gap = vec2<f32>(y / size - swing * sin(turn), y / size + swing * sin(turn));
                let front = vec2<f32>(0.62 + 0.38 * cos(turn), 0.62 - 0.38 * cos(turn));
                let strand = dot(exp(-gap * gap * 560.0), front) * exp(-d * 0.34);
                out.light += (fuel + vec3<f32>(0.10, 0.16, 0.10)) * strand;
            }
        }
        let core = clamp(fire.y, 0.0, 1.0);
        out = cover(out, mix(fuel, hot, core), clamp(fire.x * 0.95, 0.0, 1.0));
        // Glow around the flame, gone before the edge of the ribbon.
        let r = vec2<f32>(max(d - 0.3, 0.0) * 0.75, y / size * 4.4);
        out.light += fuel * 0.30 * exp(-dot(r, r)) * smoothstep(-0.4, 0.1, d) * (1.0 - fire.x);
    }
    return out;
}

// ── Output ──────────────────────────────────────────────────────────────

// Premultiplied: colour covers what is under it and light adds to it, in one draw.
fn finish(paint: Paint, rgb: vec3<f32>, fade: f32) -> vec4<f32> {
    let color = vec4<f32>(rgb * paint.a + paint.light, paint.a) * fade;
    if color.a + max(color.r, max(color.g, color.b)) < 0.004 {
        discard;
    }
    return color;
}

// WebGL canvas is a plain UNORM surface (no hardware linear->sRGB encode), so
// encode here to match the native sRGB swapchain. Selected by surface format at
// pipeline creation, same contract as map.wgsl. Alpha stays linear.
fn encoded(rgb: vec3<f32>) -> vec3<f32> {
    return pow(max(rgb, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.2));
}

@fragment
fn fs_wake(in: RibbonVertexOutput) -> @location(0) vec4<f32> {
    let paint = shade_wake(in);
    return finish(paint, paint.rgb, in.color.a);
}

@fragment
fn fs_wake_srgb(in: RibbonVertexOutput) -> @location(0) vec4<f32> {
    let paint = shade_wake(in);
    return finish(paint, encoded(paint.rgb), in.color.a);
}

@fragment
fn fs_smoke(in: RibbonVertexOutput) -> @location(0) vec4<f32> {
    let paint = shade_smoke(in);
    return finish(paint, paint.rgb, in.color.a);
}

@fragment
fn fs_smoke_srgb(in: RibbonVertexOutput) -> @location(0) vec4<f32> {
    let paint = shade_smoke(in);
    return finish(paint, encoded(paint.rgb), in.color.a);
}
