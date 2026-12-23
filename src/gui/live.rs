//! Clips saved while playing.

use std::hash::{BuildHasher, RandomState};

use eframe::egui::{Button, ComboBox, DragValue, Grid, ScrollArea, TextEdit, Ui};

use super::{
    App,
    style::{self, muted},
    text::{age, map_name},
    worker::Job,
};
use crate::tools;

impl App {
    pub(super) fn live_page(&mut self, ui: &mut Ui) {
        ui.label(style::heading("Live clips", 24.0));
        ui.label(muted(
            "OBS saves your good rounds while you play. Import the match later to name the clips.",
        ));
        ui.add_space(12.0);
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            style::card(ui, "Recording with OBS", |ui| self.live_settings(ui));
            style::card(ui, "Clips", |ui| self.live_clips(ui));
        });
    }

    fn live_settings(&mut self, ui: &mut Ui) {
        ui.label("1. In OBS, turn on the replay buffer in Settings > Output, 120 seconds or more.");
        ui.label("2. Turn on Tools > WebSocket Server Settings and copy the password here.");
        ui.label(
            "3. Press “Turn on” and start CS2. It gets one small file in its cfg folder that \
             tells it to report rounds to this app. “Turn off” removes the file.",
        );
        ui.add_space(8.0);
        let live = &mut self.settings.live;
        let on = live.on;
        ui.add_enabled_ui(!on, |ui| {
            Grid::new("live settings")
                .spacing([24.0, 8.0])
                .show(ui, |ui| {
                    let label = ui.label(muted("OBS password"));
                    let field = TextEdit::singleline(&mut live.obs_password)
                        .password(true)
                        .desired_width(200.0);
                    ui.add(field).labelled_by(label.id);
                    ui.end_row();
                    let label = ui.label(muted("OBS port"));
                    ui.add(DragValue::new(&mut live.obs_port))
                        .labelled_by(label.id);
                    ui.end_row();
                    let label = ui.label(muted("Save rounds with"));
                    let names = [
                        "3 kills, or a kill in a won round",
                        "3 kills, or 2 in a won round",
                        "3 kills",
                    ];
                    let i = live.kills_if_won.clamp(1, 3) as usize - 1;
                    ComboBox::from_id_salt("kills")
                        .width(260.0)
                        .selected_text(names[i])
                        .show_ui(ui, |ui| {
                            for (kills, name) in (1..).zip(names) {
                                ui.selectable_value(&mut live.kills_if_won, kills, name);
                            }
                        })
                        .response
                        .labelled_by(label.id);
                    ui.end_row();
                });
            ui.checkbox(
                &mut live.clean,
                "Delete clips without a highlight once the match is imported",
            );
        });
        ui.add_space(8.0);
        let text = if on { "Turn off" } else { "Turn on" };
        if ui.add(Button::new(text)).clicked() {
            live.on = !on;
            if live.token.is_empty() {
                // Random keys are what makes every `RandomState` different.
                live.token = format!("{:016x}", RandomState::new().hash_one("token"));
            }
            let settings = live.clone();
            self.send(Job::Live {
                settings,
                changed: true,
            });
        }
    }

    fn live_clips(&mut self, ui: &mut Ui) {
        let mut open = None;
        let clips = self.live.iter().rev().flat_map(|m| {
            let clips = m.rounds.iter().filter(|r| r.clip.is_some());
            clips.map(move |r| (m, r))
        });
        Grid::new("live clips")
            .striped(true)
            .spacing([24.0, 6.0])
            .show(ui, |ui| {
                for (m, round) in clips {
                    if ui.button("Play").clicked() {
                        open.clone_from(&round.clip);
                    }
                    ui.label(format!("{}, round {}", map_name(&m.map), round.num));
                    ui.label(match (&round.tag, round.kills) {
                        (Some(tag), _) => tag.clone(),
                        (None, 1) => "1 kill".to_owned(),
                        (None, kills) => format!("{kills} kills"),
                    });
                    ui.label(muted(&age(m.started)));
                    ui.end_row();
                }
            });
        if !self
            .live
            .iter()
            .any(|m| m.rounds.iter().any(|r| r.clip.is_some()))
        {
            ui.label("Nothing saved yet.");
        }
        if let Some(path) = open
            && let Err(e) = tools::open(&path)
        {
            self.errors
                .push(format!("Cannot open {}: {e:#}", path.display()));
        }
    }
}
