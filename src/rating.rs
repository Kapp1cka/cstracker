//! One number from 0 to 100 for aim and one for utility. 50 is the average player.

use serde::{Deserialize, Serialize};

use crate::model::{Match, PlayerStats, Ratio, SideAim};

struct Part {
    value: f32,
    average: f32,
    /// How much single matches differ.
    spread: f32,
    /// Negative when less is better.
    weight: f32,
}

/// `lead` is what an average player gets above 50, `stretch` how quickly good
/// stats raise the score.
fn score(parts: &[Part], lead: f32, stretch: f32) -> f32 {
    let ahead = |p: &Part| ((p.value - p.average) / p.spread).clamp(-3.0, 3.0) * p.weight;
    let weight: f32 = parts.iter().map(|p| p.weight.abs()).sum();
    let ahead = parts.iter().map(ahead).sum::<f32>() / weight;
    100.0 / (1.0 + (-1.7 * (lead + stretch * ahead)).exp())
}

/// An average that starts with a few average tries, so one lucky hit is not a
/// perfect score.
fn settle(sum: f32, count: u32, average: f32, tries: f32) -> f32 {
    (sum + tries * average) / (count as f32 + tries)
}

fn share(r: Ratio, average: f32, tries: f32) -> f32 {
    settle(r.good as f32, r.all, average, tries)
}

/// Degrees and milliseconds, then percent: counter-strafing, accuracy, headshot
/// accuracy and spray accuracy. In the order of the stats on the Aim page.
pub type Aim = [f32; 6];

/// Leetify's average player. This and the averages of each rank were read from
/// public profiles on 2026-12-23, where every profile showed the same numbers.
const AVERAGE: Aim = [10.19, 641.0, 76.0, 33.0, 19.0, 34.0];
/// From 98 players in 17 matches.
const SPREAD: Aim = [1.8, 38.0, 8.0, 5.6, 6.6, 6.4];
/// Mechanics count one and a half times.
const WEIGHTS: Aim = [-1.5, -1.5, 1.5, 1.0, 1.0, 1.0];

/// A rank to compare with.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub enum Rank {
    Faceit3,
    Faceit5,
    Premier10,
    #[default]
    Premier15,
    Premier20,
    Premier25,
    Faceit10,
}

impl Rank {
    pub const PREMIER: [Self; 4] = [
        Self::Premier10,
        Self::Premier15,
        Self::Premier20,
        Self::Premier25,
    ];
    pub const ALL: [Self; 7] = [
        Self::Premier10,
        Self::Premier15,
        Self::Premier20,
        Self::Premier25,
        Self::Faceit3,
        Self::Faceit5,
        Self::Faceit10,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Faceit3 => "FACEIT level 3",
            Self::Faceit5 => "FACEIT level 5",
            Self::Premier10 => "Premier 10–15k",
            Self::Premier15 => "Premier 15–20k",
            Self::Premier20 => "Premier 20–25k",
            Self::Premier25 => "Premier 25k+",
            Self::Faceit10 => "FACEIT level 10",
        }
    }

    /// The Premier rating alone, without "Premier".
    pub fn short(self) -> &'static str {
        self.name().trim_start_matches("Premier ")
    }

    /// How far a value of the `Aim` stat `i` is above this rank, in usual
    /// differences between matches.
    pub fn ahead(self, i: usize, value: f32) -> f32 {
        (value - self.aim()[i]) / SPREAD[i] * WEIGHTS[i].signum()
    }

    /// The average player of this rank.
    pub fn aim(self) -> Aim {
        match self {
            Self::Faceit3 => [9.83, 632.0, 72.0, 31.0, 17.0, 31.0],
            Self::Faceit5 => [9.29, 600.0, 76.0, 32.0, 19.0, 33.0],
            Self::Premier10 => [9.15, 610.0, 75.0, 32.0, 18.0, 32.0],
            Self::Premier15 => [8.65, 582.0, 78.0, 33.0, 20.0, 33.0],
            Self::Premier20 => [8.13, 552.0, 79.0, 35.0, 22.0, 34.0],
            Self::Premier25 => [7.24, 498.0, 79.0, 38.0, 26.0, 32.0],
            Self::Faceit10 => [8.36, 535.0, 80.0, 35.0, 23.0, 37.0],
        }
    }

    pub fn aim_score(self) -> f32 {
        aim_score(self.aim())
    }
}

/// Where a value stands between averages that should rise from step to step: 1.5
/// is halfway from the second to the third. -0.5 is below all, `N` - 0.5 above.
pub fn step<const N: usize>(mut averages: [f32; N], value: f32) -> f32 {
    // Some stats get slightly worse in a higher rank.
    for i in 1..N {
        averages[i] = averages[i].max(averages[i - 1]);
    }
    match averages.iter().position(|&a| value <= a) {
        Some(0) if value < averages[0] => -0.5,
        Some(0) => 0.0,
        Some(i) => {
            let below = averages[i - 1];
            i as f32 - 1.0 + (value - below) / (averages[i] - below)
        }
        None => N as f32 - 0.5,
    }
}

