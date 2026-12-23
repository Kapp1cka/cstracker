use std::collections::HashMap;

use awpy::PlayerState;

use crate::{
    aim::{Live, round_at},
    maps::Places,
    model::{Kill, PlayerStats, Round, Side},
    win_chance::{self, Routes},
};

const TRADE_SECS: f32 = 5.0;
/// Teammates this close could have traded, in a straight line and on foot. Nine
/// out of ten real trades came from within each of them.
const TRADE_DISTANCE: f32 = 1000.0;
const TRADE_WALK: f64 = 1600.0;

/// Players by Steam ID, for the ticks that were asked for.
pub type Snapshots = HashMap<i32, HashMap<u64, PlayerState>>;

/// Every death during play. `snapshots` must hold the tick before each kill.
pub fn kills(
    raw: &[awpy::Kill],
    snapshots: &Snapshots,
    live: &[Live],
    places: &Places,
    routes: &Routes,
    tick_rate: f32,
) -> Vec<Kill> {
    let side = |name: &Option<String>| name.as_deref().and_then(Side::parse);
    let mut opened = 0;
    let mut kills = Vec::with_capacity(raw.len());
    for k in raw {
        let (Some(victim), Some(victim_side), Some(round)) = (
            k.victim_steamid,
            side(&k.victim_side),
            round_at(live, k.tick),
        ) else {
            continue;
        };
        let before = snapshots.get(&(k.tick - 1));
        let body = before.and_then(|players| players.get(&victim));
        let mut kill = Kill {
            round: round.round,
            tick: k.tick,
            killer: k.attacker_steamid,
            killer_side: side(&k.attacker_side),
            assister: k
                .assister_steamid
                .filter(|_| side(&k.assister_side) != Some(victim_side)),
            victim,
            victim_side,
            weapon: k.weapon.clone(),
            headshot: k.headshot,
            opening: false,
            unused: body.map(grenades).unwrap_or_default(),
            traded_by: None,
            could_trade: Vec::new(),
            killer_pos: position(k.attacker_x, k.attacker_y, k.attacker_z),
            victim_pos: position(k.victim_x, k.victim_y, k.victim_z),
            place: None,
            killer_place: None,
        };
        let place = |pos: Option<_>| places.at(pos?).map(str::to_owned);
        kill.place = place(kill.victim_pos);
        kill.killer_place = place(kill.killer_pos);
        if kill.by_enemy() && k.tick <= round.end {
            kill.opening = opened != round.round;
            opened = round.round;

            let in_time = |t: i32| t > k.tick && (t - k.tick) as f32 <= TRADE_SECS * tick_rate;
            kill.traded_by = raw
                .iter()
                .find(|revenge| {
                    in_time(revenge.tick)
                        && revenge.victim_steamid == kill.killer
                        && side(&revenge.attacker_side) == Some(victim_side)
                })
                .and_then(|revenge| revenge.attacker_steamid);

            let dies_now = |id| {
                raw.iter()
                    .any(|o| o.tick == k.tick && o.victim_steamid == Some(id))
            };
            kill.could_trade = before
                .into_iter()
                .flatten()
                .filter(|&(&id, p)| {
                    p.health > 0
                        && p.side.and_then(Side::parse) == Some(victim_side)
                        && !dies_now(id)
                        && (kill.traded_by == Some(id)
                            || body.is_some_and(|b| is_near(b, p, routes)))
                })
                .map(|(&id, _)| id)
                .collect();
            kill.could_trade.sort_unstable();
        }
        kills.push(kill);
    }
    kills
}

fn is_near(body: &PlayerState, teammate: &PlayerState, routes: &Routes) -> bool {
    let walk = || {
        let ends = win_chance::position(teammate).zip(win_chance::position(body));
        ends.and_then(|(from, to)| routes.walk(from, to))
    };
    // Without a known map only the straight line is left.
    distance(body, teammate) <= TRADE_DISTANCE && walk().is_none_or(|w| w <= TRADE_WALK)
}

