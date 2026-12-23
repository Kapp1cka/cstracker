//! Recording highlights in the game: what to record, how, and the results.

use std::{
    collections::BTreeSet,
    path::PathBuf,
    sync::{Arc, atomic::AtomicBool, atomic::Ordering},
};

use eframe::egui::{Button, ComboBox, Grid, Panel, RichText, ScrollArea, Ui};

use super::{
    App, Page,
    style::{self, muted},
    text::{map_name, player_name},
    worker::Job,
};
use crate::{
    model::Highlight,
    store::Saved,
    tools,
    video::{Clip, Codec, Encoder, Hud, Studio},
};

/// Highlights to record: match, player and round.
pub type Chosen = BTreeSet<(String, u64, i32)>;

pub fn key(saved: &Saved, h: &Highlight) -> (String, u64, i32) {
    (saved.id.clone(), h.player, h.round)
}

/// What is on the disk, read again after every change.
pub struct Videos {
    studio: Studio,
    hlae: Option<String>,
    files: Vec<(PathBuf, u64)>,
}

impl Videos {
    pub fn new(studio: Studio) -> Self {
        let mut videos = Self {
            studio,
            hlae: None,
            files: Vec::new(),
        };
        videos.refresh();
        videos
    }

    pub fn refresh(&mut self) {
        self.hlae = self.studio.hlae_version();
        self.files = self.studio.videos();
    }
}

/// A recording that is going on.
pub struct Work {
    pub status: String,
    stop: Arc<AtomicBool>,
}

impl App {
    /// Stays in sight while the user picks highlights.
    pub(super) fn record_bar(&mut self, ui: &mut Ui) {
        if self.chosen.is_empty() {
            return;
        }
        Panel::bottom("record")
            .resizable(false)
            .frame(style::bar())
            .show(ui, |ui| {
                ui.horizontal_wrapped(|ui| {
                    let clips = self.clips();
                    let secs: f32 = clips
                        .iter()
                        .flat_map(|c| c.parts.iter().map(|[a, b]| (b - a) as f32 / c.tick_rate))
                        .sum();
                    let count = match clips.len() {
                        1 => "1 clip".to_owned(),
                        n => format!("{n} clips"),
                    };
                    let button = Button::new(
                        RichText::new(format!("Record {count}")).font(style::bold(13.5)),
                    )
                    .fill(style::ACCENT.gamma_multiply(0.75));
                    if ui.add_enabled(self.work.is_none(), button).clicked() {
                        self.export(clips);
                    }
                    if ui.button("Clear").clicked() {
                        self.chosen.clear();
                    }
                    ui.label(muted(&format!(
                        "{secs:.0} s. CS2 starts by itself, you cannot play meanwhile."
                    )));
                });
            });
    }

    /// The chosen highlights in the order they were played.
    fn clips(&self) -> Vec<Clip> {
        let mut found: Vec<(&Saved, &Highlight)> = self
            .matches
            .iter()
            .flat_map(|s| s.result.highlights.iter().map(move |h| (s, h)))
            .filter(|(s, h)| self.chosen.contains(&key(s, h)))
            .collect();
        found.sort_by_key(|(s, h)| (s.file_time, &s.id, h.start));
        let clip = |(s, h): (&Saved, &Highlight)| {
            let m = &s.result;
            let mut parts = self.settings.clip.parts(m, h);
            if !self.settings.video.cut_pauses {
                parts = vec![[parts[0][0], parts[parts.len() - 1][1]]];
            }
            Clip {
                name: format!(
                    "{} r{} {} {}",
                    map_name(&m.map),
                    h.round,
                    h.title(),
                    player_name(m, h.player)
                ),
                demo: s.demo.clone(),
                player: h.player,
                parts,
                tick_rate: m.tick_rate,
            }
        };
        found.into_iter().map(clip).collect()
    }

    fn export(&mut self, clips: Vec<Clip>) {
        let stop = Arc::new(AtomicBool::new(false));
        self.work = Some(Work {
            status: "Getting ready".into(),
            stop: stop.clone(),
        });
        self.send(Job::Export {
            clips,
            settings: self.settings.video.clone(),
            stop,
        });
        self.chosen.clear();
        self.page = Page::Videos;
    }

