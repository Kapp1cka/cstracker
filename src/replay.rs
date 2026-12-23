//! Where everybody was, for the 2D replay. Read from the demo when needed,
//! because saving it would take more space than all the stats.

use std::{collections::HashMap, path::Path, thread};

use anyhow::{Result, anyhow};
use awpy::{BombEvent, Fire, Parser, PlayerState, Smoke};

use crate::model::Side;

/// Positions are kept for every fourth tick, 16 times a second.
const STEP: i32 = 4;
/// Shown after a round is decided.
const AFTER_SECS: f32 = 4.0;
/// A bomb explodes this long after the plant.
pub const FUSE_SECS: f32 = 40.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Frame {
    pub pos: [f32; 3],
    pub yaw: f32,
    pub side: Side,
    pub health: i32,
    pub armor: i32,
    pub helmet: bool,
    pub kit: bool,
    pub bomb: bool,
    pub money: i32,
    pub weapon: &'static str,
    pub blinded: bool,
    pub defusing: bool,
    /// Units per second.
    pub speed: f32,
    pub sneaking: bool,
}

pub struct Flight {
    pub kind: String,
    pub side: Option<Side>,
    pub path: Vec<(i32, [f32; 3])>,
}

pub struct Shot {
    pub tick: i32,
    pub player: u64,
}

pub struct Replay {
    /// First and last tick of each round in the match.
    pub rounds: Vec<[i32; 2]>,
    pub flights: Vec<Flight>,
    pub smokes: Vec<Smoke>,
    pub fires: Vec<Fire>,
    pub bomb: Vec<BombEvent>,
    pub shots: Vec<Shot>,
    first: i32,
    /// `None` while dead.
    players: HashMap<u64, Vec<Option<Frame>>>,
}

#[derive(Default)]
struct Rows(Vec<(i32, u64, Frame)>);

impl Extend<PlayerState> for Rows {
    fn extend<I: IntoIterator<Item = PlayerState>>(&mut self, states: I) {
        self.0.extend(states.into_iter().filter_map(|p| {
            let frame = Frame {
                pos: [p.x?, p.y?, p.z?],
                yaw: p.yaw,
                side: p.side.and_then(Side::parse)?,
                health: p.health,
                armor: p.armor,
                helmet: p.has_helmet,
                kit: p.has_defuser,
                bomb: p.has_bomb,
                money: p.money,
                weapon: p.active_weapon.unwrap_or_default(),
                blinded: p.is_blinded,
                defusing: p.is_defusing,
                speed: p.velocity.unwrap_or_default(),
                sneaking: p.is_walking || p.is_crouched || p.is_jumping,
            };
            let id = p.steamid.filter(|&id| id != 0 && p.health > 0)?;
            Some((p.tick, id, frame))
        }));
    }
}

impl Replay {
    /// `spans` are the first and last ticks of the rounds in the match.
    pub fn load(demo: &Path, spans: &[[i32; 2]], tick_rate: f32) -> Result<Self> {
        let after = (AFTER_SECS * tick_rate) as i32;
        let rounds: Vec<[i32; 2]> = spans
            .iter()
            .map(|&[start, end]| [start, end + after])
            .collect();
        let (Some(&[first, _]), Some(&[_, last])) = (rounds.first(), rounds.last()) else {
            return Err(anyhow!("this match has no rounds"));
        };
        let ticks = rounds
            .iter()
            // Begins one step early, a round can start between two of them.
            .flat_map(|&[from, to]| (from - STEP + 1..=to).filter(|t| (t - first) % STEP == 0))
            .collect();

        let parser = Parser::from_file(demo)?;
        let (rows, projectiles, events) = thread::scope(|s| {
            let projectiles = s.spawn(|| parser.projectiles());
            let events = s.spawn(|| parser.event_datasets());
            let rows = parser.snapshots_query_chunks::<Rows>(None, &ticks, first, last);
            (rows, projectiles.join(), events.join())
        });
        let crashed = |_| anyhow!("cannot read the demo");
        let (projectiles, events) = (projectiles.map_err(crashed)??, events.map_err(crashed)??);

        let len = ((last - first) / STEP + 1) as usize;
        let mut players: HashMap<u64, Vec<Option<Frame>>> = HashMap::new();
        for (tick, id, frame) in rows?.into_iter().flat_map(|r| r.0) {
            let track = players.entry(id).or_insert_with(|| vec![None; len]);
            track[((tick - first) / STEP) as usize] = Some(frame);
        }

        let mut flights: Vec<Flight> = Vec::new();
        let mut flying = HashMap::new();
        for g in projectiles.grenades {
            let key = (g.entity_id, g.entity_serial, g.start_tick);
            let index = *flying.entry(key).or_insert_with(|| {
                flights.push(Flight {
                    kind: g.grenade_type.clone(),
                    side: g.thrower_side.as_deref().and_then(Side::parse),
                    path: Vec::new(),
                });
                flights.len() - 1
            });
            flights[index].path.push((g.tick, [g.x, g.y, g.z]));
        }
        let shots = events.shots.iter().filter(|s| {
            let weapon = s.weapon.as_str();
            !["knife", "grenade", "flashbang", "molotov", "decoy"]
                .iter()
                .any(|quiet| weapon.contains(quiet))
        });
        Ok(Self {
            rounds,
            flights,
            smokes: projectiles.smokes,
            fires: projectiles.fires,
            shots: shots
                .filter_map(|s| {
                    Some(Shot {
                        tick: s.tick,
                        player: s.steamid?,
                    })
                })
                .collect(),
            bomb: events.bomb,
            first,
            players,
        })
    }

