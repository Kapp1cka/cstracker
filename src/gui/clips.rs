//! Lists of highlights.

use eframe::egui::{
    Align, Align2, Button, Checkbox, DragValue, Frame, Layout, Margin, RichText, Sense,
    TextWrapMode, Ui, WidgetInfo, accesskit::Role, vec2,
};
use serde::{Deserialize, Serialize};

use super::{
    style::{self, muted},
    text::{clock, map_name, player_name, side_name},
    videos::{Chosen, key},
};
use crate::{
    model::{Highlight, Match},
    store::Saved,
};

/// Seconds to show around the action.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct ClipTimes {
    before: f32,
    after: f32,
}

impl Default for ClipTimes {
    fn default() -> Self {
        Self {
            before: 4.0,
            after: 2.5,
        }
    }
}

impl ClipTimes {
    /// Parts of the demo that make the clip, in ticks.
    pub fn parts(&self, m: &Match, h: &Highlight) -> Vec<[i32; 2]> {
        let ticks = |secs: f32| (secs * m.tick_rate) as i32;
        h.clip(ticks(self.before), ticks(self.after))
    }

    fn edit(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            for (name, value) in [
                ("Before the action", &mut self.before),
                ("After it", &mut self.after),
            ] {
                let label = ui.label(name);
                let field = DragValue::new(value)
                    .range(0.0..=15.0)
                    .speed(0.05)
                    .fixed_decimals(1)
                    .suffix(" s");
                ui.add(field).labelled_by(label.id);
                ui.add_space(8.0);
            }
            ui.label(muted(
                "Pauses longer than 5 seconds are skipped. Tick clips to record them in the game.",
            ));
        });
    }
}

/// Returns the index of the one to watch.
pub fn list(
    ui: &mut Ui,
    clips: &[(&Saved, &Highlight)],
    times: &mut ClipTimes,
    chosen: &mut Chosen,
    show_match: bool,
) -> Option<usize> {
    if clips.is_empty() {
        ui.label("No highlights: nobody got 3 kills in a round, won a clutch or a ninja defuse.");
        return None;
    }
    times.edit(ui);
    ui.add_space(8.0);
    let mut watch = None;
    for (i, (saved, h)) in clips.iter().enumerate() {
        let m = &saved.result;
        Frame::new()
            .fill(style::CARD)
            .corner_radius(8)
            .inner_margin(Margin::symmetric(12, 10))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.set_width(ui.available_width());
                    let mut ticked = chosen.contains(&key(saved, h));
                    let tick = ui.add(Checkbox::without_text(&mut ticked));
                    tick.widget_info(|| {
                        let name = format!("Add {} to the video", h.title());
                        WidgetInfo::selected(Role::CheckBox, true, ticked, name)
                    });
                    if tick.on_hover_text("Add to a video").changed() {
                        if ticked {
                            chosen.insert(key(saved, h));
                        } else {
                            chosen.remove(&key(saved, h));
                        }
                    }
                    let (rect, score) = ui.allocate_exact_size(vec2(54.0, 44.0), Sense::hover());
                    ui.painter()
                        .rect_filled(rect, 6.0, style::tint(style::ACCENT));
                    let text = format!("{:.0}", h.score());
                    let font = style::bold(19.0);
                    style::paint_text(ui, rect, Align2::CENTER_CENTER, &text, font, style::TEXT);
                    score.on_hover_text(
                        "Kills, clutch or ninja defuse, plus up to 20 points each for impact \
                         on the round and for clean kills: headshots and few bullets.",
                    );
                    ui.add_space(4.0);
                    ui.vertical(|ui| {
                        // The rest is for the button.
                        ui.set_max_width(ui.available_width() - 130.0);
                        ui.style_mut().wrap_mode = Some(TextWrapMode::Truncate);
                        ui.spacing_mut().item_spacing.y = 2.0;
                        ui.label(style::heading(&h.title(), 15.0));
                        let mut line = player_name(m, h.player).to_owned();
                        if show_match {
                            line = format!("{line}, {}", map_name(&m.map));
                        }
                        ui.label(muted(&format!("{line}, {}", facts(m, h))));
                    });
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let button = Button::new(RichText::new("Watch").font(style::bold(13.5)))
                            .fill(style::ACCENT.gamma_multiply(0.75));
                        if ui.add(button).on_hover_text("In the 2D replay").clicked() {
                            watch = Some(i);
                        }
                        let ticks: i32 = times.parts(m, h).iter().map(|[a, b]| b - a).sum();
                        ui.label(muted(&format!("{:.0} s", ticks as f32 / m.tick_rate)));
                    });
                });
            });
        ui.add_space(2.0);
    }
    watch
}

fn facts(m: &Match, h: &Highlight) -> String {
    let round = m.rounds.iter().find(|r| r.num == h.round);
    let side = m
        .team_of(h.player)
        .zip(round)
        .map_or("", |(team, r)| side_name(m.side_of(team, r)));
    let mut facts = vec![format!(
        "round {} as {side} at {}, {}",
        h.round,
        clock(m, h.round, h.start),
        if h.won { "won" } else { "lost" }
    )];
    if h.kills > 0 {
        let plural = |n: u32, word: &str| {
            let ending = if n == 1 { "" } else { "s" };
            format!("{n} {word}{ending}")
        };
        facts.push(plural(h.kills, "kill"));
        facts.push(plural(h.headshots, "headshot"));
        facts.push(plural(h.bullets, "bullet"));
    }
    facts.push(format!("impact {:+.0} %", h.impact));
    facts.join(", ")
}
