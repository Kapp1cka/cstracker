//! Everything that brings new matches in.

use eframe::egui::{Button, Grid, RichText, ScrollArea, TextEdit, Ui, vec2};

use super::{
    App,
    style::{self, muted},
    text::{age, map_name},
    worker::Job,
};
use crate::steam::is_share_code;

impl App {
    pub(super) fn import_page(&mut self, ui: &mut Ui) {
        ui.label(style::heading("Import", 24.0));
        ui.label(muted(
            "Drop .dem, .dem.gz, .dem.bz2 or .dem.zst files anywhere in this window.",
        ));
        ui.add_space(12.0);
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            style::card(ui, "Demo folder", |ui| self.folder(ui));
            style::card(ui, "Last Steam matches", |ui| self.steam_matches(ui));
            style::card(ui, "Share code", |ui| self.code(ui));
        });
    }

    fn folder(&mut self, ui: &mut Ui) {
        let label = ui.label("New demos in this folder are imported every time the app starts.");
        ui.horizontal(|ui| {
            let field = TextEdit::singleline(&mut self.settings.folder)
                .hint_text("Paste a path or drop a folder")
                .desired_width((ui.available_width() - 170.0).clamp(150.0, 560.0));
            ui.add(field).labelled_by(label.id);
            let ready = !self.settings.folder.trim().is_empty() && self.busy.is_none();
            let import = ui.add_enabled(ready, Button::new("Import new demos"));
            if import.clicked() {
                self.scan();
            }
        });
    }

    fn steam_matches(&mut self, ui: &mut Ui) {
        ui.label("From the account that is logged in to Steam. CS2 must be closed.");
        let auto = ui.checkbox(
            &mut self.settings.auto_import,
            "Import new matches automatically",
        );
        if auto.changed() {
            self.auto_import();
        }
        ui.label(muted(
            "When this app starts and when you close CS2. Keep the app open while you play.",
        ));
        ui.add_space(6.0);
        let button = ui.add_enabled(self.busy.is_none(), Button::new("Load Steam matches"));
        if button.clicked() {
            self.send(Job::Recent);
        }
        let Some(recent) = &self.recent else {
            return;
        };
        ui.add_space(6.0);
        if recent.is_empty() {
            ui.label("Steam knows no recent matches.");
            return;
        }
        let mut wanted = None;
        Grid::new("recent")
            .striped(true)
            .spacing([32.0, 6.0])
            .show(ui, |ui| {
                for name in ["Map", "Score", "K / D", "Played", ""] {
                    ui.label(muted(name));
                }
                ui.end_row();
                for (path, found) in recent {
                    ui.label(found.map.map_or("Unknown".into(), map_name));
                    ui.label(format!("{} : {}", found.score[0], found.score[1]));
                    ui.label(match found.kills_deaths {
                        Some([kills, deaths]) => format!("{kills} / {deaths}"),
                        None => String::new(),
                    });
                    ui.label(age(found.time));
                    if self.downloading.contains(path) {
                        ui.add_enabled(false, Button::new("Importing"));
                    } else {
                        let again = self.settings.seen.contains(path);
                        let text = if again { "Import again" } else { "Import" };
                        if ui.button(text).clicked() {
                            wanted = Some((path.clone(), found.clone()));
                        }
                    }
                    ui.end_row();
                }
            });
        if let Some((path, found)) = wanted {
            self.downloading.insert(path);
            self.send(Job::Download(found));
        }
    }

    fn code(&mut self, ui: &mut Ui) {
        let label = ui.label("Any match by its code. Uses Steam too, so CS2 must be closed.");
        ui.horizontal(|ui| {
            let field = TextEdit::singleline(&mut self.share_code)
                .hint_text("CSGO-xxxxx-xxxxx-xxxxx-xxxxx-xxxxx")
                .desired_width(320.0);
            ui.add(field).labelled_by(label.id);
            let ready = self.busy.is_none() && is_share_code(&self.share_code);
            let import = ui.add_enabled(ready, Button::new("Import code"));
            if import.clicked() {
                self.send(Job::ShareCode(self.share_code.clone()));
            }
        });
    }

    pub(super) fn error_list(&mut self, ui: &mut Ui) {
        let mut dismissed = None;
        for (i, error) in self.errors.iter().enumerate() {
            eframe::egui::Frame::new()
                .fill(style::tint(style::BAD))
                .corner_radius(6)
                .inner_margin(vec2(10.0, 6.0))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.horizontal_wrapped(|ui| {
                        if ui.small_button("Dismiss").clicked() {
                            dismissed = Some(i);
                        }
                        ui.label(RichText::new(error).color(style::TEXT));
                    });
                });
            ui.add_space(8.0);
        }
        if let Some(i) = dismissed {
            self.errors.remove(i);
        }
    }
}
