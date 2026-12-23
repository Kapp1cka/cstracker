//! Stats with their explanations, and tables that compare them.

use eframe::egui::{Color32, ScrollArea, Ui};

use super::{
    style,
    table::{Cell, Column, Row, Table, table},
};
use crate::model::{Match, PlayerStats, Ratio, SideAim};

#[derive(Clone, Copy)]
pub enum Unit {
    Percent,
    /// A gain or loss in percentage points.
    Points,
    Degrees,
    Ms,
    Secs,
    /// From 0 to 100.
    Score,
    Count,
}

impl Unit {
    pub fn show(self, value: Option<f32>) -> String {
        let Some(v) = value else {
            return "–".to_owned();
        };
        match self {
            Self::Percent => format!("{v:.0} %"),
            Self::Points if v.abs() < 0.05 => "0 %".to_owned(),
            Self::Points => format!("{v:+.1} %"),
            Self::Degrees => format!("{v:.1}°"),
            Self::Ms => format!("{v:.0} ms"),
            Self::Secs => format!("{v:.1} s"),
            Self::Score => format!("{v:.0}"),
            Self::Count if v.fract() == 0.0 => format!("{v:.0}"),
            Self::Count => format!("{v:.1}"),
        }
    }
}

/// A stat with the numbers behind it.
pub type Value = (Option<f32>, String);

pub struct Stat<T> {
    pub name: &'static str,
    pub hint: &'static str,
    pub unit: Unit,
    /// Whether more is better, if either is.
    pub higher: Option<bool>,
    pub get: fn(&T) -> Value,
}

impl<T> Stat<T> {
    pub fn cell(&self, of: &T, average: Option<f32>) -> Cell {
        let (value, detail) = (self.get)(of);
        Cell {
            detail,
            color: judge(value, average, self.higher),
            ..Cell::plain(self.unit.show(value))
        }
    }

    pub fn row<const N: usize>(&self, cells: [Cell; N], average: Option<f32>) -> Row {
        let average = Cell {
            color: style::MUTED,
            ..Cell::plain(self.unit.show(average))
        };
        Row {
            name: self.name.to_owned(),
            hint: self.hint,
            strip: None,
            selected: false,
            cells: cells.into_iter().chain([average]).collect(),
        }
    }
}

pub fn compare(
    ui: &mut Ui,
    m: &Match,
    player: &PlayerStats,
    title: &str,
    stats: &[Stat<PlayerStats>],
) {
    let rows: Vec<Row> = stats
        .iter()
        .map(|stat| {
            let average = mean(m.players().filter_map(|p| (stat.get)(p).0));
            stat.row([stat.cell(player, average)], average)
        })
        .collect();
    stat_table(ui, title, &["Match", "Everyone"], &rows);
}

