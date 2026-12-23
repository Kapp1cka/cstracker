//! How a player did over the last matches.

use eframe::egui::Ui;
use egui_plot::{GridMark, HoverPosition, Line, PlotPoints, Points};

use super::{
    charts::bar_plot,
    stats::{AIM_SCORE, COUNTER_STRAFE, CROSSHAIR, TTD, UTILITY_SCORE, Unit, judge, share},
    style::{self, muted},
    text::{age, map_name},
};
use crate::{
    model::{Match, PlayerStats, Ratio, SideAim},
    rating,
    store::Saved,
};

const SHOWN: usize = 20;
/// One match says little, so this many are averaged.
const RECENT: usize = 5;

/// The number from one match, and how much it counts in an average.
type Value = Option<(f32, f32)>;

struct Stat {
    name: &'static str,
    hint: &'static str,
    unit: Unit,
    /// Between two numbers on the scale.
    step: f64,
    higher: bool,
    get: fn(&Match, &PlayerStats) -> Value,
    /// What the number is made of.
    detail: fn(&PlayerStats) -> String,
}

const STATS: [Stat; 6] = [
    Stat {
        name: "Aim score",
        hint: AIM_SCORE,
        unit: Unit::Score,
        step: 25.0,
        higher: true,
        get: |_, p| Some((rating::aim(&p.aim.as_ref()?.total), 1.0)),
        detail: |_| String::new(),
    },
    Stat {
        name: "Utility score",
        hint: UTILITY_SCORE,
        unit: Unit::Score,
        step: 25.0,
        higher: true,
        get: |m, p| Some((rating::utility(m, p).0, 1.0)),
        detail: |_| String::new(),
    },
    Stat {
        name: "Crosshair placement",
        hint: CROSSHAIR,
        unit: Unit::Degrees,
        step: 2.0,
        higher: false,
        get: |_, p| per_duel(p, |a| a.crosshair_deg),
        detail: |_| String::new(),
    },
    Stat {
        name: "Time to damage",
        hint: TTD,
        unit: Unit::Ms,
        step: 100.0,
        higher: false,
        get: |_, p| per_duel(p, |a| a.ttd_ms),
        detail: |_| String::new(),
    },
    Stat {
        name: "Counter-strafing",
        hint: COUNTER_STRAFE,
        unit: Unit::Percent,
        step: 25.0,
        higher: true,
        get: |_, p| percent(p.aim.as_ref()?.total.counter_strafe),
        detail: |p| {
            let aim = p.aim.as_ref();
            aim.map_or(String::new(), |a| share(a.total.counter_strafe).1)
        },
    },
    Stat {
        name: "Opening duels won",
        hint: "Rounds where you got the first kill, out of those where you got it \
            or were the first to die.",
        unit: Unit::Percent,
        step: 25.0,
        higher: true,
        get: |_, p| percent(p.opening_duels),
        detail: |p| share(p.opening_duels).1,
    },
];

/// `games` are the player's matches, newest first.
pub fn show(ui: &mut Ui, games: &[(&Saved, &PlayerStats)]) {
    let games: Vec<_> = games.iter().take(SHOWN).rev().copied().collect();
    ui.label(muted(&format!(
        "Your last {} matches, the newest on the right. Dots are matches, \
         the line is the average of {RECENT} in a row. One match proves little, so its aim score \
         stays closer to 50 than your total above.",
        games.len()
    )));
    ui.add_space(8.0);
    let columns = if ui.available_width() > 700.0 { 2 } else { 1 };
    for line in STATS.chunks(columns) {
        ui.columns(columns, |uis| {
            for (ui, stat) in uis.iter_mut().zip(line) {
                style::card(ui, stat.name, |ui| chart(ui, stat, &games));
            }
        });
    }
}

