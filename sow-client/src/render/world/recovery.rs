//! The local player's captured buildings on their way back to full output
//! (docs/building-yield.md): what the map paints on them. Only their own; rivals' are skipped.

use std::collections::HashMap;

use sow_core::building::{CityAnchor, owning_city_for_coord};
use sow_core::engine::SowEngine;
use sow_core::game::BuildingKind;
use web_time::Instant;

use crate::render::motion::{
    BUILDING_CAPTURED_SECS, BUILDING_RESTORED_SECS, BuildingCaptureMotion,
    building_captured_motion, building_restored_motion,
};

/// A capture older than this when first seen (a reload, a catch-up) skips its entrance.
const FRESH_TICKS: u64 = 10;

struct Entry {
    since_tick: u64,
    /// Seconds until full output.
    seconds: u32,
    /// The City whose district it is in; that City's icon wears the clock from afar.
    city: Option<u64>,
    entered: Option<Instant>,
    /// Back to full output: when, and whether its own upgrade got it there.
    left: Option<(Instant, bool)>,
    seen_tick: u64,
}

#[derive(Default)]
pub(crate) struct CapturedRecovery {
    tick: Option<u64>,
    owner: u16,
    entries: HashMap<u64, Entry>,
    /// The longest wait among the buildings each City covers.
    city_seconds: HashMap<u64, u32>,
}

/// How to paint one recovering building this frame.
pub(super) struct RecoveryPaint {
    pub motion: BuildingCaptureMotion,
    /// Seconds since it recovered by waiting; an upgrade has its own celebration.
    pub restored: Option<f32>,
}

fn has_output(kind: BuildingKind) -> bool {
    !matches!(
        kind,
        BuildingKind::Tower | BuildingKind::SAM | BuildingKind::MissileSilo
    )
}

impl CapturedRecovery {
    /// Follow the engine once per tick; free while the player has no recent captures.
    pub(super) fn sync(&mut self, engine: Option<&SowEngine>, my_id: u16, now: Instant) {
        let Some(engine) = engine.filter(|_| my_id != 0) else {
            *self = Self::default();
            return;
        };
        let tick = engine.state.tick;
        if self.owner != my_id {
            self.entries.clear();
            self.owner = my_id;
        } else if self.tick == Some(tick) {
            return;
        }
        self.tick = Some(tick);
        let mine = |id: u64| {
            engine
                .buildings
                .binary_search_by_key(&id, |building| building.id)
                .ok()
                .map(|index| &engine.buildings[index])
                .filter(|building| building.owner_id == my_id && has_output(building.kind))
        };
        for (&id, captured) in &engine.captured_buildings {
            if captured.seconds_left(tick) == 0 || mine(id).is_none() {
                continue;
            }
            let fresh = || Entry {
                since_tick: captured.since_tick,
                seconds: 0,
                city: None,
                entered: (tick.saturating_sub(captured.since_tick) <= FRESH_TICKS).then_some(now),
                left: None,
                seen_tick: tick,
            };
            let entry = self.entries.entry(id).or_insert_with(fresh);
            if entry.since_tick != captured.since_tick {
                *entry = fresh();
            }
            entry.seconds = captured.seconds_left(tick);
            entry.seen_tick = tick;
        }
        self.entries.retain(|&id, entry| {
            if entry.seen_tick == tick {
                return true;
            }
            // Lost or destroyed: nothing of ours left to paint.
            if mine(id).is_none() {
                return false;
            }
            let (left, _) = *entry
                .left
                .get_or_insert_with(|| (now, !engine.captured_buildings.contains_key(&id)));
            now.saturating_duration_since(left).as_secs_f32() < BUILDING_RESTORED_SECS
        });

        self.city_seconds.clear();
        if self.entries.is_empty() {
            return;
        }
        let width = engine.state.map.width.max(1);
        let cities: Vec<CityAnchor> = engine
            .buildings
            .iter()
            .filter(|building| building.owner_id == my_id)
            .filter_map(|building| CityAnchor::from_building(building, width))
            .collect();
        for (&id, entry) in &mut self.entries {
            entry.city = mine(id)
                .filter(|building| building.kind != BuildingKind::City)
                .and_then(|building| {
                    owning_city_for_coord(
                        my_id,
                        building.tile_idx % width,
                        building.tile_idx / width,
                        &cities,
                        &engine.state.config,
                    )
                })
                .map(|city| city.id);
            if let Some(city) = entry.city.filter(|_| entry.left.is_none()) {
                let longest = self.city_seconds.entry(city).or_default();
                *longest = (*longest).max(entry.seconds);
            }
        }
    }

    #[inline]
    pub(super) fn paint(
        &self,
        id: u64,
        now: Instant,
        reduced_motion: bool,
    ) -> Option<RecoveryPaint> {
        if self.entries.is_empty() {
            return None;
        }
        let entry = self.entries.get(&id)?;
        let age = |since: Instant| now.saturating_duration_since(since).as_secs_f32();
        if let Some((left, upgraded)) = entry.left {
            let elapsed = age(left);
            if reduced_motion || elapsed >= BUILDING_RESTORED_SECS {
                return None;
            }
            return Some(RecoveryPaint {
                motion: building_restored_motion(elapsed, upgraded),
                restored: (!upgraded).then_some(elapsed),
            });
        }
        let motion = match entry.entered.map(age) {
            Some(elapsed) if !reduced_motion && elapsed < BUILDING_CAPTURED_SECS => {
                building_captured_motion(elapsed)
            }
            _ => BuildingCaptureMotion::REST,
        };
        Some(RecoveryPaint {
            motion,
            restored: None,
        })
    }

    /// The clock a building wears, as its size (1 at rest) and the seconds left. `from_afar`,
    /// where buildings are icons, a City wears the only clock for everything it covers.
    pub(super) fn clock(
        &self,
        id: u64,
        painted: Option<&RecoveryPaint>,
        from_afar: bool,
    ) -> Option<(f32, u32)> {
        if self.entries.is_empty() {
            return None;
        }
        let own = painted
            .zip(self.entries.get(&id))
            .filter(|(_, entry)| !from_afar || entry.city.is_none())
            .map(|(paint, entry)| (paint.motion.clock, entry.seconds));
        let district = from_afar
            .then(|| self.city_seconds.get(&id))
            .flatten()
            .map(|&seconds| (1.0, seconds));
        match (own, district) {
            (Some(own), Some(district)) => Some((1.0, own.1.max(district.1))),
            (own, district) => own.or(district),
        }
        .filter(|(size, _)| *size > 0.01)
    }
}