pub fn stat_table(ui: &mut Ui, title: &str, columns: &[&'static str], rows: &[Row]) {
    let columns: Vec<Column> = columns
        .iter()
        .map(|&name| Column {
            name,
            hint: match name {
                "Everyone" => "Average of all players in the match",
                "Match" => "All rounds",
                "Rank" => "Average player of the rank you compare with, from Leetify",
                _ => "Only rounds on this side",
            },
        })
        .collect();
    let look = Table {
        id: title,
        title,
        pill: None,
        name_width: 290.0,
        clickable: false,
    };
    ScrollArea::horizontal()
        .id_salt(title)
        .show(ui, |ui| table(ui, &look, &columns, rows));
}

/// Colors a value that is better or worse than the average by a tenth.
pub fn judge(value: Option<f32>, average: Option<f32>, higher: Option<bool>) -> Color32 {
    let (Some(value), Some(average), Some(higher)) = (value, average, higher) else {
        return style::TEXT;
    };
    let ahead = if higher {
        value - average
    } else {
        average - value
    };
    let margin = average.abs() * 0.1;
    if ahead > margin {
        style::GOOD
    } else if ahead < -margin {
        style::BAD
    } else {
        style::TEXT
    }
}

pub fn share(r: Ratio) -> Value {
    let detail = if r.all > 0 { out_of(r) } else { String::new() };
    (r.percent(), detail)
}

pub fn per(sum: u32, count: u32) -> Value {
    if count == 0 {
        return (None, "none thrown".to_owned());
    }
    (
        Some(sum as f32 / count as f32),
        format!("{sum} from {count}"),
    )
}

pub fn out_of(r: Ratio) -> String {
    format!("{} of {}", r.good, r.all)
}

pub fn mean(values: impl Iterator<Item = f32>) -> Option<f32> {
    let values: Vec<f32> = values.collect();
    (!values.is_empty()).then(|| values.iter().sum::<f32>() / values.len() as f32)
}

pub const CROSSHAIR: &str = "How far you turned between seeing an enemy and hitting them. \
    Average, lower is better.";
pub const TTD: &str = "Time from seeing an enemy to hitting them. Average of duels under 1 second.";
pub const COUNTER_STRAFE: &str = "Rifle shots at a visible enemy fired slower than 34 % of top speed, \
    without shots while crouched.";
pub const ACCURACY: &str = "Shots that hit, out of those fired with an enemy in view.";
pub const TRADE_KILLS: &str = "Teammates who died a short walk from you and whose killer you \
    killed within 5 seconds.";

pub const AIM_SCORE: &str = "All six aim stats in one number from 0 to 100. 50 is the average \
    player on Leetify. Crosshair placement, time to damage and counter-strafing count one and \
    a half times.";
pub const UTILITY_SCORE: &str = "How well your grenades worked, from 0 to 100. 50 is about the \
    average player. How many you threw counts a little.";

pub const IMPACT: &str =
    "How much the player changed the team's chance to win, on average per round.";

pub const AIM: &[Stat<SideAim>] = &[
    Stat {
        name: "Crosshair placement",
        hint: CROSSHAIR,
        unit: Unit::Degrees,
        higher: Some(false),
        get: |a| (a.crosshair_deg, String::new()),
    },
    Stat {
        name: "Time to damage",
        hint: TTD,
        unit: Unit::Ms,
        higher: Some(false),
        get: |a| (a.ttd_ms, String::new()),
    },
    Stat {
        name: "Counter-strafing",
        hint: COUNTER_STRAFE,
        unit: Unit::Percent,
        higher: Some(true),
        get: |a| share(a.counter_strafe),
    },
    Stat {
        name: "Accuracy",
        hint: ACCURACY,
        unit: Unit::Percent,
        higher: Some(true),
        get: |a| share(a.accuracy),
    },
    Stat {
        name: "Headshot accuracy",
        hint: "Hits that landed on the head, without the AWP.",
        unit: Unit::Percent,
        higher: Some(true),
        get: |a| share(a.head_accuracy),
    },
    Stat {
        name: "Spray accuracy",
        hint: "Accuracy in rifle sprays of 3 bullets or more.",
        unit: Unit::Percent,
        higher: Some(true),
        get: |a| share(a.spray_accuracy),
    },
];

pub const UTILITY: &[Stat<PlayerStats>] = &[
    Stat {
        name: "Enemies per flash",
        hint: "Enemies blinded for more than 1.1 seconds.",
        unit: Unit::Count,
        higher: Some(true),
        get: |p| per(p.utility.enemies_flashed, p.utility.flashes),
    },
    Stat {
        name: "Teammates per flash",
        hint: "Teammates blinded for more than 1.1 seconds, including you.",
        unit: Unit::Count,
        higher: Some(false),
        get: |p| per(p.utility.teammates_flashed, p.utility.flashes),
    },
    Stat {
        name: "Enemy blind time",
        hint: "Average over flashes that blinded an enemy, by the longest blind.",
        unit: Unit::Secs,
        higher: Some(true),
        get: |p| (p.utility.enemy_blind_secs, String::new()),
    },
    Stat {
        name: "Teammate blind time",
        hint: "Average over flashes that blinded a teammate, by the longest blind.",
        unit: Unit::Secs,
        higher: Some(false),
        get: |p| (p.utility.teammate_blind_secs, String::new()),
    },
    Stat {
        name: "Flash assists",
        hint: "Kills by teammates on enemies you blinded.",
        unit: Unit::Count,
        higher: Some(true),
        get: |p| (Some(p.flash_assists as f32), String::new()),
    },
    Stat {
        name: "Damage per HE",
        hint: "Damage to enemies per HE grenade thrown.",
        unit: Unit::Count,
        higher: Some(true),
        get: |p| per(p.utility.he_damage, p.utility.hes),
    },
    Stat {
        name: "Damage per molotov",
        hint: "Damage to enemies per molotov or incendiary thrown.",
        unit: Unit::Count,
        higher: Some(true),
        get: |p| per(p.utility.fire_damage, p.utility.fires),
    },
    Stat {
        name: "Smokes thrown",
        hint: "All smokes in the match.",
        unit: Unit::Count,
        higher: None,
        get: |p| (Some(p.utility.smokes as f32), String::new()),
    },
    Stat {
        name: "Died with grenades left",
        hint: "Deaths with at least one unused grenade.",
        unit: Unit::Percent,
        higher: Some(false),
        get: |p| share(p.utility.died_with_utility),
    },
];
