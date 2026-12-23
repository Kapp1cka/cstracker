use std::collections::HashMap;

use awpy::{Damage, Shot};

use crate::{
    model::{AimStats, Duel, Ratio, Side, SideAim},
    vision::World,
};

/// An enemy out of sight for longer than this counts as newly spotted.
const LOST_SIGHT_TICKS: i32 = 32;
/// Longer gaps between shots start a new spray.
const SPRAY_GAP_TICKS: i32 = 16;
/// Slower reactions are held angles, not duels. Same limit as Leetify.
pub const MAX_TTD_MS: f32 = 1000.0;
/// Shots above this share of the weapon's top speed are inaccurate.
const ACCURATE_SPEED: f32 = 0.34;

/// When a round was played.
pub struct Live {
    pub round: i32,
    pub start: i32,
    /// The round was decided.
    pub end: i32,
    /// Players could still fight until here.
    pub stop: i32,
}

struct AimShot {
    side: Side,
    weapon: String,
    hit: bool,
    head: bool,
    spotted: bool,
    /// Set for rifle shots that count towards counter-strafing.
    steady: Option<bool>,
    /// Position in the spray and the length of that spray.
    bullet: usize,
    spray_len: usize,
}

/// Aim metrics for every player, following Leetify's definitions.
pub fn aim(
    world: &World,
    shots: &[Shot],
    damages: &[Damage],
    live: &[Live],
    tick_rate: f32,
) -> (Vec<Duel>, HashMap<u64, AimStats>) {
    let hits: Vec<&Damage> = damages
        .iter()
        .filter(|d| is_gun(&d.weapon) && d.attacker_side != d.victim_side)
        .collect();
    let duels = find_duels(world, &hits, live, tick_rate);

    let mut head_hits: HashMap<(u64, i32), bool> = HashMap::new();
    for hit in hits {
        if let Some(id) = hit.attacker_steamid {
            *head_hits.entry((id, hit.tick)).or_default() |= hit.hitgroup_name == "head";
        }
    }
    let mut by_player: HashMap<u64, Vec<&Shot>> = HashMap::new();
    for shot in shots {
        if let Some(id) = shot.steamid
            && is_gun(&shot.weapon)
            && undecided_at(live, shot.tick).is_some()
        {
            by_player.entry(id).or_default().push(shot);
        }
    }

    let stats = by_player
        .into_iter()
        .map(|(id, shots)| {
            let shots = describe_shots(world, id, &shots, &head_hits, tick_rate);
            let summary = |side| summarize(id, side, &shots, &duels);
            let stats = AimStats {
                total: summary(None),
                t: summary(Some(Side::T)),
                ct: summary(Some(Side::Ct)),
                spray: spray_by_bullet(&shots),
            };
            (id, stats)
        })
        .collect();
    (duels, stats)
}

/// Every first hit on an enemy, traced back to when that enemy came into view.
fn find_duels(world: &World, hits: &[&Damage], live: &[Live], tick_rate: f32) -> Vec<Duel> {
    let mut last_hit: HashMap<(u64, u64), i32> = HashMap::new();
    let mut duels = Vec::new();
    for hit in hits {
        let (Some(attacker), Some(victim)) = (hit.attacker_steamid, hit.victim_steamid) else {
            continue;
        };
        let previous = last_hit.insert((attacker, victim), hit.tick);
        let Some(round) = undecided_at(live, hit.tick) else {
            continue;
        };
        let Some(spotted) = spotted_since(world, attacker, victim, hit.tick, round.start) else {
            continue;
        };
        if previous.is_some_and(|tick| tick >= spotted) {
            continue;
        }
        let (Some(before), Some(now)) = (world.at(attacker, spotted), world.at(attacker, hit.tick))
        else {
            continue;
        };
        let Some(attacker_side) = now.side else {
            continue;
        };
        duels.push(Duel {
            round: round.round,
            attacker,
            victim,
            attacker_side,
            weapon: hit.weapon.clone(),
            spotted_tick: spotted,
            first_hit_tick: hit.tick,
            ttd_ms: (hit.tick - spotted) as f32 * 1000.0 / tick_rate,
            crosshair_deg: before.turn_to(now),
        });
    }
    duels
}

