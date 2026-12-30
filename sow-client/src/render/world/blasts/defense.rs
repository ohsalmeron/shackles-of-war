//! Defense posts shown in the Era of the building that defends: while an attack is inside its
//! cover the post keeps firing its weapon at the front, and its wall holds the border there.
//! Score: docs/defense-vfx.md.
use super::{BlastInstanceGpu, BlastPackParams, BlastScene, Instant, ruin_footprint};
use crate::ui::settings::GraphicsQuality;
use sow_core::building::{hex_distance, tower_range_for_level};
use sow_core::engine::SowEngine;
use sow_core::game::BuildingKind;
use sow_core::protocol::{AttackSnapshot, BuildingSnapshot, DirtyTile};
use sow_render::{
    BLAST_KIND_ARMS_HIT, BLAST_KIND_ARMS_SHOT, BLAST_KIND_ARMS_UNIT, BLAST_KIND_DEFENSE_HIT,
    BLAST_KIND_DEFENSE_MARK, BLAST_KIND_DEFENSE_SHARD, BLAST_KIND_DEFENSE_WALL,
    BLAST_KIND_DEFENSE_WAVE,
};
use std::collections::VecDeque;
use web_time::Duration;

const MAX_CLASHES: usize = 4;
/// Posts firing at once by quality tier; the local player's fights go first.
const MAX_POSTS: [usize; 3] = [4, 8, 12];
/// Front tiles each post spreads its volleys over.
const AIMS: usize = 6;
/// Front tiles looked at per snapshot, shared by every attack on the map.
const FRONT_SAMPLES: usize = 1024;
/// A post stays up this long after the last attacker leaves its cover.
const POST_LINGER: f32 = 0.35;
/// A shot shorter than this on screen, in CSS pixels, is noise.
const MIN_SHOT_PX: f32 = 14.0;
/// However many posts fire, one volley is heard this often.
const VOLLEY_SOUND_GAP: f32 = 0.9;
/// How long a post's recoil lasts (`BlastScene::post_recoil`).
const RECOIL_SECS: f32 = 0.22;
const SEGMENTS: usize = 8;
/// Half-width of the sampled stretch, in tiles, either side of the front anchor.
const SPAN: i32 = 6;
const CLASH_LINGER: f32 = 0.3;
const WALL_IN: f32 = 0.12;
const WALL_OUT: f32 = 0.3;
const MARK_LIFE: f32 = 0.9;
const WAVE_LIFE: f32 = 0.7;
const RAISE_FLASH: f32 = 0.5;
const MAX_WAVES: usize = 6;
const WAVE_GAP: f32 = 0.09;
const BREACH_GAP: f32 = 0.8;
const POOL: [usize; 3] = [64, 160, 256];
const RAISE_SEGMENTS: [usize; 3] = [10, 16, 24];
const SHARDS: [usize; 3] = [6, 10, 14];

/// How one Era's post fires. The look is the Era weapon of blast.wgsl (kinds 53–55).
struct Volley {
    /// Tiles per second. The laser is there at once: see `FUTURE`.
    speed: f32,
    /// Seconds between volleys from one post: the least, and the seeded extra.
    cadence: [f32; 2],
    /// Shots per volley by quality tier.
    shots: [usize; 3],
    /// Seconds between the shots of one volley.
    stagger: f32,
    /// Seconds its impact lasts.
    hit: f32,
    /// Seconds the flash and smoke stay at its mouth; 0 = the weapon has none.
    muzzle: f32,
}

const FUTURE: u8 = 7;
/// The laser burns this long and marks its target soon after it lights.
const BEAM_SECS: f32 = 0.34;

