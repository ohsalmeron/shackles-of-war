//! A building changing hands: its new owner's flag goes up behind it while a ring of the same
//! colour runs out over the plot. Score: docs/capture-vfx.md.
use super::{BlastInstanceGpu, BlastPackParams, BlastScene, Instant, pack_rgb_f32, ruin_footprint};
use sow_core::game::BuildingKind;
use sow_render::{BLAST_KIND_CAPTURE_FLAG, BLAST_KIND_CAPTURE_GROUND};
use std::collections::VecDeque;

/// Flags up at once; a whole country changing hands keeps the newest on screen.
const MAX_LIVE: usize = 24;
const RING_SECS: f32 = 0.85;
const FLAG_SECS: f32 = 1.9;
const CITY_FLAG_SECS: f32 = 2.5;
const LIGHT_SECS: f32 = 1.5;
/// Flag radius in CSS pixels, however far or close the camera is.
const FLAG_PX: [f32; 2] = [17.0, 80.0];

struct Capture {
    city: bool,
    /// Half the drawn building, in tiles.
    half: f32,
    tile: u32,
    world: [f32; 2],
    color: f32,
    start: Instant,
    seed: f32,
}

impl Capture {
    fn flag_secs(&self) -> f32 {
        if self.city { CITY_FLAG_SECS } else { FLAG_SECS }
    }
}

#[derive(Default)]
pub(super) struct CaptureFx {
    live: VecDeque<Capture>,
}

impl BlastScene {
    /// `world` is the middle of the building and `color` its new owner's.
    pub(crate) fn raise_flag(
        &mut self,
        kind: BuildingKind,
        level: u8,
        tile: u32,
        world: [f32; 2],
        color: [f32; 3],
        now: Instant,
    ) {
        let seed = self.alloc_seed();
        if !Self::make_room(&mut self.capture.live, MAX_LIVE, self.view, world) {
            return;
        }
        self.capture.live.push_back(Capture {
            city: kind == BuildingKind::City,
            half: ruin_footprint(kind, level),
            tile,
            world,
            color: pack_rgb_f32(color),
            start: now,
            seed,
        });
    }
}

impl CaptureFx {
    pub(super) fn active(&self) -> bool {
        !self.live.is_empty()
    }

    pub(super) fn pack(
        &mut self,
        p: &BlastPackParams<'_>,
        push: &mut impl FnMut(bool, BlastInstanceGpu),
    ) {
        let age = |c: &Capture| p.now.saturating_duration_since(c.start).as_secs_f32();
        self.live.retain(|c| age(c) < c.flag_secs());
        let zoom = p.camera_zoom.max(0.0001);
        let css = (crate::web_canvas::device_pixel_ratio() as f32).max(0.01);
        for c in &self.live {
            if p.fog_of_war && !p.fog_visible.contains(c.tile) {
                continue;
            }
            let grand = if c.city { 1.25 } else { 1.0 };
            let radius =
                (c.half * zoom * 1.3).clamp(FLAG_PX[0] * css, FLAG_PX[1] * css) * grand;
            let [x, y] = p.world_to_screen(c.world);
            // The light of a City reaches three radii above its middle.
            let reach = 3.0 * radius;
            if x < -reach || x > p.screen_w + reach || y < -reach || y > p.screen_h + reach {
                continue;
            }
            let age = age(c);
            let flag = BlastInstanceGpu {
                world_pos: c.world,
                bound_radius: radius / zoom,
                inner_radius: c.color,
                outer_radius: f32::from(c.city),
                age_secs: age,
                expand_dur: if p.reduced_motion {
                    -c.flag_secs()
                } else {
                    c.flag_secs()
                },
                lifetime_secs: 1.0,
                kind: BLAST_KIND_CAPTURE_FLAG,
                seed: c.seed,
                lift: 0.0,
            };
            if !p.reduced_motion {
                if age < RING_SECS {
                    push(
                        false,
                        BlastInstanceGpu {
                            kind: BLAST_KIND_CAPTURE_GROUND,
                            bound_radius: flag.bound_radius * 1.7,
                            expand_dur: RING_SECS,
                            ..flag
                        },
                    );
                }
                if c.city && age < LIGHT_SECS {
                    push(
                        true,
                        BlastInstanceGpu {
                            outer_radius: 2.0,
                            ..flag
                        },
                    );
                }
            }
            push(true, flag);
        }
    }
}