/// First tick of the sighting that led to a hit at `tick`. `None` means the
/// enemy was not visible, as in hits through a wall or smoke.
fn spotted_since(world: &World, id: u64, enemy: u64, tick: i32, start: i32) -> Option<i32> {
    let mut first = None;
    let mut last_seen = tick;
    for t in (start..=tick).rev() {
        if world.sees_enemy(id, enemy, t) {
            (first, last_seen) = (Some(t), t);
        } else if last_seen - t > LOST_SIGHT_TICKS {
            break;
        }
    }
    first
}

fn describe_shots(
    world: &World,
    id: u64,
    shots: &[&Shot],
    head_hits: &HashMap<(u64, i32), bool>,
    tick_rate: f32,
) -> Vec<AimShot> {
    let same_spray =
        |a: &&Shot, b: &&Shot| a.weapon == b.weapon && b.tick - a.tick <= SPRAY_GAP_TICKS;
    let mut described = Vec::with_capacity(shots.len());
    for spray in shots.chunk_by(same_spray) {
        for (bullet, shot) in spray.iter().enumerate() {
            // A bullet kills on its own tick, so look at the moment before it.
            let aimed = shot.tick - 1;
            let Some(state) = world.at(id, aimed) else {
                continue;
            };
            let Some(side) = state.side else {
                continue;
            };
            let weapon = shot.weapon.trim_start_matches("weapon_");
            let spotted = world.sees_any_enemy(id, aimed);
            let speed = world.step(id, shot.tick).map(|step| step * tick_rate);
            let steady = rifle_speed(weapon, shot.scoped == Some(true))
                .zip(speed)
                .filter(|_| spotted && !state.crouched)
                .map(|(max, speed)| speed < max * ACCURATE_SPEED);
            let head = head_hits.get(&(id, shot.tick));
            described.push(AimShot {
                side,
                weapon: weapon.to_owned(),
                hit: head.is_some(),
                head: head == Some(&true),
                spotted,
                steady,
                bullet,
                spray_len: spray.len(),
            });
        }
    }
    described
}

fn summarize(id: u64, side: Option<Side>, shots: &[AimShot], duels: &[Duel]) -> SideAim {
    let shots = || {
        shots
            .iter()
            .filter(|s| side.is_none_or(|side| s.side == side))
    };
    let duels = || {
        duels
            .iter()
            .filter(|d| d.attacker == id && side.is_none_or(|side| d.attacker_side == side))
    };
    let spotted = || shots().filter(|s| s.spotted);
    SideAim {
        crosshair_deg: median(duels().map(|d| d.crosshair_deg)),
        ttd_ms: median(duels().map(|d| d.ttd_ms).filter(|&ms| ms < MAX_TTD_MS)),
        counter_strafe: ratio(shots().filter_map(|s| s.steady)),
        accuracy: ratio(spotted().map(|s| s.hit)),
        head_accuracy: ratio(
            shots()
                .filter(|s| s.hit && s.weapon != "awp")
                .map(|s| s.head),
        ),
        spray_accuracy: ratio(
            spotted()
                .filter(|s| s.spray_len >= 3 && rifle_speed(&s.weapon, false).is_some())
                .map(|s| s.hit),
        ),
    }
}

/// Accuracy of each bullet in a spray, per rifle.
fn spray_by_bullet(shots: &[AimShot]) -> HashMap<String, Vec<Ratio>> {
    let mut spray: HashMap<String, Vec<Ratio>> = HashMap::new();
    for shot in shots {
        if shot.spotted && rifle_speed(&shot.weapon, false).is_some() {
            let bullets = spray.entry(shot.weapon.clone()).or_default();
            if bullets.len() <= shot.bullet {
                bullets.resize(shot.bullet + 1, Ratio::default());
            }
            bullets[shot.bullet].add(shot.hit);
        }
    }
    spray
}

/// Top running speed with a rifle in hand, `None` for other weapons.
fn rifle_speed(weapon: &str, scoped: bool) -> Option<f32> {
    match weapon {
        "aug" | "sg556" if scoped => Some(150.0),
        "ak47" | "galilar" => Some(215.0),
        "m4a1" | "m4a1_silencer" => Some(225.0),
        "famas" | "aug" => Some(220.0),
        "sg556" => Some(210.0),
        _ => None,
    }
}