/// Ancient … Future, indexed by `building level − 1` (`Era::level`).
const VOLLEYS: [Volley; 8] = [
    // Arrows.
    Volley {
        speed: 13.0,
        cadence: [0.7, 0.3],
        shots: [2, 3, 5],
        stagger: 0.06,
        hit: 0.4,
        muzzle: 0.0,
    },
    // Fire arrows.
    Volley {
        speed: 14.0,
        cadence: [0.7, 0.3],
        shots: [2, 3, 5],
        stagger: 0.05,
        hit: 0.55,
        muzzle: 0.0,
    },
    // Fire pots, lobbed.
    Volley {
        speed: 10.0,
        cadence: [0.95, 0.35],
        shots: [1, 1, 2],
        stagger: 0.24,
        hit: 0.8,
        muzzle: 0.0,
    },
    // Muskets.
    Volley {
        speed: 55.0,
        cadence: [0.65, 0.3],
        shots: [2, 3, 4],
        stagger: 0.07,
        hit: 0.35,
        muzzle: 0.8,
    },
    // Cannon.
    Volley {
        speed: 20.0,
        cadence: [0.85, 0.3],
        shots: [1, 1, 2],
        stagger: 0.22,
        hit: 0.75,
        muzzle: 1.0,
    },
    // Heavy gun.
    Volley {
        speed: 42.0,
        cadence: [0.55, 0.25],
        shots: [1, 2, 3],
        stagger: 0.13,
        hit: 0.6,
        muzzle: 0.55,
    },
    // Missiles.
    Volley {
        speed: 18.0,
        cadence: [0.8, 0.3],
        shots: [1, 2, 3],
        stagger: 0.12,
        hit: 0.6,
        muzzle: 0.6,
    },
    // Laser.
    Volley {
        speed: 0.0,
        cadence: [0.5, 0.25],
        shots: [1, 1, 2],
        stagger: 0.16,
        hit: 0.45,
        muzzle: 0.0,
    },
];

fn era_of(level: u8) -> u8 {
    level.clamp(1, 8) - 1
}

fn secs(now: Instant, then: Instant) -> f32 {
    now.saturating_duration_since(then).as_secs_f32()
}

fn after(t: Instant, s: f32) -> Instant {
    t + Duration::from_secs_f32(s.max(0.0))
}

fn hash(mut h: u32) -> f32 {
    h = h.wrapping_mul(0x9E37_79B9);
    h ^= h >> 15;
    h = h.wrapping_mul(0x85EB_CA6B);
    h ^= h >> 13;
    (h & 0x00FF_FFFF) as f32 * (1.0 / 16_777_215.0)
}

fn center(tile: u32, w: u32) -> [f32; 2] {
    [(tile % w) as f32 + 0.5, (tile / w) as f32 + 0.5]
}

/// `outer_radius`: the era index in the integer part, the strength in the fraction.
fn code(era: u8, strength: f32) -> f32 {
    f32::from(era) + 0.99 * strength.clamp(0.0, 1.0)
}

#[derive(Clone, Copy)]
struct Segment {
    tile: u32,
    world: [f32; 2],
    born: Instant,
}

#[derive(Clone, Copy)]
struct Clash {
    attacker: u16,
    target: u16,
    era: u8,
    strength: f32,
    /// Neither side is the local player: half-strength wall.
    third: bool,
    /// World angle from the wall toward the attacker.
    facing: f32,
    segs: [Option<Segment>; SEGMENTS],
    seen: Instant,
}

impl Clash {
    fn opacity(&self, now: Instant) -> f32 {
        let gone = secs(now, self.seen);
        (1.0 - (gone - CLASH_LINGER).max(0.0) / WALL_OUT).clamp(0.0, 1.0)
    }

    fn alive(&self, now: Instant) -> bool {
        secs(now, self.seen) < CLASH_LINGER + WALL_OUT
    }
}

/// A Tower or defending City with attackers inside its cover.
#[derive(Clone, Copy)]
struct Post {
    tile: u32,
    era: u8,
    /// The middle of the building and half its drawn size, in tiles.
    world: [f32; 2],
    half: f32,
    /// Front tiles inside its cover this snapshot (the last `AIMS` of `seen_tiles`).
    aims: [[f32; 2]; AIMS],
    seen_tiles: usize,
    /// The local player attacks or defends here.
    local: bool,
    seen: Instant,
    next_volley: Instant,
    fired: Option<Instant>,
}

#[derive(Clone, Copy)]
enum Size {
    /// The radius Era weapons are drawn in.
    Weapon,
    /// Times the composition radius R.
    R(f32),
    /// World units.
    World(f32),
}

/// Where a post's weapon points: the target, and how far from the post's middle it leaves.
#[derive(Clone, Copy)]
struct Aim {
    at: [f32; 2],
    from: f32,
}

/// One timed instance: marks, raise flashes, shots, hits and shards.
#[derive(Clone, Copy)]
struct Fx {
    kind: f32,
    world: [f32; 2],
    tile: u32,
    born: Instant,
    delay: f32,
    life: f32,
    size: Size,
    angle: f32,
    code: f32,
    /// Opacity for marks, flashes and breach hits; speed (R/s) for shards.
    value: f32,
    seed: f32,
    /// Shots and muzzles: `pack` turns it into their angle and distance on screen.
    aim: Option<Aim>,
}