fn aim_score(aim: Aim) -> f32 {
    let parts: [Part; 6] = std::array::from_fn(|i| Part {
        value: aim[i],
        average: AVERAGE[i],
        spread: SPREAD[i],
        weight: WEIGHTS[i],
    });
    // Fitted to the aim ratings that Leetify gives each rank.
    score(&parts, 0.0, 0.52)
}

pub fn aim(aim: &SideAim) -> f32 {
    let duels = |mean: Option<f32>, i: usize| {
        let sum = mean.unwrap_or(0.0) * aim.duels as f32;
        settle(sum, aim.duels, AVERAGE[i], 8.0)
    };
    let shots = |r: Ratio, i: usize, tries| 100.0 * share(r, AVERAGE[i] / 100.0, tries);
    aim_score([
        duels(aim.crosshair_deg, 0),
        duels(aim.ttd_ms, 1),
        shots(aim.counter_strafe, 2, 20.0),
        shots(aim.accuracy, 3, 30.0),
        shots(aim.head_accuracy, 4, 15.0),
        shots(aim.spray_accuracy, 5, 25.0),
    ])
}

pub const UTILITY_PARTS: [(&str, &str); 5] = [
    (
        "Flashes",
        "Enemies out of everyone you blinded. Flashes that blinded nobody do not count.",
    ),
    ("HE grenades", "Damage to enemies per HE grenade thrown."),
    (
        "Molotovs",
        "Damage to enemies per molotov or incendiary thrown.",
    ),
    (
        "Unused grenades",
        "Deaths with a grenade left. Counts half.",
    ),
    (
        "Amount",
        "Grenades thrown per round, with smokes. Counts half.",
    ),
];

/// The score, and what it would be from each of `UTILITY_PARTS` alone.
///
/// The averages come from 17 matches of players that Leetify would rate about
/// 60 in utility, hence the lead.
pub fn utility(m: &Match, player: &PlayerStats) -> (f32, [f32; 5]) {
    let u = &player.utility;
    let (he, thrown) = if m.is_wingman() {
        (12.5, 1.2)
    } else {
        (7.6, 1.5)
    };
    let blinded = Ratio {
        good: u.enemies_flashed,
        all: u.enemies_flashed + u.teammates_flashed,
    };
    let part = |value, average, spread, weight| Part {
        value,
        average,
        spread,
        weight,
    };
    let count = (u.flashes + u.hes + u.fires + u.smokes) as f32;
    let parts = [
        part(share(blinded, 0.68, 3.0), 0.68, 0.107, 1.0),
        part(settle(u.he_damage as f32, u.hes, he, 4.0), he, 4.8, 1.0),
        part(
            settle(u.fire_damage as f32, u.fires, 3.3, 4.0),
            3.3,
            2.5,
            1.0,
        ),
        part(share(u.died_with_utility, 0.54, 5.0), 0.54, 0.117, -0.5),
        part(count / m.rounds.len().max(1) as f32, thrown, 0.57, 0.5),
    ];
    let score = |parts: &[Part]| score(parts, 0.25, 1.0);
    let alone = std::array::from_fn(|i| score(&parts[i..=i]));
    (score(&parts), alone)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::UtilityStats;

    #[test]
    fn ranks_score_like_on_leetify() {
        assert!((aim_score(AVERAGE) - 50.0).abs() < 0.01);
        for (rank, leetify) in Rank::ALL.into_iter().zip([55, 61, 68, 76, 49, 57, 71]) {
            let ours = rank.aim_score();
            assert!((ours - leetify as f32).abs() < 3.0, "{rank:?}: {ours}");
        }
    }

    #[test]
    fn steps_between_ranks() {
        let averages = [32.0, 33.0, 35.0, 34.0];
        let steps = [31.0, 32.0, 32.5, 34.0, 35.0, 36.0].map(|v| step(averages, v));
        assert_eq!(steps, [-0.5, 0.0, 0.5, 1.5, 2.0, 3.5]);
    }

    #[test]
    fn only_flashes_that_blinded_someone_count() {
        let flashes = |thrown, enemies_flashed, teammates_flashed| {
            let player = PlayerStats {
                utility: UtilityStats {
                    flashes: thrown,
                    enemies_flashed,
                    teammates_flashed,
                    ..Default::default()
                },
                ..Default::default()
            };
            utility(&Match::default(), &player).1[0]
        };
        let nobody = flashes(5, 0, 0);
        assert_eq!(nobody, flashes(0, 0, 0));
        assert!(flashes(5, 1, 0) > nobody && flashes(5, 2, 0) > flashes(5, 1, 0));
        assert!(flashes(5, 0, 1) < nobody);
    }
}