fn position(x: Option<f32>, y: Option<f32>, z: Option<f32>) -> Option<[f32; 3]> {
    Some([x?, y?, z?])
}

/// Fill in the stats of a player that come from the list of kills.
pub fn count_for(player: &mut PlayerStats, kills: &[Kill], rounds: &[Round]) {
    let id = player.steam_id;
    let won = |k: &Kill, side| {
        let round = rounds.iter().find(|r| r.num == k.round);
        round.is_some_and(|r| Some(r.winner_side) == side)
    };
    for k in kills {
        if k.victim == id {
            player.utility.died_with_utility.add(!k.unused.is_empty());
            if !k.could_trade.is_empty() {
                player.traded_deaths.add(k.traded_by.is_some());
            }
            if k.opening {
                player.opening_duels.add(false);
                player
                    .won_after_opening_death
                    .add(won(k, Some(k.victim_side)));
            }
        }
        // A teammate who was faster is not this player's mistake.
        if k.could_trade.contains(&id) && k.traded_by.is_none_or(|by| by == id) {
            player.trade_kills.add(k.traded_by.is_some());
        }
        if k.opening && k.killer == Some(id) {
            player.opening_duels.add(true);
            player.won_after_opening_kill.add(won(k, k.killer_side));
        }
    }
}

fn grenades(p: &PlayerState) -> Vec<String> {
    [
        ("smoke", p.smoke_grenades),
        ("flash", p.flashbangs),
        ("HE", p.he_grenades),
        ("molotov", p.fire_grenades),
        ("decoy", p.decoy_grenades),
    ]
    .into_iter()
    .flat_map(|(name, count)| (0..count).map(move |_| name.to_owned()))
    .collect()
}

pub fn distance(a: &PlayerState, b: &PlayerState) -> f32 {
    let axis = |a: Option<f32>, b: Option<f32>| a.zip(b).map_or(f32::INFINITY, |(a, b)| a - b);
    axis(a.x, b.x).hypot(axis(a.y, b.y)).hypot(axis(a.z, b.z))
}

#[cfg(test)]
mod tests {
    use awpy::{Nav, NavArea};

    use super::*;
    use crate::model::Ratio;

    const T: &str = "terrorist";
    const CT: &str = "counter-terrorist";

    /// T players 1, 2 and 3 against CT player 11. Player 3 is far away.
    fn snapshot() -> HashMap<u64, PlayerState> {
        [(1, T, 0.0), (2, T, 900.0), (3, T, 5000.0), (11, CT, 500.0)]
            .map(|(id, side, x)| {
                let p = PlayerState {
                    side: Some(side),
                    health: 100,
                    x: Some(x),
                    y: Some(0.0),
                    z: Some(0.0),
                    flashbangs: i32::from(id == 1) * 2,
                    ..Default::default()
                };
                (id, p)
            })
            .into()
    }

    fn kill(tick: i32, killer: (u64, &str), victim: (u64, &str)) -> awpy::Kill {
        awpy::Kill {
            tick,
            attacker_steamid: Some(killer.0),
            attacker_side: Some(killer.1.into()),
            victim_steamid: Some(victim.0),
            victim_side: Some(victim.1.into()),
            ..Default::default()
        }
    }

    fn run(raw: &[awpy::Kill]) -> Vec<Kill> {
        run_on(raw, None)
    }

    fn run_on(raw: &[awpy::Kill], nav: Option<&Nav>) -> Vec<Kill> {
        let live = [Live {
            round: 1,
            start: 0,
            end: 1000,
            stop: 1100,
        }];
        let snapshots = raw.iter().map(|k| (k.tick - 1, snapshot())).collect();
        kills(
            raw,
            &snapshots,
            &live,
            &Places::default(),
            &Routes::new(nav),
            64.0,
        )
    }