#[derive(Default)]
pub(super) struct DefenseFx {
    clashes: Vec<Clash>,
    posts: Vec<Post>,
    fx: VecDeque<Fx>,
    /// Owners whose Cities already defend (Hold the Line), to wave once when it is taken.
    city_posts: Vec<u16>,
    rng: u32,
    quality: Option<GraphicsQuality>,
    shake: Option<(Instant, f32)>,
    last_breach_shake: Option<Instant>,
    reduced: bool,
    /// The loudest local defense moment since the last [`BlastScene::take_defense_sound`].
    sound: Option<DefenseSound>,
    last_volley_sound: Option<Instant>,
}

/// What the defense just did, for the Era's sound school (`AudioCue::Defense`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct DefenseSound {
    pub era: u8,
    pub kind: DefenseSoundKind,
    pub world: [f32; 2],
}

/// The sound's subtype code; a louder moment replaces a quieter one in the same snapshot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(crate) enum DefenseSoundKind {
    Raise = 0,
    Volley = 1,
    Breach = 2,
}

impl DefenseSoundKind {
    fn rank(self) -> u8 {
        match self {
            Self::Volley => 0,
            Self::Raise => 1,
            Self::Breach => 2,
        }
    }
}

impl DefenseFx {
    fn rand(&mut self) -> f32 {
        self.rng = self.rng.wrapping_add(1);
        hash(self.rng ^ 0xDEF3_7A11)
    }

    fn tier(&self) -> usize {
        match self.quality {
            Some(GraphicsQuality::Low) => 0,
            Some(GraphicsQuality::High) => 2,
            _ => 1,
        }
    }

    fn hear(&mut self, era: u8, kind: DefenseSoundKind, world: [f32; 2]) {
        if self.sound.is_none_or(|s| kind.rank() >= s.kind.rank()) {
            self.sound = Some(DefenseSound { era, kind, world });
        }
    }

    fn push(&mut self, fx: Fx) {
        while self.fx.len() >= POOL[self.tier()] {
            self.fx.pop_front();
        }
        self.fx.push_back(fx);
    }

    pub(super) fn active(&self) -> bool {
        !self.clashes.is_empty() || !self.fx.is_empty()
    }

