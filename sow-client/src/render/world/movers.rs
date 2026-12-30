use crate::render::gpu::{
    MoverInstanceGpu, MoverRenderer, MoverSpriteId, RibbonKind, RibbonLook, RibbonPoint,
    TRAIL_STYLE_BEAM, TRAIL_STYLE_FLAT, TRAIL_STYLE_PLUME, TrailSegmentGpu,
};
use sow_core::fast_hash::FxHashMap;
use sow_core::game::{BuildingKind, ProjectileKind, UnitType};
use sow_core::protocol::{BuildingSnapshot, FleetSnapshot, ProjectileSnapshot, SimSnapshot};
use std::collections::HashMap;

const TRAIL_CAP: usize = 32;
const NUKE_ARC_MIN_HEIGHT: f32 = 50.0;
/// Length of a ship, in tiles.
const SHIP_TILES: f32 = 1.0;
/// Tiles of route averaged to each side of a ship to place its hull. Sea routes step from tile to
/// tile at right angles; the average of ~5 steps is a straight diagonal and a smooth turn.
const COURSE_REACH: f32 = 2.4;
/// Tiles of route behind and ahead that aim the bow. Short enough to follow tight turns cleanly.
const BOW_REACH: f32 = 3.2;
/// Rudder: how much of the turn left is taken each tick, and base radians per tick before
/// speed scaling (faster warships turn faster so they never slide sideways).
const RUDDER: f32 = 0.62;
const TURN_PER_TICK: f32 = 0.85;
/// A ship that has not sailed yet shows its side.
const RESTING_HEADING: f32 = std::f32::consts::FRAC_PI_2;
/// A new order starts its route slightly off the drawn hull; this much of the gap is left a tick
/// later.
const DRIFT_KEPT: f32 = 0.55;
/// A ship found farther than this from where it was drawn began a trip elsewhere, like a trade
/// ship back at its port: it must not cross the map to get there.
const NEW_TRIP_TILES: f32 = 8.0;
/// Wake of a ship: the last places its hull was drawn, closer together where it turned.
const WAKE_POINTS: usize = 16;
const WAKE_SPACING: f32 = 2.0;
const WAKE_TURN: f32 = 0.25;
const WAKE_TURN_SPACING: f32 = 0.6;
/// Shortest stretch of wake worth a segment of its own, in screen pixels.
const WAKE_SEGMENT_PX: f32 = 6.0;
/// Simulation tick, in seconds. Foam and smoke age by ticks, so a trail covers the same tiles at
/// any game speed and waits during a pause.
const TICK_SECS: f32 = 0.1;
/// Screen pixels that each stretch of a bomb's smoke covers, and of the thin line behind it.
const SMOKE_STRETCH_PX: f32 = 14.0;
const LINE_STRETCH_PX: f32 = 48.0;
/// Smoke of a bomb inside a swarm, in screen pixels.
const SWARM_SMOKE_PX: f32 = 64.0;
/// Trails of ships and bombs already gone that may fade at once.
const MAX_SPENT_TRAILS: usize = 256;
const FLEET_LOCATE_DURATION_SECS: f32 = 3.0;
/// Smoke left by a spent SAM interceptor, battery to intercept point.
const SAM_WAKE_SECS: f32 = 1.6;
/// Electric bolt that links the intercept back to the battery.
const SAM_BOLT_SECS: f32 = 0.3;
const SAM_WAKE_SEGMENTS: usize = 12;
const MAX_SAM_WAKES: usize = 64;
const SAM_SMOKE_RGB: [f32; 3] = [0.80, 0.83, 0.88];

#[derive(Clone, Copy, PartialEq, Eq)]
enum TrailMode {
    Normal,
    /// Flying warheads and interceptors: the caller projects them onto the board at their own
    /// height, and they draw in the deferred pass.
    Airborne,
}

/// Seconds on a 10-minute wrapping clock for animated trail shaders (keeps f32 precise).
pub fn trail_clock() -> f32 {
    static START: std::sync::OnceLock<web_time::Instant> = std::sync::OnceLock::new();
    START
        .get_or_init(web_time::Instant::now)
        .elapsed()
        .as_secs_f32()
        % 600.0
}

/// Exhaust plume along a trail (`fraction` 0 = oldest tail, 1 = nozzle): white-hot and narrow
/// at the nozzle, the propellant colour behind it, then widening grey smoke.
#[inline]
fn plume_at(width: f32, color: [f32; 4], fraction: f32) -> (f32, [f32; 4]) {
    const HOT: [f32; 3] = [1.0, 0.94, 0.72];
    const SMOKE: [f32; 3] = [0.58, 0.56, 0.55];
    let heat = fraction.powi(4);
    let smoke = (1.0 - fraction).powf(1.3) * 0.85;
    let mut rgb = [0.0; 3];
    for c in 0..3 {
        let aged = color[c] + (SMOKE[c] - color[c]) * smoke;
        rgb[c] = aged + (HOT[c] - aged) * heat;
    }
    (
        width * (1.35 - 0.75 * fraction),
        [rgb[0], rgb[1], rgb[2], color[3]],
    )
}

#[inline]
fn lerp2(a: [f32; 2], b: [f32; 2], t: f32) -> [f32; 2] {
    [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t]
}

#[inline]
fn wake_hash(key: u32) -> f32 {
    let mut x = key.wrapping_mul(0x9E37_79B9);
    x ^= x >> 16;
    x = x.wrapping_mul(0x7FEB_352D);
    x ^= x >> 15;
    (x & 0xFFFF) as f32 / 65_535.0
}

/// Spent SAM interceptor: its smoke drifts and thins out, and for a moment a jagged bolt
/// re-strikes between the intercept point and the battery.
fn push_sam_wake(
    renderer: &mut crate::render::gpu::MoverRenderer,
    wake: &SamWake,
    width: f32,
    params: &MoverPackParams<'_>,
) {
    let zoom = params.input.camera_zoom.max(0.001);
    let [x0, y0] = wake.from;
    let [x1, y1] = wake.to;
    let pad = width * 4.0 + 8.0;
    if !params
        .input
        .world_rect_visible([x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1)], pad)
    {
        return;
    }
    let age = wake.started.elapsed().as_secs_f32();
    let t = (age / SAM_WAKE_SECS).clamp(0.0, 1.0);
    let d = [wake.to[0] - wake.from[0], wake.to[1] - wake.from[1]];
    let len = d[0].hypot(d[1]);
    if len < 0.01 {
        return;
    }
    let n = [-d[1] / len, d[0] / len];
    let segments = SAM_WAKE_SEGMENTS as f32;
    // A wake left in the air keeps the interceptor's air line; one without it lies on the ground.
    let air = wake.air.zip(params.input.tabletop.as_deref());
    let along = |i: usize, offset: f32| {
        let f = i as f32 / segments;
        let point = [
            wake.from[0] + d[0] * f + n[0] * offset,
            wake.from[1] + d[1] * f + n[1] * offset,
        ];
        match air {
            Some(((launch, meet), table)) => {
                table.project_at_height(point, launch + (meet - launch) * f)
            }
            None => point,
        }
    };
    let push = |renderer: &mut crate::render::gpu::MoverRenderer, segment: TrailSegmentGpu| {
        if air.is_some() {
            renderer.push_nuke_trail_segment(segment);
        } else {
            renderer.push_trail_segment(segment);
        }
    };

    // Smoke: sways sideways and widens as it dissipates; older smoke near the battery is fainter.
    let sway = (1.5 / zoom + len * 0.04) * t;
    let phase = wake_hash(wake.seed) * std::f32::consts::TAU;
    let smoke_point = |i: usize| {
        let f = i as f32 / segments;
        along(i, (f * 7.0 + phase + t * 2.5).sin() * sway * f.sqrt())
    };
    let smoke_alpha = 0.6 * (1.0 - t) * (1.0 - t);
    let smoke_width = width * (0.8 + 1.8 * t);
    for i in 0..SAM_WAKE_SEGMENTS {
        let f = (i as f32 + 0.5) / segments;
        push(
            renderer,
            TrailSegmentGpu {
                p0: smoke_point(i),
                p1: smoke_point(i + 1),
                width: smoke_width,
                color: [
                    SAM_SMOKE_RGB[0],
                    SAM_SMOKE_RGB[1],
                    SAM_SMOKE_RGB[2],
                    smoke_alpha * (0.35 + 0.65 * f),
                ],
                style: TRAIL_STYLE_PLUME,
            },
        );
    }

    // Bolt (Future interceptors): re-strikes at 24 Hz with a fresh jagged path, skipping some
    // strikes to flicker.
    if age >= SAM_BOLT_SECS || wake.tier < 3 {
        return;
    }
    let strike = (age * 24.0) as u32;
    let strike_key = wake.seed ^ strike.wrapping_mul(0x85EB_CA6B);
    if wake_hash(strike_key) < 0.2 {
        return;
    }
    let fade = 1.0 - age / SAM_BOLT_SECS;
    let jag = (4.0 / zoom).max(len * 0.07);
    let bolt_point = |i: usize| {
        let edge = i == 0 || i == SAM_WAKE_SEGMENTS;
        let offset = if edge {
            0.0
        } else {
            (wake_hash(strike_key.wrapping_add(i as u32 * 0x27D4_EB2F)) - 0.5) * jag
        };
        along(i, offset)
    };
    for i in 0..SAM_WAKE_SEGMENTS {
        push(
            renderer,
            TrailSegmentGpu {
                p0: bolt_point(i),
                p1: bolt_point(i + 1),
                width: width.max(2.0),
                color: [0.45, 0.85, 1.0, 0.95 * fade],
                style: TRAIL_STYLE_BEAM,
            },
        );
    }
}

#[inline]
pub fn world_to_tile(wx: f32, wy: f32) -> (i32, i32) {
    (wx.floor() as i32, wy.floor() as i32)
}

#[inline]
pub fn tile_to_world(tile: u32, map_w: u32) -> (f32, f32) {
    let tx = (tile % map_w) as f32;
    let ty = (tile / map_w) as f32;
    let wx = tx + 0.5;
    let wy = ty + 0.5;
    (wx, wy)
}

/// Tiles sailed along the current route, or `None` for a ship at rest.
fn tiles_sailed(fleet: &FleetSnapshot) -> Option<f32> {
    (fleet.path_cursor > 0 && !fleet.path.is_empty()).then(|| {
        ((fleet.path_cursor - 1) as f32 + fleet.movement_progress.clamp(0.0, 1.0))
            .min((fleet.path.len() - 1) as f32)
    })
}

/// Where a hull is drawn after sailing `s` tiles of `path`: the mean of the route around it. It
/// depends on nothing but the route, so every overlay finds the hull in the same place.
fn course_point(path: &[u32], map_w: u32, s: f32) -> [f32; 2] {
    let end = path.len().saturating_sub(1) as f32;
    let s = s.clamp(0.0, end);
    // The reach closes at both ends, so a trip starts and ends exactly on its tiles.
    let reach = COURSE_REACH.min(s).min(end - s);
    if reach < 1e-3 {
        return path_world_at(path, map_w, s).into();
    }
    // A tile weighs as much as the route around it: all of it by the time the next one is
    // reached, half on the tile itself. This is the part of that weight left behind at `t`.
    let behind = |t: f32| {
        let t = t.clamp(-1.0, 1.0);
        0.5 + t - 0.5 * t * t.abs()
    };
    let (from, to) = (s - reach, s + reach);
    let (first, last) = (from as usize, (to as usize + 1).min(path.len() - 1));
    // Measured from the first tile: small numbers keep the hull from trembling.
    let (x0, y0) = tile_to_world(path[first], map_w);
    let mut sum = [0.0; 2];
    for (i, &tile) in (first..).zip(&path[first..=last]) {
        let weight = behind(to - i as f32) - behind(from - i as f32);
        let (x, y) = tile_to_world(tile, map_w);
        sum[0] += (x - x0) * weight;
        sum[1] += (y - y0) * weight;
    }
    [x0 + sum[0] / (to - from), y0 + sum[1] / (to - from)]
}

/// Which way the bow points there, or `None` when the route leads nowhere.
fn course_bow(path: &[u32], map_w: u32, s: f32) -> Option<[f32; 2]> {
    let end = path.len().saturating_sub(1) as f32;
    let (x0, y0) = path_world_at(path, map_w, (s - BOW_REACH).max(0.0));
    let (x1, y1) = path_world_at(path, map_w, (s + BOW_REACH).min(end));
    let bow = [x1 - x0, y1 - y0];
    (bow[0] * bow[0] + bow[1] * bow[1] > 1e-4).then_some(bow)
}

/// Whether two places on the map are at most `tiles` apart.
#[inline]
fn within(a: [f32; 2], b: [f32; 2], tiles: f32) -> bool {
    let (dx, dy) = (a[0] - b[0], a[1] - b[1]);
    dx * dx + dy * dy <= tiles * tiles
}

/// Sprite angle for a direction on the board: 0 = up, clockwise.
#[inline]
fn heading_of(direction: [f32; 2]) -> f32 {
    direction[1].atan2(direction[0]) + std::f32::consts::FRAC_PI_2
}

/// One tick of rudder: `from` turned toward `to` by the shortest way, easing out of the turn.
fn turn_toward(from: f32, to: f32, max_step: f32) -> f32 {
    let turn = std::f32::consts::TAU;
    let left = to - from;
    let left = left - (left / turn).round_ties_even() * turn;
    from + (left * RUDDER).clamp(-max_step, max_step)
}

#[inline]
pub(crate) fn fleet_world_pos(fleet: &FleetSnapshot, map_w: u32) -> (f32, f32) {
    let w = map_w.max(1);
    match tiles_sailed(fleet) {
        Some(s) => course_point(&fleet.path, w, s).into(),
        None => tile_to_world(fleet.current_tile, w),
    }
}

#[inline]
fn fleet_sprite_for_unit(unit_type: UnitType) -> MoverSpriteId {
    match unit_type {
        UnitType::TransportShip => MoverSpriteId::TransportShip,
        UnitType::TradeShip => MoverSpriteId::TradeShip,
        UnitType::Warship => MoverSpriteId::Warship,
    }
}

#[inline]
fn ship_sprite_world_size(base_size: f32, class_scale: f32, min_px: f32, camera_zoom: f32) -> f32 {
    let mut size = base_size * class_scale;
    if min_px > 0.0 && size * camera_zoom < min_px {
        size = min_px / camera_zoom.max(0.0001);
    }
    size
}

#[inline]
fn flight_progress(path_len: usize, path_index: f32) -> f32 {
    if path_len <= 1 {
        1.0
    } else {
        (path_index / (path_len - 1) as f32).clamp(0.0, 1.0)
    }
}

#[inline]
fn nuke_arc_height(progress: f32, peak: f32) -> f32 {
    peak * progress * (1.0 - progress)
}

/// Where a warhead is drawn on the tabletop. The relief under its path would make it bob over
/// every ridge, so its height eases from the launch ground to the impact ground instead.
#[inline]
fn nuke_board_point(
    table: Option<&sow_render::map_renderer::Tabletop>,
    path: Option<&NukeArcPath>,
    progress: f32,
    point: [f32; 2],
) -> [f32; 2] {
    let Some(table) = table else {
        return point;
    };
    let Some(path) = path else {
        return table.project(point);
    };
    let from = table.ground_height(path.start_world);
    let to = table.ground_height(path.end_world);
    table.project_at_height(point, from + (to - from) * progress.clamp(0.0, 1.0))
}

