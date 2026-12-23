//! What only shows over many matches: clutches, KAST and places where a player
//! keeps dying.

use std::collections::HashSet;

use crate::model::{Kill, Match, PlayerStats, Ratio, Side, SideAim};

/// A place counts as a habit after this many deaths, in two matches or more.
const HABIT: usize = 3;

/// Rounds with a kill, an assist, survival or an avenged death.
pub fn kast(m: &Match, player: u64) -> Ratio {
    let mut kast = Ratio::default();
    for r in &m.rounds {
        let kills = || m.kills.iter().filter(|k| k.round == r.num);
        let death = kills().find(|k| k.victim == player && k.tick <= r.end_tick);
        kast.add(
            death.is_none_or(|k| k.traded_by.is_some())
                || kills().any(|k| {
                    k.by_enemy() && (k.killer == Some(player) || k.assister == Some(player))
                }),
        );
    }
    kast
}

/// Rounds won as the last player alive, by the number of enemies left then. The
/// first is one against one.
///
/// shortcut: a team with a substitute never has a last player, use the roster of
/// each round when that matters
pub fn clutches(m: &Match, player: u64) -> [Ratio; 5] {
    let mut clutches = [Ratio::default(); 5];
    let Some(team) = m.team_of(player) else {
        return clutches;
    };
    for r in &m.rounds {
        let in_round = |k: &&Kill| k.round == r.num && k.tick <= r.end_tick;
        let kills: Vec<&Kill> = m.kills.iter().filter(in_round).collect();
        let alive = |team: usize, tick| {
            let dead = |id| kills.iter().any(|k| k.victim == id && k.tick <= tick);
            let ids = m.teams[team].players.iter().map(|p| p.steam_id);
            ids.filter(|&id| !dead(id)).collect::<Vec<u64>>()
        };
        let alone = kills.iter().find(|k| alive(team, k.tick) == [player]);
        let enemies = alone.map_or(0, |k| alive(1 - team, k.tick).len());
        if let Some(clutch) = enemies.checked_sub(1).and_then(|i| clutches.get_mut(i)) {
            clutch.add(r.winner == team);
        }
    }
    clutches
}

/// The aim over several matches. Those with more duels and shots count more.
pub fn total_aim<'a>(players: impl Iterator<Item = &'a PlayerStats>) -> Option<SideAim> {
    players
        .filter_map(|p| Some(p.aim.as_ref()?.total.clone()))
        .reduce(|a, b| {
            let mean = |x: Option<f32>, y: Option<f32>| match (x, y) {
                (Some(x), Some(y)) => {
                    let (a, b) = (a.duels as f32, b.duels as f32);
                    Some((x * a + y * b) / (a + b))
                }
                _ => x.or(y),
            };
            let sum = |x: Ratio, y: Ratio| Ratio {
                good: x.good + y.good,
                all: x.all + y.all,
            };
            SideAim {
                duels: a.duels + b.duels,
                crosshair_deg: mean(a.crosshair_deg, b.crosshair_deg),
                ttd_ms: mean(a.ttd_ms, b.ttd_ms),
                counter_strafe: sum(a.counter_strafe, b.counter_strafe),
                accuracy: sum(a.accuracy, b.accuracy),
                head_accuracy: sum(a.head_accuracy, b.head_accuracy),
                spray_accuracy: sum(a.spray_accuracy, b.spray_accuracy),
            }
        })
}

/// Deaths in the same place on the same side.
pub struct Habit<'a> {
    pub map: &'a str,
    pub place: &'a str,
    pub side: Side,
    pub deaths: Vec<Death<'a>>,
    /// By the player from the same place.
    pub kills: usize,
}

pub struct Death<'a> {
    /// Index into the matches.
    pub game: usize,
    pub kill: &'a Kill,
    /// Win chance the team lost, below zero.
    pub cost: f32,
}

impl Habit<'_> {
    pub fn cost(&self) -> f32 {
        self.deaths.iter().map(|d| d.cost).sum()
    }

    pub fn games(&self) -> usize {
        let games: HashSet<usize> = self.deaths.iter().map(|d| d.game).collect();
        games.len()
    }

    pub fn count(&self, what: impl Fn(&Kill) -> bool) -> usize {
        self.deaths.iter().filter(|d| what(d.kill)).count()
    }
}