    /// Wall tiles the attack fire should crash against (`capture_multiplier > 1.2`).
    pub(super) fn walls(&self) -> impl Iterator<Item = [f32; 2]> + '_ {
        self.clashes
            .iter()
            .filter(|c| c.strength > 0.25)
            .flat_map(|c| c.segs.iter().flatten().map(|s| s.world))
    }

    pub(super) fn shake(&self, now: Instant) -> [f32; 2] {
        let Some((at, amp)) = self.shake else {
            return [0.0; 2];
        };
        let t = secs(now, at);
        if t >= 0.12 {
            return [0.0; 2];
        }
        let amp = amp * (1.0 - t / 0.12).powi(2);
        [amp * (t * 110.0).sin(), amp * 0.7 * (t * 93.0).cos()]
    }

    /// The post's own border inside its reach lights up in its wall, nearest first.
    #[allow(clippy::too_many_arguments)]
    fn raise(
        &mut self,
        engine: &SowEngine,
        owner: u16,
        tile: u32,
        level: u8,
        range: i32,
        delay: f32,
        now: Instant,
    ) {
        let map = &engine.state.map;
        let (w, h) = (map.width, map.height);
        if w == 0 {
            return;
        }
        let era = era_of(level);
        let (px, py) = ((tile % w) as i32, (tile / w) as i32);
        let post = center(tile, w);
        let seed = self.rand();
        self.push(Fx {
            kind: BLAST_KIND_DEFENSE_MARK,
            world: post,
            tile,
            born: now,
            delay,
            life: MARK_LIFE,
            size: Size::R(0.8),
            angle: 0.0,
            code: code(era, 1.0),
            value: 1.0,
            seed,
            aim: None,
        });
        if self.tier() > 0 && range > 0 {
            let seed = self.rand();
            self.push(Fx {
                kind: BLAST_KIND_DEFENSE_WAVE,
                world: post,
                tile,
                born: now,
                delay,
                life: WAVE_LIFE,
                size: Size::World(range as f32),
                angle: 0.0,
                code: code(era, 1.0),
                value: 1.0,
                seed,
                aim: None,
            });
        }
        // Rank border tiles by a hash so the chosen ones spread evenly, without allocation churn.
        let keep = RAISE_SEGMENTS[self.tier()];
        let salt = self.rng.rotate_left(11);
        let mut best: Vec<(f32, u32, i32)> = Vec::with_capacity(keep + 1);
        for y in (py - range).max(0)..=(py + range).min(h as i32 - 1) {
            for x in (px - range).max(0)..=(px + range).min(w as i32 - 1) {
                let d = hex_distance(x, y, px, py);
                if d > range || map.owner_id(x as u32, y as u32) != owner {
                    continue;
                }
                let edge = [(1, 0), (-1, 0), (0, 1), (0, -1)].iter().any(|(dx, dy)| {
                    let (nx, ny) = (x + dx, y + dy);
                    nx < 0
                        || ny < 0
                        || nx >= w as i32
                        || ny >= h as i32
                        || map.owner_id(nx as u32, ny as u32) != owner
                });
                if !edge {
                    continue;
                }
                let idx = y as u32 * w + x as u32;
                let rank = hash(idx ^ salt);
                if best.len() < keep || rank < best[keep - 1].0 {
                    let at = best.partition_point(|b| b.0 < rank);
                    best.insert(at, (rank, idx, d));
                    best.truncate(keep);
                }
            }
        }
        for (_, idx, d) in best {
            let at = center(idx, w);
            let facing = (at[1] - post[1]).atan2(at[0] - post[0]);
            self.push(Fx {
                kind: BLAST_KIND_DEFENSE_WALL,
                world: at,
                tile: idx,
                born: now,
                delay: delay + WAVE_LIFE * d as f32 / range.max(1) as f32,
                life: RAISE_FLASH,
                size: Size::R(0.6),
                angle: facing,
                code: code(era, 0.4),
                value: 0.4,
                seed: hash(idx),
                aim: None,
            });
        }
    }

    /// Every post with attackers on screen inside its cover, aimed at tiles of the real front.
    fn find_posts(
        &mut self,
        engine: &SowEngine,
        view: Option<([f32; 4], f32)>,
        my_id: u16,
        now: Instant,
    ) {
        self.posts
            .retain(|post| secs(now, post.seen) < POST_LINGER && !self.reduced);
        for post in &mut self.posts {
            post.seen_tiles = 0;
        }
        let Some(([min_x, max_x, min_y, max_y], _)) = view.filter(|_| !self.reduced) else {
            return;
        };
        let map = &engine.state.map;
        let grid = &engine.defense_grid;
        let cap = MAX_POSTS[self.tier()];
        let fronts = || {
            engine
                .attacks
                .iter()
                .filter(|attack| !attack.retreating && attack.target_owner != 0)
        };
        let tiles: usize = fronts().map(|attack| attack.to_conquer.len()).sum();
        let step = (tiles / FRONT_SAMPLES).max(1);
        for attack in fronts() {
            let target = attack.target_owner;
            let local = my_id != 0 && (attack.owner_id == my_id || target == my_id);
            for front in attack.to_conquer.iter().step_by(step) {
                let at = [front.x as f32 + 0.5, front.y as f32 + 0.5];
                let seen =
                    (min_x..=max_x).contains(&at[0]) && (min_y..=max_y).contains(&at[1]);
                // The queue keeps tiles that already fell.
                if !seen || map.owner_id(front.x, front.y) != target {
                    continue;
                }
                let Some(cover) = grid.strongest_post(front.x, front.y, target) else {
                    continue;
                };
                let tile = cover.y * map.width + cover.x;
                let index = match self.posts.iter().position(|post| post.tile == tile) {
                    Some(index) => index,
                    None => {
                        if self.posts.len() >= cap {
                            let other = self.posts.iter().position(|post| !post.local);
                            let Some(other) = other.filter(|_| local) else {
                                continue;
                            };
                            self.posts.swap_remove(other);
                        }
                        let Some(building) =
                            engine.buildings.iter().find(|b| b.tile_idx == tile)
                        else {
                            continue;
                        };
                        let wait = 0.35 * self.rand();
                        self.posts.push(Post {
                            tile,
                            era: 0,
                            world: crate::render::world::overlays::building_world_center(
                                building.kind,
                                tile,
                                map.width,
                            ),
                            half: ruin_footprint(building.kind, cover.active_level),
                            aims: [[0.0; 2]; AIMS],
                            seen_tiles: 0,
                            local,
                            seen: now,
                            next_volley: after(now, wait),
                            fired: None,
                        });
                        self.posts.len() - 1
                    }
                };
                let post = &mut self.posts[index];
                post.era = era_of(cover.active_level);
                post.local |= local;
                post.aims[post.seen_tiles % AIMS] = at;
                post.seen_tiles += 1;
                post.seen = now;
            }
        }
    }

    /// Volleys run on the snapshot clock so each one can be heard.
    fn fire_posts(&mut self, map_w: u32, now: Instant) {
        for i in 0..self.posts.len() {
            let post = self.posts[i];
            if post.seen_tiles == 0 || now < post.next_volley {
                continue;
            }
            let volley = &VOLLEYS[usize::from(post.era)];
            // A strength over 0.25 tells the shader that a post fires, not an attack.
            let code = code(post.era, 0.5);
            let aims = post.seen_tiles.min(AIMS);
            for shot in 0..volley.shots[self.tier()] {
                let aim = post.aims[(self.rand() * aims as f32) as usize % aims];
                let (dx, dy) = (aim[0] - post.world[0], aim[1] - post.world[1]);
                let dist = dx.hypot(dy).max(0.5);
                let (dx, dy) = (dx / dist, dy / dist);
                // It lands among the attackers, just past the tile they are taking.
                let past = 0.4 + 0.9 * self.rand();
                let side = 1.6 * (self.rand() - 0.5);
                let at = [
                    aim[0] + dx * past - dy * side,
                    aim[1] + dy * past + dx * side,
                ];
                let delay = shot as f32 * volley.stagger * (0.7 + 0.6 * self.rand());
                let (flight, lands) = if post.era == FUTURE {
                    (BEAM_SECS, 0.2 * BEAM_SECS)
                } else {
                    let reach = (dist + past - post.half).max(0.5);
                    let secs = (reach / volley.speed).clamp(0.12, 1.5) * (0.9 + 0.2 * self.rand());
                    (secs, secs)
                };
                let mut fire = |kind: f32, world, tile, delay, life, from: Option<f32>| {
                    let seed = self.rand();
                    self.push(Fx {
                        kind,
                        world,
                        tile,
                        born: now,
                        delay,
                        life,
                        size: Size::Weapon,
                        angle: 0.0,
                        code,
                        value: 0.0,
                        seed,
                        aim: from.map(|from| Aim { at, from }),
                    });
                };
                let from = Some(post.half);
                if volley.muzzle > 0.0 {
                    let life = volley.muzzle;
                    fire(BLAST_KIND_ARMS_UNIT, post.world, post.tile, delay, life, from);
                }
                fire(BLAST_KIND_ARMS_SHOT, post.world, post.tile, delay, flight, from);
                let tile = aim[1] as u32 * map_w + aim[0] as u32;
                fire(BLAST_KIND_ARMS_HIT, at, tile, delay + lands, volley.hit, None);
            }
            let gap = volley.cadence[0] + volley.cadence[1] * self.rand();
            self.posts[i].next_volley = after(now, gap);
            self.posts[i].fired = Some(now);
            if post.local
                && self
                    .last_volley_sound
                    .is_none_or(|last| secs(now, last) >= VOLLEY_SOUND_GAP)
            {
                self.last_volley_sound = Some(now);
                self.hear(post.era, DefenseSoundKind::Volley, post.world);
            }
        }
    }

    fn breach(&mut self, c: Clash, tile: u32, w: u32, my_id: u16, now: Instant) {
        let at = center(tile, w);
        let code = code(c.era, c.strength);
        let seed = self.rand();
        self.push(Fx {
            kind: BLAST_KIND_DEFENSE_HIT,
            world: at,
            tile,
            born: now,
            delay: 0.0,
            life: 0.45,
            size: Size::R(0.55),
            angle: c.facing,
            code,
            value: 1.0,
            seed,
            aim: None,
        });
        for _ in 0..SHARDS[self.tier()] {
            let b = self.rand();
            let angle = c.facing + (self.rand() - 0.5) * 2.4;
            let speed = 0.8 + 1.8 * self.rand();
            let seed = self.rand();
            self.push(Fx {
                kind: BLAST_KIND_DEFENSE_SHARD,
                world: at,
                tile,
                born: now,
                delay: 0.0,
                life: 0.3 + 0.6 * b * b,
                size: Size::R(1.0),
                angle,
                code,
                value: speed,
                seed,
                aim: None,
            });
        }
        if c.attacker == my_id || c.target == my_id {
            self.hear(c.era, DefenseSoundKind::Breach, at);
        }
        if c.target == my_id
            && self
                .last_breach_shake
                .is_none_or(|t| secs(now, t) >= BREACH_GAP)
        {
            self.shake = Some((now, 0.5));
            self.last_breach_shake = Some(now);
        }
    }
}

