//! Finds the moments worth a clip: many kills, clutches and ninja defuses.

use std::collections::{BTreeMap, HashMap};

use awpy::{BombEvent, Damage, Shot};

use crate::{
    kills::{Snapshots, distance},
    model::{Highlight, Kill, Round, Side},
};

/// Pauses longer than this are cut out of a clip.
const QUIET_SECS: f32 = 5.0;
/// Shots this long before the first kill still belong to it.
const AIM_SECS: f32 = 3.0;
/// An enemy this close could have stopped a defuse.
const NINJA_DISTANCE: f32 = 1000.0;
const GRENADES: [&str; 6] = [
    "flashbang",
    "smokegrenade",
    "hegrenade",
    "molotov",
    "incgrenade",
    "decoy",
];

/// What happened in the match, for `highlights`.
pub struct Events<'a> {
    pub rounds: &'a [Round],
    /// Who played each of the `rounds` on which side.
    pub rosters: &'a [HashMap<u64, Side>],
    pub kills: &'a [Kill],
    pub shots: &'a [Shot],
    pub damages: &'a [Damage],
    pub bomb: &'a [BombEvent],
    /// Must hold the ticks of all defuses.
    pub snapshots: &'a Snapshots,
    pub tick_rate: f32,
}

struct Clutch {
    player: u64,
    enemies: u32,
    tick: i32,
}

/// At most one per player and round, so overlapping moments share a clip.
/// Best first. `impact` tells how much win chance a player added in a round.
pub fn highlights(events: &Events, impact: impl Fn(u64, i32) -> f32) -> Vec<Highlight> {
    let mut found = Vec::new();
    for (round, roster) in events.rounds.iter().zip(events.rosters) {
        let kills: Vec<&Kill> = events
            .kills
            .iter()
            .filter(|k| k.round == round.num && k.tick <= round.end_tick)
            .collect();
        let clutch = clutch(round, roster, &kills);
        let defuse = events
            .bomb
            .iter()
            .find(|b| b.event == "defuse" && (round.start_tick..=round.end_tick).contains(&b.tick));
        for (&player, &side) in roster {
            let mine: Vec<&Kill> = kills
                .iter()
                .copied()
                .filter(|k| k.killer == Some(player) && k.by_enemy())
                .collect();
            let defused = defuse.filter(|b| b.steamid == Some(player)).map(|b| b.tick);
            let ninja = defused.is_some_and(|tick| enemy_near(events, player, side, tick));
            let clutch = clutch.as_ref().filter(|c| {
                let acted = mine.iter().any(|k| k.tick >= c.tick) || defused.is_some();
                c.player == player && acted
            });
            if mine.len() < 3 && clutch.is_none() && !ninja {
                continue;
            }
            let moments = mine.iter().map(|k| k.tick).chain(defused);
            let starts = moments.clone().chain(clutch.map(|c| c.tick));
            let (Some(start), Some(end)) = (starts.min(), moments.max()) else {
                continue;
            };
            found.push(Highlight {
                quiet: quiet(events, player, start, end),
                bullets: bullets(events, player, &mine),
                headshots: mine.iter().filter(|k| k.headshot).count() as u32,
                kills: mine.len() as u32,
                clutch: clutch.map(|c| c.enemies),
                ninja,
                won: round.winner_side == side,
                impact: impact(player, round.num),
                round: round.num,
                player,
                start,
                end,
            });
        }
    }
    found.sort_by(|a, b| b.score().total_cmp(&a.score()));
    found
}

fn enemy_near(events: &Events, player: u64, side: Side, tick: i32) -> bool {
    let Some(players) = events.snapshots.get(&tick) else {
        return false;
    };
    let near = |p| {
        let me = players.get(&player);
        me.is_some_and(|me| distance(me, p) <= NINJA_DISTANCE)
    };
    players
        .values()
        .any(|p| p.health > 0 && p.side.and_then(Side::parse) == Some(side.other()) && near(p))
}

/// Players of a side who lived through `tick`.
fn alive(roster: &HashMap<u64, Side>, kills: &[&Kill], side: Side, tick: i32) -> usize {
    let dead = |id: &u64| kills.iter().any(|k| k.victim == *id && k.tick <= tick);
    let team = roster.iter().filter(|&(_, &s)| s == side);
    team.filter(|(id, _)| !dead(id)).count()
}

/// The winner's last player alive, when they faced at least two enemies.
fn clutch(round: &Round, roster: &HashMap<u64, Side>, kills: &[&Kill]) -> Option<Clutch> {
    let side = round.winner_side;
    let last_loss = kills
        .iter()
        .find(|k| alive(roster, kills, side, k.tick) == 1)?;
    let tick = last_loss.tick;
    let enemies = alive(roster, kills, side.other(), tick) as u32;
    let dead = |id: u64| kills.iter().any(|k| k.victim == id && k.tick <= tick);
    let (&player, _) = roster.iter().find(|&(&id, &s)| s == side && !dead(id))?;
    (enemies >= 2).then_some(Clutch {
        player,
        enemies,
        tick,
    })
}

