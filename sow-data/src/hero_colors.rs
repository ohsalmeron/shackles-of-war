//! Territory colors a player can wear with each hero. Color 0 is the hero's own; the rest are
//! derived from it and are earned by playing that hero or, when they have a price, with gems.
use crate::leaders::Leader;
use crate::profile::LeaderCareerStats;
use std::collections::{BTreeMap, BTreeSet};

pub const HERO_COLOR_COUNT: usize = 5;
/// Prestige color: earned only, never sold, and the only one that glows.
pub const MASTER_COLOR: u8 = 4;

/// Finished matches with the hero that unlock each color. They match the hero's mastery
/// achievements, so both arrive together.
const MATCHES: [u32; HERO_COLOR_COUNT] = [0, 3, 10, 25, 100];
/// Gems that unlock each color early; 0 is not for sale.
const GEMS: [u64; HERO_COLOR_COUNT] = [0, 0, 40, 80, 0];

/// Hue turn, saturation and lightness of each derived color.
const TONES: [(i32, f32, f32); HERO_COLOR_COUNT - 1] = [
    (72, 0.68, 0.56),
    (216, 0.74, 0.44),
    (144, 0.60, 0.38),
    (288, 0.90, 0.54),
];

/// Colors the map already gives a meaning: ocean, shore, inland water, tribes, white and black.
const RESERVED: [[i32; 3]; 6] = [
    [71, 133, 181],
    [126, 170, 203],
    [52, 160, 196],
    [209, 205, 199],
    [255, 255, 255],
    [10, 10, 12],
];
const RESERVED_GAP: i32 = 110;
/// Below this distance two territories are hard to tell apart.
const CLASH_GAP: i32 = 90;

pub fn matches_required(index: u8) -> Option<u32> {
    MATCHES.get(usize::from(index)).copied()
}

/// Gem price, or `None` when the color is not sold.
pub fn price_gems(index: u8) -> Option<u64> {
    GEMS.get(usize::from(index)).copied().filter(|gems| *gems > 0)
}

/// How a bought color is saved in the profile.
pub fn color_key(leader: Leader, index: u8) -> String {
    format!("{}:{index}", leader.id())
}

pub fn owns_color(
    leader: Leader,
    index: u8,
    finished_matches: u32,
    purchased: &BTreeSet<String>,
) -> bool {
    matches_required(index).is_some_and(|needed| finished_matches >= needed)
        || purchased.contains(&color_key(leader, index))
}

/// Matches with this hero that count toward its colors.
pub fn finished_matches(stats: &BTreeMap<String, LeaderCareerStats>, leader: Leader) -> u32 {
    stats
        .get(leader.name())
        .or_else(|| stats.get(leader.id()))
        .map_or(0, LeaderCareerStats::finished)
}

/// Step toward the hero's next color made by the match that brought the count to `after`.
/// It shares the id of the mastery achievement at the same count.
pub fn match_advance(leader: Leader, after: u32) -> Option<crate::profile::GoalAdvance> {
    let next = MATCHES.iter().position(|needed| *needed >= after.max(1))?;
    Some(crate::profile::GoalAdvance {
        chain_id: format!("hero_color:{}", leader.id()),
        achievement_id: format!("{}_mastery_{}", leader.id(), MATCHES[next]),
        progress_before: u64::from(after.saturating_sub(1)),
        progress_after: u64::from(after),
        previous_target: u64::from(MATCHES[next - 1]),
        target: u64::from(MATCHES[next]),
    })
}

/// The color the player wears with this hero, or 0 when the saved one is not theirs.
pub fn selected_color(
    leader: Leader,
    selected: &BTreeMap<String, u8>,
    stats: &BTreeMap<String, LeaderCareerStats>,
    purchased: &BTreeSet<String>,
) -> u8 {
    selected
        .get(leader.id())
        .copied()
        .filter(|index| owns_color(leader, *index, finished_matches(stats, leader), purchased))
        .unwrap_or(0)
}

pub fn color_rgb(leader: Leader, index: u8) -> [f32; 3] {
    match palette(leader).get(usize::from(index)) {
        Some(color) if index > 0 => unit(*color),
        _ => leader.filler_rgb(),
    }
}

/// True for a land painted in its hero's prestige color.
pub fn is_master_color(leader: Leader, rgb: [f32; 3]) -> bool {
    bytes(rgb) == palette(leader)[usize::from(MASTER_COLOR)]
}

/// The hero's five colors as `#rrggbb`.
pub fn palette_hex(leader: Leader) -> [String; HERO_COLOR_COUNT] {
    palette(leader).map(|[r, g, b]| format!("#{r:02x}{g:02x}{b:02x}"))
}