/// Reach of a defense post with its owner's hero and Era multipliers, as `overlays.rs` shows it.
fn post_range(engine: &SowEngine, owner: u16, level: u8) -> i32 {
    let mult = engine.state.player(owner).map_or(1.0, |p| {
        p.leader.tower_range_multiplier() * p.era_bonus.tower_range_multiplier
    });
    tower_range_for_level(level, &engine.state.config, mult)
}

fn city_posts(engine: &SowEngine, owner: u16) -> bool {
    engine
        .state
        .player(owner)
        .is_some_and(|p| p.era_bonus.city_tower_defense)
}

impl BlastScene {
    pub(crate) fn take_defense_sound(&mut self) -> Option<DefenseSound> {
        self.defense.sound.take()
    }

    /// The kick of the post at `tile`: 1 as it fires, 0 once it is over.
    pub(crate) fn post_recoil(&self, tile: u32, now: Instant) -> f32 {
        self.defense
            .posts
            .iter()
            .find(|post| post.tile == tile)
            .and_then(|post| post.fired)
            .map_or(0.0, |fired| {
                (1.0 - secs(now, fired) / RECOIL_SECS).clamp(0.0, 1.0).powi(2)
            })
    }

    /// A post finished, levelled up, or a City became a post: its wall greets its border.
    pub(crate) fn raise_defense(
        &mut self,
        engine: &SowEngine,
        before: &BuildingSnapshot,
        after: &BuildingSnapshot,
        my_id: u16,
        now: Instant,
    ) {
        let post = after.kind == BuildingKind::Tower
            || (after.kind == BuildingKind::City && city_posts(engine, after.owner_id));
        if !post
            || before.owner_id != after.owner_id
            || after.active_level() <= before.active_level()
        {
            return;
        }
        let level = after.active_level();
        let range = post_range(engine, after.owner_id, level);
        if after.owner_id == my_id {
            let w = engine.state.map.width.max(1);
            self.defense.hear(
                era_of(level),
                DefenseSoundKind::Raise,
                center(after.tile_idx, w),
            );
        }
        self.defense.raise(
            engine,
            after.owner_id,
            after.tile_idx,
            level,
            range,
            0.0,
            now,
        );
    }