#[inline]
fn path_world_at(path: &[u32], map_w: u32, index_f: f32) -> (f32, f32) {
    if path.is_empty() {
        return (0.0, 0.0);
    }
    let max_idx = path.len() - 1;
    let idx = (index_f.floor() as usize).min(max_idx);
    let next = (idx + 1).min(max_idx);
    let frac = (index_f - idx as f32).clamp(0.0, 1.0);
    let (x0, y0) = tile_to_world(path[idx], map_w);
    if idx == next || frac <= 0.0 {
        (x0, y0)
    } else {
        let (x1, y1) = tile_to_world(path[next], map_w);
        (x0 + (x1 - x0) * frac, y0 + (y1 - y0) * frac)
    }
}

#[inline]
fn bezier_point(points: [[f32; 2]; 4], t: f32) -> [f32; 2] {
    let one_minus_t = 1.0 - t;
    let a = one_minus_t * one_minus_t * one_minus_t;
    let b = 3.0 * one_minus_t * one_minus_t * t;
    let c = 3.0 * one_minus_t * t * t;
    let d = t * t * t;
    [
        a * points[0][0] + b * points[1][0] + c * points[2][0] + d * points[3][0],
        a * points[0][1] + b * points[1][1] + c * points[2][1] + d * points[3][1],
    ]
}

#[derive(Clone, Copy)]
pub(crate) struct NukeArcPath {
    controls: [[f32; 2]; 4],
    lengths: [f32; 17],
    bounds: [f32; 4], // min x, min y, max x, max y
    start_world: [f32; 2],
    end_world: [f32; 2],
    map_w: u32,
    map_h: u32,
    descending: bool,
}

impl NukeArcPath {
    pub(crate) fn new(
        src_tile: u32,
        dst_tile: u32,
        map_w: u32,
        map_h: u32,
        min_height: f32,
    ) -> Self {
        let s = tile_to_world(src_tile, map_w);
        let e = tile_to_world(dst_tile, map_w);
        Self::from_world([s.0, s.1], [e.0, e.1], map_w, map_h, min_height, false)
    }

    pub(crate) fn from_world(
        start: [f32; 2],
        end: [f32; 2],
        map_w: u32,
        map_h: u32,
        min_height: f32,
        descending: bool,
    ) -> Self {
        let dx = end[0] - start[0];
        let dy = end[1] - start[1];
        let distance = (dx * dx + dy * dy).sqrt();
        let height = if distance == 0.0 {
            0.0
        } else {
            (distance / 3.0).max(min_height)
        };
        let min_y = 0.5;
        let max_y = (map_h.max(1) as f32 - 0.5).max(min_y);
        let controls = if descending {
            let gentle = (distance * 0.16).min(height * 0.5);
            [
                start,
                [
                    start[0] + dx * 0.32,
                    (start[1] + dy * 0.14 - gentle).clamp(min_y, max_y),
                ],
                [
                    start[0] + dx * 0.72,
                    (start[1] + dy * 0.52 - gentle * 0.45).clamp(min_y, max_y),
                ],
                end,
            ]
        } else {
            [
                start,
                [
                    start[0] + dx / 4.0,
                    (start[1] + dy / 4.0 - height).clamp(min_y, max_y),
                ],
                [
                    start[0] + dx * 3.0 / 4.0,
                    (start[1] + dy * 3.0 / 4.0 - height).clamp(min_y, max_y),
                ],
                end,
            ]
        };

        let mut lengths = [0.0; 17];
        let mut prev = controls[0];
        for i in 1..=16 {
            let point = bezier_point(controls, i as f32 / 16.0);
            lengths[i] = lengths[i - 1] + (point[0] - prev[0]).hypot(point[1] - prev[1]);
            prev = point;
        }
        let mut bounds = [start[0], start[1], start[0], start[1]];
        for p in controls {
            bounds = [
                bounds[0].min(p[0]),
                bounds[1].min(p[1]),
                bounds[2].max(p[0]),
                bounds[3].max(p[1]),
            ];
        }
        Self {
            controls,
            lengths,
            bounds,
            start_world: start,
            end_world: end,
            map_w,
            map_h,
            descending,
        }
    }

    fn rebuild(&mut self, min_height: f32) {
        *self = Self::from_world(
            self.start_world,
            self.end_world,
            self.map_w,
            self.map_h,
            min_height,
            self.descending,
        );
    }

    #[inline]
    fn parameter(&self, progress: f32) -> f32 {
        let d = progress.clamp(0.0, 1.0) * self.lengths[16];
        let i = self.lengths.partition_point(|&s| s < d).clamp(1, 16);
        let fraction =
            (d - self.lengths[i - 1]) / (self.lengths[i] - self.lengths[i - 1]).max(f32::EPSILON);
        (i as f32 - 1.0 + fraction) / 16.0
    }

    pub(crate) fn point_at(&self, progress: f32) -> [f32; 2] {
        bezier_point(self.controls, self.parameter(progress))
    }

    fn direction(&self, progress: f32) -> [f32; 2] {
        let t = self.parameter(progress);
        let u = 1.0 - t;
        let [a, b, c, d] = self.controls;
        let axis =
            |i: usize| u * u * (b[i] - a[i]) + 2.0 * u * t * (c[i] - b[i]) + t * t * (d[i] - c[i]);
        [axis(0), axis(1)]
    }
}

#[inline]
fn in_viewport(sx: f32, sy: f32, min_sx: f32, min_sy: f32, max_sx: f32, max_sy: f32) -> bool {
    sx >= min_sx && sx <= max_sx && sy >= min_sy && sy <= max_sy
}

fn locate_highlight_color(color: [f32; 4], intensity: f32) -> [f32; 4] {
    let amount = intensity.clamp(0.0, 1.0) * 0.35;
    [
        color[0] + (1.0 - color[0]) * amount,
        color[1] + (1.0 - color[1]) * amount,
        color[2] + (1.0 - color[2]) * amount,
        color[3] + (1.0 - color[3]) * amount,
    ]
}

/// Seconds from `tick` to the moment drawn, `alpha` of the way to `snap_tick` from the tick before.
fn secs_since(tick: u16, snap_tick: u64, alpha: f32) -> f32 {
    let ticks = (snap_tick as u16).wrapping_sub(tick);
    (f32::from(ticks) - 1.0 + alpha).max(0.0) * TICK_SECS
}

/// What a bomb burns, and the seconds its whole flight takes.
#[derive(Clone, Copy)]
struct Exhaust {
    kind: RibbonKind,
    flight_secs: f32,
}

/// Trail of a warship or bomb that is gone. It fades where it was left.
struct SpentTrail {
    slot: MoverSlot,
    path: Option<NukeArcPath>,
}

/// Lays the ribbons of one frame.
struct RibbonPen<'a> {
    input: &'a crate::app::InputState,
    moving: bool,
    /// Share of the foam and smoke that is drawn, from the head back.
    length: f32,
    /// Screen pixels that may still get foam and puffs. Past them, trails are plain streaks.
    detail_left: f32,
    points: Vec<RibbonPoint>,
}

impl RibbonPen<'_> {
    /// Lays the gathered points as one ribbon, `wide` pixels across at its widest.
    fn lay(&mut self, renderer: &mut MoverRenderer, mut look: RibbonLook, wide: f32) {
        look.detail &= self.detail_left > 0.0;
        let secs = look.kind.secs();
        let input = self.input;
        let mut joints = self.points.iter().map(|joint| (input.board_to_screen(joint.at), joint.age));
        let Some(([mut ax, mut ay], _)) = joints.next() else {
            return;
        };
        let mut on_screen = false;
        let mut painted = 0.0;
        for ([bx, by], age) in joints {
            if ax.max(bx) > -wide
                && ax.min(bx) < input.screen_w + wide
                && ay.max(by) > -wide
                && ay.min(by) < input.screen_h + wide
            {
                on_screen = true;
                if !look.detail {
                    break;
                }
                if age < secs {
                    painted += ((bx - ax).abs() + (by - ay).abs()) * wide;
                }
            }
            (ax, ay) = (bx, by);
        }
        if !on_screen {
            return;
        }
        if look.detail {
            self.detail_left -= painted;
        }
        renderer.push_ribbon(&look, &self.points, self.input.camera_zoom);
    }
}

/// Flame, smoke and thin line behind a bomb, from its silo to `progress` along its arc. `gone` is
/// how many seconds ago it burst there: the flame is out and the smoke stays to fade.
#[allow(clippy::too_many_arguments)]
fn push_exhaust(
    renderer: &mut MoverRenderer,
    pen: &mut RibbonPen<'_>,
    path: &NukeArcPath,
    exhaust: Exhaust,
    progress: f32,
    gone: f32,
    size: f32,
    grain: f32,
    color: [f32; 4],
    dense: bool,
) {
    let zoom = pen.input.camera_zoom;
    let table = pen.input.tabletop.as_deref();
    let secs = exhaust.kind.secs();
    let arc_px = path.lengths[16] * zoom;
    if progress * arc_px < 1.0 || pen.length <= 0.0 {
        return;
    }
    // In a swarm the smoke keeps a constant length on screen, even on map-spanning flights.
    let flight_secs = if dense {
        exhaust.flight_secs.max(secs * arc_px / SWARM_SMOKE_PX)
    } else {
        exhaust.flight_secs
    };
    let smoke_from = (progress - (secs * pen.length - gone).max(0.0) / flight_secs).max(0.0);
    pen.points.clear();
    let mut stretch = |from: f32, to: f32, px: f32, most: f32| {
        let steps = ((to - from) * arc_px / px).ceil().clamp(1.0, most);
        pen.points.extend((0..steps as usize).map(|step| {
            let at = from + (to - from) * step as f32 / steps;
            RibbonPoint {
                at: nuke_board_point(table, Some(path), at, path.point_at(at)),
                age: gone + (progress - at) * flight_secs,
            }
        }));
    };
    if smoke_from > 0.0 && !dense {
        stretch(0.0, smoke_from, LINE_STRETCH_PX, 48.0);
    }
    if smoke_from < progress {
        stretch(smoke_from, progress, SMOKE_STRETCH_PX, 40.0);
    }
    pen.points.push(RibbonPoint {
        at: nuke_board_point(table, Some(path), progress, path.point_at(progress)),
        age: gone,
    });
    let look = RibbonLook {
        kind: exhaust.kind,
        size: size * zoom,
        grain: grain * 0.42,
        color,
        detail: !dense,
        moving: pen.moving,
        burning: gone == 0.0,
    };
    pen.lay(renderer, look, (1.6 * size + 0.5) * zoom);
}

/// Foam behind a warship: every place its hull was drawn while the foam lasts, then its bow.
/// `age` tells how many seconds ago a tick was.
#[allow(clippy::too_many_arguments)]
fn push_foam(
    renderer: &mut MoverRenderer,
    pen: &mut RibbonPen<'_>,
    helm: &Helm,
    hull: [f32; 2],
    heading: f32,
    size: f32,
    color: [f32; 4],
    stride: usize,
    from_afar: bool,
    age: impl Fn(u16) -> f32,
) {
    let secs = RibbonKind::Wake.secs() * pen.length;
    let moved = age(helm.moved);
    if helm.wake_len == 0 || moved >= secs {
        return;
    }
    let input = pen.input;
    let left = usize::from(helm.wake_len);
    // From afar a wake takes fewer, longer stretches; its newest point stays. Of the foam already
    // gone only the last joint counts: the rest fades toward it.
    let mut oldest = left - 1;
    while oldest >= stride && age(helm.wake_tick[oldest]) < secs {
        oldest -= stride;
    }
    pen.points.clear();
    pen.points.extend((oldest..left).step_by(stride).map(|i| RibbonPoint {
        at: input.project_board(helm.wake[i]),
        age: age(helm.wake_tick[i]),
    }));
    let hull = input.project_board(hull);
    let tail = pen.points[0].at;
    // A ship setting out raises its foam little by little.
    let sailed = [hull[0] - tail[0], hull[1] - tail[1]].map(|gap| gap / size.max(1e-3));
    let raised = (sailed[0] * sailed[0] + sailed[1] * sailed[1]).sqrt().min(1.0);
    pen.points.push(RibbonPoint { at: hull, age: moved });
    // From afar the hull covers its own bow.
    if !from_afar {
        let (sin, cos) = heading.sin_cos();
        let bow = [hull[0] + sin * 0.42 * size, hull[1] - cos * 0.42 * size];
        pen.points.push(RibbonPoint { at: bow, age: moved });
    }
    let zoom = input.camera_zoom;
    let look = RibbonLook {
        kind: RibbonKind::Wake,
        size: size * zoom,
        grain: size * 0.24,
        color: [color[0], color[1], color[2], raised],
        detail: !from_afar,
        moving: pen.moving,
        burning: false,
    };
    pen.lay(renderer, look, 2.4 * size * zoom);
}

#[derive(Clone, Copy)]
struct MoverSlot {
    id: u64,
    prev_x: f32,
    prev_y: f32,
    curr_x: f32,
    curr_y: f32,
    path_progress_prev: f32,
    path_progress_curr: f32,
    size: f32,
    color: [f32; 4],
    trail_color: [f32; 4],
    sprite: MoverSpriteId,
    trail_start: u32,
    trail_len: u32,
    is_fleet: bool,
    is_shell: bool,
    /// Bombs only: they fly on an arc and leave smoke.
    exhaust: Option<Exhaust>,
    is_owned_warship: bool,
    health_fraction: f32,
    veterancy: u8,
    era: u8,
    /// Snapshot tick that last carried this mover.
    seen: u64,
    helm: Helm,
}

/// Parabolic arc & short tracer history for a live warship shell.
#[derive(Clone, Copy)]
struct ShellArc {
    origin: [f32; 2],
    initial_dist: f32,
    peak_height: f32,
    trail: [[f32; 2]; 5],
    trail_len: u8,
}

/// Brief procedural muzzle flash right at a firing warship's bow.
#[derive(Clone, Copy)]
struct MuzzleFlash {
    world: [f32; 2],
    started: web_time::Instant,
    era: u8,
    size: f32,
}

const MUZZLE_FLASH_SECS: f32 = 0.14;
const MAX_MUZZLE_FLASHES: usize = 48;

/// What a ship keeps from tick to tick to sail smoothly.
#[derive(Clone, Copy)]
struct Helm {
    /// Sprite angle at the previous and the current tick, on the board.
    heading_prev: f32,
    heading: f32,
    /// Route being sailed (its address) and the tiles sailed along it.
    route: usize,
    sailed: f32,
    /// How far the hull is still drawn from its route after a change of orders.
    drift: [f32; 2],
    wake: [[f32; 2]; WAKE_POINTS],
    /// Tick each wake point was left at, and the last one the hull moved in.
    wake_tick: [u16; WAKE_POINTS],
    moved: u16,
    wake_len: u8,
    wake_heading: f32,
}