    /// Everyone alive at a moment between two ticks, gliding between the
    /// positions that were kept.
    pub fn at(&self, tick: f32) -> Vec<(u64, Frame)> {
        let place = (tick - self.first as f32) / STEP as f32;
        let index = place.max(0.0) as usize;
        let part = place.fract().max(0.0);
        let mut alive: Vec<(u64, Frame)> = self
            .players
            .iter()
            .filter_map(|(&id, track)| {
                let now = (*track.get(index)?)?;
                let next = track.get(index + 1).copied().flatten().unwrap_or(now);
                Some((id, glide(now, next, part)))
            })
            .collect();
        alive.sort_unstable_by_key(|(id, _)| *id);
        alive
    }

    /// When the defuse that runs at `tick` was started.
    pub fn defusing_since(&self, id: u64, tick: f32) -> Option<i32> {
        let track = self.players.get(&id)?;
        let now = ((tick as i32 - self.first) / STEP).max(0) as usize;
        let earlier = track.get(..=now)?.iter().rev();
        let steps = earlier.take_while(|f| f.is_some_and(|f| f.defusing));
        Some(self.first + (now as i32 + 1 - steps.count() as i32) * STEP)
    }

    /// The last state of a player in this round, also after death.
    pub fn last_seen(&self, id: u64, round: usize, tick: f32) -> Option<Frame> {
        let track = self.players.get(&id)?;
        let index = |tick: i32| ((tick - self.first) / STEP).max(0) as usize;
        let from = index(self.rounds.get(round)?[0]);
        let to = index(tick as i32).min(track.len().saturating_sub(1));
        track.get(from..=to)?.iter().rev().flatten().next().copied()
    }
}

fn glide(now: Frame, next: Frame, part: f32) -> Frame {
    let mix = |a: f32, b: f32| a + (b - a) * part;
    // The short way around the circle.
    let turn = (next.yaw - now.yaw + 540.0).rem_euclid(360.0) - 180.0;
    Frame {
        pos: [0, 1, 2].map(|i| mix(now.pos[i], next.pos[i])),
        yaw: now.yaw + turn * part,
        ..now
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn players_glide_and_disappear_when_dead() {
        let frame = |x: f32, yaw: f32| Frame {
            pos: [x, 0.0, 0.0],
            yaw,
            side: Side::T,
            health: 100,
            armor: 0,
            helmet: false,
            kit: false,
            bomb: false,
            money: 0,
            weapon: "ak47",
            blinded: false,
            defusing: false,
            speed: 0.0,
            sneaking: false,
        };
        let track = vec![Some(frame(0.0, 170.0)), Some(frame(8.0, -170.0)), None];
        let replay = Replay {
            rounds: vec![[100, 108]],
            flights: Vec::new(),
            smokes: Vec::new(),
            fires: Vec::new(),
            bomb: Vec::new(),
            shots: Vec::new(),
            first: 100,
            players: HashMap::from([(1, track)]),
        };
        let (_, half) = replay.at(102.0)[0];
        assert_eq!((half.pos[0], half.yaw), (4.0, 180.0));
        assert!(replay.at(108.0).is_empty() && replay.at(500.0).is_empty());
        assert_eq!(replay.last_seen(1, 0, 108.0).unwrap().pos[0], 8.0);
    }
}
