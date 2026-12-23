use std::collections::HashMap;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Side {
    T,
    Ct,
}

impl Side {
    pub(crate) fn parse(name: &str) -> Option<Self> {
        match name {
            "terrorist" => Some(Self::T),
            "counter-terrorist" => Some(Self::Ct),
            _ => None,
        }
    }

    pub fn other(self) -> Self {
        match self {
            Self::T => Self::Ct,
            Self::Ct => Self::T,
        }
    }
}

#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Match {
    pub map: String,
    pub tick_rate: f32,
    /// Team 0 started on T, team 1 on CT.
    pub teams: [Team; 2],
    /// Scored rounds only, knife rounds are left out.
    pub rounds: Vec<Round>,
    pub duels: Vec<Duel>,
    pub kills: Vec<Kill>,
    pub smokes: Vec<Smoke>,
    /// Who changed the chance to win a round, and by how much.
    pub impacts: Vec<Impact>,
    /// Best first.
    pub highlights: Vec<Highlight>,
}

impl Match {
    /// Played without full teams, mostly two against two.
    pub fn is_wingman(&self) -> bool {
        self.teams.iter().all(|t| t.players.len() < 5)
    }

    pub fn players(&self) -> impl Iterator<Item = &PlayerStats> {
        self.teams.iter().flat_map(|t| &t.players)
    }

    /// Index into `teams`.
    pub fn team_of(&self, id: u64) -> Option<usize> {
        let has = |t: &Team| t.players.iter().any(|p| p.steam_id == id);
        self.teams.iter().position(has)
    }

    /// First and last tick of every round.
    pub fn spans(&self) -> Vec<[i32; 2]> {
        let span = |r: &Round| [r.start_tick, r.end_tick];
        self.rounds.iter().map(span).collect()
    }

    /// The side a team played in a round.
    pub fn side_of(&self, team: usize, round: &Round) -> Side {
        if round.winner == team {
            round.winner_side
        } else {
            round.winner_side.other()
        }
    }

    /// Percentage points of win chance a player added in one round.
    pub fn points_in(&self, player: u64, round: i32, cause: Option<Cause>) -> f32 {
        let shares = self.impacts.iter().filter(|i| {
            i.player == player && i.round == round && cause.is_none_or(|c| c == i.cause)
        });
        shares.map(|i| i.points).sum()
    }

    /// Win chance the victim's team lost with a death, below zero.
    pub fn cost(&self, k: &Kill) -> Option<f32> {
        let fights = |i: &&Impact| matches!(i.cause, Cause::Fight | Cause::Trade);
        let at_death = self
            .impacts
            .iter()
            .filter(|i| i.tick == k.tick && i.player == k.victim && i.points < 0.0);
        at_death.filter(fights).map(|i| i.points).reduce(f32::min)
    }

    /// `points_in` as an average per round, optionally for one side only.
    pub fn points_per_round(
        &self,
        player: u64,
        side: Option<Side>,
        cause: Option<Cause>,
    ) -> Option<f32> {
        let team = self.team_of(player)?;
        let rounds = self
            .rounds
            .iter()
            .filter(|r| side.is_none_or(|s| s == self.side_of(team, r)));
        let points: Vec<f32> = rounds
            .map(|r| self.points_in(player, r.num, cause))
            .collect();
        (!points.is_empty()).then(|| points.iter().sum::<f32>() / points.len() as f32)
    }
}

#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Team {
    pub score: u32,
    pub players: Vec<PlayerStats>,
}

#[derive(Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PlayerStats {
    pub steam_id: u64,
    pub name: String,
    pub kills: i32,
    pub deaths: i32,
    /// Includes flash assists, like the in-game scoreboard. FACEIT leaves them out.
    pub assists: i32,
    pub flash_assists: i32,
    pub adr: f32,
    /// Missing on maps without published geometry.
    pub aim: Option<AimStats>,
    pub utility: UtilityStats,
    /// Nearby teammates' deaths this player avenged. Leaves out deaths that
    /// another teammate avenged.
    pub trade_kills: Ratio,
    /// Own deaths that a nearby teammate avenged.
    pub traded_deaths: Ratio,
    /// First kills of a round, out of all the first kills and deaths.
    pub opening_duels: Ratio,
    pub won_after_opening_kill: Ratio,
    pub won_after_opening_death: Ratio,
}