impl MoverSlot {
    /// Drawn position `alpha` of the way through the tick.
    #[inline]
    fn hull_at(&self, alpha: f32) -> [f32; 2] {
        lerp2([self.prev_x, self.prev_y], [self.curr_x, self.curr_y], alpha)
    }
}

impl Helm {
    fn new(heading: f32, route: usize, sailed: f32) -> Self {
        Self {
            heading_prev: heading,
            heading,
            route,
            sailed,
            drift: [0.0; 2],
            wake: [[0.0; 2]; WAKE_POINTS],
            wake_tick: [0; WAKE_POINTS],
            moved: 0,
            wake_len: 0,
            wake_heading: heading,
        }
    }

    #[inline]
    fn heading_at(&self, alpha: f32) -> f32 {
        self.heading_prev + (self.heading - self.heading_prev) * alpha
    }

    fn wake(&self) -> &[[f32; 2]] {
        &self.wake[..usize::from(self.wake_len)]
    }

    /// The far end of the wake sinks back into the sea.
    fn shorten_wake(&mut self) {
        if self.wake_len > 0 {
            self.wake.copy_within(1.., 0);
            self.wake_tick.copy_within(1.., 0);
            self.wake_len -= 1;
        }
    }

    /// Leaves a wake point where the hull was drawn at `tick`, so the wake follows it through
    /// every turn.
    fn leave_wake(&mut self, hull: [f32; 2], tick: u16) {
        self.moved = tick.wrapping_add(1);
        if let Some(last) = self.wake().last() {
            let turned = (self.heading_prev - self.wake_heading).abs() >= WAKE_TURN;
            let spacing = if turned { WAKE_TURN_SPACING } else { WAKE_SPACING };
            if within(hull, *last, spacing) {
                return;
            }
        }
        if usize::from(self.wake_len) == WAKE_POINTS {
            self.shorten_wake();
        }
        self.wake[usize::from(self.wake_len)] = hull;
        self.wake_tick[usize::from(self.wake_len)] = tick;
        self.wake_len += 1;
        self.wake_heading = self.heading_prev;
    }
}

/// The simulation intercepts on the nuke's tile path, but the nuke is drawn on its arc.
/// Where a nuke is caught: the meeting point on the plane, the board height both were drawn at
/// (tabletop only) and the battery that fired, when an interceptor was aimed at it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct InterceptPoint {
    pub world: [f32; 2],
    pub height: Option<f32>,
    pub battery: Option<u32>,
}

/// An interceptor flies, on screen, from its battery to where the drawn nuke will be on the
/// intercept tick, so both meet in the same frame.
#[derive(Clone, Copy)]
struct SamAim {
    from: [f32; 2],
    to: [f32; 2],
    target: u64,
    /// Battery tile the interceptor left from (`src_tile`), to style its intercept by tier.
    battery: u32,
    /// How far along its arc the target nuke is at the meeting point (0..1).
    to_progress: f32,
    /// Board heights at launch and at the meeting point, filled in while the nuke arc is known so
    /// the interceptor and the wake it leaves keep the same air line afterwards.
    air: Option<(f32, f32)>,
}

struct SamWake {
    from: [f32; 2],
    to: [f32; 2],
    /// Battery tier: only Future interceptors keep the cyan bolt.
    tier: u8,
    /// Board heights at launch and at the meeting point, when the interceptor was aimed in the air.
    air: Option<(f32, f32)>,
    started: web_time::Instant,
    seed: u32,
}

const BIRTH_SECS: f32 = 1.2;

/// A new hull surges out of the splash, overshoots and settles. Returns its scale and how far it
/// leaps, in sprite sizes.
fn birth_motion(age: f32) -> (f32, f32) {
    let t = age.max(0.0);
    let scale = 0.2 + 0.8 * crate::render::motion::spring_overshoot(t);
    let hop = 0.3 * (t / 0.45 * std::f32::consts::PI).sin().max(0.0) * f32::from(t < 0.45);
    let settle = ((BIRTH_SECS - t) / 0.2).clamp(0.0, 1.0);
    (1.0 + (scale - 1.0) * settle, hop)
}

struct WarshipLaunchPulse {
    center: [f32; 2],
    owner_id: u16,
    started: web_time::Instant,
}

struct WarshipHealthRing {
    center: [f32; 2],
    radius_tiles: f32,
    health: f32,
    reduced_motion: bool,
}

struct FleetLocateRing {
    center: [f32; 2],
    radius_tiles: f32,
    strength: f32,
    pulse: f32,
    reduced_motion: bool,
}

fn warship_health_color(health: f32) -> [f32; 3] {
    let h = health.clamp(0.0, 1.0);
    if h >= 0.55 {
        let t = (h - 0.55) / 0.45;
        [
            0.98 + (0.22 - 0.98) * t,
            0.74 + (0.95 - 0.74) * t,
            0.22 + (0.56 - 0.22) * t,
        ]
    } else {
        let t = h / 0.55;
        [
            1.0 + (0.98 - 1.0) * t,
            0.26 + (0.74 - 0.26) * t,
            0.22 + (0.22 - 0.22) * t,
        ]
    }
}

/// A SAM that just left its battery, for the launch effects (docs/sam-vfx.md § Tobera).
#[derive(Clone, Copy, Debug)]
pub(crate) struct SamLaunch {
    pub from: [f32; 2],
    pub to: [f32; 2],
    pub battery: u32,
    pub owner_id: u16,
    /// Order inside its battery's salvo this snapshot, to stagger the flashes.
    pub salvo_index: u8,
    /// The battery's SAM tier (1 Atomic, 2 Modern, 3 Future).
    pub tier: u8,
}

/// A flying interceptor's nozzle this frame, for its exhaust sparks (docs/sam-vfx.md § Misil).
/// Only visible interceptors have a slot, so these are already fog-filtered.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SamExhaust {
    pub world: [f32; 2],
    /// Board height of the nozzle (tabletop only).
    pub height: Option<f32>,
    /// Flight direction on the plane, radians.
    pub angle: f32,
    pub tier: u8,
}

/// Per-interceptor style: its battery's tier and when it left (for the boost phase).
#[derive(Clone, Copy)]
struct SamMeta {
    tier: u8,
    born: web_time::Instant,
}

/// The first part of the flight, where the trail leaves thick and bright.
const SAM_BOOST_SECS: f32 = 0.25;
/// Tier 2 wake spiral: one weave every this many sprite lengths, this far to each side.
const SAM_SPIRAL_WAVELENGTH: f32 = 5.0;
const SAM_SPIRAL_AMPLITUDE: f32 = 0.3;

/// Tier 2's correction spiral (docs/sam-vfx.md § Misil): its wake weaves across the aim line,
/// fixed in the world like a corkscrew of smoke. Damped as the missile locks on near its
/// target and faded in behind the head, so the trail stays on the sprite.
fn sam_spiral(
    point: [f32; 2],
    aim: &SamAim,
    head: [f32; 2],
    sprite_size: f32,
    phase: f32,
) -> [f32; 2] {
    let line = [aim.to[0] - aim.from[0], aim.to[1] - aim.from[1]];
    let len = line[0].hypot(line[1]);
    if len < 1e-4 || sprite_size <= 0.0 {
        return point;
    }
    let dir = [line[0] / len, line[1] / len];
    let along = (point[0] - aim.from[0]) * dir[0] + (point[1] - aim.from[1]) * dir[1];
    let lock = 1.0 - 0.7 * (along / len).clamp(0.0, 1.0);
    let behind = (point[0] - head[0]).hypot(point[1] - head[1]) / (2.5 * sprite_size);
    let fade_in = behind.clamp(0.0, 1.0);
    let wave =
        (along / (SAM_SPIRAL_WAVELENGTH * sprite_size) * std::f32::consts::TAU + phase).sin();
    let side = SAM_SPIRAL_AMPLITUDE * sprite_size * wave * lock * fade_in * fade_in;
    [point[0] - dir[1] * side, point[1] + dir[0] * side]
}

/// Propellant colour and trail width by tier: Atomic long orange flame and thick smoke,
/// Modern short white flame and thin smoke, Future cyan exhaust with no smoke.
fn sam_trail_style(tier: u8) -> ([f32; 4], f32, bool) {
    match tier {
        1 => ([1.0, 0.58, 0.2, 0.9], 1.25, true),
        2 => ([0.94, 0.95, 0.98, 0.8], 0.8, true),
        _ => ([0.45, 0.88, 1.0, 0.85], 0.9, false),
    }
}

/// How long a battery dips when it fires.
const SAM_RECOIL_SECS: f32 = 0.15;

pub struct MoverScene {
    launch_pulses: Vec<WarshipLaunchPulse>,
    warship_health_rings: Vec<WarshipHealthRing>,
    fleet_locate_rings: Vec<FleetLocateRing>,
    /// Own hulls surging out of their launch splash (docs/warship-launch-vfx.md).
    births: Vec<(u64, web_time::Instant)>,
    /// Own troop boats that just set out, with the tile they left from.
    boat_departures: Vec<(u64, u32)>,
    sam_launches: Vec<SamLaunch>,
    sam_exhausts: Vec<SamExhaust>,
    sam_meta: HashMap<u64, SamMeta>,
    /// Battery world position and when it last fired.
    sam_recoils: Vec<([f32; 2], web_time::Instant)>,
    sam_wakes: Vec<SamWake>,
    spent_trails: Vec<SpentTrail>,
    sam_aims: HashMap<u64, SamAim>,
    id_to_idx: FxHashMap<u64, u32>,
    slots: Vec<MoverSlot>,
    trail_points: Vec<[f32; 2]>,
    arc_scratch: Vec<[f32; 2]>,
    ribbon_scratch: Vec<RibbonPoint>,
    dead_scratch: Vec<u64>,
    arc_paths: HashMap<u64, std::sync::Arc<Vec<u32>>>,
    nuke_arcs: HashMap<u64, NukeArcPath>,
    shell_arcs: FxHashMap<u64, ShellArc>,
    muzzle_flashes: Vec<MuzzleFlash>,
    mirv_split_origins: Vec<(u16, u32, [f32; 2], u64)>,
    player_colors: FxHashMap<u16, [f32; 3]>,
    player_eras: FxHashMap<u16, u8>,
    last_snap_tick: u64,
    last_linear_alpha: f32,
    /// How much the board squashes its vertical axis, from the last frame drawn.
    board_y_scale: f32,
    last_curve_tuning: u32,
    map_w: u32,
    located_fleet: Option<(u64, web_time::Instant)>,
}

pub struct MoverPackParams<'a> {
    pub input: &'a crate::app::InputState,
    pub zoom_scaled: f32,
    pub linear_alpha: f32,
    pub shader_params: &'a [[f32; 4]; sow_render::shader_params::PARAM_CAPACITY],
    pub sprites_enabled: bool,
    pub trails_enabled: bool,
    pub graphics_quality: crate::ui::settings::GraphicsQuality,
    pub reduced_motion: bool,
}

impl MoverScene {
    pub fn new() -> Self {
        Self {
            id_to_idx: FxHashMap::default(),
            slots: Vec::new(),
            trail_points: Vec::new(),
            arc_scratch: Vec::with_capacity(64),
            ribbon_scratch: Vec::with_capacity(128),
            dead_scratch: Vec::new(),
            arc_paths: HashMap::new(),
            nuke_arcs: HashMap::new(),
            shell_arcs: FxHashMap::default(),
            muzzle_flashes: Vec::new(),
            mirv_split_origins: Vec::new(),
            player_colors: FxHashMap::default(),
            player_eras: FxHashMap::default(),
            last_snap_tick: u64::MAX,
            last_linear_alpha: 0.0,
            board_y_scale: sow_render::map_renderer::TABLETOP_Y_SCALE,
            last_curve_tuning: 0,
            map_w: 1,
            located_fleet: None,
            launch_pulses: Vec::new(),
            warship_health_rings: Vec::new(),
            fleet_locate_rings: Vec::new(),
            births: Vec::new(),
            boat_departures: Vec::new(),
            sam_launches: Vec::new(),
            sam_exhausts: Vec::new(),
            sam_meta: HashMap::new(),
            sam_recoils: Vec::new(),
            sam_wakes: Vec::new(),
            spent_trails: Vec::new(),
            sam_aims: HashMap::new(),
        }
    }

    #[inline]
    pub(crate) fn player_era(&self, owner_id: u16) -> u8 {
        self.player_eras.get(&owner_id).copied().unwrap_or(0)
    }

    pub(crate) fn warship_muzzle_flash(
        &mut self,
        source_fleet_id: Option<u64>,
        src_tile: u32,
        target_tile: u32,
        owner_id: u16,
        map_w: u32,
        now: web_time::Instant,
    ) {
        let w = map_w.max(1);
        let origin = source_fleet_id
            .and_then(|id| self.id_to_idx.get(&id))
            .and_then(|&idx| self.slots.get(idx as usize))
            .map(|slot| slot.hull_at(self.last_linear_alpha))
            .unwrap_or_else(|| tile_to_world(src_tile, w).into());
        let (tx, ty) = tile_to_world(target_tile, w);
        let dx = tx - origin[0];
        let dy = ty - origin[1];
        let len = dx.hypot(dy);
        let world = if len > 0.1 {
            [origin[0] + dx / len * 0.55, origin[1] + dy / len * 0.55]
        } else {
            origin
        };
        let era = self.player_era(owner_id);
        if self.muzzle_flashes.len() >= MAX_MUZZLE_FLASHES {
            self.muzzle_flashes.remove(0);
        }
        self.muzzle_flashes.push(MuzzleFlash {
            world,
            started: now,
            era,
            size: if era >= 5 { 1.45 } else { 1.25 },
        });
    }

    pub(crate) fn hull_born(&mut self, fleet_id: u64, now: web_time::Instant) {
        self.births.push((fleet_id, now));
    }

    pub(crate) fn take_boat_departures(&mut self) -> Vec<(u64, u32)> {
        std::mem::take(&mut self.boat_departures)
    }

    pub fn warship_launch_pulse(
        &mut self,
        center: [f32; 2],
        owner_id: u16,
        started: web_time::Instant,
    ) {
        self.launch_pulses
            .retain(|pulse| started.duration_since(pulse.started).as_secs_f32() < 0.6);
        self.launch_pulses.push(WarshipLaunchPulse {
            center,
            owner_id,
            started,
        });
    }

    fn record_sam_launch(
        &mut self,
        proj: &ProjectileSnapshot,
        map_w: u32,
        tier: u8,
        now: web_time::Instant,
    ) {
        let (fx, fy) = tile_to_world(proj.src_tile, map_w);
        let (tx, ty) = tile_to_world(proj.dst_tile, map_w);
        let salvo_index = self
            .sam_launches
            .iter()
            .filter(|launch| launch.battery == proj.src_tile)
            .count()
            .min(255) as u8;
        self.sam_launches.push(SamLaunch {
            from: [fx, fy],
            to: [tx, ty],
            battery: proj.src_tile,
            owner_id: proj.owner_id,
            salvo_index,
            tier,
        });
        self.sam_recoils
            .retain(|(_, t)| now.duration_since(*t).as_secs_f32() < SAM_RECOIL_SECS);
        self.sam_recoils.push(([fx, fy], now));
    }

