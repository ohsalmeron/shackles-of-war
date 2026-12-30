//! Client-only streak copy. Pools share a draw history across opponents and idle resets.
use super::state::StreakCategory;
use web_time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Pool {
    Capture,
    Takeover,
    Empire,
    Farms,
    Ports,
    Upgrade,
    Industry,
    Megaproject,
    Landing,
    Invasion,
    Armada,
    Sink,
    Fleet,
    Admiral,
    Nuclear,
    Fallout,
    Legend,
    Flurry,
    Onslaught,
    Overkill,
    Defense,
    Rebuff,
    Heavy,
    Unbroken,
}

impl Pool {
    /// Two to sixteen lines each: `Rotation` deals them from a `u16` bag without repeats.
    fn lines(self) -> &'static [&'static str] {
        match self {
            Self::Capture => &[
                "FINDERS KEEPERS!",
                "NEW MANAGEMENT!",
                "MINE NOW!",
                "YOINK!",
                "CHANGED THE LOCKS!",
                "RENT'S DUE!",
                "SOLD!",
                "FREE REAL ESTATE!",
                "THANKS FOR BUILDING IT!",
                "UNDER NEW OWNERSHIP!",
                "DIBS!",
            ],
            Self::Takeover => &[
                "HOSTILE TAKEOVER!",
                "SHOPPING SPREE!",
                "EVICTION NOTICE!",
                "LAND GRAB!",
                "ALL THIS WAS YOURS?",
                "I'LL TAKE THE LOT!",
                "EVERYTHING MUST GO!",
                "MOVING DAY!",
                "WE OWN THE STREET!",
            ],
            Self::Empire => &[
                "EMPIRE BREAKER!",
                "EMPIRE FOR SALE!",
                "CROWN REPOSSESSED!",
                "WHAT BORDER?!",
                "REPRINT THE MAP!",
                "ALL YOUR BASE!",
                "WHOLESALE CONQUEST!",
                "HISTORY BOOKS UPDATED!",
            ],
            Self::Farms => &[
                "CROP ROTATION!",
                "FARM TO TABLE!",
                "GRAIN RAID!",
                "HOSTILE HARVEST!",
                "FRESHLY PICKED!",
            ],
            Self::Ports => &[
                "PIER PRESSURE!",
                "DOCKS AND ALL!",
                "CUSTOMS SEIZED!",
                "PORT AUTHORITY!",
            ],
            Self::Upgrade => &[
                "BUILDING SPREE!",
                "NIGHT SHIFT!",
                "HAMMER TIME!",
                "PERMITS APPROVED!",
                "GLOW UP!",
                "ONE MORE FLOOR!",
                "HARD HATS ON!",
                "NEW AND IMPROVED!",
                "WET CEMENT!",
                "NOW WITH STAIRS!",
            ],
            Self::Industry => &[
                "MASTER BUILDER!",
                "INDUSTRIAL TYCOON!",
                "AHEAD OF SCHEDULE!",
                "UNDER BUDGET?!",
                "DOUBLE SHIFT!",
                "MORE BRICKS!",
                "BRIBE THE INSPECTOR!",
                "ZONING? WHAT ZONING?",
                "PAYDAY FOR THE GUILD!",
            ],
            Self::Megaproject => &[
                "MEGAPROJECT!",
                "SKYSCRAPER FEVER!",
                "WHAT BUDGET?!",
                "VISIBLE FROM ORBIT!",
                "TAXES WELL SPENT!",
                "WE RAN OUT OF SKY!",
                "ANOTHER WONDER?!",
                "ARCHITECT GONE WILD!",
                "PARDON THE DUST!",
                "THE QUARRY'S EMPTY!",
            ],
            Self::Landing => &[
                "LAND HO!",
                "KNOCK KNOCK!",
                "SURPRISE!",
                "BEACHHEAD!",
                "SPECIAL DELIVERY!",
                "WE BROUGHT FRIENDS!",
                "UNINVITED GUESTS!",
                "NO PASSPORTS!",
                "WET BOOTS!",
                "WHO PACKED THE HORSE?",
            ],
            Self::Invasion => &[
                "INVASION FORCE!",
                "BEACH PARTY!",
                "STORM THE BEACH!",
                "SURF'S UP!",
                "MORE ON THE WAY!",
                "HIGH TIDE!",
                "THERE GOES THE BEACH!",
                "ROOM ON THE BEACH?",
            ],
            Self::Armada => &[
                "ARMADA!",
                "THE SEA IS YOURS!",
                "WE NEED A BIGGER BEACH!",
                "WHO NEEDS ROADS?!",
                "SO MANY BOATS!",
                "OUT OF DOCK SPACE!",
                "COASTLINE CONQUEROR!",
                "ALL HANDS ASHORE!",
            ],
            Self::Sink => &[
                "FISH FOOD!",
                "GLUB GLUB!",
                "MAN OVERBOARD!",
                "UNSINKABLE, HUH?",
                "ABANDON SHIP!",
                "DOWN SHE GOES!",
                "MIND THE LEAK!",
                "NOW A SUBMARINE!",
                "FREE REEF!",
            ],
            Self::Fleet => &[
                "FLEET WRECKER!",
                "BOTTOMS UP!",
                "SUNK COSTS!",
                "DAVY JONES SAYS HI!",
                "SEND A LIFEGUARD!",
                "FULL OF HOLES!",
                "DEEP SIX!",
                "WATERY GRAVE!",
            ],
            Self::Admiral => &[
                "RELEASE THE KRAKEN!",
                "LORD OF THE SEAS!",
                "FLEET? WHAT FLEET?",
                "GRAVEYARD OF SHIPS!",
                "NEW DIVING SPOT!",
                "TERROR OF THE SEAS!",
            ],
            Self::Nuclear => &[
                "NUCLEAR STRIKE!",
                "DIPLOMACY FAILED!",
                "SECOND SUN!",
                "DUCK AND COVER!",
                "BRING SUNSCREEN!",
                "CHECK THE WIND!",
                "HOT ZONE!",
            ],
            Self::Fallout => &[
                "ARMAGEDDON!",
                "GEIGER GOES BRRR!",
                "THE SKY IS ON FIRE!",
                "SAND TO GLASS!",
                "TO THE BUNKERS!",
                "DAYLIGHT AT MIDNIGHT!",
                "SUNRISE AGAIN?!",
                "LONG WINTER!",
            ],
            Self::Legend => &[
                "UNTOUCHABLE!",
                "INVINCIBLE!",
                "MERCILESS!",
                "INCONCEIVABLE!",
                "RELENTLESS!",
                "RUTHLESS!",
            ],
            Self::Flurry => &[
                "FLURRY!",
                "BARRAGE!",
                "STAMPEDE!",
                "SEND IT!",
                "PRESS ON!",
                "CHARGE!",
                "COMING THROUGH!",
            ],
            Self::Onslaught => &[
                "ONSLAUGHT!",
                "NO BRAKES!",
                "FULL SEND!",
                "KNOCK HARDER!",
                "EVERYBODY IN!",
                "THEY NEVER SAW IT COMING!",
                "WHO LEFT THE GATE OPEN?",
            ],
            Self::Overkill => &[
                "OVERKILL!",
                "IS THIS EVEN LEGAL?!",
                "SOMEBODY CALL THE UN!",
                "LEAVE SOME FOR US!",
                "THE MAP IS SCARED!",
                "SEND EVEN MORE!",
            ],
            Self::Defense => &[
                "HOLD THE LINE!",
                "BRICK WALL!",
                "NOT ONE STEP BACK!",
                "DIG IN!",
                "SHIELDS UP!",
                "LOCK SHIELDS!",
            ],
            Self::Rebuff => &[
                "NICE TRY, BUDDY!",
                "WRONG HOUSE, PAL!",
                "TRY AGAIN NEXT CENTURY!",
                "NOT TODAY!",
                "GET OFF MY LAWN!",
                "NOBODY'S HOME!",
            ],
            Self::Heavy => &[
                "BRACE FOR IMPACT!",
                "HOLD EVERYTHING!",
                "LAST STAND!",
                "TO THE LAST!",
                "CLOSE RANKS!",
                "NO WAY THROUGH!",
            ],
            Self::Unbroken => &[
                "STILL STANDING!",
                "I DIDN'T HEAR NO BELL!",
                "THEY SENT THE WHOLE MAP!",
                "IS THAT ALL?!",
                "THIS IS FINE!",
                "WALL OF LEGENDS!",
            ],
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Bag {
    unused: u16,
    last: u16,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Rotation {
    bags: [Bag; Pool::Unbroken as usize + 1],
    pub seed: u64,
}

impl Rotation {
    // Draw without replacement. Leave the previous draw eligible later in the next bag.
    pub fn draw(&mut self, pool: Pool) -> &'static str {
        let lines = pool.lines();
        let bag = &mut self.bags[pool as usize];
        if bag.unused == 0 {
            bag.unused = ((1u32 << lines.len()) - 1) as u16;
        }
        let mut choices = bag.unused & !bag.last;
        // Local to presentation. Never advance simulation RNG for a label.
        self.seed = self
            .seed
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        let skip = ((self.seed >> 32) * u64::from(choices.count_ones())) >> 32;
        for _ in 0..skip {
            choices &= choices - 1;
        }
        let index = choices.trailing_zeros();
        bag.last = 1 << index;
        bag.unused &= !bag.last;
        lines[index as usize]
    }
}

/// Both clocks run on game time (`CombatStreakTracker::clock`).
struct Ladder {
    /// The streak ends after this long without another one.
    idle_secs: u64,
    /// It also ends this long after the player's last order for it, so nothing the Council, a
    /// patrol or a forgotten attack does alone ever builds a streak.
    order_secs: u64,
    milestones: &'static [(u32, Pool)],
    repeat: Option<u32>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Milestone {
    pub pool: Pool,
    pub step: u8,
    pub count: u32,
}

impl StreakCategory {
    fn ladder(self) -> Option<Ladder> {
        use Pool::*;
        Some(match self {
            Self::BuildingCapture => Ladder {
                idle_secs: 15,
                order_secs: 45,
                milestones: &[
                    (3, Capture),
                    (6, Takeover),
                    (10, Empire),
                    (15, Empire),
                    (25, Empire),
                ],
                repeat: Some(15),
            },
            Self::BuildingUpgrade => Ladder {
                // Each order is one, so both clocks are the same.
                idle_secs: 12,
                order_secs: 12,
                milestones: &[
                    (4, Upgrade),
                    (8, Upgrade),
                    (15, Industry),
                    (30, Megaproject),
                    (60, Megaproject),
                ],
                repeat: Some(60),
            },
            Self::TransportLanding => Ladder {
                idle_secs: 15,
                // Boats can take a while to cross.
                order_secs: 150,
                milestones: &[
                    (2, Landing),
                    (3, Invasion),
                    (5, Invasion),
                    (8, Armada),
                    (12, Armada),
                ],
                repeat: Some(6),
            },
            Self::NavalSink => Ladder {
                idle_secs: 12,
                order_secs: 45,
                milestones: &[
                    (2, Sink),
                    (4, Fleet),
                    (7, Fleet),
                    (12, Admiral),
                    (20, Admiral),
                ],
                repeat: Some(10),
            },
            Self::NuclearDetonation => Ladder {
                idle_secs: 20,
                order_secs: 60,
                milestones: &[(2, Nuclear), (3, Nuclear), (5, Fallout), (8, Fallout)],
                repeat: None,
            },
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Activity {
    count: u32,
    /// The highest milestone that reached the screen. One that another banner covered waits
    /// here for the next event instead of being lost.
    celebrated: u32,
    last_at: Option<Instant>,
    uniform_kind: Option<sow_core::game::BuildingKind>,
}

impl Activity {
    pub fn add(
        &mut self,
        category: StreakCategory,
        amount: u32,
        kind: Option<sow_core::game::BuildingKind>,
        ordered: Option<Instant>,
        now: Instant,
    ) -> Option<Milestone> {
        let ladder = category.ladder()?;
        let over = |since: Option<Instant>, secs| {
            since.is_none_or(|at| now.saturating_duration_since(at) >= Duration::from_secs(secs))
        };
        if over(ordered, ladder.order_secs) {
            *self = Self::default();
            return None;
        }
        if over(self.last_at, ladder.idle_secs) {
            *self = Self::default();
        }
        self.last_at = Some(now);
        if self.count == 0 {
            self.uniform_kind = kind;
        } else if self.uniform_kind != kind {
            self.uniform_kind = None;
        }
        self.count = self.count.saturating_add(amount);
        // A sweep can skip several thresholds. Only the highest earns a banner.
        let (index, &(threshold, pool)) = ladder
            .milestones
            .iter()
            .enumerate()
            .rev()
            .find(|(_, (n, _))| self.count >= *n)?;
        let extra = ladder
            .repeat
            .filter(|_| index + 1 == ladder.milestones.len())
            .map_or(0, |every| (self.count - threshold) / every);
        let reached = threshold + extra * ladder.repeat.unwrap_or(0);
        use sow_core::game::BuildingKind;
        let pool = match (pool, self.uniform_kind) {
            (Pool::Capture, Some(BuildingKind::Farm)) => Pool::Farms,
            (Pool::Capture, Some(BuildingKind::Port)) => Pool::Ports,
            _ => pool,
        };
        (self.celebrated < reached).then_some(Milestone {
            pool,
            step: (index as u32 + 1 + extra).min(6) as u8,
            count: self.count,
        })
    }

    pub fn celebrate(&mut self) {
        self.celebrated = self.count;
    }
}