fn is_gun(weapon: &str) -> bool {
    const OTHER: [&str; 11] = [
        "knife",
        "bayonet",
        "grenade",
        "flashbang",
        "molotov",
        "inferno",
        "decoy",
        "c4",
        "taser",
        "world",
        "breachcharge",
    ];
    !weapon.is_empty() && !OTHER.iter().any(|name| weapon.contains(name))
}

/// Round played at `tick`, including the time after it was decided.
pub fn round_at(live: &[Live], tick: i32) -> Option<&Live> {
    live.iter().find(|r| (r.start..=r.stop).contains(&tick))
}

fn undecided_at(live: &[Live], tick: i32) -> Option<&Live> {
    round_at(live, tick).filter(|r| tick <= r.end)
}

fn ratio(outcomes: impl Iterator<Item = bool>) -> Ratio {
    let mut ratio = Ratio::default();
    outcomes.for_each(|good| ratio.add(good));
    ratio
}

fn median(values: impl Iterator<Item = f32>) -> Option<f32> {
    let mut values: Vec<f32> = values.collect();
    values.sort_by(f32::total_cmp);
    let middle = values.len() / 2;
    match values.len() {
        0 => None,
        n if n % 2 == 1 => Some(values[middle]),
        _ => Some((values[middle - 1] + values[middle]) / 2.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vision::State;

    /// The enemy stands ahead at yaw 0. The attacker first looks away, turns to
    /// them on tick 100 while running, and hits on 120 and 126. Then they look
    /// away again and kill on tick 180 after a second sighting on 171.
    #[test]
    fn duels_and_shots_of_a_known_fight() {
        let attacker = |t: i32| State {
            pos: [0.0, (t.min(120) * 2) as f32, 0.0],
            yaw: match t {
                100..120 => 10.0,
                120..130 | 171.. => 0.0,
                _ => 180.0,
            },
            side: Some(Side::Ct),
            ..Default::default()
        };
        let enemy = |t: i32| State {
            pos: [500.0, 240.0, 0.0],
            side: (t < 180).then_some(Side::T),
            ..Default::default()
        };
        let world = World::open_field(HashMap::from([
            (1, (0..200).map(attacker).collect()),
            (2, (0..200).map(enemy).collect()),
        ]));
        let shot = |tick| Shot {
            tick,
            steamid: Some(1),
            weapon: "weapon_ak47".into(),
            ..Default::default()
        };
        let hit = |tick, hitgroup: &str| Damage {
            tick,
            attacker_steamid: Some(1),
            victim_steamid: Some(2),
            attacker_side: Some("counter-terrorist".into()),
            victim_side: Some("terrorist".into()),
            weapon: "ak47".into(),
            hitgroup_name: hitgroup.into(),
            ..Default::default()
        };
        // Tick 150 is fired while looking away.
        let shots = [120, 126, 132, 150, 180].map(shot);
        let hits = [hit(120, "chest"), hit(126, "chest"), hit(180, "head")];
        let live = [Live {
            round: 1,
            start: 0,
            end: 190,
            stop: 190,
        }];

        let (duels, stats) = aim(&world, &shots, &hits, &live, 64.0);

        let ticks: Vec<_> = duels
            .iter()
            .map(|d| (d.spotted_tick, d.first_hit_tick))
            .collect();
        assert_eq!(ticks, [(100, 120), (171, 180)]);
        assert_eq!(duels[0].ttd_ms, 312.5);
        assert!((duels[0].crosshair_deg - 10.0).abs() < 0.01);

        let ct = &stats[&1].ct;
        assert_eq!(ct, &stats[&1].total);
        assert_eq!(stats[&1].t.accuracy.all, 0);
        assert_eq!(ct.ttd_ms, Some((312.5 + 140.625) / 2.0));
        assert_eq!(ct.accuracy, Ratio { good: 3, all: 3 });
        assert_eq!(ct.head_accuracy, Ratio { good: 1, all: 3 });
        // Still running on tick 120, standing on 126 and 180.
        assert_eq!(ct.counter_strafe, Ratio { good: 2, all: 3 });
        assert_eq!(ct.spray_accuracy, Ratio { good: 2, all: 2 });
        let ak = &stats[&1].spray["ak47"];
        assert_eq!(
            ak[..2],
            [Ratio { good: 2, all: 2 }, Ratio { good: 1, all: 1 }]
        );
    }
}