    pub(super) fn videos_page(&mut self, ui: &mut Ui) {
        ui.label(style::heading("Videos", 24.0));
        ui.label(muted(
            "Tick highlights in a match or on the Highlights page, then record them in the real game.",
        ));
        ui.add_space(12.0);
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            if let Some(work) = &self.work {
                style::card(ui, "Working", |ui| {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(&work.status);
                        let stopping = work.stop.load(Ordering::Relaxed);
                        let text = if stopping { "Cancelling" } else { "Cancel" };
                        if ui.add_enabled(!stopping, Button::new(text)).clicked() {
                            work.stop.store(true, Ordering::Relaxed);
                        }
                    });
                    ui.label(muted(
                        "Leave the CS2 window alone, it closes when it is done.",
                    ));
                });
            }
            style::card(ui, "Finished videos", |ui| self.finished(ui));
            style::card(ui, "New videos", |ui| self.video_settings(ui));
            style::card(ui, "HLAE", |ui| self.hlae(ui));
        });
    }

    fn finished(&mut self, ui: &mut Ui) {
        let mut open = None;
        if self.videos.files.is_empty() {
            ui.label("Nothing recorded yet.");
        } else {
            Grid::new("videos")
                .striped(true)
                .spacing([24.0, 6.0])
                .show(ui, |ui| {
                    for (path, size) in &self.videos.files {
                        if ui.button("Play").clicked() {
                            open = Some(path.clone());
                        }
                        let name = path.file_stem().unwrap_or_default();
                        ui.label(name.to_string_lossy());
                        ui.label(muted(&format!("{:.1} MiB", *size as f64 / 1_048_576.0)));
                        ui.end_row();
                    }
                });
            ui.add_space(6.0);
            if ui.button("Open folder").clicked() {
                open = Some(self.videos.studio.folder().to_owned());
            }
        }
        if let Some(path) = open
            && let Err(e) = tools::open(&path)
        {
            self.errors
                .push(format!("Cannot open {}: {e:#}", path.display()));
        }
    }

    fn video_settings(&mut self, ui: &mut Ui) {
        let video = &mut self.settings.video;
        Grid::new("video settings")
            .spacing([24.0, 8.0])
            .show(ui, |ui| {
                let codecs = [
                    (Codec::Av1, "AV1"),
                    (Codec::H264, "H.264"),
                    (Codec::H265, "H.265"),
                ];
                choice(ui, "Codec", &mut video.codec, &codecs);
                let encoders = [
                    (Encoder::Cpu, "Processor"),
                    (Encoder::Nvidia, "NVIDIA card"),
                    (Encoder::Amd, "AMD card"),
                ];
                choice(ui, "Encode with", &mut video.encoder, &encoders);
                ui.end_row();
                let sizes = [
                    ([1280, 720], "1280 x 720"),
                    ([1920, 1080], "1920 x 1080"),
                    ([2560, 1440], "2560 x 1440"),
                    ([3840, 2160], "3840 x 2160"),
                ];
                choice(ui, "Resolution", &mut video.size, &sizes);
                let rates = [(30, "30 FPS"), (60, "60 FPS"), (120, "120 FPS")];
                choice(ui, "Frame rate", &mut video.fps, &rates);
                ui.end_row();
                let limits = [
                    (None, "No limit"),
                    (Some(10), "10 MiB"),
                    (Some(20), "20 MiB"),
                    (Some(50), "50 MiB"),
                    (Some(100), "100 MiB"),
                ];
                choice(ui, "File size", &mut video.limit_mib, &limits);
                let huds = [
                    (Hud::Full, "Full"),
                    (Hud::KillFeed, "Only kill feed"),
                    (Hud::Hidden, "Hidden"),
                ];
                choice(ui, "HUD", &mut video.hud, &huds);
                ui.end_row();
            });
        ui.add_space(6.0);
        ui.checkbox(&mut video.join, "Join all clips into one video");
        ui.checkbox(&mut video.cut_pauses, "Cut pauses longer than 5 seconds");
        ui.checkbox(&mut video.sound, "Game sound");
        ui.checkbox(&mut video.xray, "Show enemies through walls");
    }

    fn hlae(&mut self, ui: &mut Ui) {
        let version = match &self.videos.hlae {
            Some(version) => format!("Installed: {version}."),
            None => "Downloaded with the first recording, together with FFmpeg.".to_owned(),
        };
        ui.label(format!(
            "The tool that records CS2 demos. {version} When recording stops working after an \
             update of CS2, update HLAE too."
        ));
        let button = Button::new("Update HLAE");
        if ui.add_enabled(self.work.is_none(), button).clicked() {
            self.work = Some(Work {
                status: "Downloading HLAE".into(),
                stop: Arc::default(),
            });
            self.send(Job::UpdateHlae);
        }
    }
}

fn choice<T: Copy + PartialEq>(ui: &mut Ui, name: &str, value: &mut T, all: &[(T, &str)]) {
    let label = ui.label(muted(name));
    let current = all.iter().find(|(v, _)| v == value);
    ComboBox::from_id_salt(name)
        .width(130.0)
        .selected_text(current.map_or("", |(_, name)| name))
        .show_ui(ui, |ui| {
            for (v, name) in all {
                ui.selectable_value(value, *v, *name);
            }
        })
        .response
        .labelled_by(label.id);
}