/// Places with more kills than deaths are no mistake and left out. The most
/// expensive habit and the most expensive death in it come first.
pub fn habits<'a>(matches: impl Iterator<Item = &'a Match> + Clone, player: u64) -> Vec<Habit<'a>> {
    let mut habits: Vec<Habit> = Vec::new();
    for (game, m) in matches.clone().enumerate() {
        let deaths = m
            .kills
            .iter()
            .filter(|k| k.victim == player && k.by_enemy());
        for kill in deaths {
            let (map, side) = (m.map.as_str(), kill.victim_side);
            let Some(place) = kill.place.as_deref() else {
                continue;
            };
            let death = Death {
                game,
                kill,
                cost: m.cost(kill).unwrap_or(0.0),
            };
            let same = |h: &&mut Habit| (h.map, h.place, h.side) == (map, place, side);
            match habits.iter_mut().find(same) {
                Some(habit) => habit.deaths.push(death),
                None => habits.push(Habit {
                    map,
                    place,
                    side,
                    deaths: vec![death],
                    kills: 0,
                }),
            }
        }
    }
    habits.retain(|h| h.deaths.len() >= HABIT && h.games() >= 2);
    for habit in &mut habits {
        let same = |m: &&Match| m.map == habit.map;
        let kills = matches.clone().filter(same).flat_map(|m| &m.kills);
        let here = kills.filter(|k| {
            k.killer == Some(player)
                && k.by_enemy()
                && k.killer_side == Some(habit.side)
                && k.killer_place.as_deref() == Some(habit.place)
        });
        habit.kills = here.count();
        habit.deaths.sort_by(|a, b| a.cost.total_cmp(&b.cost));
    }
    habits.retain(|h| h.deaths.len() >= h.kills);
    habits.sort_by(|a, b| a.cost().total_cmp(&b.cost()));
    habits
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Round, Team};

    /// Players 1 and 2 (T) against 11 and 12 (CT).
    fn game(rounds: &[(usize, &[(u64, u64)])]) -> Match {
        let team = |ids: [u64; 2]| Team {
            players: ids
                .map(|steam_id| PlayerStats {
                    steam_id,
                    ..Default::default()
                })
                .into(),
            ..Default::default()
        };
        let side = |id: u64| if id < 10 { Side::T } else { Side::Ct };
        let mut m = Match {
            map: "de_nuke".into(),
            teams: [team([1, 2]), team([11, 12])],
            ..Default::default()
        };
        for (num, &(winner, kills)) in (1..).zip(rounds) {
            m.rounds.push(Round {
                num,
                winner,
                winner_side: [Side::T, Side::Ct][winner],
                reason: String::new(),
                start_tick: num * 1000,
                end_tick: num * 1000 + 500,
            });
            for (i, &(killer, victim)) in (1..).zip(kills) {
                m.kills.push(Kill {
                    round: num,
                    tick: num * 1000 + i,
                    killer: Some(killer),
                    killer_side: Some(side(killer)),
                    assister: None,
                    victim,
                    victim_side: side(victim),
                    weapon: String::new(),
                    headshot: false,
                    opening: i == 1,
                    unused: Vec::new(),
                    traded_by: None,
                    could_trade: Vec::new(),
                    killer_pos: None,
                    victim_pos: None,
                    place: Some("Outside".into()),
                    killer_place: None,
                });
            }
        }
        m
    }

    #[test]
    fn a_clutch_starts_when_the_last_teammate_dies() {
        let m = game(&[
            // Alone against two, and wins.
            (0, &[(11, 2), (1, 11), (1, 12)]),
            // Alone against one, and loses.
            (1, &[(1, 11), (12, 2), (12, 1)]),
            // The teammate outlives player 1.
            (1, &[(11, 1), (11, 2)]),
            // Nobody left to fight.
            (0, &[(1, 11), (1, 12), (11, 2)]),
        ]);
        let [one, two, ..] = clutches(&m, 1);
        assert_eq!(one, Ratio { good: 0, all: 1 });
        assert_eq!(two, Ratio { good: 1, all: 1 });
        assert_eq!(clutches(&m, 2)[1], Ratio { good: 0, all: 1 });
    }

    #[test]
    fn kast_counts_kills_assists_survival_and_trades() {
        let mut m = game(&[
            (1, &[(11, 1)]),
            (1, &[(1, 12), (11, 1)]),
            (0, &[(11, 2)]),
            (1, &[(11, 1), (2, 11)]),
            (1, &[(11, 1), (2, 12)]),
        ]);
        m.kills[4].traded_by = Some(2);
        m.kills[7].assister = Some(1);
        assert_eq!(kast(&m, 1), Ratio { good: 4, all: 5 });
    }

    #[test]
    fn habits_need_two_matches_and_few_kills() {
        let twice = game(&[(1, &[(11, 1)]), (1, &[(12, 1)])]);
        let once = game(&[(1, &[(11, 1)])]);
        assert!(habits([&twice].into_iter(), 1).is_empty());
        let found = habits([&twice, &once].into_iter(), 1);
        assert_eq!(found.len(), 1);
        assert_eq!((found[0].deaths.len(), found[0].games()), (3, 2));

        let mut good = game(&[(0, &[(1, 11), (1, 12)]), (0, &[(1, 11), (1, 12)])]);
        for k in &mut good.kills {
            k.killer_place = Some("Outside".into());
        }
        assert!(habits([&twice, &once, &good].into_iter(), 1).is_empty());
    }
}
