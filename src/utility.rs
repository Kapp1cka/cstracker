use std::collections::{BTreeMap, HashMap};

use awpy::{Blind, Damage, Shot};

use crate::{
    aim::{Live, round_at},
    model::UtilityStats,
};

/// Shorter blinds are half-blinds of players who turned away. Same limit as Leetify.
const FULL_BLIND_SECS: f32 = 1.1;

/// Grenades thrown and what they did, for every player. Smokes and
/// `died_with_utility` come from elsewhere.
pub fn utility(
    shots: &[Shot],
    blinds: &[Blind],
    damages: &[Damage],
    live: &[Live],
) -> HashMap<u64, UtilityStats> {
    let mut stats: HashMap<u64, UtilityStats> = HashMap::new();
    for shot in shots {
        let (Some(id), Some(_)) = (shot.steamid, round_at(live, shot.tick)) else {
            continue;
        };
        let stats = stats.entry(id).or_default();
        match shot.weapon.trim_start_matches("weapon_") {
            "flashbang" => stats.flashes += 1,
            "hegrenade" => stats.hes += 1,
            "molotov" | "incgrenade" => stats.fires += 1,
            "smokegrenade" => stats.smokes += 1,
            _ => {}
        }
    }

    // The longest blind of every flash, on enemies and on teammates. Ordered, so
    // that rounding gives the same averages every time.
    let mut flashes: BTreeMap<(u64, i32), [f32; 2]> = BTreeMap::new();
    for blind in blinds {
        let (Some(id), Some(_)) = (blind.attacker_steamid, round_at(live, blind.tick)) else {
            continue;
        };
        if blind.duration <= FULL_BLIND_SECS {
            continue;
        }
        let stats = stats.entry(id).or_default();
        let teammate = blind.attacker_side == blind.victim_side;
        if teammate {
            stats.teammates_flashed += 1;
        } else {
            stats.enemies_flashed += 1;
        }
        let longest = &mut flashes.entry((id, blind.tick)).or_default()[usize::from(teammate)];
        *longest = longest.max(blind.duration);
    }
    for (&id, stats) in &mut stats {
        let average = |who: usize| {
            let mine = flashes.iter().filter(|((thrower, _), _)| *thrower == id);
            let secs: Vec<f32> = mine.map(|(_, s)| s[who]).filter(|&s| s > 0.0).collect();
            (!secs.is_empty()).then(|| secs.iter().sum::<f32>() / secs.len() as f32)
        };
        stats.enemy_blind_secs = average(0);
        stats.teammate_blind_secs = average(1);
    }

    // The game reports damage beyond the health the victim had left.
    let mut health: HashMap<(i32, u64), i32> = HashMap::new();
    for hit in damages {
        let (Some(victim), Some(round)) = (hit.victim_steamid, round_at(live, hit.tick)) else {
            continue;
        };
        let left = health.entry((round.round, victim)).or_insert(100);
        let damage = hit.dmg_health.clamp(0, (*left).max(0)) as u32;
        *left = hit.health_post;
        let Some(id) = hit.attacker_steamid else {
            continue;
        };
        if hit.attacker_side != hit.victim_side {
            let stats = stats.entry(id).or_default();
            match hit.weapon.as_str() {
                "hegrenade" => stats.he_damage += damage,
                "inferno" | "molotov" | "incgrenade" => stats.fire_damage += damage,
                _ => {}
            }
        }
    }
    stats
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_flashes_and_caps_damage() {
        let live = [Live {
            round: 1,
            start: 0,
            end: 1000,
            stop: 1100,
        }];
        let throw = |tick, weapon: &str| Shot {
            tick,
            steamid: Some(1),
            weapon: format!("weapon_{weapon}"),
            ..Default::default()
        };
        let blind = |tick, victim_side: &str, duration| Blind {
            tick,
            attacker_steamid: Some(1),
            attacker_side: Some("terrorist".into()),
            victim_side: Some(victim_side.into()),
            duration,
            ..Default::default()
        };
        let hit = |tick, weapon: &str, dmg_health, health_post| Damage {
            tick,
            attacker_steamid: Some(1),
            attacker_side: Some("terrorist".into()),
            victim_steamid: Some(2),
            victim_side: Some("counter-terrorist".into()),
            weapon: weapon.into(),
            dmg_health,
            health_post,
            ..Default::default()
        };

        let stats = utility(
            &[
                throw(10, "flashbang"),
                throw(20, "flashbang"),
                throw(30, "flashbang"),
                throw(40, "hegrenade"),
                // After the round and its aftermath.
                throw(2000, "hegrenade"),
            ],
            &[
                blind(100, "counter-terrorist", 2.0),
                blind(100, "counter-terrorist", 4.0),
                blind(100, "terrorist", 1.5),
                blind(200, "counter-terrorist", 2.0),
                blind(300, "counter-terrorist", 0.5),
            ],
            &[
                hit(400, "ak47", 70, 30),
                hit(500, "hegrenade", 50, 0),
                hit(2000, "hegrenade", 50, 50),
            ],
            &live,
        );

        let expected = UtilityStats {
            flashes: 3,
            enemies_flashed: 3,
            teammates_flashed: 1,
            enemy_blind_secs: Some(3.0),
            teammate_blind_secs: Some(1.5),
            hes: 1,
            he_damage: 30,
            ..Default::default()
        };
        assert_eq!(stats, HashMap::from([(1, expected)]));
    }
}
