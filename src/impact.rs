//! Win Probability Added: every change of the round's win chance is shared out
//! among the players who caused it. A port of awpy 3.7.0's `_wpa.py`.

use std::collections::{BTreeMap, HashMap, HashSet};

use anyhow::Result;
use awpy::{Nav, Parser, datasets::EventDatasets, stats::KillAssisters};

use crate::{
    aim::Live,
    model::{Cause, Impact, Side},
    win_chance::WinChance,
};

/// Of the killer's share, for teammates who blinded the victim.
const FLASH_SHARE: f64 = 0.25;
/// Of the trader's share, for the teammate whose death was traded.
const TRADE_SHARE: f64 = 0.5;

/// Damage or a kill between enemies.
struct Attack<'a> {
    tick: i32,
    attacker: u64,
    attacker_side: Side,
    victim: u64,
    victim_side: Side,
    kill: Option<Killed<'a>>,
}

struct Killed<'a> {
    /// Tick of the teammate's death that this kill avenges, and who that was.
    trades: Option<(i32, u64)>,
    assists: &'a KillAssisters<'a>,
}

enum Ending {
    Defuse,
    Explosion,
    Clock,
    Kill { attacker: u64, victim: u64 },
}

/// The event that settled a round.
struct Decision {
    tick: i32,
    winner: Side,
    ending: Ending,
}

/// `reasons` says how each of the `live` rounds ended, `assists` belong to the
/// kills in `events`.
pub fn impact(
    parser: &Parser,
    map: &str,
    nav: Option<&Nav>,
    events: &EventDatasets,
    assists: &[KillAssisters],
    live: &[Live],
    reasons: &[&str],
) -> Result<Vec<Impact>> {
    let attacks = attacks(events, assists);
    let mut ticks: HashSet<i32> = attacks.iter().map(|a| a.tick).collect();
    ticks.extend(events.bomb.iter().map(|b| b.tick));
    ticks.extend(events.kills.iter().map(|k| k.tick));
    ticks.extend(live.iter().map(|r| r.end));
    ticks.extend(ticks.clone().iter().map(|t| t - 1));
    ticks.extend(live.iter().map(|r| r.start));
    ticks.retain(|t| live.iter().any(|r| (r.start..=r.end).contains(t)));
    let chance = WinChance::load(parser, map, nav, live, &events.bomb, &ticks)?;

    let mut impacts = Vec::new();
    for (round, reason) in live.iter().zip(reasons) {
        let mut shares = Shares {
            round: round.round,
            impacts: &mut impacts,
        };
        share_round(&mut shares, &chance, events, &attacks, round, reason);
    }
    Ok(impacts)
}

