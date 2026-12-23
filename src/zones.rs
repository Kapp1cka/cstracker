//! Groups kills and deaths from many matches by the part of the map.

use std::collections::HashMap;

use crate::model::{Match, Side};

/// A kill or a death of the player.
#[derive(Debug, Clone, PartialEq)]
pub struct Spot<'a> {
    /// Index into the matches that were searched.
    pub game: usize,
    pub round: i32,
    pub tick: i32,
    /// Since the round began.
    pub secs: f32,
    pub side: Side,
    pub death: bool,
    /// A death that nearby teammates did not avenge.
    pub untraded: bool,
    /// Where the player stood.
    pub pos: [f32; 3],
    pub place: Option<&'a str>,
}

#[derive(Debug, Default, PartialEq)]
pub struct Zone<'a> {
    pub name: &'a str,
    pub kills: u32,
    pub deaths: u32,
    pub untraded: u32,
}

pub fn spots<'a>(matches: impl IntoIterator<Item = &'a Match>, player: u64) -> Vec<Spot<'a>> {
    let mut spots = Vec::new();
    for (game, m) in matches.into_iter().enumerate() {
        for k in &m.kills {
            let death = k.victim == player;
            if !death && !(k.killer == Some(player) && k.by_enemy()) {
                continue;
            }
            let (pos, place, side) = if death {
                (k.victim_pos, &k.place, Some(k.victim_side))
            } else {
                (k.killer_pos, &k.killer_place, k.killer_side)
            };
            let round = m.rounds.iter().find(|r| r.num == k.round);
            let (Some(pos), Some(side), Some(round)) = (pos, side, round) else {
                continue;
            };
            spots.push(Spot {
                game,
                round: k.round,
                tick: k.tick,
                secs: (k.tick - round.start_tick) as f32 / m.tick_rate,
                side,
                death,
                untraded: death && k.traded_by.is_none() && !k.could_trade.is_empty(),
                pos,
                place: place.as_deref(),
            });
        }
    }
    spots
}

/// Where the player dies most comes first.
pub fn zones<'a>(spots: &[Spot<'a>]) -> Vec<Zone<'a>> {
    let mut zones: HashMap<&str, Zone> = HashMap::new();
    for s in spots {
        let Some(name) = s.place else {
            continue;
        };
        let zone = zones.entry(name).or_default();
        zone.name = name;
        zone.kills += u32::from(!s.death);
        zone.deaths += u32::from(s.death);
        zone.untraded += u32::from(s.untraded);
    }
    let mut zones: Vec<Zone> = zones.into_values().collect();
    zones.sort_by_key(|z| (std::cmp::Reverse(z.deaths), z.kills, z.name));
    zones
}

/// "BombsiteA" reads as "Bombsite A" and "TSideUpper" as "T side upper".
pub fn place_name(name: &str) -> String {
    if name == "SnipersNest" {
        return "Window".to_owned();
    }
    let letters: Vec<char> = name.chars().collect();
    let mut text = String::new();
    for (i, &c) in letters.iter().enumerate() {
        let after_word = i > 0 && !letters[i - 1].is_uppercase();
        let starts_word = letters.get(i + 1).is_some_and(|next| next.is_lowercase());
        if c.is_uppercase() && i > 0 && (after_word || starts_word) {
            text.push(' ');
            text.push(if starts_word {
                c.to_ascii_lowercase()
            } else {
                c
            });
        } else {
            text.push(c);
        }
    }
    text.replace("Topof ", "Top of ")
        .replace("Backof ", "Back of ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn place_names_are_readable() {
        let names = [
            "BombsiteA",
            "TSideUpper",
            "CTSpawn",
            "TopofMid",
            "SnipersNest",
        ];
        let readable = [
            "Bombsite A",
            "T side upper",
            "CT spawn",
            "Top of mid",
            "Window",
        ];
        assert_eq!(names.map(place_name), readable);
    }

    #[test]
    fn zones_count_untraded_deaths() {
        let spot = |place, death, untraded| Spot {
            game: 0,
            round: 1,
            tick: 0,
            secs: 10.0,
            side: Side::T,
            death,
            untraded,
            pos: [0.0; 3],
            place: Some(place),
        };
        let found = [
            spot("Hut", false, false),
            spot("Ramp", true, true),
            spot("Ramp", true, false),
        ];
        let zone = |name, kills, deaths, untraded| Zone {
            name,
            kills,
            deaths,
            untraded,
        };
        assert_eq!(zones(&found), [zone("Ramp", 0, 2, 1), zone("Hut", 1, 0, 0)]);
    }
}
