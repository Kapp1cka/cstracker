//! Charts that stand still and show numbers under the pointer.

use eframe::egui::Ui;
use egui_plot::{Bar, BarChart, GridMark, HoverPosition, Legend, Line, Plot, PlotPoints};

use super::{stats::Unit, style};
use crate::model::{Match, PlayerStats, Ratio};

/// A fixed chart with whole numbers below it.
pub fn bar_plot<'a>(
    id: &str,
    ui: &Ui,
    x_label: &str,
    hint: impl Fn(&HoverPosition<'_>) -> Option<String> + 'a,
) -> Plot<'a> {
    Plot::new(id.to_owned())
        .height(230.0)
        .width(ui.available_width())
        .label_formatter(hint)
        // Otherwise it keeps the scale of what it showed before.
        .reset()
        .allow_drag(false)
        .allow_zoom(false)
        .allow_scroll(false)
        .allow_boxed_zoom(false)
        .show_crosshair(false)
        .show_background(false)
        .show_grid([false, true])
        .grid_color(style::HOVERED)
        .x_axis_label(x_label.to_owned())
        .x_axis_formatter(|mark, _| format!("{:.0}", mark.value))
        .x_grid_spacer(|input| {
            let (first, last) = input.bounds;
            let mark = |i| GridMark {
                value: f64::from(i),
                // Larger than the real step, so no number is hidden or faded.
                step_size: 10.0,
            };
            (first.ceil() as i32..=last.floor() as i32)
                .map(mark)
                .collect()
        })
}

pub fn impact_chart(ui: &mut Ui, m: &Match, player: &PlayerStats) {
    let id = player.steam_id;
    let points: Vec<(i32, f32)> = m
        .rounds
        .iter()
        .map(|r| (r.num, m.points_in(id, r.num, None)))
        .collect();
    let highest = points.iter().fold(25.0, |high, (_, p)| p.abs().max(high));
    let limit = f64::from(highest) * 1.08;
    let step = if highest > 100.0 { 50.0 } else { 25.0 };
    let bars = points
        .iter()
        .map(|&(round, p)| {
            Bar::new(f64::from(round), f64::from(p))
                .width(0.6)
                .fill(style::ACCENT)
        })
        .collect();
    let hint = |at: &HoverPosition<'_>| match at {
        HoverPosition::NearDataPoint { position, .. } => {
            let (round, p) = points
                .iter()
                .find(|(round, _)| f64::from(*round) == position.x.round())?;
            Some(format!("Round {round}\n{}", Unit::Points.show(Some(*p))))
        }
        HoverPosition::Elsewhere { .. } => None,
    };
    let last = points.last().map_or(1, |(round, _)| *round);
    bar_plot("impact_chart", ui, "Round", hint)
        .y_grid_spacer(move |_| {
            let count = (limit / step) as i32;
            let mark = |i| GridMark {
                value: f64::from(i) * step,
                step_size: step,
            };
            (-count..=count).map(mark).collect()
        })
        .default_x_bounds(0.4, f64::from(last) + 0.6)
        .default_y_bounds(-limit, limit)
        .y_axis_formatter(|mark, _| match mark.value {
            0.0 => "0 %".to_owned(),
            v => format!("{v:+.0} %"),
        })
        .show(ui, |plot| {
            plot.bar_chart(
                BarChart::new(player.name.clone(), bars)
                    .color(style::ACCENT)
                    .element_formatter(Box::new(|_, _| String::new())),
            );
        });
}

pub fn spray_chart(ui: &mut Ui, m: &Match, player: &PlayerStats, bullets: &[Ratio], rifle: &str) {
    let bars = bullets
        .iter()
        .enumerate()
        .filter(|(_, b)| b.all > 0)
        .map(|(i, b)| {
            Bar::new(i as f64 + 1.0, f64::from(b.percent().unwrap_or(0.0)))
                .width(0.6)
                .fill(style::ACCENT)
        })
        .collect();
    let average: Vec<[f64; 2]> = (0..bullets.len())
        .filter_map(|i| {
            let everyone = m.players().filter_map(|p| p.aim.as_ref()?.spray.get(rifle));
            let mut all = Ratio::default();
            for b in everyone.filter_map(|b| b.get(i)) {
                all.good += b.good;
                all.all += b.all;
            }
            Some([i as f64 + 1.0, f64::from(all.percent()?)])
        })
        .collect();
    let hint = |at: &HoverPosition<'_>| match at {
        HoverPosition::NearDataPoint { position, .. } => {
            let bullet = position.x.round() as usize;
            let b = bullets.get(bullet.checked_sub(1)?)?;
            Some(format!("Bullet {bullet}\n{} of {} hit", b.good, b.all))
        }
        HoverPosition::Elsewhere { .. } => None,
    };
    bar_plot("spray", ui, "Bullet", hint)
        .legend(Legend::default())
        .y_grid_spacer(|_| {
            let mark = |i| GridMark {
                value: f64::from(i) * 25.0,
                step_size: 25.0,
            };
            (0..=4).map(mark).collect()
        })
        .default_x_bounds(0.4, bullets.len().max(10) as f64 + 0.6)
        .default_y_bounds(0.0, 105.0)
        .y_axis_formatter(|mark, _| format!("{:.0} %", mark.value))
        .show(ui, |plot| {
            plot.bar_chart(
                BarChart::new(player.name.clone(), bars)
                    .color(style::ACCENT)
                    .element_formatter(Box::new(|_, _| String::new())),
            );
            plot.line(
                Line::new("All players", PlotPoints::from(average))
                    .color(style::MUTED)
                    .width(2.0)
                    .allow_hover(false),
            );
        });
}