    /// Flying interceptors' nozzles from the last pack.
    pub(crate) fn take_sam_exhausts(&mut self) -> Vec<SamExhaust> {
        std::mem::take(&mut self.sam_exhausts)
    }

    /// SAMs that left their battery since the last call.
    pub(crate) fn take_sam_launches(&mut self) -> Vec<SamLaunch> {
        std::mem::take(&mut self.sam_launches)
    }

    pub fn highlight_fleet(&mut self, fleet_id: u64) {
        self.located_fleet = Some((fleet_id, web_time::Instant::now()));
    }

    /// World position of a fleet sprite for the current frame: the same prev→curr
    /// lerp `pack_gpu` draws with, so ground overlays stay glued to the hull.
    /// `None` when the scene has not ingested this snapshot (movers disabled).
    pub(crate) fn fleet_render_pos(&self, id: u64, snap_tick: u64) -> Option<[f32; 2]> {
        if self.last_snap_tick != snap_tick {
            return None;
        }
        self.interpolated_fleet_world(id, self.last_linear_alpha)
    }

    /// Where a ship was last drawn and the angle of its sprite, to sink it from there.
    pub(crate) fn fleet_pose(&self, fleet: &FleetSnapshot, map_w: u32) -> ([f32; 2], f32) {
        let alpha = self.last_linear_alpha;
        self.id_to_idx
            .get(&fleet.id)
            .and_then(|&idx| self.slots.get(idx as usize))
            .map_or_else(
                || (fleet_world_pos(fleet, map_w).into(), RESTING_HEADING),
                |slot| (slot.hull_at(alpha), slot.helm.heading_at(alpha)),
            )
    }