fn chart(ui: &mut Ui, stat: &Stat, games: &[(&Saved, &PlayerStats)]) {
    let values: Vec<Value> = games
        .iter()
        .map(|(g, p)| (stat.get)(&g.result, p))
        .collect();
    let (before, recent) = values.split_at(values.len().saturating_sub(RECENT));
    let (now, past) = (average(recent), average(before));
    let color = judge(now, past, Some(stat.higher));
    ui.horizontal(|ui| {
        let number = style::heading(&stat.unit.show(now), 24.0).color(color);
        ui.label(number).on_hover_text(stat.hint);
        let compared = match past {
            Some(_) if color == style::GOOD => "better than",
            Some(_) if color == style::BAD => "worse than",
            Some(_) => "about the same as",
            None => "",
        };
        ui.label(muted(&match past {
            Some(_) => format!(
                "in the last {}, {compared} {} in the {} before",
                recent.len(),
                stat.unit.show(past),
                before.len()
            ),
            None => "not enough matches to compare yet".to_owned(),
        }));
    });

    let dots: Vec<[f64; 2]> = values
        .iter()
        .enumerate()
        .filter_map(|(i, v)| Some([i as f64, f64::from((*v)?.0)]))
        .collect();
    let line: Vec<[f64; 2]> = values
        .windows(RECENT)
        .enumerate()
        .filter_map(|(i, w)| Some([(i + RECENT - 1) as f64, f64::from(average(w)?)]))
        .collect();
    let highest = dots.iter().fold(0.0, |high, [_, v]| v.max(high));
    let top = highest.max(stat.step) * 1.15;
    let hint = |at: &HoverPosition<'_>| match at {
        HoverPosition::NearDataPoint { position, .. } => {
            let (game, player) = games.get(position.x.round() as usize)?;
            Some(format!(
                "{}, {}\n{}  {}",
                map_name(&game.result.map),
                age(game.file_time),
                stat.unit.show(Some(position.y as f32)),
                (stat.detail)(player)
            ))
        }
        HoverPosition::Elsewhere { .. } => None,
    };
    bar_plot(stat.name, ui, "", hint)
        .height(170.0)
        .show_axes([false, true])
        .default_x_bounds(-0.5, games.len() as f64 - 0.5)
        // Room for a whole dot at zero.
        .default_y_bounds(top * -0.05, top)
        .y_grid_spacer(move |_| {
            let mark = |i| GridMark {
                value: f64::from(i) * stat.step,
                // Larger than the real step, so no number is hidden or faded.
                step_size: top,
            };
            (0..=(top / stat.step) as i32).map(mark).collect()
        })
        .y_axis_formatter(|mark, _| scale(stat.unit, mark.value))
        .show(ui, |plot| {
            plot.line(
                Line::new("Average", PlotPoints::from(line))
                    .color(style::ACCENT)
                    .width(2.0)
                    .allow_hover(false),
            );
            plot.points(
                Points::new("Matches", PlotPoints::from(dots))
                    .color(style::TEXT)
                    .radius(4.0),
            );
        });
}

/// Whole numbers are enough on the scale.
fn scale(unit: Unit, value: f64) -> String {
    match unit {
        Unit::Degrees => format!("{value:.0}°"),
        _ => unit.show(Some(value as f32)),
    }
}

fn per_duel(p: &PlayerStats, get: fn(&SideAim) -> Option<f32>) -> Value {
    let aim = &p.aim.as_ref()?.total;
    Some((get(aim)?, aim.duels as f32))
}

fn percent(r: Ratio) -> Value {
    Some((r.percent()?, r.all as f32))
}

/// Matches with more duels or shots count more.
fn average(values: &[Value]) -> Option<f32> {
    let known = || values.iter().flatten();
    let weight: f32 = known().map(|(_, w)| w).sum();
    (weight > 0.0).then(|| known().map(|(v, w)| v * w).sum::<f32>() / weight)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_average_counts_duels_and_skips_matches_without_them() {
        let duels = |good, all| percent(Ratio { good, all });
        // 1 of 1 and 2 of 9 are 3 of 10, not the middle of 100 % and 22 %.
        let average = average(&[duels(1, 1), duels(0, 0), duels(2, 9)]).unwrap();
        assert!((average - 30.0).abs() < 0.01);
        assert_eq!(super::average(&[None, duels(0, 0)]), None);
    }
}
