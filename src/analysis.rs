use std::{
    collections::{HashMap, HashSet},
    path::Path,
};

use anyhow::Result;
use awpy::{
    Damage, Fire,
    stats::{PlayerStatsAccumulator, kill_assists},
};

use crate::{
    aim::{Live, aim, round_at},
    highlights::{Events, highlights},
    impact::impact,
    kills::{Snapshots, count_for, kills},
    maps::{self, Places},
    model::{Match, PlayerStats, Round, Side, Smoke, Team},
    utility::utility,
    vision::World,
    win_chance::Routes,
};

type Roster = HashMap<u64, Side>;

/// Map geometry is downloaded to `maps_dir` when missing.
pub fn analyze(path: &Path, maps_dir: &Path) -> Result<Match> {
    let parser = awpy::Parser::from_file(path)?;
    let map = parser.file_header()?.map_name.unwrap_or_default();

    let tick_rate = parser.tickrate();
    let all_rounds = parser.rounds()?;
    let mut events = parser.event_datasets()?;
    credit_fires(&mut events.damages, &parser.fires()?);
    let smokes = parser.smokes()?;

    let raw_rounds: Vec<_> = all_rounds.iter().filter(|r| !r.is_knife_round).collect();
    let (live, reasons): (Vec<Live>, Vec<&str>) = raw_rounds
        .iter()
        .filter_map(|r| {
            let live = Live {
                round: r.round_num,
                start: r.freeze_end_tick?,
                end: r.end_tick,
                stop: r.official_end_tick.unwrap_or(r.end_tick),
            };
            Some((live, r.reason_name.as_str()))
        })
        .unzip();
    let smoke_list = smokes
        .iter()
        .filter_map(|s| {
            Some(Smoke {
                round: round_at(&live, s.start_tick)?.round,
                thrower: s.thrower_steamid?,
                side: s.thrower_side.as_deref().and_then(Side::parse)?,
                tick: s.start_tick,
                pos: [s.x, s.y, s.z],
            })
        })
        .collect();
    let (duels, mut aim_stats) = match (live.first(), live.last(), maps::load_mesh(maps_dir, &map)?)
    {
        (Some(first), Some(last), Some(mesh)) => {
            let world = World::load(&parser, mesh, smokes, first.start, last.stop)?;
            aim(&world, &events.shots, &events.damages, &live, tick_rate)
        }
        _ => Default::default(),
    };

    let ticks: Vec<i32> = raw_rounds
        .iter()
        .map(|r| r.freeze_end_tick.unwrap_or(r.end_tick))
        .collect();
    let mut wanted: HashSet<i32> = ticks.iter().copied().collect();
    wanted.extend(events.kills.iter().map(|k| k.tick - 1));
    wanted.extend(events.bomb.iter().map(|b| b.tick));
    let mut snapshots = Snapshots::new();
    if let (Some(&first), Some(&last)) = (wanted.iter().min(), wanted.iter().max()) {
        for p in parser.snapshots_query(None, &wanted, first, last)? {
            if let Some(id) = p.steamid.filter(|&id| id != 0) {
                snapshots.entry(p.tick).or_default().insert(id, p);
            }
        }
    }
    let rosters: Vec<Roster> = ticks
        .iter()
        .map(|tick| {
            let players = snapshots.get(tick).into_iter().flatten();
            players
                .filter_map(|(&id, p)| Some((id, p.side.and_then(Side::parse)?)))
                .collect()
        })
        .collect();
    let (team_of, team0_sides) = assign_teams(&rosters);

    let mut teams = [Team::default(), Team::default()];
    let mut rounds = Vec::with_capacity(raw_rounds.len());
    let mut played = Vec::with_capacity(raw_rounds.len());
    for ((r, team0_side), roster) in raw_rounds.into_iter().zip(team0_sides).zip(rosters) {
        let Some(winner_side) = Side::parse(&r.winner_side) else {
            continue;
        };
        played.push(roster);
        let winner = usize::from(winner_side != team0_side);
        teams[winner].score += 1;
        rounds.push(Round {
            num: r.round_num,
            winner,
            winner_side,
            reason: r.reason_name.clone(),
            start_tick: r.freeze_end_tick.unwrap_or(r.end_tick),
            end_tick: r.end_tick,
        });
    }
    let places = Places::load(maps_dir, &map)?;
    let nav = maps::load_nav(maps_dir, &map)?;
    let routes = Routes::new(nav.as_ref());
    let kills = kills(
        &events.kills,
        &snapshots,
        &live,
        &places,
        &routes,
        tick_rate,
    );
    let assists = kill_assists(&events.kills, &events.blinds, &all_rounds, tick_rate);
    let impacts = impact(
        &parser,
        &map,
        nav.as_ref(),
        &events,
        &assists,
        &live,
        &reasons,
    )?;
    let happened = Events {
        rounds: &rounds,
        rosters: &played,
        kills: &kills,
        shots: &events.shots,
        damages: &events.damages,
        bomb: &events.bomb,
        snapshots: &snapshots,
        tick_rate,
    };
    let highlights = highlights(&happened, |player, round| {
        let shares = impacts
            .iter()
            .filter(|i| i.player == player && i.round == round);
        shares.map(|i| i.points).sum()
    });
    let mut utility = utility(&events.shots, &events.blinds, &events.damages, &live);

    // Unlike `Parser::player_stats`, this drops deaths after the last round,
    // which are only players leaving the server.
    let mut stats = PlayerStatsAccumulator::default();
    stats.add_part(&events, &all_rounds, tick_rate, true);
    for stats in stats.finish() {
        if let Some(&team) = team_of.get(&stats.steamid) {
            let mut player = PlayerStats {
                steam_id: stats.steamid,
                name: stats.name,
                kills: stats.kills,
                deaths: stats.deaths,
                assists: stats.assists,
                flash_assists: stats.flash_assists,
                adr: stats.adr,
                aim: aim_stats.remove(&stats.steamid),
                utility: utility.remove(&stats.steamid).unwrap_or_default(),
                ..Default::default()
            };
            count_for(&mut player, &kills, &rounds);
            teams[team].players.push(player);
        }
    }
    for team in &mut teams {
        team.players.sort_by_key(|p| std::cmp::Reverse(p.kills));
    }

    Ok(Match {
        map,
        tick_rate,
        teams,
        rounds,
        duels,
        kills,
        smokes: smoke_list,
        impacts,
        highlights,
    })
}

