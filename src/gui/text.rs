//! Words and numbers the way the window shows them.

use std::time::{SystemTime, UNIX_EPOCH};

use crate::model::{Match, Round, Side};

pub fn side_name(side: Side) -> &'static str {
    match side {
        Side::T => "T",
        Side::Ct => "CT",
    }
}

pub fn player_name(m: &Match, id: u64) -> &str {
    let player = m.players().find(|p| p.steam_id == id);
    player.map_or("unknown player", |p| p.name.as_str())
}

pub fn weapon_name(weapon: &str) -> String {
    let name = match weapon {
        "ak47" => "AK-47",
        "m4a1" => "M4A4",
        "m4a1_silencer" => "M4A1-S",
        "galilar" => "Galil AR",
        "famas" => "FAMAS",
        "aug" => "AUG",
        "sg556" => "SG 553",
        "awp" => "AWP",
        "ssg08" => "SSG 08",
        "usp_silencer" => "USP-S",
        "hkp2000" => "P2000",
        "glock" => "Glock-18",
        "deagle" => "Desert Eagle",
        "tec9" => "Tec-9",
        "elite" => "Dual Berettas",
        "taser" => "Zeus",
        "hegrenade" => "HE grenade",
        "smokegrenade" => "Smoke",
        "flashbang" => "Flashbang",
        "molotov" => "Molotov",
        "incgrenade" | "incendiary" => "Incendiary",
        "decoy" => "Decoy",
        "inferno" => "Fire",
        "planted_c4" | "c4" => "Bomb",
        "fiveseven" => "Five-SeveN",
        "mac10" => "MAC-10",
        "bizon" => "PP-Bizon",
        "nova" => "Nova",
        "negev" => "Negev",
        w if w.contains("knife") || w.contains("bayonet") => "Knife",
        other => return other.to_uppercase(),
    };
    name.to_owned()
}

pub fn reason(r: &Round) -> String {
    match r.reason.as_str() {
        "target_bombed" => "bomb exploded".to_owned(),
        "bomb_defused" => "bomb defused".to_owned(),
        "ct_win" | "terrorists_win" => "team eliminated".to_owned(),
        "target_saved" => "time ran out".to_owned(),
        other => other.replace('_', " "),
    }
}

/// Minutes and seconds.
pub fn time(secs: f32) -> String {
    format!("{}:{:02}", secs as i32 / 60, secs as i32 % 60)
}

/// Time since the freeze ended.
pub fn clock(m: &Match, round: i32, tick: i32) -> String {
    let start = m.rounds.iter().find(|r| r.num == round);
    let ticks = start.map_or(0, |r| (tick - r.start_tick).max(0));
    time(ticks as f32 / m.tick_rate)
}

/// "de_nuke" reads as "Nuke".
pub fn map_name(map: &str) -> String {
    if map == "de_cbble" {
        return "Cobblestone".to_owned();
    }
    let name = map.split_once('_').map_or(map, |(_, n)| n);
    let mut words = name.replace('_', " ");
    if let Some(first) = words.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    words
}

pub fn age(unix_secs: u64) -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    let hours = now.map_or(0, |d| d.as_secs().saturating_sub(unix_secs) / 3600);
    match hours / 24 {
        0 if hours == 0 => "just now".to_owned(),
        0 if hours == 1 => "1 hour ago".to_owned(),
        0 => format!("{hours} hours ago"),
        1 => "1 day ago".to_owned(),
        days @ 2..60 => format!("{days} days ago"),
        days => format!("{} months ago", days / 30),
    }
}

/// From the side of the player: us, them.
pub fn score(m: &Match, player: Option<u64>) -> [u32; 2] {
    let ours = player.and_then(|id| m.team_of(id)).unwrap_or(0);
    [m.teams[ours].score, m.teams[1 - ours].score]
}