    fn player(id: u64, kills: &[Kill]) -> PlayerStats {
        let round = Round {
            num: 1,
            winner: 0,
            winner_side: Side::T,
            reason: String::new(),
            start_tick: 0,
            end_tick: 1000,
        };
        let mut player = PlayerStats {
            steam_id: id,
            ..Default::default()
        };
        count_for(&mut player, kills, &[round]);
        player
    }

    #[test]
    fn a_trade_is_credited_to_the_trader_only() {
        // Exactly 5 seconds later.
        let kills = run(&[kill(100, (11, CT), (1, T)), kill(420, (2, T), (11, CT))]);

        assert_eq!(kills[0].traded_by, Some(2));
        assert_eq!(kills[0].could_trade, [2]);
        assert_eq!(kills[0].unused, ["flash", "flash"]);
        assert!(kills[0].opening && !kills[1].opening);

        let victim = player(1, &kills);
        assert_eq!(victim.traded_deaths, Ratio { good: 1, all: 1 });
        assert_eq!(victim.utility.died_with_utility, Ratio { good: 1, all: 1 });
        assert_eq!(victim.opening_duels, Ratio { good: 0, all: 1 });
        assert_eq!(victim.won_after_opening_death, Ratio { good: 1, all: 1 });
        assert_eq!(player(2, &kills).trade_kills, Ratio { good: 1, all: 1 });
        assert_eq!(player(3, &kills).trade_kills.all, 0);
        assert_eq!(
            player(11, &kills).won_after_opening_kill,
            Ratio { good: 0, all: 1 }
        );
    }

    #[test]
    fn a_teammate_who_has_to_walk_around_could_not_trade() {
        let square = |area_id, x: f32, y: f32, connections: &[u32]| {
            let corners = [(-50.0, -50.0), (50.0, -50.0), (50.0, 50.0), (-50.0, 50.0)];
            NavArea {
                area_id,
                hull_index: 0,
                dynamic_attribute_flags: 0,
                corners: corners.map(|(dx, dy)| [x + dx, y + dy, 0.0]).into(),
                connections: connections.into(),
                ladders_above: Vec::new(),
                ladders_below: Vec::new(),
            }
        };
        // Player 1 dies on the first square, player 2 stands on the second.
        let could_trade = |ways: [&[u32]; 3]| {
            let [a, b, c] = ways;
            let nav = Nav::from_areas(vec![
                square(1, 0.0, 0.0, a),
                square(2, 900.0, 0.0, b),
                square(3, 450.0, 1500.0, c),
            ]);
            run_on(&[kill(100, (11, CT), (1, T))], Some(&nav))[0]
                .could_trade
                .clone()
        };
        assert_eq!(could_trade([&[2], &[1], &[]]), [2]);
        assert!(could_trade([&[3], &[3], &[1, 2]]).is_empty());
        assert!(could_trade([&[], &[], &[]]).is_empty());
    }

    #[test]
    fn late_far_and_faster_teammates() {
        // One tick too late: player 2 missed the chance.
        let kills = run(&[kill(100, (11, CT), (1, T)), kill(421, (2, T), (11, CT))]);
        assert_eq!(kills[0].traded_by, None);
        assert_eq!(player(2, &kills).trade_kills, Ratio { good: 0, all: 1 });
        assert_eq!(player(1, &kills).traded_deaths, Ratio { good: 0, all: 1 });

        // Player 3 trades from far away, so player 2 missed nothing.
        let kills = run(&[kill(100, (11, CT), (1, T)), kill(200, (3, T), (11, CT))]);
        assert_eq!(kills[0].could_trade, [2, 3]);
        assert_eq!(player(3, &kills).trade_kills, Ratio { good: 1, all: 1 });
        assert_eq!(player(2, &kills).trade_kills.all, 0);

        // Team kills and deaths after the round are neither duels nor trades.
        let kills = run(&[kill(100, (2, T), (1, T)), kill(1050, (11, CT), (2, T))]);
        assert!(kills.iter().all(|k| !k.opening && k.could_trade.is_empty()));
    }
}