    /// Per snapshot: Hold the Line waves, clashes at attack fronts inside cover, and breaches.
    pub(crate) fn feed_defense(
        &mut self,
        engine: &SowEngine,
        attacks: &[AttackSnapshot],
        dirty: &[DirtyTile],
        my_id: u16,
        now: Instant,
    ) {
        let view = self.view;
        let fx = &mut self.defense;
        let map = &engine.state.map;
        let w = map.width;
        if w == 0 {
            return;
        }

        // Hold the Line: every City of that owner becomes a post at once.
        for player in engine.state.players.iter().filter(|p| p.alive) {
            let id = player.id;
            let has = player.era_bonus.city_tower_defense;
            let known = fx.city_posts.contains(&id);
            if has && !known {
                fx.city_posts.push(id);
                let mut cities: Vec<(u32, u8)> = engine
                    .buildings
                    .iter()
                    .filter(|b| b.owner_id == id && b.kind == BuildingKind::City)
                    .map(|b| (b.tile_idx, b.active_level()))
                    .filter(|&(_, level)| level > 0)
                    .collect();
                let Some(&(capital, _)) = cities.iter().max_by_key(|c| c.1) else {
                    continue;
                };
                let cap = center(capital, w);
                cities.sort_by(|a, b| {
                    let da = center(a.0, w);
                    let db = center(b.0, w);
                    let da = (da[0] - cap[0]).hypot(da[1] - cap[1]);
                    let db = (db[0] - cap[0]).hypot(db[1] - cap[1]);
                    da.total_cmp(&db)
                });
                for (i, &(tile, level)) in cities.iter().enumerate() {
                    let range = if i < MAX_WAVES {
                        post_range(engine, id, level)
                    } else {
                        0
                    };
                    fx.raise(engine, id, tile, level, range, i as f32 * WAVE_GAP, now);
                    if id == my_id && i == 0 {
                        fx.hear(era_of(level), DefenseSoundKind::Raise, center(tile, w));
                    }
                }
            } else if !has && known {
                fx.city_posts.retain(|&p| p != id);
            }
        }

        // Clashes: attack fronts inside a defender's cover.
        let grid = &engine.defense_grid;
        let seed = engine.state.seed;
        let cfg = &engine.state.config;
        for attack in attacks {
            if attack.retreating
                || attack.target_owner == 0
                || (attack.front_cx == 0.0 && attack.front_cy == 0.0)
            {
                continue;
            }
            let (ax, ay) = (attack.front_cx.floor(), attack.front_cy.floor());
            if ax < 0.0 || ay < 0.0 || ax >= w as f32 || ay >= map.height as f32 {
                continue;
            }
            let (fx_t, fy_t) = (ax as u32, ay as u32);
            let target = attack.target_owner;
            let influence = grid.influence(fx_t, fy_t, w, target, attack.owner_id, seed, cfg);
            if influence.attacker_loss_multiplier <= 1.0 {
                continue;
            }
            let Some(post) = grid.strongest_post(fx_t, fy_t, target) else {
                continue;
            };
            let strength = ((influence.attacker_loss_multiplier - 1.0) / 0.5) as f32;
            let dir = [attack.dir_x, attack.dir_y];
            let dir = if dir[0].hypot(dir[1]) > 1e-3 {
                dir
            } else {
                let p = [post.x as f32 + 0.5, post.y as f32 + 0.5];
                let v = [p[0] - attack.front_cx, p[1] - attack.front_cy];
                let len = v[0].hypot(v[1]).max(1e-3);
                [v[0] / len, v[1] / len]
            };
            let n = [-dir[1], dir[0]];
            // Sample the stretch across the push and snap each sample onto the target's land.
            let mut tiles = [0u32; SEGMENTS];
            let mut count = 0;
            let step = (2 * SPAN) as f32 / (SEGMENTS - 1) as f32;
            for i in 0..SEGMENTS {
                let k = -SPAN as f32 + i as f32 * step;
                let mut p = [attack.front_cx + n[0] * k, attack.front_cy + n[1] * k];
                for _ in 0..4 {
                    let (x, y) = (p[0].floor(), p[1].floor());
                    if x >= 0.0 && y >= 0.0 && x < w as f32 && y < map.height as f32 {
                        let (x, y) = (x as u32, y as u32);
                        if map.owner_id(x, y) == target {
                            let covered = grid
                                .influence(x, y, w, target, attack.owner_id, seed, cfg)
                                .attacker_loss_multiplier
                                > 1.0;
                            if covered {
                                tiles[count] = y * w + x;
                                count += 1;
                            }
                            break;
                        }
                    }
                    p = [p[0] + dir[0], p[1] + dir[1]];
                }
            }
            let third = attack.owner_id != my_id && target != my_id;
            let facing = (-dir[1]).atan2(-dir[0]);
            let slot = fx
                .clashes
                .iter()
                .position(|c| c.attacker == attack.owner_id && c.target == target);
            let slot = match slot {
                Some(i) => i,
                None => {
                    if fx.clashes.len() >= MAX_CLASHES {
                        continue;
                    }
                    fx.clashes.push(Clash {
                        attacker: attack.owner_id,
                        target,
                        era: 0,
                        strength: 0.0,
                        third,
                        facing,
                        segs: [None; SEGMENTS],
                        seen: now,
                    });
                    fx.clashes.len() - 1
                }
            };
            let c = &mut fx.clashes[slot];
            c.era = era_of(post.active_level);
            c.strength = strength.clamp(0.0, 1.0);
            c.third = third;
            c.facing = facing;
            c.seen = now;
            // A wall already standing on a tile keeps its age; new tiles rise.
            let previous = c.segs;
            c.segs = [None; SEGMENTS];
            for (i, &tile) in tiles[..count].iter().enumerate() {
                let born = previous
                    .iter()
                    .flatten()
                    .find(|s| s.tile == tile)
                    .map_or(now, |s| s.born);
                c.segs[i] = Some(Segment {
                    tile,
                    world: center(tile, w),
                    born,
                });
            }
        }

        // Breaches: a covered tile the attacker just took from the defender near the wall.
        let mask = sow_core::map::GameMap::PLAYER_ID_MASK;
        let mut breaks = [0u8; MAX_CLASHES];
        for tile in dirty {
            let owner = tile.new_owner & mask;
            let Some(i) = fx.clashes.iter().position(|c| c.attacker == owner) else {
                continue;
            };
            if breaks[i] >= 3 {
                continue;
            }
            let c = fx.clashes[i];
            let at = center(tile.index, w);
            let near = c
                .segs
                .iter()
                .flatten()
                .any(|s| (s.world[0] - at[0]).hypot(s.world[1] - at[1]) < 3.0);
            let (x, y) = (tile.index % w, tile.index / w);
            if near
                && grid
                    .influence(x, y, w, c.target, owner, seed, cfg)
                    .attacker_loss_multiplier
                    > 1.0
            {
                breaks[i] += 1;
                fx.breach(c, tile.index, w, my_id, now);
            }
        }
        fx.find_posts(engine, view, my_id, now);
        fx.fire_posts(w, now);
        let walls: Vec<[f32; 2]> = self.defense.walls().collect();
        self.attack.set_walls(walls);
    }
}