/// Bullets fired for the kills, from shortly before the first one.
fn bullets(events: &Events, player: u64, kills: &[&Kill]) -> u32 {
    let (Some(first), Some(last)) = (kills.first(), kills.last()) else {
        return 0;
    };
    let from = first.tick - (AIM_SECS * events.tick_rate) as i32;
    let fired = events.shots.iter().filter(|s| {
        let weapon = s.weapon.trim_start_matches("weapon_");
        s.steamid == Some(player)
            && (from..=last.tick).contains(&s.tick)
            && !GRENADES.contains(&weapon)
            && !weapon.contains("knife")
    });
    fired.count() as u32
}

/// Long pauses without a shot, a hit or a kill by the player.
fn quiet(events: &Events, player: u64, start: i32, end: i32) -> Vec<[i32; 2]> {
    let shots = events.shots.iter().filter(|s| s.steamid == Some(player));
    let hits = events
        .damages
        .iter()
        .filter(|d| [d.attacker_steamid, d.victim_steamid].contains(&Some(player)));
    let kills = events.kills.iter().filter(|k| k.killer == Some(player));
    let action: BTreeMap<i32, ()> = shots
        .map(|s| s.tick)
        .chain(hits.map(|d| d.tick))
        .chain(kills.map(|k| k.tick))
        .filter(|t| (start..=end).contains(t))
        .chain([start, end])
        .map(|t| (t, ()))
        .collect();
    let ticks: Vec<i32> = action.into_keys().collect();
    let longest = (QUIET_SECS * events.tick_rate) as i32;
    ticks
        .windows(2)
        .filter(|pair| pair[1] - pair[0] > longest)
        .map(|pair| [pair[0], pair[1]])
        .collect()
}

#[cfg(test)]
mod tests {
    use awpy::PlayerState;

    use super::*;

    fn kill(tick: i32, killer: u64, victim: u64) -> Kill {
        let side = |id| if id < 10 { Side::T } else { Side::Ct };
        Kill {
            round: 1,
            tick,
            killer: Some(killer),
            killer_side: Some(side(killer)),
            assister: None,
            victim,
            victim_side: side(victim),
            weapon: "ak47".into(),
            headshot: true,
            opening: false,
            unused: Vec::new(),
            traded_by: None,
            could_trade: Vec::new(),
            killer_pos: None,
            victim_pos: None,
            place: None,
            killer_place: None,
        }
    }

    /// Players 1 to 3 on T against 11 to 13.
    fn run(kills: &[Kill], winner_side: Side, enemy: Option<(f32, i32)>) -> Vec<Highlight> {
        let round = Round {
            num: 1,
            winner: 0,
            winner_side,
            reason: String::new(),
            start_tick: 0,
            end_tick: 3000,
        };
        let side = |id| (id, if id < 10 { Side::T } else { Side::Ct });
        let defuse = BombEvent {
            tick: 2000,
            event: "defuse".into(),
            steamid: Some(11),
            ..Default::default()
        };
        let person = |id, x, side, health| {
            let state = PlayerState {
                x: Some(x),
                y: Some(0.0),
                z: Some(0.0),
                side: Some(side),
                health,
                ..Default::default()
            };
            (id, state)
        };
        let snapshots = enemy.into_iter().map(|(x, health)| {
            let me = person(11, 0.0, "counter-terrorist", 100);
            (2000, [me, person(1, x, "terrorist", health)].into())
        });
        let shots = [90, 100, 1000, 1010].map(|tick| Shot {
            tick,
            steamid: Some(1),
            weapon: "weapon_ak47".into(),
            ..Default::default()
        });
        let events = Events {
            rounds: &[round],
            rosters: &[[1, 2, 3, 11, 12, 13].map(side).into()],
            kills,
            shots: &shots,
            damages: &[],
            bomb: if enemy.is_some() { &[defuse] } else { &[] },
            snapshots: &snapshots.collect(),
            tick_rate: 64.0,
        };
        highlights(&events, |_, _| 50.0)
    }

    #[test]
    fn an_ace_in_a_clutch_is_one_highlight() {
        let kills = [
            kill(100, 1, 11),
            kill(200, 12, 2),
            kill(210, 12, 3),
            kill(1000, 1, 12),
            kill(1010, 1, 13),
        ];
        let found = run(&kills, Side::T, None);
        assert_eq!(found.len(), 1);
        let h = &found[0];
        assert_eq!((h.player, h.kills, h.clutch), (1, 3, Some(2)));
        assert_eq!((h.start, h.end, h.bullets, h.headshots), (100, 1010, 4, 3));
        assert_eq!(h.quiet, [[100, 1000]]);
        // Three seconds before, two after, without the pause.
        assert_eq!(h.clip(192, 128), [[-92, 228], [808, 1138]]);

        // Nothing special when the round was lost and there were two kills.
        assert!(run(&kills[1..], Side::Ct, None).is_empty());
    }

    #[test]
    fn a_ninja_defuse_needs_an_enemy_nearby() {
        let found = run(&[], Side::Ct, Some((800.0, 100)));
        assert_eq!(found.len(), 1);
        assert!(found[0].ninja && found[0].player == 11);

        assert!(run(&[], Side::Ct, Some((800.0, 0))).is_empty());
        assert!(run(&[], Side::Ct, Some((3000.0, 100))).is_empty());
    }
}