/// Final colors of a match, in roster order. A chosen color stays; the hero colors that would be
/// confused with it move to a nearby tone, and so does the second of two equal choices.
pub fn resolve_match_colors(roster: &[(Leader, u8)]) -> Vec<[f32; 3]> {
    let mut colors: Vec<[f32; 3]> = roster
        .iter()
        .map(|(leader, index)| color_rgb(*leader, *index))
        .collect();
    let mut taken: Vec<([i32; 3], bool)> = Vec::with_capacity(roster.len());
    for chosen in [true, false] {
        for (slot, (_, index)) in roster.iter().enumerate() {
            if (*index > 0) != chosen {
                continue;
            }
            let own = bytes(colors[slot]);
            // Two different heroes may have similar colors of their own; only a choice claims room.
            let clashes = taken.iter().any(|(other, claimed)| {
                let gap = distance(*other, own);
                gap == 0 || (*claimed && gap < CLASH_GAP)
            });
            let color = if clashes {
                nearby_tone(own, &taken).unwrap_or(own)
            } else {
                own
            };
            if color != own {
                colors[slot] = unit(color);
            }
            taken.push((color, chosen));
        }
    }
    colors
}

fn nearby_tone(color: [i32; 3], taken: &[([i32; 3], bool)]) -> Option<[i32; 3]> {
    let (hue, saturation, lightness) = to_hsl(color);
    let saturation = saturation.max(0.45);
    (1..=8)
        .flat_map(|step| [step * 18, -step * 18])
        .flat_map(|turn| [0.0, 0.14, -0.14].map(|shade| (turn, shade)))
        .map(|(turn, shade)| {
            from_hsl(hue + turn, saturation, (lightness + shade).clamp(0.3, 0.68))
        })
        .find(|tone| {
            is_readable(*tone) && taken.iter().all(|(other, _)| distance(*other, *tone) >= CLASH_GAP)
        })
}

fn palette(leader: Leader) -> [[i32; 3]; HERO_COLOR_COUNT] {
    let own = bytes(leader.filler_rgb());
    let (hue, _, _) = to_hsl(own);
    let mut colors = [own; HERO_COLOR_COUNT];
    for (slot, (turn, saturation, lightness)) in TONES.into_iter().enumerate() {
        let (earlier, rest) = colors.split_at_mut(slot + 1);
        // Turn a little further, to either side, until the color stands apart.
        let color = (0..30)
            .flat_map(|step| [step * 6, -step * 6])
            .map(|nudge| from_hsl(hue + turn + nudge, saturation, lightness))
            .find(|color| {
                is_readable(*color)
                    && earlier
                        .iter()
                        .all(|other| distance(*other, *color) >= CLASH_GAP)
            });
        rest[0] = color.unwrap_or_else(|| from_hsl(hue + turn, saturation, lightness));
    }
    colors
}

fn is_readable(color: [i32; 3]) -> bool {
    RESERVED
        .iter()
        .all(|reserved| distance(*reserved, color) >= RESERVED_GAP)
}

/// Eye-weighted RGB distance ("redmean"), in whole numbers so every device agrees.
fn distance(a: [i32; 3], b: [i32; 3]) -> i32 {
    let red = (a[0] + b[0]) / 2;
    let [dr, dg, db] = [a[0] - b[0], a[1] - b[1], a[2] - b[2]];
    let square =
        (((512 + red) * dr * dr) >> 8) + 4 * dg * dg + (((767 - red) * db * db) >> 8);
    square.isqrt()
}

fn bytes(rgb: [f32; 3]) -> [i32; 3] {
    rgb.map(|channel| (channel * 255.0).round().clamp(0.0, 255.0) as i32)
}

fn unit(color: [i32; 3]) -> [f32; 3] {
    color.map(|channel| channel as f32 / 255.0)
}

/// Hue in degrees, saturation and lightness.
fn to_hsl(color: [i32; 3]) -> (i32, f32, f32) {
    let [r, g, b] = color;
    let (high, low) = (r.max(g).max(b), r.min(g).min(b));
    let spread = high - low;
    let lightness = (high + low) as f32 / 510.0;
    if spread == 0 {
        return (0, 0.0, lightness);
    }
    let hue = if high == r {
        60 * (g - b) / spread
    } else if high == g {
        120 + 60 * (b - r) / spread
    } else {
        240 + 60 * (r - g) / spread
    };
    let saturation = spread as f32 / 255.0 / (1.0 - (2.0 * lightness - 1.0).abs());
    (hue.rem_euclid(360), saturation.min(1.0), lightness)
}

fn from_hsl(hue: i32, saturation: f32, lightness: f32) -> [i32; 3] {
    let hue = hue.rem_euclid(360);
    let chroma = (1.0 - (2.0 * lightness - 1.0).abs()) * saturation;
    let middle = chroma * (1.0 - ((hue % 120) as f32 / 60.0 - 1.0).abs());
    let [r, g, b] = match hue / 60 {
        0 => [chroma, middle, 0.0],
        1 => [middle, chroma, 0.0],
        2 => [0.0, chroma, middle],
        3 => [0.0, middle, chroma],
        4 => [middle, 0.0, chroma],
        _ => [chroma, 0.0, middle],
    };
    let base = lightness - chroma / 2.0;
    bytes([r + base, g + base, b + base])
}
