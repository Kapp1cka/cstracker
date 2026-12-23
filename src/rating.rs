//! One number from 0 to 100 for aim and one for utility. 50 is the average player.

use crate::model::{Match, PlayerStats, Ratio};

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

/// Mean degrees and milliseconds of a duel, then counter-strafing, accuracy,
/// headshot accuracy and spray accuracy.
type Aim = [f32; 6];

/// What Leetify's average player does. Its ranks below were read from public
/// profiles on 2026-12-23. The last four numbers here are close to FACEIT level
/// 3, which Leetify rates 49.
const AVERAGE: Aim = [10.19, 641.0, 0.72, 0.31, 0.17, 0.31];
/// From 98 players in 17 matches.
const SPREAD: Aim = [1.8, 38.0, 0.08, 0.056, 0.066, 0.064];
/// Mechanics count one and a half times.
const WEIGHTS: Aim = [-1.5, -1.5, 1.5, 1.0, 1.0, 1.0];
const RANKS: [(&str, Aim); 5] = [
    ("Premier 10–15k", [9.15, 610.0, 0.75, 0.32, 0.18, 0.32]),
    ("Premier 15–20k", [8.65, 582.0, 0.78, 0.33, 0.20, 0.33]),
    ("Premier 20–25k", [8.13, 552.0, 0.79, 0.35, 0.22, 0.34]),
    ("Premier 25k+", [7.24, 498.0, 0.79, 0.38, 0.26, 0.32]),
    ("FACEIT level 10", [8.36, 535.0, 0.80, 0.35, 0.23, 0.37]),
];

fn aim_score(aim: Aim) -> f32 {
    let parts: [Part; 6] = std::array::from_fn(|i| Part {
        value: aim[i],
        average: AVERAGE[i],
        spread: SPREAD[i],
        weight: WEIGHTS[i],
    });
    score(&parts, 0.0, 0.42)
}

/// The aim score of an average player of each rank.
pub fn ranks() -> [(&'static str, f32); 5] {
    RANKS.map(|(name, aim)| (name, aim_score(aim)))
}

pub fn aim(m: &Match, player: &PlayerStats) -> Option<f32> {
    let aim = &player.aim.as_ref()?.total;
    // Leetify averages duels, while the app shows the median.
    let duels = || {
        let mine = m.duels.iter().filter(|d| d.attacker == player.steam_id);
        mine.filter(|d| d.ttd_ms < crate::aim::MAX_TTD_MS)
    };
    let count = duels().count() as u32;
    Some(aim_score([
        settle(
            duels().map(|d| d.crosshair_deg).sum(),
            count,
            AVERAGE[0],
            8.0,
        ),
        settle(duels().map(|d| d.ttd_ms).sum(), count, AVERAGE[1], 8.0),
        share(aim.counter_strafe, AVERAGE[2], 20.0),
        share(aim.accuracy, AVERAGE[3], 30.0),
        share(aim.head_accuracy, AVERAGE[4], 15.0),
        share(aim.spray_accuracy, AVERAGE[5], 25.0),
    ]))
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
        for ((name, ours), leetify) in ranks().into_iter().zip([55.0, 61.0, 68.0, 76.0, 71.0]) {
            assert!((ours - leetify).abs() < 4.0, "{name}: {ours} vs {leetify}");
        }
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