impl DefenseFx {
    pub(super) fn pack(
        &mut self,
        p: &BlastPackParams<'_>,
        push: &mut impl FnMut(bool, BlastInstanceGpu),
    ) {
        let now = p.now;
        self.quality = Some(p.graphics_quality);
        self.clashes.retain(|c| c.alive(now));
        if p.reduced_motion {
            self.fx.retain(|f| f.kind == BLAST_KIND_DEFENSE_MARK);
        }
        self.fx.retain(|f| secs(now, f.born) < f.delay + f.life);
        self.reduced = p.reduced_motion;

        let zoom = p.camera_zoom.max(0.0001);
        let r = (4.0 * zoom).clamp(26.0, 64.0) / zoom;
        let css = (crate::web_canvas::device_pixel_ratio() as f32).max(0.01);
        let weapon = (3.4 * zoom).clamp(22.0 * css, 56.0 * css) / zoom;
        let shown = |tile: u32, world: [f32; 2], extent: f32| {
            if p.fog_of_war && !p.fog_visible.contains(tile) {
                return false;
            }
            let [x, y] = p.world_to_screen(world);
            let m = extent * zoom;
            x > -m && x < p.screen_w + m && y > -m && y < p.screen_h + m
        };
        let reduced = if p.reduced_motion { -1.0 } else { 1.0 };

        for c in &self.clashes {
            let fade = c.opacity(now) * if c.third { 0.5 } else { 1.0 };
            let base = if p.reduced_motion {
                0.6
            } else {
                0.35 + 0.65 * c.strength
            };
            for s in c.segs.iter().flatten() {
                if !shown(s.tile, s.world, r) {
                    continue;
                }
                let age = secs(now, s.born);
                let fade_in = if p.reduced_motion {
                    1.0
                } else {
                    (age / WALL_IN).min(1.0)
                };
                push(
                    true,
                    BlastInstanceGpu {
                        world_pos: s.world,
                        bound_radius: r * 0.6,
                        inner_radius: c.facing,
                        outer_radius: code(c.era, c.strength),
                        age_secs: age,
                        expand_dur: reduced,
                        lifetime_secs: base * fade * fade_in,
                        kind: BLAST_KIND_DEFENSE_WALL,
                        seed: hash(s.tile),
                        lift: 0.0,
                    },
                );
            }
        }
        for f in &self.fx {
            let age = secs(now, f.born) - f.delay;
            if age < 0.0 {
                continue;
            }
            let bound = match f.size {
                Size::Weapon => weapon,
                Size::R(k) => r * k,
                Size::World(world) => world,
            };
            let mut world = f.world;
            let mut angle = f.angle;
            let mut value = f.value;
            let mut extent = bound.max(r);
            if let Some(aim) = f.aim {
                // The weapon leaves the edge of the building. The air pass draws in screen
                // space, so angle and distance come from where the board puts both ends.
                let (dx, dy) = (aim.at[0] - world[0], aim.at[1] - world[1]);
                let dist = dx.hypot(dy).max(0.001);
                let from = aim.from.max(10.0 * css / zoom).min(0.6 * dist) / dist;
                world = [world[0] + dx * from, world[1] + dy * from];
                let (a, b) = (p.world_to_screen(world), p.world_to_screen(aim.at));
                let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
                let px = dx.hypot(dy);
                if px < MIN_SHOT_PX * css {
                    continue;
                }
                angle = dy.atan2(dx);
                extent += px / zoom;
                if f.kind == BLAST_KIND_ARMS_SHOT {
                    // The shader runs the shot this many of its own radii.
                    value = px / (zoom * bound);
                }
            }
            if !shown(f.tile, world, extent) {
                continue;
            }
            if f.kind == BLAST_KIND_DEFENSE_WALL {
                // A raise flash fades in and out over its life.
                value *= (age / f.life * std::f32::consts::PI).sin();
            }
            push(
                f.kind != BLAST_KIND_DEFENSE_WAVE,
                BlastInstanceGpu {
                    world_pos: world,
                    bound_radius: bound,
                    inner_radius: angle,
                    outer_radius: f.code,
                    age_secs: age,
                    expand_dur: if f.kind == BLAST_KIND_DEFENSE_WALL
                        || f.kind == BLAST_KIND_DEFENSE_MARK
                    {
                        reduced
                    } else {
                        f.life
                    },
                    lifetime_secs: value,
                    kind: f.kind,
                    seed: f.seed,
                    lift: 0.0,
                },
            );
        }
    }
}