    pub(crate) fn mirv_split_world(&self, owner_id: u16, split_tile: u32) -> [f32; 2] {
        let w = self.map_w.max(1);
        let sx = split_tile % w;
        let sy = split_tile / w;
        if let Some(&(_, _, world_pos, _)) =
            self.mirv_split_origins
                .iter()
                .rev()
                .find(|&&(owner, tile, _, _)| {
                    owner == owner_id
                        && (tile % w).abs_diff(sx) <= 8
                        && (tile / w).abs_diff(sy) <= 8
                })
        {
            world_pos
        } else {
            let (wx, wy) = tile_to_world(split_tile, w);
            [wx, wy]
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn on_snapshot(
        &mut self,
        snap: &SimSnapshot,
        map_w: u32,
        map_h: u32,
        fog_of_war_enabled: bool,
        my_id: u16,
        fog_visible: &sow_core::bitset::DenseBitSet,
        shader_params: &[[f32; 4]; sow_render::shader_params::PARAM_CAPACITY],
        mut era_for_player: impl FnMut(u16) -> u8,
    ) {
        let setting = |id: &str, fallback: f32| {
            sow_render::shader_params::shader_slot(id)
                .map(|slot| shader_params[slot][0])
                .unwrap_or(fallback)
        };
        let min_height = setting("mover.nuke.arc_height", NUKE_ARC_MIN_HEIGHT);
        let curve_tuning = min_height.to_bits();
        if curve_tuning != self.last_curve_tuning {
            for path in self.nuke_arcs.values_mut() {
                path.rebuild(min_height);
            }
            self.last_curve_tuning = curve_tuning;
        }
        if snap.tick == self.last_snap_tick {
            return;
        }
        self.last_snap_tick = snap.tick;
        self.last_curve_tuning = curve_tuning;
        self.map_w = map_w.max(1);
        self.mirv_split_origins
            .retain(|&(_, _, _, tick)| snap.tick.saturating_sub(tick) <= 40);
        self.trail_points.clear();
        self.player_colors.clear();
        self.player_colors.reserve(snap.players.len());
        self.player_eras.clear();
        self.player_eras.reserve(snap.players.len());
        for player in &snap.players {
            let rgb = sow_core::player::player_territory_rgb(
                player.player_type,
                player.team,
                player.color,
                player.is_campaign_faction,
            );
            self.player_colors.insert(player.id, rgb);
            self.player_eras
                .insert(player.id, era_for_player(player.id).min(7));
        }

        for fleet in &snap.fleets {
            let is_visible = !fog_of_war_enabled
                || fleet.owner_id == my_id
                || fog_visible.contains(fleet.current_tile);
            if is_visible {
                // Boats already at sea on joining a match have left their first tiles behind.
                if fleet.owner_id == my_id
                    && fleet.unit_type == UnitType::TransportShip
                    && !fleet.retreating
                    && fleet.path_cursor <= 3
                    && !self.id_to_idx.contains_key(&fleet.id)
                {
                    let shore = fleet.path.first().copied().unwrap_or(fleet.current_tile);
                    self.boat_departures.push((fleet.id, shore));
                }
                self.ingest_fleet(fleet, map_w, my_id);
            }
        }
        for building in &snap.buildings {
            let is_sam = building.kind == BuildingKind::SAM
                || (building.kind == BuildingKind::Tower
                    && building.active_level() >= BuildingKind::STRATEGIC_LEVEL);
            if !is_sam {
                continue;
            }
            let visible = !fog_of_war_enabled
                || building.owner_id == my_id
                || fog_visible.contains(building.tile_idx);
            if visible {
                self.ingest_sam_building(building, map_w);
            }
        }
        for proj in &snap.projectiles {
            if proj.path.is_empty() {
                continue;
            }
            let is_visible = !fog_of_war_enabled
                || fog_visible.contains(proj.src_tile)
                || fog_visible.contains(proj.dst_tile);
            if is_visible {
                let key = proj.id | (1u64 << 63);
                // A new interceptor: style it by its battery, and if it is still at the
                // battery it just fired.
                if proj.kind == ProjectileKind::SAMMissile && !self.id_to_idx.contains_key(&key) {
                    let tier = crate::render::world::blasts::sam_battery_tier(
                        &snap.buildings,
                        proj.src_tile,
                    );
                    let fresh = proj.path_cursor <= usize::from(proj.steps_per_tick) * 2;
                    let now = web_time::Instant::now();
                    let born = if fresh {
                        now
                    } else {
                        now.checked_sub(web_time::Duration::from_secs(1))
                            .unwrap_or(now)
                    };
                    self.sam_meta.insert(key, SamMeta { tier, born });
                    if fresh {
                        self.record_sam_launch(proj, map_w, tier, now);
                    }
                }

                // Nukes precede the interceptors launched at them, so their arcs exist here.
                if proj.kind == ProjectileKind::SAMMissile && !self.sam_aims.contains_key(&key) {
                    self.aim_sam(proj, &snap.projectiles, map_w);
                }
                self.ingest_projectile(proj, map_w, map_h, min_height);
            }
        }

        let mut dead = std::mem::take(&mut self.dead_scratch);
        dead.clear();
        dead.extend(
            self.slots
                .iter()
                .filter(|slot| slot.seen != snap.tick)
                .map(|slot| slot.id),
        );
        self.remove_dead_slots(&dead);
        self.dead_scratch = dead;
    }

    /// Aim an interceptor at the drawn nuke: same arithmetic as `execute_sam` (the nuke's
    /// cursor after the interceptor's remaining ticks), evaluated on the nuke's arc. Once per SAM.
    fn aim_sam(
        &mut self,
        sam: &ProjectileSnapshot,
        projectiles: &[ProjectileSnapshot],
        map_w: u32,
    ) {
        let Some(target_id) = sam.target_fleet_id else {
            return;
        };
        let target = target_id | (1u64 << 63);
        let Some(arc) = self.nuke_arcs.get(&target) else {
            return;
        };
        let Some(nuke) = projectiles.iter().find(|p| p.id == target_id) else {
            return;
        };
        let remaining = sam
            .path
            .len()
            .saturating_sub(1)
            .saturating_sub(sam.path_cursor);
        let ticks = remaining.div_ceil(usize::from(sam.steps_per_tick.max(1)));
        let nuke_cursor = nuke.path_cursor + usize::from(nuke.steps_per_tick) * ticks;
        let to_progress = flight_progress(nuke.path.len(), nuke_cursor as f32);
        let to = arc.point_at(to_progress);
        let (fx, fy) = tile_to_world(sam.src_tile, map_w);
        self.sam_aims.insert(
            sam.id | (1u64 << 63),
            SamAim {
                from: [fx, fy],
                to,
                target,
                battery: sam.src_tile,
                to_progress,
                air: None,
            },
        );
    }

    /// Where an intercepted nuke visibly dies: the aim point of the interceptor that caught it,
    /// else (battery right under it) its drawn arc position. Valid until the next `on_snapshot`.
    pub(crate) fn intercept_point(&self, nuke_id: u64) -> Option<InterceptPoint> {
        let key = nuke_id | (1u64 << 63);
        if let Some(aim) = self.sam_aims.values().find(|aim| aim.target == key) {
            return Some(InterceptPoint {
                world: aim.to,
                height: aim.air.map(|(_, meet)| meet),
                battery: Some(aim.battery),
            });
        }
        let slot = self.slots.get(*self.id_to_idx.get(&key)? as usize)?;
        Some(InterceptPoint {
            world: self.nuke_arcs.get(&key)?.point_at(slot.path_progress_curr),
            height: None,
            battery: None,
        })
    }

    /// Exact interpolated world position of a live nuke along its curved Bezier arc.
    pub(crate) fn interpolated_nuke_world(
        &self,
        nuke_id: u64,
        linear_alpha: f32,
    ) -> Option<[f32; 2]> {
        let key = nuke_id | (1u64 << 63);
        let slot = self.slots.get(*self.id_to_idx.get(&key)? as usize)?;
        let alpha = linear_alpha.clamp(0.0, 1.0);
        let progress =
            slot.path_progress_prev + (slot.path_progress_curr - slot.path_progress_prev) * alpha;
        if let Some(path) = self.nuke_arcs.get(&key) {
            return Some(path.point_at(progress));
        }
        Some([
            slot.prev_x + (slot.curr_x - slot.prev_x) * alpha,
            slot.prev_y + (slot.curr_y - slot.prev_y) * alpha,
        ])
    }

    /// Where a live nuke is drawn on the board, at its air height. The tutorial hand rides this,
    /// not the ground projection of the nuke's world point, which would bob over the relief.
    pub(crate) fn nuke_board_world(
        &self,
        nuke_id: u64,
        linear_alpha: f32,
        table: Option<&sow_render::map_renderer::Tabletop>,
    ) -> Option<[f32; 2]> {
        let key = nuke_id | (1u64 << 63);
        let slot = self.slots.get(*self.id_to_idx.get(&key)? as usize)?;
        let alpha = linear_alpha.clamp(0.0, 1.0);
        let progress =
            slot.path_progress_prev + (slot.path_progress_curr - slot.path_progress_prev) * alpha;
        let path = self.nuke_arcs.get(&key)?;
        Some(nuke_board_point(
            table,
            Some(path),
            progress,
            path.point_at(progress),
        ))
    }

    /// Where an interceptor is drawn on the board. It climbs from its battery's ground to the
    /// height of the nuke it meets, by how far along the aim line the point is.
    fn sam_board_point(
        table: Option<&sow_render::map_renderer::Tabletop>,
        aim: &SamAim,
        point: [f32; 2],
    ) -> [f32; 2] {
        match (table, Self::sam_air_height(table, aim, point)) {
            (Some(table), Some(height)) => table.project_at_height(point, height),
            _ => point,
        }
    }

    /// Board height of an interceptor at `point` (tabletop only): it climbs from its battery's
    /// ground to the height of the nuke it meets, by how far along the aim line the point is.
    fn sam_air_height(
        table: Option<&sow_render::map_renderer::Tabletop>,
        aim: &SamAim,
        point: [f32; 2],
    ) -> Option<f32> {
        let table = table?;
        let Some((launch, meet)) = aim.air else {
            return Some(table.ground_height(point));
        };
        let line = [aim.to[0] - aim.from[0], aim.to[1] - aim.from[1]];
        let len_sq = line[0] * line[0] + line[1] * line[1];
        let along = if len_sq > 1e-6 {
            (((point[0] - aim.from[0]) * line[0] + (point[1] - aim.from[1]) * line[1]) / len_sq)
                .clamp(0.0, 1.0)
        } else {
            1.0
        };
        Some(launch + (meet - launch) * along)
    }

    /// Exact interpolated world position of a live fleet (Warship or TransportShip).
    pub(crate) fn interpolated_fleet_world(
        &self,
        fleet_id: u64,
        linear_alpha: f32,
    ) -> Option<[f32; 2]> {
        let slot = self.slots.get(*self.id_to_idx.get(&fleet_id)? as usize)?;
        Some(slot.hull_at(linear_alpha.clamp(0.0, 1.0)))
    }

    fn remove_dead_slots(&mut self, dead: &[u64]) {
        for &id in dead {
            let path = self.arc_paths.remove(&id);
            let aim = self.sam_aims.remove(&id);
            let meta = self.sam_meta.remove(&id);
            let arc = self.nuke_arcs.remove(&id);
            self.shell_arcs.remove(&id);
            if let Some(idx) = self.id_to_idx.remove(&id) {
                let rem = idx as usize;
                if rem < self.slots.len() {
                    let slot = &self.slots[rem];
                    let ends = aim.map(|aim| (aim.from, aim.to)).or_else(|| {
                        let path = path?;
                        let (fx, fy) = tile_to_world(*path.first()?, self.map_w);
                        let (tx, ty) = tile_to_world(*path.last()?, self.map_w);
                        Some(([fx, fy], [tx, ty]))
                    });
                    if slot.sprite == MoverSpriteId::SamMissile
                        && !slot.is_shell
                        && !slot.is_fleet
                        && let Some((from, to)) = ends
                    {
                        if self.sam_wakes.len() >= MAX_SAM_WAKES {
                            self.sam_wakes.remove(0);
                        }
                        self.sam_wakes.push(SamWake {
                            from,
                            to,
                            tier: meta.map_or(3, |meta| meta.tier),
                            air: aim.and_then(|aim| aim.air),
                            started: web_time::Instant::now(),
                            seed: id as u32,
                        });
                    }
                    let leaves_trail = slot.exhaust.is_some()
                        || (slot.sprite == MoverSpriteId::Warship && slot.helm.wake_len > 0);
                    if leaves_trail && self.spent_trails.len() < MAX_SPENT_TRAILS {
                        self.spent_trails.push(SpentTrail {
                            slot: *slot,
                            path: arc,
                        });
                    }
                    let last = self.slots.len() - 1;
                    if rem != last {
                        self.slots.swap(rem, last);
                        let moved_id = self.slots[rem].id;
                        self.id_to_idx.insert(moved_id, rem as u32);
                    }
                    self.slots.pop();
                }
            }
        }
    }

    fn ingest_sam_building(&mut self, building: &BuildingSnapshot, map_w: u32) {
        let (x, y) = tile_to_world(building.tile_idx, map_w.max(1));
        let color = self
            .player_colors
            .get(&building.owner_id)
            .copied()
            .unwrap_or([0.5, 0.7, 0.8]);
        self.upsert_slot(
            building.id | (1u64 << 62),
            MoverSlot {
                id: 0,
                prev_x: x,
                prev_y: y,
                curr_x: x,
                curr_y: y,
                path_progress_prev: 0.0,
                path_progress_curr: 0.0,
                size: 0.9,
                color: [
                    color[0],
                    color[1],
                    color[2],
                    if building.under_construction {
                        0.55
                    } else {
                        1.0
                    },
                ],
                trail_color: [0.0; 4],
                sprite: MoverSpriteId::SamMissile,
                trail_start: 0,
                trail_len: 0,
                is_fleet: true,
                is_shell: false,
                exhaust: None,
                is_owned_warship: false,
                health_fraction: 1.0,
                veterancy: 0,
                era: 0,
                seen: 0,
                helm: Helm::new(0.0, 0, 0.0),
            },
        );
    }

    fn ingest_fleet(&mut self, fleet: &FleetSnapshot, map_w: u32, my_id: u16) {
        let course: [f32; 2] = fleet_world_pos(fleet, map_w).into();
        let sailed = tiles_sailed(fleet);
        let course_bow_dir = sailed.and_then(|s| course_bow(&fleet.path, map_w.max(1), s));
        let bow = course_bow_dir.map(|[x, y]| heading_of([x, y * self.board_y_scale]));
        let sailed = sailed.unwrap_or(0.0);
        // Every order builds a new route, so its address tells one from another.
        let route = std::sync::Arc::as_ptr(&fleet.path) as usize;
        let era = self.player_era(fleet.owner_id);

        let rgb = self
            .player_colors
            .get(&fleet.owner_id)
            .copied()
            .unwrap_or([0.5, 0.5, 0.5]);

        let new_idx = self.slots.len() as u32;
        let idx = *self.id_to_idx.entry(fleet.id).or_insert(new_idx);
        if idx == new_idx {
            self.slots.push(MoverSlot {
                id: fleet.id,
                // Drawn nowhere yet, so its first trip starts below.
                prev_x: f32::INFINITY,
                prev_y: f32::INFINITY,
                curr_x: f32::INFINITY,
                curr_y: f32::INFINITY,
                path_progress_prev: 0.0,
                path_progress_curr: 0.0,
                size: SHIP_TILES,
                color: [1.0; 4],
                trail_color: [1.0; 4],
                sprite: fleet_sprite_for_unit(fleet.unit_type),
                trail_start: 0,
                trail_len: 0,
                is_fleet: true,
                is_shell: false,
                exhaust: None,
                is_owned_warship: false,
                health_fraction: 1.0,
                veterancy: 0,
                era,
                seen: 0,
                helm: Helm::new(RESTING_HEADING, route, sailed),
            });
        }
        // Thousands of ships pass here every tick, so only what changes is written, in place.
        let slot = &mut self.slots[idx as usize];
        slot.seen = self.last_snap_tick;
        slot.color = [rgb[0], rgb[1], rgb[2], 1.0];
        slot.trail_color = [
            rgb[0] * 0.7 + 0.3,
            rgb[1] * 0.7 + 0.3,
            rgb[2] * 0.7 + 0.3,
            0.75,
        ];
        slot.is_owned_warship = fleet.unit_type == UnitType::Warship && fleet.owner_id == my_id;
        slot.health_fraction = (fleet.troops / fleet.max_health.max(1.0)).clamp(0.0, 1.0) as f32;
        slot.veterancy = fleet.warship.as_ref().map_or(0, |state| state.veterancy);
        slot.era = era;

        let hull = [slot.curr_x, slot.curr_y];
        let helm = &mut slot.helm;
        if !within(hull, course, NEW_TRIP_TILES) {
            *helm = Helm::new(bow.unwrap_or(RESTING_HEADING), route, sailed);
            [slot.prev_x, slot.prev_y] = course;
            [slot.curr_x, slot.curr_y] = course;
            return;
        }
        if helm.route != route || sailed < helm.sailed {
            helm.drift = [hull[0] - course[0], hull[1] - course[1]];
        }
        helm.drift = helm.drift.map(|gap| gap * DRIFT_KEPT);
        helm.route = route;
        helm.sailed = sailed;
        let curr = [course[0] + helm.drift[0], course[1] + helm.drift[1]];
        let step = [curr[0] - hull[0], curr[1] - hull[1]];
        let step_dist = step[0].hypot(step[1]);
        let target_bow = if step_dist > 0.08 {
            let move_dir = [step[0] / step_dist, step[1] / step_dist];
            let dir = match course_bow_dir {
                Some(b) => {
                    let bl = b[0].hypot(b[1]).max(1e-4);
                    let bd = [b[0] / bl, b[1] / bl];
                    if move_dir[0] * bd[0] + move_dir[1] * bd[1] > 0.0 {
                        [move_dir[0] * 0.72 + bd[0] * 0.28, move_dir[1] * 0.72 + bd[1] * 0.28]
                    } else {
                        move_dir
                    }
                }
                None => move_dir,
            };
            Some(heading_of([dir[0], dir[1] * self.board_y_scale]))
        } else {
            bow
        };
        helm.heading_prev = helm.heading;
        if let Some(target_bow) = target_bow {
            let max_turn = (TURN_PER_TICK + step_dist * 0.65).min(1.75);
            helm.heading = turn_toward(helm.heading, target_bow, max_turn);
        }
        let tick = self.last_snap_tick as u16;
        if !within(curr, hull, 0.01) {
            if fleet.unit_type != UnitType::TradeShip {
                helm.leave_wake(hull, tick.wrapping_sub(1));
            }
        } else if fleet.unit_type != UnitType::Warship {
            helm.shorten_wake();
        } else if secs_since(helm.moved, self.last_snap_tick, 0.0) > RibbonKind::Wake.secs() {
            // The foam of a warship thins out by itself.
            helm.wake_len = 0;
        }
        [slot.prev_x, slot.prev_y] = hull;
        [slot.curr_x, slot.curr_y] = curr;
    }

    fn ingest_projectile(
        &mut self,
        proj: &ProjectileSnapshot,
        map_w: u32,
        map_h: u32,
        min_height: f32,
    ) {
        let cursor = proj.path_cursor.min(proj.path.len().saturating_sub(1));
        let prev_idx = cursor.saturating_sub(proj.steps_per_tick as usize);
        let path_len = proj.path.len();
        let progress_curr = flight_progress(path_len, cursor as f32);
        let progress_prev = flight_progress(path_len, prev_idx as f32);
        let key = proj.id | (1u64 << 63);
        let aim = self.sam_aims.get(&key).copied();
        let ((curr_x, curr_y), (prev_x, prev_y)) = match aim {
            Some(aim) => {
                let [cx, cy] = lerp2(aim.from, aim.to, progress_curr);
                let [px, py] = lerp2(aim.from, aim.to, progress_prev);
                ((cx, cy), (px, py))
            }
            None => (
                tile_to_world(proj.path[cursor], map_w),
                tile_to_world(proj.path[prev_idx], map_w),
            ),
        };

        let shell_era = self.player_era(proj.owner_id);
        let exhaust = match proj.kind {
            ProjectileKind::Nuke { level } => Some(Exhaust {
                kind: match level {
                    4.. => RibbonKind::Warhead,
                    3 => RibbonKind::Mirv,
                    2 => RibbonKind::Hydrogen,
                    _ => RibbonKind::Atom,
                },
                flight_secs: path_len.saturating_sub(1).max(1) as f32
                    / f32::from(proj.steps_per_tick.max(1))
                    * TICK_SECS,
            }),
            _ => None,
        };
        let (sprite, size, trail_color) = match proj.kind {
            ProjectileKind::Nuke { level } => {
                // Unify AtomBomb and descending MIRV warheads (level 4) so MIRV warheads
                // read and trail just like standard nukes.
                let visual_level = if level == 4 { 1 } else { level };
                let sprite = match visual_level {
                    3.. => MoverSpriteId::Mirv,
                    2 => MoverSpriteId::HydrogenBomb,
                    _ => MoverSpriteId::AtomBomb,
                };
                // Hydrogen burns the Cherenkov blue of its blast (docs/nuke-vfx.md).
                let tc = if visual_level >= 3 {
                    [1.0, 0.55, 0.08, 1.0]
                } else if visual_level == 2 {
                    [0.10, 0.42, 1.0, 1.0]
                } else {
                    [1.0, 0.353, 0.0, 1.0]
                };
                (sprite, 0.65 + visual_level as f32 * 0.12, tc)
            }
            ProjectileKind::SAMMissile => (
                MoverSpriteId::SamMissile,
                0.6,
                [SAM_SMOKE_RGB[0], SAM_SMOKE_RGB[1], SAM_SMOKE_RGB[2], 0.85],
            ),
            ProjectileKind::Shell => {
                let tc = if shell_era <= 2 {
                    [1.0, 0.56, 0.16, 0.90]
                } else if shell_era <= 4 {
                    [0.92, 0.78, 0.55, 0.85]
                } else if shell_era <= 6 {
                    [1.0, 0.88, 0.58, 0.92]
                } else {
                    [0.32, 0.92, 1.0, 0.95]
                };
                (MoverSpriteId::SamMissile, 0.38, tc)
            }
        };

        let is_nuke = matches!(proj.kind, ProjectileKind::Nuke { .. });
        if is_nuke {
            if matches!(proj.kind, ProjectileKind::Nuke { level: 3 }) {
                let path = self.nuke_arcs.entry(key).or_insert_with(|| {
                    NukeArcPath::new(proj.src_tile, proj.dst_tile, map_w, map_h, min_height)
                });
                let split_idx = (proj.path.len() / 2)
                    .next_multiple_of(usize::from(proj.steps_per_tick.max(1)))
                    .min(proj.path.len().saturating_sub(1));
                if let Some(&split_tile) = proj.path.get(split_idx) {
                    let split_world = path.point_at(0.5);
                    if let Some(existing) = self
                        .mirv_split_origins
                        .iter_mut()
                        .find(|(owner, tile, _, _)| *owner == proj.owner_id && *tile == split_tile)
                    {
                        existing.2 = split_world;
                        existing.3 = self.last_snap_tick;
                    } else {
                        self.mirv_split_origins.push((
                            proj.owner_id,
                            split_tile,
                            split_world,
                            self.last_snap_tick,
                        ));
                    }
                }
            } else if matches!(proj.kind, ProjectileKind::Nuke { level: 4 }) {
                let w = map_w.max(1);
                let sx = proj.src_tile % w;
                let sy = proj.src_tile / w;
                let split_world = self
                    .mirv_split_origins
                    .iter()
                    .rev()
                    .find(|&&(owner, tile, _, _)| {
                        owner == proj.owner_id
                            && (tile % w).abs_diff(sx) <= 8
                            && (tile / w).abs_diff(sy) <= 8
                    })
                    .map(|&(_, _, pos, _)| pos);
                self.nuke_arcs.entry(key).or_insert_with(|| {
                    if let Some(start) = split_world {
                        let end = tile_to_world(proj.dst_tile, map_w);
                        NukeArcPath::from_world(
                            start,
                            [end.0, end.1],
                            map_w,
                            map_h,
                            min_height,
                            true,
                        )
                    } else {
                        NukeArcPath::new(proj.src_tile, proj.dst_tile, map_w, map_h, min_height)
                    }
                });
            } else {
                self.nuke_arcs.entry(key).or_insert_with(|| {
                    NukeArcPath::new(proj.src_tile, proj.dst_tile, map_w, map_h, min_height)
                });
            }
        } else if proj.kind != ProjectileKind::Shell {
            self.arc_paths
                .insert(key, std::sync::Arc::clone(&proj.path));
        }

        let (trail_start, trail_len) = if is_nuke {
            (0, 0)
        } else if proj.kind == ProjectileKind::Shell {
            let source_origin = proj
                .source_fleet_id
                .and_then(|id| self.id_to_idx.get(&id))
                .and_then(|&idx| self.slots.get(idx as usize))
                .map(|slot| [slot.curr_x, slot.curr_y])
                .unwrap_or_else(|| tile_to_world(proj.src_tile, map_w).into());
            let target_pt: [f32; 2] = tile_to_world(proj.dst_tile, map_w).into();
            let arc = self.shell_arcs.entry(key).or_insert_with(|| {
                let initial_dist =
                    (target_pt[0] - source_origin[0]).hypot(target_pt[1] - source_origin[1]).max(1.0);
                let peak_height = if shell_era >= 7 {
                    0.0
                } else if shell_era <= 4 {
                    (initial_dist * 0.18).clamp(1.2, 5.5)
                } else {
                    (initial_dist * 0.11).clamp(0.8, 3.6)
                };
                ShellArc {
                    origin: source_origin,
                    initial_dist,
                    peak_height,
                    trail: [source_origin; 5],
                    trail_len: 1,
                }
            });
            let trail_start = self.trail_points.len() as u32;
            let sample = [prev_x, prev_y];
            let len = usize::from(arc.trail_len);
            if len == 0 || !within(arc.trail[len - 1], sample, 0.05) {
                if len < 5 {
                    arc.trail[len] = sample;
                    arc.trail_len += 1;
                } else {
                    arc.trail.copy_within(1.., 0);
                    arc.trail[4] = sample;
                }
            }
            let copy_len = usize::from(arc.trail_len);
            for pt in &arc.trail[..copy_len] {
                self.trail_points.push(*pt);
            }
            (trail_start, copy_len as u32)
        } else if let Some(aim) = aim {
            // Up to the previous tick: the interpolated head always leads its own trail.
            let trail_start = self.trail_points.len() as u32;
            self.trail_points.push(aim.from);
            if progress_prev > 0.0 {
                for i in 1..=8 {
                    self.trail_points
                        .push(lerp2(aim.from, aim.to, progress_prev * i as f32 / 8.0));
                }
            }
            (trail_start, self.trail_points.len() as u32 - trail_start)
        } else {
            let trail_start = self.trail_points.len() as u32;
            let traveled = cursor;
            if traveled > 0 {
                let start = traveled.saturating_sub(TRAIL_CAP);
                let stride = ((traveled - start) / 12).max(1);
                for i in (start..=traveled).step_by(stride) {
                    let (wx, wy) = tile_to_world(proj.path[i], map_w);
                    self.trail_points.push([wx, wy]);
                }
            }
            let trail_len = self.trail_points.len() as u32 - trail_start;
            (trail_start, trail_len)
        };

        let entry = MoverSlot {
            id: 0,
            prev_x,
            prev_y,
            curr_x,
            curr_y,
            path_progress_prev: progress_prev,
            path_progress_curr: progress_curr,
            size,
            color: [1.0, 1.0, 1.0, 1.0],
            trail_color,
            sprite,
            trail_start,
            trail_len,
            is_fleet: false,
            is_shell: matches!(proj.kind, ProjectileKind::Shell),
            exhaust,
            is_owned_warship: false,
            health_fraction: 1.0,
            veterancy: 0,
            era: shell_era,
            seen: 0,
            helm: Helm::new(0.0, 0, 0.0),
        };
        self.upsert_slot(key, entry);
    }

    /// Stores a mover that glides from wherever it was drawn a tick ago.
    fn upsert_slot(&mut self, id: u64, mut entry: MoverSlot) {
        entry.id = id;
        entry.seen = self.last_snap_tick;
        if let Some(&idx) = self.id_to_idx.get(&id) {
            let old = &self.slots[idx as usize];
            entry.prev_x = old.curr_x;
            entry.prev_y = old.curr_y;
            entry.path_progress_prev = old.path_progress_curr;
            self.slots[idx as usize] = entry;
        } else {
            self.id_to_idx.insert(id, self.slots.len() as u32);
            self.slots.push(entry);
        }
    }

    fn push_trail_segments(
        &self,
        renderer: &mut crate::render::gpu::MoverRenderer,
        points: &[[f32; 2]],
        head: [f32; 2],
        width: f32,
        color: [f32; 4],
        fade_tail: bool,
        thermal: bool,
        mode: TrailMode,
        trail_length: f32,
        tail_fade: f32,
    ) {
        if points.is_empty() || trail_length <= 0.0 {
            return;
        }
        let count = ((points.len() as f32 * trail_length.clamp(0.0, 1.0)).ceil() as usize)
            .clamp(1, points.len());
        let points = &points[points.len() - count..];
        let style = if thermal {
            TRAIL_STYLE_PLUME
        } else {
            TRAIL_STYLE_FLAT
        };
        let mut prev = points[0];
        for (i, pt) in points[1..].iter().enumerate() {
            let fraction = (i + 1) as f32 / (count - 1).max(1) as f32;
            let (segment_width, mut segment_color) = if thermal {
                plume_at(width, color, fraction)
            } else {
                (width, color)
            };
            if fade_tail {
                let fade = (i + 1) as f32 / points.len() as f32;
                segment_color[3] = (segment_color[3] * (1.0 + (fade - 1.0) * tail_fade)).max(0.0);
            }
            let segment = TrailSegmentGpu {
                p0: prev,
                p1: *pt,
                width: segment_width,
                color: segment_color,
                style,
            };
            if mode == TrailMode::Airborne {
                renderer.push_nuke_trail_segment(segment);
            } else {
                renderer.push_trail_segment(segment);
            }
            prev = *pt;
        }
        if prev == head {
            return;
        }
        let (width, color) = if thermal {
            plume_at(width, color, 1.0)
        } else {
            (width, color)
        };
        let segment = TrailSegmentGpu {
            p0: prev,
            p1: head,
            width,
            color,
            style,
        };
        if mode == TrailMode::Airborne {
            renderer.push_nuke_trail_segment(segment);
        } else {
            renderer.push_trail_segment(segment);
        }
    }

    fn arc_visible(
        &self,
        points: &[[f32; 2]],
        head: [f32; 2],
        params: &MoverPackParams<'_>,
        bounds: (f32, f32, f32, f32),
    ) -> bool {
        let (min_sx, min_sy, max_sx, max_sy) = bounds;
        for pt in points {
            let [sx, sy] = params.input.world_to_screen(*pt);
            if in_viewport(sx, sy, min_sx, min_sy, max_sx, max_sy) {
                return true;
            }
        }
        let [sx, sy] = params.input.world_to_screen(head);
        in_viewport(sx, sy, min_sx, min_sy, max_sx, max_sy)
    }

    /// Launch flash as a single selection-ring SDF quad (same shader as the tower
    /// selection "WOW") instead of a 16-segment flat ribbon: one quad, acquire ripple.
    pub fn render_launch_rings(
        &self,
        text: &mut crate::render::gpu::TextRenderer,
        input: &crate::app::InputState,
        sf: f32,
    ) {
        for pulse in &self.launch_pulses {
            let center = input.world_to_screen(pulse.center);
            if !in_viewport(
                center[0],
                center[1],
                -24.0,
                -24.0,
                input.screen_w + 24.0,
                input.screen_h + 24.0,
            ) {
                continue;
            }
            let t = pulse.started.elapsed().as_secs_f32().min(0.6) / 0.6;
            let radius = (9.0 + 13.0 * t) * sf;
            let [r, g, b] = self
                .player_colors
                .get(&pulse.owner_id)
                .copied()
                .unwrap_or([1.0; 3]);
            text.push_selection_ring(
                center,
                [radius, radius],
                sf,
                1.0,
                0.0,
                0.0,
                1.0 - t,
                [r, g, b, 0.85 * (1.0 - t)],
                [1.0, 0.97, 0.88, 0.92],
            );
        }

        let clock = trail_clock();
        for ring in &self.fleet_locate_rings {
            let center = input.world_to_screen(ring.center);
            if !in_viewport(
                center[0],
                center[1],
                -48.0,
                -48.0,
                input.screen_w + 48.0,
                input.screen_h + 48.0,
            ) {
                continue;
            }
            let r = (ring.radius_tiles * input.camera_zoom / 0.70).max(16.0 * sf);
            let phase = if ring.reduced_motion {
                0.0
            } else {
                (clock * 0.22).fract()
            };
            text.push_selection_ring(
                center,
                [r, r],
                sf,
                1.0,
                phase,
                ring.pulse,
                (1.0 - ring.strength).clamp(0.0, 1.0),
                [1.0, 0.90, 0.54, 0.85 * ring.strength],
                [1.0, 0.98, 0.88, 0.95],
            );
        }

        for ring in &self.warship_health_rings {
            let center = input.world_to_screen(ring.center);
            let radius = (ring.radius_tiles * input.camera_zoom).max(12.5 * sf);
            let margin = radius + 16.0 * sf;
            if !in_viewport(
                center[0],
                center[1],
                -margin,
                -margin,
                input.screen_w + margin,
                input.screen_h + margin,
            ) {
                continue;
            }
            let thickness = (3.4 * sf).clamp(2.4, 5.2 * sf);
            let rim = (0.85 * sf).max(0.6);
            let [cr, cg, cb] = warship_health_color(ring.health);
            let (critical, pulse) = if ring.health < 0.35 && !ring.reduced_motion {
                (
                    ((0.35 - ring.health) / 0.35).clamp(0.0, 1.0),
                    0.5 + 0.5 * (clock * 6.0).sin(),
                )
            } else {
                (0.0, 0.0)
            };
            let halo_r = (radius - thickness * 0.5).max(4.0) / 0.70;
            let halo_phase = if ring.reduced_motion {
                0.0
            } else {
                (clock * 0.10).fract()
            };
            let halo_alpha = 0.32 + 0.20 * critical * pulse;
            text.push_selection_ring(
                center,
                [halo_r, halo_r],
                sf,
                0.0,
                halo_phase,
                pulse * critical,
                0.0,
                [cr, cg, cb, halo_alpha],
                [1.0, 0.96, 0.90, 0.70],
            );
            text.push_progress_ring(
                center,
                radius,
                thickness,
                rim,
                ring.health,
                [cr, cg, cb, 0.96],
                [0.02, 0.04, 0.07, 0.76],
            );
        }
    }

    pub fn pack_gpu(
        &mut self,
        params: &MoverPackParams<'_>,
        renderer: &mut crate::render::gpu::MoverRenderer,
    ) {
        self.warship_health_rings.clear();
        self.fleet_locate_rings.clear();
        self.last_linear_alpha = params.linear_alpha;
        let board_y_scale = params.input.board_y_scale();
        self.board_y_scale = board_y_scale;
        let setting = |id: &str, fallback: f32| {
            sow_render::shader_params::shader_slot(id)
                .map(|slot| params.shader_params[slot][0])
                .unwrap_or(fallback)
        };
        let margin = setting("mover.viewport_margin", 64.0);
        let sprite_uniform_scale = setting("mover.sprite.scale", 1.0);
        let trail_length = setting("mover.trail.length", 1.0);
        let tail_fade = setting("mover.trail.fade", 1.0);
        let fleet_trail_gain = setting("mover.trail.fleet_width", 0.4);
        let fleet_trail_min = setting("mover.trail.fleet_min", 1.0);
        let fleet_trail_max = setting("mover.trail.fleet_max", 6.0);
        let projectile_trail_zoom = setting("mover.trail.projectile_zoom", 0.5);
        let projectile_trail_base = setting("mover.trail.projectile_base", 2.0);
        let projectile_trail_min = setting("mover.trail.projectile_min", 3.0);
        let projectile_trail_max = setting("mover.trail.projectile_max", 10.0);
        let (fleet_trail_min, fleet_trail_max) = (
            fleet_trail_min.min(fleet_trail_max),
            fleet_trail_min.max(fleet_trail_max),
        );
        let (projectile_trail_min, projectile_trail_max) = (
            projectile_trail_min.min(projectile_trail_max),
            projectile_trail_min.max(projectile_trail_max),
        );
        let arc_peak = setting("mover.nuke.arc_peak", 4.0);
        let height_scale = setting("mover.height_scale", 0.5);
        let height_limit = setting("mover.height_limit", 2.0);
        // Hulls and warheads must read as such on any screen density.
        let dpr = crate::web_canvas::device_pixel_ratio() as f32;
        let min_transport_px = setting("mover.transport.minimum_px", 16.0) * dpr;
        let min_trade_ship_px = setting("mover.trade_ship.minimum_px", 18.0) * dpr;
        let min_warship_px = setting("mover.warship.minimum_px", 22.0) * dpr;
        let min_nuke_px = setting("mover.nuke.minimum_px", 24.0) * dpr;
        let min_sam_px = setting("mover.sam.minimum_px", 11.0);
        let transport_scale = setting("mover.transport.scale", 1.0);
        let trade_ship_scale = setting("mover.trade_ship.scale", 1.0);
        let warship_scale = setting("mover.warship.scale", 1.0);
        let projectile_scale = setting("mover.projectile.scale", 1.0);
        let nuke_scale = setting("mover.nuke.scale", 1.0);
        let sam_scale = setting("mover.sam.scale", 1.0);
        let dot_zoom =
            sow_render::shader_params::number_value(params.shader_params, "lod.building.dot_zoom")
                .max(0.0);
        let hide_projectiles = dot_zoom > 0.0 && params.zoom_scaled <= dot_zoom;
        // Drawn size of a mover, in tiles, `progress` of the way along its flight.
        let size_of = |slot: &MoverSlot, progress: f32| {
            let scale = if slot.is_fleet {
                1.0
            } else {
                let height = if slot.is_shell {
                    0.0
                } else {
                    nuke_arc_height(progress, arc_peak)
                };
                (1.0 + height * height_scale).min(height_limit)
            };
            let class_scale = match slot.sprite {
                MoverSpriteId::TransportShip => transport_scale,
                MoverSpriteId::TradeShip => trade_ship_scale,
                MoverSpriteId::Warship => warship_scale,
                MoverSpriteId::AtomBomb | MoverSpriteId::HydrogenBomb | MoverSpriteId::Mirv => {
                    projectile_scale * nuke_scale
                }
                MoverSpriteId::SamMissile => projectile_scale * sam_scale,
            };
            let minimum_screen_size = match slot.sprite {
                MoverSpriteId::TransportShip => min_transport_px,
                MoverSpriteId::TradeShip => min_trade_ship_px,
                MoverSpriteId::Warship => min_warship_px,
                MoverSpriteId::AtomBomb | MoverSpriteId::HydrogenBomb | MoverSpriteId::Mirv => {
                    min_nuke_px
                }
                MoverSpriteId::SamMissile if slot.is_shell => {
                    if slot.era >= 5 {
                        14.0 * dpr
                    } else {
                        12.0 * dpr
                    }
                }
                MoverSpriteId::SamMissile => min_sam_px,
            };
            ship_sprite_world_size(
                slot.size * scale,
                class_scale,
                minimum_screen_size,
                params.input.camera_zoom,
            )
        };
        if let Some(table) = params.input.tabletop.as_deref() {
            for aim in self.sam_aims.values_mut() {
                if let Some(nuke) = self.nuke_arcs.get(&aim.target) {
                    let nuke_from = table.ground_height(nuke.start_world);
                    let nuke_to = table.ground_height(nuke.end_world);
                    aim.air = Some((
                        table.ground_height(aim.from),
                        nuke_from + (nuke_to - nuke_from) * aim.to_progress.clamp(0.0, 1.0),
                    ));
                }
            }
        }
        self.launch_pulses
            .retain(|pulse| pulse.started.elapsed().as_secs_f32() < 0.6);
        self.births
            .retain(|(_, born)| born.elapsed().as_secs_f32() < BIRTH_SECS);
        self.sam_wakes
            .retain(|wake| wake.started.elapsed().as_secs_f32() < SAM_WAKE_SECS);
        if params.trails_enabled && !hide_projectiles {
            let width = (params.input.camera_zoom * projectile_trail_zoom + projectile_trail_base)
                .clamp(projectile_trail_min, projectile_trail_max);
            for wake in &self.sam_wakes {
                push_sam_wake(renderer, wake, width, params);
            }
        }
        let mut arc_scratch = std::mem::take(&mut self.arc_scratch);
        let mut exhausts = Vec::new();
        let located_fleet = self.located_fleet.as_ref().and_then(|(fleet_id, started)| {
            let elapsed = started.elapsed().as_secs_f32();
            (elapsed < FLEET_LOCATE_DURATION_SECS).then_some((*fleet_id, elapsed))
        });
        if located_fleet.is_none() {
            self.located_fleet = None;
        }

        // Only engage dense culling on extreme multi-MIRV saturation (>192 arcs in flight),
        // or force flat ribbons on Low / denser threshold on Medium.
        let dense = match params.graphics_quality {
            crate::ui::settings::GraphicsQuality::High => self.nuke_arcs.len() > 192,
            crate::ui::settings::GraphicsQuality::Medium => self.nuke_arcs.len() > 48,
            crate::ui::settings::GraphicsQuality::Low => true,
        };
        let quality_detail = match params.graphics_quality {
            crate::ui::settings::GraphicsQuality::High => 1.5,
            crate::ui::settings::GraphicsQuality::Medium => 0.6,
            crate::ui::settings::GraphicsQuality::Low => 0.0,
        };
        let mut pen = RibbonPen {
            input: params.input,
            moving: !params.reduced_motion,
            length: trail_length,
            detail_left: params.input.screen_w * params.input.screen_h * quality_detail,
            points: std::mem::take(&mut self.ribbon_scratch),
        };
        let (snap_tick, alpha) = (self.last_snap_tick, params.linear_alpha);
        self.spent_trails.retain(|SpentTrail { slot, .. }| {
            let kind = slot.exhaust.map_or(RibbonKind::Wake, |exhaust| exhaust.kind);
            secs_since(slot.seen as u16, snap_tick, alpha) < kind.secs()
        });
        let mut occupied = [0u32; 16];
        // The tiles on screen, with room around them for the longest wake: a fast ship leaves its
        // points up to a tile farther apart.
        let wake_reach = WAKE_POINTS as f32 * (WAKE_SPACING + 1.0);
        let ([left, top], [right, bottom]) = params.input.world_bounds_for_screen(
            [-margin, -margin],
            [
                params.input.screen_w + margin,
                params.input.screen_h + margin,
            ],
        );
        let (left, right) = (left - wake_reach, right + wake_reach);
        let (top, bottom) = (top - wake_reach, bottom + wake_reach);
        let wake_stride = (WAKE_SEGMENT_PX / (WAKE_SPACING * params.input.camera_zoom))
            .ceil()
            .clamp(1.0, 4.0) as usize;
        if params.trails_enabled {
            for SpentTrail { slot, path } in &self.spent_trails {
                let gone = secs_since(slot.seen as u16, snap_tick, alpha);
                let size = size_of(slot, slot.path_progress_curr);
                let grain = size_of(slot, 0.0);
                if let (Some(path), Some(exhaust)) = (path, slot.exhaust) {
                    let mut color = slot.trail_color;
                    color[3] *= 1.0 - gone / exhaust.kind.secs();
                    let progress = slot.path_progress_curr;
                    push_exhaust(
                        renderer, &mut pen, path, exhaust, progress, gone, size, grain, color, dense,
                    );
                } else if params.graphics_quality != crate::ui::settings::GraphicsQuality::Low {
                    let hull = [slot.curr_x, slot.curr_y];
                    push_foam(
                        renderer,
                        &mut pen,
                        &slot.helm,
                        hull,
                        slot.helm.heading,
                        size,
                        slot.trail_color,
                        wake_stride,
                        hide_projectiles,
                        |tick| secs_since(tick, snap_tick, alpha),
                    );
                }
            }
        }
        for slot in &self.slots {
            let is_nuke_slot = slot.exhaust.is_some()
                || matches!(
                    slot.sprite,
                    MoverSpriteId::AtomBomb | MoverSpriteId::HydrogenBomb | MoverSpriteId::Mirv
                );
            if hide_projectiles && !slot.is_fleet && !is_nuke_slot {
                continue;
            }
            let id = &slot.id;
            arc_scratch.clear();

            let (wx, wy, progress) = if slot.is_fleet {
                let [wx, wy] = slot.hull_at(params.linear_alpha);
                // Thousands sail at once: a ship out of sight ends here, after four comparisons.
                if wx < left || wx > right || wy < top || wy > bottom {
                    continue;
                }
                (wx, wy, 0.0)
            } else {
                let progress = slot.path_progress_prev
                    + (slot.path_progress_curr - slot.path_progress_prev) * params.linear_alpha;
                if slot.exhaust.is_some()
                    && let Some(path) = self.nuke_arcs.get(id)
                {
                    let [wx, wy] = path.point_at(progress);
                    (wx, wy, progress)
                } else if let Some(aim) = self.sam_aims.get(id) {
                    let [wx, wy] = lerp2(aim.from, aim.to, progress);
                    (wx, wy, progress)
                } else if let Some(path) = self.arc_paths.get(id) {
                    let path_len = path.len();
                    if path_len > 0 {
                        let idx_f = progress * (path_len - 1) as f32;
                        let pos = path_world_at(path, self.map_w, idx_f);
                        (pos.0, pos.1, progress)
                    } else {
                        let [wx, wy] = slot.hull_at(params.linear_alpha);
                        (wx, wy, progress)
                    }
                } else {
                    let [wx, wy] = slot.hull_at(params.linear_alpha);
                    (wx, wy, progress)
                }
            };

            if dense && slot.exhaust.is_some() {
                let [x, y] = params.input.world_to_screen([wx, wy]);
                if !in_viewport(
                    x,
                    y,
                    -40.0,
                    -40.0,
                    params.input.screen_w + 40.0,
                    params.input.screen_h + 40.0,
                ) {
                    continue;
                }
                let col = ((x * 24.0 / params.input.screen_w.max(1.0)) as usize).min(23);
                let row = ((y * 16.0 / params.input.screen_h.max(1.0)) as usize).min(15);
                let bit = 1 << col;
                if occupied[row] & bit != 0 {
                    continue;
                }
                occupied[row] |= bit;
            }
            let shell_arc = if slot.is_shell {
                self.shell_arcs.get(id).copied()
            } else {
                None
            };
            let shell_lift = |pt: [f32; 2], table: Option<&sow_render::map_renderer::Tabletop>| {
                if let Some(arc) = shell_arc
                    && arc.peak_height > 0.0
                {
                    let u = ((pt[0] - arc.origin[0]).hypot(pt[1] - arc.origin[1])
                        / arc.initial_dist.max(1.0))
                        .clamp(0.0, 1.0);
                    let h = 4.0 * u * (1.0 - u) * arc.peak_height;
                    match table {
                        Some(t) => t.project_at_height(pt, h),
                        None => [pt[0], pt[1] - h],
                    }
                } else {
                    pt
                }
            };
            let mut world_pos = [wx, wy];
            // A battery that just fired dips one screen pixel and settles (docs/sam-vfx.md).
            if *id & (1u64 << 62) != 0
                && !params.reduced_motion
                && let Some((_, fired)) = self
                    .sam_recoils
                    .iter()
                    .find(|(at, _)| at[0] == slot.curr_x && at[1] == slot.curr_y)
            {
                let age = fired.elapsed().as_secs_f32();
                if age < SAM_RECOIL_SECS {
                    let dip = (age / SAM_RECOIL_SECS * std::f32::consts::PI).sin();
                    world_pos[1] += dip / params.input.camera_zoom.max(0.001);
                }
            }

            let mut sprite_size = size_of(slot, progress);
            let locate_age = located_fleet
                .filter(|(fleet_id, _)| slot.is_fleet && fleet_id == id)
                .map(|(_, age)| age);
            let locate_pulse = locate_age
                .map(|age| 0.5 + 0.5 * (age * std::f32::consts::TAU * 1.2).sin())
                .unwrap_or(0.0);
            let locate_strength = locate_age
                .map(|age| {
                    (1.0 - age / FLEET_LOCATE_DURATION_SECS).clamp(0.0, 1.0)
                        * (0.7 + 0.3 * locate_pulse)
                })
                .unwrap_or(0.0);
            sprite_size *= 1.0 + locate_strength * 0.08;
            let mut leap = 0.0;
            if slot.is_fleet
                && let Some((_, born)) = self.births.iter().find(|(fleet_id, _)| fleet_id == id)
            {
                let (scale, hop) = birth_motion(born.elapsed().as_secs_f32());
                leap = hop * sprite_size;
                sprite_size *= scale;
            }

            let [sx, sy] = params.input.world_to_screen(world_pos);
            let sprite_margin = margin
                + (sprite_size * params.input.camera_zoom * sprite_uniform_scale).abs()
                    * std::f32::consts::FRAC_1_SQRT_2;
            let sprite_visible = in_viewport(
                sx,
                sy,
                -sprite_margin,
                -sprite_margin,
                params.input.screen_w + sprite_margin,
                params.input.screen_h + sprite_margin,
            );

            let trail_width = if slot.is_fleet {
                (params.input.camera_zoom * fleet_trail_gain)
                    .clamp(fleet_trail_min, fleet_trail_max)
            } else {
                (params.input.camera_zoom * projectile_trail_zoom + projectile_trail_base)
                    .clamp(projectile_trail_min, projectile_trail_max)
            };
            let trail_margin = margin + trail_width.abs() * 0.5;
            let trail_bounds = (
                -trail_margin,
                -trail_margin,
                params.input.screen_w + trail_margin,
                params.input.screen_h + trail_margin,
            );

            if let Some(exhaust) = slot.exhaust {
                if params.trails_enabled
                    && let Some(path) = self.nuke_arcs.get(id)
                    && params.input.world_rect_visible(path.bounds, trail_margin)
                {
                    push_exhaust(
                        renderer,
                        &mut pen,
                        path,
                        exhaust,
                        progress,
                        0.0,
                        sprite_size,
                        size_of(slot, 0.0),
                        slot.trail_color,
                        dense,
                    );
                }
            } else if params.trails_enabled && slot.sprite == MoverSpriteId::Warship {
                if params.graphics_quality != crate::ui::settings::GraphicsQuality::Low
                    || slot.is_owned_warship
                {
                    push_foam(
                        renderer,
                        &mut pen,
                        &slot.helm,
                        [wx, wy],
                        slot.helm.heading_at(alpha),
                        sprite_size,
                        locate_highlight_color(slot.trail_color, locate_strength),
                        wake_stride,
                        hide_projectiles,
                        |tick| secs_since(tick, snap_tick, alpha),
                    );
                }
            } else if params.trails_enabled && (slot.trail_len > 0 || slot.helm.wake_len > 0) {
                let start = slot.trail_start as usize;
                let end = start + slot.trail_len as usize;
                let trail_points = if slot.is_fleet {
                    slot.helm.wake()
                } else {
                    &self.trail_points[start..end]
                };
                let interceptor =
                    slot.sprite == MoverSpriteId::SamMissile && !slot.is_shell && !slot.is_fleet;
                let skip_trail = match params.graphics_quality {
                    crate::ui::settings::GraphicsQuality::Low => {
                        !interceptor && !slot.is_shell
                    }
                    _ => {
                        params.zoom_scaled < 1.15
                            && !interceptor
                            && !slot.is_shell
                            && locate_strength <= 0.02
                    }
                };
                let effective_points = if !skip_trail
                    && params.graphics_quality == crate::ui::settings::GraphicsQuality::Medium
                    && !interceptor
                    && !slot.is_shell
                    && trail_points.len() > 2
                {
                    &trail_points[trail_points.len() / 2..]
                } else {
                    trail_points
                };
                let interceptor_aim = if interceptor {
                    self.sam_aims.get(id).copied()
                } else {
                    None
                };
                if !skip_trail
                    && self.arc_visible(effective_points, world_pos, params, trail_bounds)
                {
                    if slot.is_shell {
                        let table = params.input.tabletop.as_deref();
                        arc_scratch.clear();
                        for pt in effective_points {
                            arc_scratch.push(shell_lift(*pt, table));
                        }
                        let head = shell_lift([wx, wy], table);
                        let style = if slot.era >= 7 {
                            TRAIL_STYLE_BEAM
                        } else {
                            TRAIL_STYLE_PLUME
                        };
                        let w_scale = if slot.era >= 7 {
                            0.95
                        } else if slot.era >= 5 {
                            0.90
                        } else {
                            1.05
                        };
                        let count = arc_scratch.len();
                        let mut prev = arc_scratch[0];
                        for (i, pt) in arc_scratch[1..].iter().copied().chain([head]).enumerate() {
                            if prev == pt {
                                continue;
                            }
                            let frac = (i + 1) as f32 / count.max(1) as f32;
                            let mut c = slot.trail_color;
                            c[3] *= 0.18 + 0.82 * frac;
                            let seg = TrailSegmentGpu {
                                p0: prev,
                                p1: pt,
                                width: trail_width * w_scale * (0.45 + 0.55 * frac),
                                color: c,
                                style,
                            };
                            if shell_arc.is_some_and(|a| a.peak_height > 0.0) {
                                renderer.push_nuke_trail_segment(seg);
                            } else {
                                renderer.push_trail_segment(seg);
                            }
                            prev = pt;
                        }
                        arc_scratch.clear();
                    } else if let Some(aim) = &interceptor_aim {
                        let table = params.input.tabletop.as_deref();
                        // docs/sam-vfx.md § Misil: style by tier, thick and bright at launch.
                        let meta = self.sam_meta.get(id).copied();
                        let tier = meta.map_or(3, |meta| meta.tier);
                        let phase = (*id & 0xFFFF) as f32 * 0.61;
                        arc_scratch.clear();
                        match (tier, effective_points.first(), effective_points.last()) {
                            // The wake is a straight line: resample it finely enough for the
                            // spiral's weave, then bend it.
                            (2, Some(&first), Some(&last)) => {
                                let span = (last[0] - first[0]).hypot(last[1] - first[1]);
                                let steps = (span / (0.8 * sprite_size.max(1e-3))).clamp(8.0, 48.0)
                                    as usize;
                                arc_scratch.extend((0..=steps).map(|i| {
                                    let point = lerp2(first, last, i as f32 / steps as f32);
                                    let point =
                                        sam_spiral(point, aim, world_pos, sprite_size, phase);
                                    Self::sam_board_point(table, aim, point)
                                }));
                            }
                            _ => arc_scratch.extend(
                                effective_points
                                    .iter()
                                    .map(|point| Self::sam_board_point(table, aim, *point)),
                            ),
                        }
                        let head = Self::sam_board_point(table, aim, world_pos);
                        let (mut color, width_mul, smoky) = sam_trail_style(tier);
                        let age = meta.map_or(1.0, |meta| meta.born.elapsed().as_secs_f32());
                        let boost = 1.0 - (age / SAM_BOOST_SECS).clamp(0.0, 1.0);
                        color[3] = (color[3] * (1.0 + 0.4 * boost)).min(1.0);
                        self.push_trail_segments(
                            renderer,
                            &arc_scratch,
                            head,
                            trail_width * width_mul * (1.0 + 0.8 * boost),
                            locate_highlight_color(color, locate_strength),
                            true,
                            smoky,
                            TrailMode::Airborne,
                            trail_length,
                            tail_fade,
                        );
                        arc_scratch.clear();
                        // Nozzle glow: a flickering white-hot point at the tail of the sprite.
                        let d = [aim.to[0] - aim.from[0], aim.to[1] - aim.from[1]];
                        let len = d[0].hypot(d[1]).max(1e-4);
                        let back = [-d[0] / len, -d[1] / len];
                        let tail = sprite_size * 0.45;
                        let nozzle = [world_pos[0] + back[0] * tail, world_pos[1] + back[1] * tail];
                        let behind = [
                            nozzle[0] + back[0] * tail * 0.6,
                            nozzle[1] + back[1] * tail * 0.6,
                        ];
                        let flicker = 0.7
                            + 0.3
                                * (trail_clock() * 30.0 + (*id & 0xFFFF) as f32 * 0.37)
                                    .sin()
                                    .abs();
                        let glow = sam_trail_style(tier).0;
                        renderer.push_nuke_trail_segment(TrailSegmentGpu {
                            p0: Self::sam_board_point(table, aim, behind),
                            p1: Self::sam_board_point(table, aim, nozzle),
                            width: trail_width * (1.4 + boost),
                            color: [glow[0], glow[1], glow[2], 0.9 * flicker],
                            style: TRAIL_STYLE_BEAM,
                        });
                        exhausts.push(SamExhaust {
                            world: nozzle,
                            height: Self::sam_air_height(table, aim, nozzle),
                            angle: d[1].atan2(d[0]),
                            tier,
                        });
                    } else {
                        // From afar a wake takes fewer, longer segments; its newest point stays.
                        let points = if slot.is_fleet && wake_stride > 1 {
                            let newest_first = effective_points.iter().rev();
                            arc_scratch.extend(newest_first.step_by(wake_stride).copied());
                            arc_scratch.reverse();
                            &arc_scratch[..]
                        } else {
                            effective_points
                        };
                        self.push_trail_segments(
                            renderer,
                            points,
                            [wx, wy],
                            trail_width,
                            locate_highlight_color(slot.trail_color, locate_strength),
                            slot.is_fleet || interceptor,
                            interceptor,
                            TrailMode::Normal,
                            trail_length,
                            tail_fade,
                        );
                        arc_scratch.clear();
                    }
                }
            }

            let ring_margin = margin + (sprite_size * 1.55 * params.input.camera_zoom).abs();
            let ring_visible = in_viewport(
                sx,
                sy,
                -ring_margin,
                -ring_margin,
                params.input.screen_w + ring_margin,
                params.input.screen_h + ring_margin,
            );

            if locate_strength > 0.02 && ring_visible {
                self.fleet_locate_rings.push(FleetLocateRing {
                    center: [wx, wy],
                    radius_tiles: sprite_size * (0.78 + locate_pulse * 0.16),
                    strength: locate_strength,
                    pulse: locate_pulse,
                    reduced_motion: params.reduced_motion,
                });
            }

            // Owned warships carry no idle ring: selection draws its own. Only damage shows.
            if slot.is_owned_warship && ring_visible && slot.health_fraction < 0.999 {
                let radius_tiles = sprite_size * 0.80 * (1.18 + f32::from(slot.veterancy) * 0.06);
                self.warship_health_rings.push(WarshipHealthRing {
                    center: [wx, wy],
                    radius_tiles,
                    health: slot.health_fraction,
                    reduced_motion: params.reduced_motion,
                });
            }

            if !params.sprites_enabled || !sprite_visible {
                continue;
            }

            let heading = if slot.is_fleet {
                slot.helm.heading_at(params.linear_alpha)
            } else {
                let flown = [slot.curr_x - slot.prev_x, slot.curr_y - slot.prev_y];
                let direction = if let Some(path) = self.nuke_arcs.get(id) {
                    path.direction(progress)
                } else if slot.trail_len > 0 && !slot.is_shell {
                    let last = self.trail_points[(slot.trail_start + slot.trail_len - 1) as usize];
                    let ahead = [wx - last[0], wy - last[1]];
                    if ahead[0] * ahead[0] + ahead[1] * ahead[1] > 1e-8 {
                        ahead
                    } else {
                        flown
                    }
                } else {
                    flown
                };
                if direction == [0.0; 2] {
                    0.0
                } else {
                    heading_of([direction[0], direction[1] * board_y_scale])
                }
            };
            let sam_aim = if slot.exhaust.is_some() || slot.is_fleet || slot.is_shell {
                None
            } else {
                self.sam_aims.get(id).copied()
            };
            let table = params.input.tabletop.as_deref();
            let (uv_rect, rotation, sprite_pos, sprite_color, sprite_fx) = if slot.is_shell {
                (
                    [0.0; 4],
                    heading,
                    shell_lift([wx, wy], table),
                    [1.0; 4],
                    -(2.0 + f32::from(slot.era)),
                )
            } else if slot.is_fleet {
                let (uv, rot) = slot.sprite.facing_for_era(slot.era, heading);
                (
                    uv,
                    rot,
                    [wx, wy - leap],
                    locate_highlight_color(slot.color, locate_strength),
                    -1.0,
                )
            } else {
                let (uv, rot) = slot.sprite.facing(heading);
                let pos = if slot.exhaust.is_some() {
                    nuke_board_point(table, self.nuke_arcs.get(id), progress, [wx, wy])
                } else if let Some(aim) = &sam_aim {
                    Self::sam_board_point(table, aim, [wx, wy])
                } else {
                    [wx, wy]
                };
                (
                    uv,
                    rot,
                    pos,
                    locate_highlight_color(slot.color, locate_strength),
                    if slot.exhaust.is_some() && !dense { 1.0 } else { 0.0 },
                )
            };
            let instance = MoverInstanceGpu {
                world_pos: sprite_pos,
                size: sprite_size,
                rotation,
                color: sprite_color,
                uv_rect,
                height: 0.0,
                fx: sprite_fx,
            };
            if slot.exhaust.is_some() || sam_aim.is_some() {
                renderer.push_nuke_sprite(instance);
            } else {
                renderer.push_sprite(instance);
            }
        }
        // Emit short procedural muzzle flashes at firing warships' bows.
        self.muzzle_flashes
            .retain(|f| f.started.elapsed().as_secs_f32() < MUZZLE_FLASH_SECS);
        if params.sprites_enabled && !params.reduced_motion {
            for flash in &self.muzzle_flashes {
                let t = (flash.started.elapsed().as_secs_f32() / MUZZLE_FLASH_SECS).clamp(0.0, 1.0);
                let alpha = (1.0 - t) * (1.0 - t);
                let min_world = 16.0 * dpr / params.input.camera_zoom.max(0.0001);
                let sz = (flash.size * (0.65 + 0.65 * t)).max(min_world);
                renderer.push_sprite(MoverInstanceGpu {
                    world_pos: flash.world,
                    size: sz,
                    rotation: 0.0,
                    color: [1.0, 1.0, 1.0, alpha],
                    uv_rect: [0.0; 4],
                    height: 0.0,
                    fx: if flash.era >= 7 { -11.0 } else { -10.0 },
                });
            }
        }
        self.arc_scratch = arc_scratch;
        self.ribbon_scratch = pen.points;
        self.sam_exhausts = exhausts;
    }

    /// Pack wave-synced dying ships into the same GPU sprite batch as live movers
    /// (zero extra draw calls, zero CPU UI vertices, strict shard LOD/cap for low-end devices).
    #[allow(clippy::too_many_arguments)]
    pub fn pack_dying_ships(
        &self,
        dying_ships: impl Iterator<Item = crate::render::world::blasts::DyingShipRender>,
        params: &MoverPackParams<'_>,
        fog_of_war: bool,
        my_player_id: u16,
        fog_visible: &sow_core::bitset::DenseBitSet,
        reduced_motion: bool,
        renderer: &mut crate::render::gpu::MoverRenderer,
    ) {
        if !params.sprites_enabled {
            return;
        }
        let setting = |id: &str, fallback: f32| {
            sow_render::shader_params::shader_slot(id)
                .map(|slot| params.shader_params[slot][0])
                .unwrap_or(fallback)
        };
        let dpr = crate::web_canvas::device_pixel_ratio() as f32;
        let min_transport_px = setting("mover.transport.minimum_px", 16.0) * dpr;
        let min_trade_ship_px = setting("mover.trade_ship.minimum_px", 18.0) * dpr;
        let min_warship_px = setting("mover.warship.minimum_px", 22.0) * dpr;
        let transport_scale = setting("mover.transport.scale", 1.0);
        let trade_ship_scale = setting("mover.trade_ship.scale", 1.0);
        let warship_scale = setting("mover.warship.scale", 1.0);
        let zoom = params.input.camera_zoom.max(0.0001);
        let inv_zoom = 1.0 / zoom;
        let margin = 48.0;

        // Hard shard cap per frame keeps fill-rate predictable on weak mobile GPUs during MIRV strikes.
        let mut shard_budget: i32 = 64;
        const SHARD_SUB_UVS: [[f32; 4]; 3] = [
            [0.05, 0.12, 0.56, 0.62],
            [0.44, 0.08, 0.95, 0.60],
            [0.14, 0.45, 0.86, 0.94],
        ];

        for dying in dying_ships {
            if fog_of_war
                && dying.owner_id != 0
                && dying.owner_id != my_player_id
                && !fog_visible.contains(dying.tile_idx)
            {
                continue;
            }
            let sprite = fleet_sprite_for_unit(dying.unit_type);
            let (class_scale, min_px) = match sprite {
                MoverSpriteId::TransportShip => (transport_scale, min_transport_px),
                MoverSpriteId::TradeShip => (trade_ship_scale, min_trade_ship_px),
                _ => (warship_scale, min_warship_px),
            };
            let base_size = ship_sprite_world_size(SHIP_TILES, class_scale, min_px, zoom);
            let screen_px = base_size * zoom;
            let [sx, sy] = params.input.world_to_screen([dying.world_x, dying.world_y]);
            let cull = margin + screen_px * 1.4;
            if sx + cull < 0.0
                || sx - cull > params.input.screen_w
                || sy + cull < 0.0
                || sy - cull > params.input.screen_h
            {
                continue;
            }

            let (uv, facing) = sprite.facing_for_era(self.player_era(dying.owner_id), dying.heading);
            let [r, g, b] = dying.rgb;
            let phase_ang = dying.seed * std::f32::consts::TAU;

            match dying.phase {
                crate::render::world::blasts::DyingBuildingPhase::PreWave(pre_t) => {
                    let (jx, jy, rot, color) = if reduced_motion {
                        (0.0, 0.0, facing, [r, g, b, 1.0])
                    } else {
                        let ramp = pre_t * pre_t;
                        let amp = (1.6 * ramp * inv_zoom).min(base_size * 0.16);
                        let jx = (pre_t * 68.0 + phase_ang).sin() * amp;
                        let jy = (pre_t * 79.0 - phase_ang * 1.3).cos() * amp;
                        let rot = facing + (pre_t * 42.0 + phase_ang).sin() * 0.14 * ramp;
                        let tint = [
                            (r + 0.45 * ramp).min(1.6),
                            (g + 0.12 * ramp * (1.0 - ramp * 0.5)).min(1.4),
                            b * (1.0 - 0.35 * ramp),
                            1.0,
                        ];
                        (jx, jy, rot, tint)
                    };
                    renderer.push_sprite(MoverInstanceGpu {
                        world_pos: [dying.world_x + jx, dying.world_y + jy],
                        size: base_size,
                        rotation: rot,
                        color,
                        uv_rect: uv,
                        height: 0.0,
                        fx: -1.0,
                    });
                }
                crate::render::world::blasts::DyingBuildingPhase::Collapsing(ct) => {
                    let dir = dying.blast_dir;
                    let tilt_sign = if dying.seed >= 0.5 { 1.0 } else { -1.0 };

                    if ct < 0.22 {
                        let u = ct / 0.22;
                        let kick = if reduced_motion {
                            0.0
                        } else {
                            base_size * 0.26 * u
                        };
                        let rot = if reduced_motion {
                            facing
                        } else {
                            facing + tilt_sign * (0.28 + 0.55 * u)
                        };
                        let swell = 1.0 + 0.24 * (1.0 - u);
                        let fade = (1.0 - u * 0.2).max(0.0);
                        let color = if reduced_motion {
                            [r, g, b, fade]
                        } else {
                            let flash = 1.0 - u;
                            [
                                (r * 0.4 + 1.15 * flash).min(1.5),
                                (g * 0.35 + 0.65 * flash).min(1.3),
                                (b * 0.25 + 0.22 * flash).min(1.0),
                                fade,
                            ]
                        };
                        renderer.push_sprite(MoverInstanceGpu {
                            world_pos: [
                                dying.world_x + dir[0] * kick,
                                dying.world_y + dir[1] * kick,
                            ],
                            size: base_size * swell,
                            rotation: rot,
                            color,
                            uv_rect: uv,
                            height: 0.0,
                            fx: -1.0,
                        });
                    } else {
                        let p = ((ct - 0.22) / 0.78).clamp(0.0, 1.0);
                        let ease = 1.0 - (1.0 - p) * (1.0 - p);
                        let drift = if reduced_motion {
                            0.0
                        } else {
                            base_size * (0.26 + 0.55 * ease)
                        };
                        let sink_px = -screen_px * 0.42 * ease * inv_zoom;
                        let rot = if reduced_motion {
                            facing
                        } else {
                            facing + tilt_sign * (0.83 + 0.68 * ease)
                        };
                        let scale = (1.0 - 0.52 * ease).max(0.32);
                        let fade = (1.0 - p * p).max(0.0);
                        let hull_color = if reduced_motion {
                            [r * 0.55, g * 0.55, b * 0.55, fade]
                        } else {
                            let heat = (1.0 - p * 1.4).max(0.0);
                            [
                                0.18 + 0.85 * heat,
                                0.14 + 0.42 * heat * heat,
                                0.13 + 0.14 * heat * heat,
                                fade * 0.92,
                            ]
                        };
                        renderer.push_sprite(MoverInstanceGpu {
                            world_pos: [
                                dying.world_x + dir[0] * drift,
                                dying.world_y + dir[1] * drift,
                            ],
                            size: base_size * scale,
                            rotation: rot,
                            color: hull_color,
                            uv_rect: uv,
                            height: sink_px,
                            fx: -1.0,
                        });

                        // Skip tiny sub-pixel shatter debris on low-end/zoomed-out viewports.
                        if !reduced_motion && screen_px >= 10.0 && shard_budget >= 3 {
                            let perp = [-dir[1], dir[0]];
                            let du = uv[2] - uv[0];
                            let dv = uv[3] - uv[1];
                            let du_travel = base_size * 1.05 * ease;
                            let heat = (1.0 - p * 1.25).clamp(0.0, 1.0);
                            let shard_fade = (1.0 - p).powf(0.85);
                            let shard_col = [
                                0.22 + 1.15 * heat,
                                0.16 + 0.58 * heat * heat,
                                0.14 + 0.20 * heat * heat,
                                shard_fade * 0.9,
                            ];
                            for (i, sub) in SHARD_SUB_UVS.iter().enumerate() {
                                let shard_uv = [
                                    uv[0] + du * sub[0],
                                    uv[1] + dv * sub[1],
                                    uv[0] + du * sub[2],
                                    uv[1] + dv * sub[3],
                                ];
                                let side = if (i as f32 + dying.seed * 7.0) as i32 % 2 == 0 {
                                    1.0
                                } else {
                                    -1.0
                                };
                                let vx = dir[0] * 0.85 + perp[0] * 0.55 * side;
                                let vy = dir[1] * 0.85 + perp[1] * 0.55 * side;
                                let loft = base_size * (1.25 * p - 1.35 * p * p);
                                renderer.push_sprite(MoverInstanceGpu {
                                    world_pos: [
                                        dying.world_x + vx * du_travel,
                                        dying.world_y + vy * du_travel,
                                    ],
                                    size: base_size * 0.48 * (1.0 - 0.35 * p),
                                    rotation: rot + side * (1.6 + 2.4 * p),
                                    color: shard_col,
                                    uv_rect: shard_uv,
                                    height: loft,
                                    fx: 0.0,
                                });
                            }
                            shard_budget -= 3;
                        }
                    }
                }
            }
        }
    }
}

impl Default for MoverScene {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dummy_slot(id: u64) -> MoverSlot {
        MoverSlot {
            id,
            prev_x: 0.0,
            prev_y: 0.0,
            curr_x: id as f32,
            curr_y: 0.0,
            path_progress_prev: 0.0,
            path_progress_curr: 0.0,
            size: 1.0,
            color: [1.0; 4],
            trail_color: [1.0; 4],
            sprite: MoverSpriteId::AtomBomb,
            trail_start: 0,
            trail_len: 0,
            is_fleet: false,
            is_shell: false,
            exhaust: None,
            is_owned_warship: false,
            health_fraction: 1.0,
            veterancy: 0,
            era: 0,
            seen: 0,
            helm: Helm::new(0.0, 0, 0.0),
        }
    }

    #[test]
    fn swap_remove_dead_slots_keeps_id_to_idx_consistent_in_o1() {
        let mut scene = MoverScene::new();
        for id in 10..=14u64 {
            scene.upsert_slot(id, dummy_slot(id));
        }
        scene.remove_dead_slots(&[10, 12]);
        assert_eq!(scene.slots.len(), 3);
        for id in [11u64, 13, 14] {
            let idx = *scene.id_to_idx.get(&id).expect("surviving id present");
            assert_eq!(scene.slots[idx as usize].id, id);
            assert_eq!(scene.slots[idx as usize].curr_x, id as f32);
        }
        assert!(!scene.id_to_idx.contains_key(&10));
        assert!(!scene.id_to_idx.contains_key(&12));
    }
}