fn share_round(
    shares: &mut Shares,
    chance: &WinChance,
    events: &EventDatasets,
    attacks: &[Attack],
    round: &Live,
    reason: &str,
) {
    let decision = decision(chance, events, round, reason);
    let decided = decision.as_ref().map(|d| d.tick);
    let played = |tick: i32| tick > round.start && tick <= decided.unwrap_or(round.end);

    let mut fights: BTreeMap<i32, Vec<&Attack>> = BTreeMap::new();
    for attack in attacks.iter().filter(|a| played(a.tick)) {
        fights.entry(attack.tick).or_default().push(attack);
    }
    let mut plants = events.bomb.iter().filter(|b| b.event == "finish_plant");
    let plant = plants
        .find(|b| played(b.tick))
        .filter(|b| Some(b.tick) != decided);
    for tick in plant.map(|b| b.tick).into_iter().chain(decided) {
        fights.entry(tick).or_default();
    }

    let mut last_scored = round.start;
    let mut losses = HashMap::new();
    for (tick, mut fight) in fights {
        let decision = decision.as_ref().filter(|d| d.tick == tick);
        let after = match decision {
            Some(d) => Some(f64::from(u8::from(d.winner == Side::Ct))),
            None => chance.ct_at(tick),
        };
        let before = match decision {
            // Nobody did anything at that moment, the clock was running all along.
            Some(d) if matches!(d.ending, Ending::Clock) => last_scored,
            _ => tick - 1,
        };
        let (Some(after), Some(before)) = (after, chance.ct_at(before)) else {
            continue;
        };
        last_scored = tick;
        // Percentage points gained by CT.
        let swing = (after - before) * 100.0;

        let everyone = |tick, side| -> Vec<u64> {
            let ids = chance.players(tick, side).filter_map(|p| p.steamid);
            ids.filter(|&id| id != 0).collect()
        };
        let survivors = |tick, side| -> Vec<u64> {
            let alive = chance.players(tick, side).filter(|p| p.health > 0);
            let ids = alive.filter_map(|p| p.steamid);
            ids.filter(|&id| id != 0).collect()
        };
        match decision.map(|d| &d.ending) {
            Some(Ending::Explosion) => {
                // The blast itself kills, so look just before it.
                let [ct, t] = [Side::Ct, Side::T].map(|side| survivors(tick - 1, side));
                shares.both(tick, Cause::Bomb, swing, &ct, &t);
            }
            Some(Ending::Clock) => {
                let [ct, t] = [Side::Ct, Side::T].map(|side| survivors(tick, side));
                shares.both(tick, Cause::Clock, swing, &ct, &t);
            }
            Some(Ending::Defuse) => {
                let [ct, t] = [Side::Ct, Side::T].map(|side| everyone(tick, side));
                shares.both(tick, Cause::Bomb, swing, &ct, &t);
            }
            Some(&Ending::Kill { attacker, victim }) => {
                fight.retain(|a| a.kill.is_some() && (a.attacker, a.victim) == (attacker, victim));
                share_fight(shares, round, tick, swing, &fight, &mut losses);
            }
            None => match plant.filter(|p| p.tick == tick) {
                Some(plant) => {
                    // With shots on the same tick nobody can tell what did it.
                    let mixed = events.kills.iter().any(|k| k.tick == tick)
                        || events.damages.iter().any(|d| d.tick == tick);
                    let planter = plant.steamid.filter(|&id| id != 0);
                    if let (false, Some(planter)) = (mixed, planter) {
                        // shortcut: awpy gives up to half of the planter's share
                        // to teammates who covered the site. Port `_plant_support`
                        // if plants ever look overrated.
                        let ct = everyone(tick, Side::Ct);
                        shares.both(tick, Cause::Bomb, swing, &ct, &[planter]);
                    }
                }
                None => share_fight(shares, round, tick, swing, &fight, &mut losses),
            },
        }
    }
}