/// The game names no attacker when a fire burns someone after its thrower died.
/// Credit the thrower of the nearest fire burning at that moment.
fn credit_fires(damages: &mut [Damage], fires: &[Fire]) {
    for d in damages {
        if d.weapon != "inferno" || d.attacker_steamid.is_some() {
            continue;
        }
        let (Some(x), Some(y), Some(z)) = (d.victim_x, d.victim_y, d.victim_z) else {
            continue;
        };
        let distance = |f: &Fire| (f.x - x).powi(2) + (f.y - y).powi(2) + (f.z - z).powi(2);
        let nearest = fires
            .iter()
            .filter(|f| (f.start_tick..=f.end_tick).contains(&d.tick))
            .min_by(|a, b| distance(a).total_cmp(&distance(b)));
        if let Some(fire) = nearest {
            d.attacker_steamid = fire.thrower_steamid;
            d.attacker_name.clone_from(&fire.thrower_name);
            d.attacker_side.clone_from(&fire.thrower_side);
        }
    }
}

/// Follow the two teams through side swaps and substitutions. Returns each
/// player's team (0 started on T) and the side team 0 played in every round.
fn assign_teams(rosters: &[Roster]) -> (HashMap<u64, usize>, Vec<Side>) {
    let mut team_of = HashMap::new();
    let mut team0_side = Side::T;
    let mut sides = Vec::with_capacity(rosters.len());
    for roster in rosters {
        let known = roster
            .iter()
            .filter_map(|(id, &side)| Some((*team_of.get(id)?, side)));
        // Positive when known players say team 0 is on T, zero keeps the last side.
        let vote: i32 = known
            .map(|(team, side)| {
                if (team == 0) == (side == Side::T) {
                    1
                } else {
                    -1
                }
            })
            .sum();
        if vote != 0 {
            team0_side = if vote > 0 { Side::T } else { Side::Ct };
        }
        for (&id, &side) in roster {
            team_of.entry(id).or_insert(usize::from(side != team0_side));
        }
        sides.push(team0_side);
    }
    (team_of, sides)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn teams_survive_halftime_and_substitution() {
        let first = Roster::from([(1, Side::T), (2, Side::T), (11, Side::Ct), (12, Side::Ct)]);
        // Sides swap, and 3 replaces 2 in the same round.
        let second = Roster::from([(1, Side::Ct), (3, Side::Ct), (11, Side::T), (12, Side::T)]);

        let (team_of, sides) = assign_teams(&[first.clone(), second, Roster::new(), first]);

        assert_eq!(sides, [Side::T, Side::Ct, Side::Ct, Side::T]);
        assert_eq!((team_of[&1], team_of[&2], team_of[&3]), (0, 0, 0));
        assert_eq!((team_of[&11], team_of[&12]), (1, 1));
    }
}