/// Players count as flashed only when fully blinded.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct UtilityStats {
    pub flashes: u32,
    pub enemies_flashed: u32,
    /// Includes the thrower.
    pub teammates_flashed: u32,
    /// Average over flashes that hit someone, by the longest blind of each.
    pub enemy_blind_secs: Option<f32>,
    pub teammate_blind_secs: Option<f32>,
    pub hes: u32,
    pub he_damage: u32,
    /// Molotovs and incendiaries.
    pub fires: u32,
    pub fire_damage: u32,
    pub smokes: u32,
    /// Deaths with a grenade left, out of all deaths.
    pub died_with_utility: Ratio,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AimStats {
    pub total: SideAim,
    pub t: SideAim,
    pub ct: SideAim,
    /// Per rifle, accuracy of the first, second, ... bullet of a spray.
    pub spray: HashMap<String, Vec<Ratio>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SideAim {
    /// Enemies hit within a second of spotting them.
    pub duels: u32,
    /// How far the view turned between spotting an enemy and hitting them. Like
    /// `ttd_ms` the average of `duels`.
    pub crosshair_deg: Option<f32>,
    pub ttd_ms: Option<f32>,
    pub counter_strafe: Ratio,
    /// Shots fired with an enemy in view.
    pub accuracy: Ratio,
    pub head_accuracy: Ratio,
    pub spray_accuracy: Ratio,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ratio {
    pub good: u32,
    pub all: u32,
}

impl Ratio {
    pub(crate) fn add(&mut self, good: bool) {
        self.good += u32::from(good);
        self.all += 1;
    }

    pub fn percent(self) -> Option<f32> {
        (self.all > 0).then(|| self.good as f32 * 100.0 / self.all as f32)
    }
}

/// From spotting an enemy to the first hit on them.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct Duel {
    pub round: i32,
    pub attacker: u64,
    pub victim: u64,
    pub attacker_side: Side,
    pub weapon: String,
    pub spotted_tick: i32,
    pub first_hit_tick: i32,
    pub ttd_ms: f32,
    pub crosshair_deg: f32,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct Round {
    pub num: i32,
    /// Index into `Match::teams`.
    pub winner: usize,
    pub winner_side: Side,
    pub reason: String,
    /// End of the freeze time.
    pub start_tick: i32,
    pub end_tick: i32,
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct Kill {
    pub round: i32,
    pub tick: i32,
    /// Can be a teammate or the victim. Missing when nobody caused the death.
    pub killer: Option<u64>,
    pub killer_side: Option<Side>,
    pub assister: Option<u64>,
    pub victim: u64,
    pub victim_side: Side,
    pub weapon: String,
    pub headshot: bool,
    /// First kill of the round.
    pub opening: bool,
    /// Grenades the victim died with.
    pub unused: Vec<String>,
    pub traded_by: Option<u64>,
    /// Teammates close enough to trade, and whoever did.
    pub could_trade: Vec<u64>,
    pub killer_pos: Option<[f32; 3]>,
    pub victim_pos: Option<[f32; 3]>,
    /// The game's name for the place where the victim died.
    pub place: Option<String>,
    pub killer_place: Option<String>,
}

impl Kill {
    pub fn by_enemy(&self) -> bool {
        self.killer_side
            .is_some_and(|side| side != self.victim_side)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Cause {
    /// Damage and kills, for both the attacker and the victim.
    Fight,
    /// The same for kills that avenged a teammate, including the teammate's share.
    Trade,
    /// Blinding the victim of a kill.
    Flash,
    /// Plants, defuses and explosions.
    Bomb,
    /// CT ran down the clock.
    Clock,
}

/// One player's share of a change in the round's win chance.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct Impact {
    pub round: i32,
    pub tick: i32,
    pub player: u64,
    pub cause: Cause,
    /// Percentage points, negative when the player's team lost them.
    pub points: f32,
}

/// Something a player did in one round that is worth a clip.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Highlight {
    pub player: u64,
    pub round: i32,
    /// The first and the last moment that matter.
    pub start: i32,
    pub end: i32,
    pub kills: u32,
    pub headshots: u32,
    pub bullets: u32,
    /// Enemies left when the player was the last one of the winning team.
    pub clutch: Option<u32>,
    /// Defused with enemies alive.
    pub ninja: bool,
    pub won: bool,
    /// Percentage points of win chance the player added in the round.
    pub impact: f32,
    /// Long pauses between `start` and `end`.
    pub quiet: Vec<[i32; 2]>,
}

impl Highlight {
    /// What happened counts most, then how much it mattered and how clean it
    /// was. A round that was lost anyway takes a third away.
    pub fn score(&self) -> f32 {
        let kills = match self.kills {
            5.. => 100.0,
            4 => 60.0,
            3 => 30.0,
            few => few as f32 * 8.0,
        };
        let clutch = self
            .clutch
            .map_or(0.0, |enemies| 30.0 * (enemies as f32 - 1.0));
        let ninja = if self.ninja { 40.0 } else { 0.0 };
        let impact = self.impact.clamp(0.0, 100.0) * 0.2;
        let clean = if self.kills == 0 {
            0.0
        } else {
            let each = 1.0 / self.kills as f32;
            // From one bullet per kill down to ten.
            let bullets = (10.0 - self.bullets.max(1) as f32 * each).clamp(0.0, 9.0) / 9.0;
            10.0 * self.headshots as f32 * each + 10.0 * bullets
        };
        let total = kills + clutch + ninja + impact + clean;
        if self.won { total } else { total * 2.0 / 3.0 }
    }

    /// "ACE, 1v4 clutch"
    pub fn title(&self) -> String {
        let kills = match self.kills {
            5.. => Some("ACE".to_owned()),
            3 | 4 => Some(format!("{}K", self.kills)),
            _ => None,
        };
        let clutch = self.clutch.map(|enemies| format!("1v{enemies} clutch"));
        let ninja = self.ninja.then(|| "ninja defuse".to_owned());
        let parts: Vec<String> = [kills, clutch, ninja].into_iter().flatten().collect();
        let mut title = parts.join(", ");
        if let Some(first) = title.get_mut(..1) {
            first.make_ascii_uppercase();
        }
        title
    }

    /// Parts of the demo to show, with some time around them, in ticks.
    pub fn clip(&self, before: i32, after: i32) -> Vec<[i32; 2]> {
        let mut parts = vec![[self.start - before, self.end + after]];
        for &[from, to] in &self.quiet {
            let last = parts.len() - 1;
            // Only when something is left to cut.
            if from + after < to - before {
                let end = parts[last][1];
                parts[last][1] = from + after;
                parts.push([to - before, end]);
            }
        }
        parts
    }
}

#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub struct Smoke {
    pub round: i32,
    pub thrower: u64,
    pub side: Side,
    /// When and where it popped.
    pub tick: i32,
    pub pos: [f32; 3],
}