/// Kills replace damage of the same attacker, victim and tick.
fn attacks<'a>(events: &EventDatasets, assists: &'a [KillAssisters<'a>]) -> Vec<Attack<'a>> {
    let pair = |attacker: Option<u64>,
                side: &Option<String>,
                victim,
                victim_side: &Option<String>| {
        let parse = |side: &Option<String>| side.as_deref().and_then(Side::parse);
        let (attacker, side) = (attacker.filter(|&id| id != 0)?, parse(side)?);
        let (victim, victim_side) = (Option::filter(victim, |&id| id != 0)?, parse(victim_side)?);
        (attacker != victim && side != victim_side).then_some((attacker, side, victim, victim_side))
    };
    let damages = events.damages.iter().map(|d| {
        let pair = pair(
            d.attacker_steamid,
            &d.attacker_side,
            d.victim_steamid,
            &d.victim_side,
        );
        (d.tick, pair, None)
    });
    let kills = events.kills.iter().zip(assists).map(|(k, assists)| {
        let pair = pair(
            k.attacker_steamid,
            &k.attacker_side,
            k.victim_steamid,
            &k.victim_side,
        );
        let trades = k.traded_death_tick.zip(k.traded_steamid);
        (k.tick, pair, Some(Killed { trades, assists }))
    });
    let mut attacks = BTreeMap::new();
    for (tick, pair, kill) in damages.chain(kills) {
        if let Some((attacker, attacker_side, victim, victim_side)) = pair {
            let attack = Attack {
                tick,
                attacker,
                attacker_side,
                victim,
                victim_side,
                kill,
            };
            attacks.insert((tick, attacker, victim), attack);
        }
    }
    attacks.into_values().collect()
}

fn decision(
    chance: &WinChance,
    events: &EventDatasets,
    round: &Live,
    reason: &str,
) -> Option<Decision> {
    let played = |tick: i32| tick > round.start && tick <= round.end;
    let mut bomb = events.bomb.iter();
    if let Some(defuse) = bomb.find(|b| b.event == "defuse" && played(b.tick)) {
        return Some(Decision {
            tick: defuse.tick,
            winner: Side::Ct,
            ending: Ending::Defuse,
        });
    }
    let (winner, ending) = match reason {
        "target_bombed" => (Side::T, Some(Ending::Explosion)),
        "target_saved" => (Side::Ct, Some(Ending::Clock)),
        "ct_win" => (Side::Ct, None),
        "terrorists_win" => (Side::T, None),
        _ => return None,
    };
    if let Some(ending) = ending {
        return Some(Decision {
            tick: round.end,
            winner,
            ending,
        });
    }
    // The last death can also be a suicide or a team kill, which nobody won.
    let side = |name: &Option<String>| name.as_deref().and_then(Side::parse);
    let loser = winner.other();
    let deaths = events.kills.iter().filter(|k| played(k.tick));
    let last = deaths
        .filter(|k| side(&k.victim_side) == Some(loser))
        .max_by_key(|k| k.tick)?;
    let attacker = last.attacker_steamid.filter(|&id| id != 0)?;
    let victim = last.victim_steamid.filter(|&id| id != 0)?;
    let wiped = || {
        let mut players = chance.players(last.tick, loser).peekable();
        players.peek().is_some() && players.all(|p| p.health <= 0)
    };
    (side(&last.attacker_side) == Some(winner) && (last.tick == round.end || wiped())).then_some(
        Decision {
            tick: last.tick,
            winner,
            ending: Ending::Kill { attacker, victim },
        },
    )
}

/// `losses` remembers what each death cost, by tick, killer and victim.
fn share_fight(
    shares: &mut Shares,
    round: &Live,
    tick: i32,
    swing: f64,
    fight: &[&Attack],
    losses: &mut HashMap<(i32, u64, u64), f64>,
) {
    let gaining = if swing > 0.0 { Side::Ct } else { Side::T };
    let winning = |a: &Attack| a.attacker_side == gaining;
    let share = swing.abs() / fight.iter().filter(|a| winning(a)).count() as f64;
    // An attack that lowered the attacker's chances is worth nothing.
    for attack in fight.iter().filter(|a| winning(a)) {
        debug_assert_ne!(attack.attacker_side, attack.victim_side);
        let trades = attack.kill.as_ref().and_then(|k| k.trades);
        let trades = trades.filter(|&(death, _)| (round.start..tick).contains(&death));
        let cause = if trades.is_some() {
            Cause::Trade
        } else {
            Cause::Fight
        };
        shares.add(tick, attack.victim, cause, -share);

        let mut rest = share;
        if let Some(kill) = &attack.kill {
            losses.insert((tick, attack.attacker, attack.victim), share);
            let flashers: Vec<u64> = kill
                .assists
                .iter()
                .filter(|&(&id, &(_, flash))| flash && id != 0)
                .map(|(&id, _)| id)
                .collect();
            if !flashers.is_empty() {
                let pool = share * FLASH_SHARE;
                rest -= pool;
                for &id in &flashers {
                    shares.add(tick, id, Cause::Flash, pool / flashers.len() as f64);
                }
            }
            if let Some((death, teammate)) = trades
                && let Some(&loss) = losses.get(&(death, attack.victim, teammate))
            {
                let recovered = rest.min(loss) * TRADE_SHARE;
                shares.add(tick, teammate, Cause::Trade, recovered);
                rest -= recovered;
            }
        }
        shares.add(tick, attack.attacker, cause, rest);
    }
}

struct Shares<'a> {
    round: i32,
    impacts: &'a mut Vec<Impact>,
}

impl Shares<'_> {
    fn add(&mut self, tick: i32, player: u64, cause: Cause, points: f64) {
        self.impacts.push(Impact {
            round: self.round,
            tick,
            player,
            cause,
            points: points as f32,
        });
    }

    /// Split CT's gain equally on both sides. Without players on one of them
    /// it stays with the teams.
    fn both(&mut self, tick: i32, cause: Cause, swing: f64, ct: &[u64], t: &[u64]) {
        if ct.is_empty() || t.is_empty() {
            return;
        }
        for (side, swing) in [(ct, swing), (t, -swing)] {
            for &id in side {
                self.add(tick, id, cause, swing / side.len() as f64);
            }
        }
    }
}
