mod charts;
mod clips;
mod detail;
mod heatmap;
mod import;
mod live;
mod player;
mod profile;
mod progress;
mod radar;
mod stats;
mod style;
mod table;
pub(crate) mod text;
mod videos;
mod worker;

use std::{
    collections::{BTreeSet, HashMap},
    fs, mem,
    path::{Path, PathBuf},
    sync::mpsc::{Receiver, Sender},
};

use anyhow::Result;
use eframe::egui::{
    self, Align2, ComboBox, Context, CursorIcon, FontId, Id, Modal, Panel, RichText, ScrollArea,
    Sense, Ui, WidgetInfo, accesskit::Role, vec2,
};
use serde::{Deserialize, Serialize};

use crate::{
    live::{Live, LiveMatch, LiveSettings},
    model::Highlight,
    rating::Rank,
    steam::{Steam, SteamMatch},
    store::{Saved, Store},
    video::{Studio, VideoSettings},
};
use clips::ClipTimes;
use detail::{Action, Detail, outcome};
use heatmap::Heatmap;
use radar::Pictures;
use style::muted;
use table::{Cell, Column, Row, Table, table};
use text::{age, map_name, score};
use videos::{Chosen, Videos, Work};
use worker::{Event, Job};

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Settings {
    /// Steam ID of the player to show first.
    me: Option<u64>,
    /// Aim stats are compared with its average player.
    rank: Rank,
    /// Folder that is searched for new demos.
    folder: String,
    /// Import played matches from Steam by itself.
    auto_import: bool,
    /// Demos that a scan must not import again, even after their deletion.
    seen: BTreeSet<PathBuf>,
    clip: ClipTimes,
    video: VideoSettings,
    live: LiveSettings,
}

const PICK_YOURSELF: &str = "Open a match, pick yourself in it and press “This is me”.";

/// Something that a thread is still working on, or could not get.
pub enum Loaded<T> {
    Loading,
    Missing(String),
    Ready(T),
}

impl<T> Loaded<T> {
    fn error(&self) -> Option<&str> {
        match self {
            Self::Missing(error) => Some(error),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Page {
    Matches,
    /// The selected match.
    Match,
    Profile,
    Highlights,
    Maps,
    Videos,
    Live,
    Import,
}

pub struct App {
    settings: Settings,
    /// What the file holds.
    saved_settings: Settings,
    settings_path: PathBuf,
    jobs: Sender<Job>,
    events: Receiver<Event>,
    busy: Option<String>,
    errors: Vec<String>,
    /// Newest first.
    matches: Vec<Saved>,
    broken: Vec<(String, String)>,
    /// Who seems to own the matches, until the user says who they are.
    guess: Option<u64>,
    page: Page,
    selected: Option<String>,
    detail: Detail,
    deleting: Option<String>,
    pictures: Pictures,
    everyone: bool,
    map: String,
    /// How many of the last matches to look at.
    last: usize,
    heatmap: Heatmap,
    /// Whether to show the profile for Wingman, until then the mode played last.
    wingman: Option<bool>,
    /// Where Steam matches are downloaded, and the matches. `None` until Steam
    /// answers.
    recent: Option<Vec<(PathBuf, SteamMatch)>>,
    downloading: BTreeSet<PathBuf>,
    share_code: String,
    chosen: Chosen,
    work: Option<Work>,
    videos: Videos,
    /// Matches seen by the live mode, oldest first.
    live: Vec<LiveMatch>,
}

impl App {
    /// `data` holds saved matches and settings.
    pub fn new(ctx: &Context, data: &Path) -> Result<Self> {
        style::apply(ctx);
        let store = Store::open(data)?;
        let settings_path = data.join("settings.json");
        let settings: Settings = match fs::read(&settings_path) {
            Ok(json) => serde_json::from_slice(&json)?,
            Err(_) => Settings::default(),
        };
        let steam = Steam::new(data.join("steam"));
        let studio = Studio::new(data);
        let live = Live::open(data)?;
        let videos = Videos::new(studio.clone());
        let recorded = live.matches();
        live.set_clean(settings.live.clean);
        let (jobs, events) = worker::start(store, steam, studio, live, ctx.clone());
        let app = Self {
            saved_settings: settings.clone(),
            settings,
            settings_path,
            pictures: Pictures::new(jobs.clone()),
            jobs,
            events,
            busy: None,
            errors: Vec::new(),
            matches: Vec::new(),
            broken: Vec::new(),
            guess: None,
            page: Page::Matches,
            selected: None,
            detail: Detail::default(),
            deleting: None,
            everyone: false,
            map: String::new(),
            last: 10,
            heatmap: Heatmap::default(),
            wingman: None,
            recent: None,
            downloading: BTreeSet::new(),
            share_code: String::new(),
            chosen: Chosen::new(),
            work: None,
            videos,
            live: recorded,
        };
        if app.settings.live.on {
            app.send(Job::Live {
                settings: app.settings.live.clone(),
                changed: false,
            });
        }
        app.send(Job::Load);
        app.scan();
        if app.settings.auto_import {
            app.auto_import();
        }
        Ok(app)
    }

    fn send(&self, job: Job) {
        // The worker lives as long as this sender.
        let _ = self.jobs.send(job);
    }

    fn scan(&self) {
        let folder = self.settings.folder.trim();
        if !folder.is_empty() {
            self.send(Job::Scan(folder.into(), self.settings.seen.clone()));
        }
    }

    fn auto_import(&self) {
        let on = self.settings.auto_import;
        self.send(Job::Auto(on.then(|| self.settings.seen.clone())));
    }

    fn save_settings(&mut self) {
        // Also after an error, which would repeat with every frame.
        self.saved_settings = self.settings.clone();
        let saved = serde_json::to_vec_pretty(&self.settings)
            .map_err(anyhow::Error::from)
            .and_then(|json| {
                let temp = self.settings_path.with_extension("tmp");
                fs::write(&temp, json)?;
                Ok(fs::rename(temp, &self.settings_path)?)
            });
        if let Err(e) = saved {
            self.errors.push(format!("Settings were not saved: {e:#}"));
        }
    }

    fn receive(&mut self, ctx: &Context) {
        while let Ok(event) = self.events.try_recv() {
            match event {
                Event::Busy(what) => self.busy = what,
                Event::Loaded(saved) => self.add(*saved),
                Event::Broken(id, error) => self.broken.push((id, error)),
                Event::Imported(source, saved) => {
                    self.settings.seen.insert(source);
                    self.broken.retain(|(id, _)| *id != saved.id);
                    // Never away from something else that somebody looks at.
                    if matches!(self.page, Page::Matches | Page::Import) {
                        self.open(&saved.id);
                    }
                    self.add(*saved);
                }
                Event::Recent(found) => self.recent = Some(found),
                Event::Downloaded(path) => {
                    self.downloading.remove(&path);
                }
                Event::Seen(path) => {
                    self.settings.seen.insert(path);
                }
                Event::Deleted(id) => {
                    self.matches.retain(|m| m.id != id);
                    self.broken.retain(|(broken, _)| *broken != id);
                    self.chosen.retain(|(chosen, ..)| *chosen != id);
                    self.guess = owner(&self.matches);
                    if self.selected.as_ref() == Some(&id) {
                        self.selected = None;
                        self.page = Page::Matches;
                    }
                }
                Event::Replay(id, replay) => {
                    if self.selected.as_ref() == Some(&id) {
                        self.detail.add_replay(replay);
                    }
                }
                Event::Radar(map, radar) => self.pictures.add(ctx, map, radar),
                Event::Working(status) => {
                    if let Some(work) = &mut self.work {
                        work.status = status;
                    }
                }
                Event::WorkDone => {
                    self.work = None;
                    self.videos.refresh();
                }
                Event::Live(matches) => self.live = matches,
                Event::LiveOff(error) => {
                    self.settings.live.on = false;
                    self.errors.push(error);
                }
                Event::Failed(error) => self.errors.push(error),
            }
        }
    }

    fn add(&mut self, saved: Saved) {
        self.matches.retain(|m| m.id != saved.id);
        let newer = |m: &Saved| m.file_time >= saved.file_time;
        let place = self.matches.partition_point(newer);
        self.matches.insert(place, saved);
        self.guess = owner(&self.matches);
    }

    fn me(&self) -> Option<u64> {
        self.settings.me.or(self.guess)
    }

    fn open(&mut self, id: &str) {
        self.page = Page::Match;
        if self.selected.as_deref() != Some(id) {
            self.selected = Some(id.to_owned());
            self.detail = Detail::default();
        }
    }

    fn take_dropped_files(&mut self, ctx: &Context) {
        for file in ctx.input_mut(|i| mem::take(&mut i.raw.dropped_files)) {
            let path = file.path().to_owned();
            if path.is_dir() {
                self.settings.folder = path.to_string_lossy().into_owned();
                self.scan();
            } else {
                self.send(Job::Import(path));
            }
        }
    }

    pub fn show(&mut self, ui: &mut Ui) {
        self.receive(ui.ctx());
        self.take_dropped_files(ui.ctx());

        Panel::left("pages")
            .exact_size(168.0)
            .resizable(false)
            .frame(style::sidebar())
            .show(ui, |ui| self.navigation(ui));
        egui::CentralPanel::default()
            .frame(style::page())
            .show(ui, |ui| {
                self.error_list(ui);
                if matches!(self.page, Page::Match | Page::Highlights) {
                    self.record_bar(ui);
                }
                match self.page {
                    Page::Matches => self.matches_page(ui),
                    Page::Match => self.match_page(ui),
                    Page::Profile => self.profile_page(ui),
                    Page::Highlights => self.highlights_page(ui),
                    Page::Maps => self.maps_page(ui),
                    Page::Videos => self.videos_page(ui),
                    Page::Live => self.live_page(ui),
                    Page::Import => self.import_page(ui),
                }
            });
        self.confirm_delete(ui.ctx());
        // Not with every step of a drag.
        if self.settings != self.saved_settings && !ui.input(|i| i.pointer.any_down()) {
            self.save_settings();
        }
    }

    fn navigation(&mut self, ui: &mut Ui) {
        ui.label(style::heading("CS Tracker", 17.0));
        ui.add_space(18.0);
        ui.spacing_mut().item_spacing.y = 4.0;
        for (page, name) in [
            (Page::Matches, "Matches"),
            (Page::Profile, "Profile"),
            (Page::Highlights, "Highlights"),
            (Page::Maps, "Maps"),
            (Page::Videos, "Videos"),
            (Page::Live, "Live clips"),
            (Page::Import, "Import"),
        ] {
            let current = page == self.page || (page, self.page) == (Page::Matches, Page::Match);
            let size = vec2(ui.available_width(), 38.0);
            let (rect, response) = ui.allocate_exact_size(size, Sense::click());
            let response = response.on_hover_cursor(CursorIcon::PointingHand);
            response.widget_info(|| WidgetInfo::selected(Role::Button, true, current, name));
            if current || response.hovered() || response.has_focus() {
                ui.painter().rect_filled(rect, 6.0, style::RAISED);
            }
            if current {
                let mut edge = rect.shrink2(vec2(0.0, 9.0));
                edge.set_width(3.0);
                ui.painter().rect_filled(edge, 1.5, style::ACCENT);
            }
            let color = if current { style::TEXT } else { style::MUTED };
            let inside = rect.shrink2(vec2(14.0, 0.0));
            let font = FontId::proportional(14.0);
            style::paint_text(ui, inside, Align2::LEFT_CENTER, name, font, color);
            if response.clicked() {
                self.page = page;
            }
        }
        let work = self.work.as_ref().map(|work| &work.status);
        for what in self.busy.iter().chain(work) {
            ui.add_space(16.0);
            ui.horizontal_wrapped(|ui| {
                ui.spinner();
                ui.label(RichText::new(what).size(12.5));
            });
        }
    }

    fn matches_page(&mut self, ui: &mut Ui) {
        if self.matches.is_empty() && self.broken.is_empty() {
            empty_page(ui, self.busy.as_deref());
            return;
        }
        ui.label(style::heading("Matches", 24.0));
        ui.add_space(12.0);
        let mut clicked = None;
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            if !self.matches.is_empty() {
                clicked = match_table(ui, &self.matches, self.me());
            }
            for (id, error) in &self.broken {
                style::card(ui, "Match cannot be loaded", |ui| {
                    ui.label(error);
                    if ui.button("Delete match").clicked() {
                        self.deleting = Some(id.clone());
                    }
                });
            }
        });
        if let Some(i) = clicked {
            let id = self.matches[i].id.clone();
            self.open(&id);
        }
    }

    fn match_page(&mut self, ui: &mut Ui) {
        let me = self.me();
        let selected = |m: &&Saved| Some(&m.id) == self.selected.as_ref();
        let Some(saved) = self.matches.iter().find(selected) else {
            self.page = Page::Matches;
            return;
        };
        self.detail.rank = self.settings.rank;
        let times = &mut self.settings.clip;
        let (chosen, pictures) = (&mut self.chosen, &mut self.pictures);
        match self.detail.show(ui, saved, me, times, chosen, pictures) {
            Some(Action::Delete) => self.deleting = Some(saved.id.clone()),
            Some(Action::SetMe(id)) => self.settings.me = Some(id),
            None => {}
        }
        self.settings.rank = self.detail.rank;
    }

    fn highlights_page(&mut self, ui: &mut Ui) {
        ui.label(style::heading("Highlights", 24.0));
        ui.label(muted("The best moments of all matches."));
        ui.add_space(8.0);
        let me = self.me();
        if me.is_some() {
            ui.checkbox(&mut self.everyone, "Include other players");
        }
        let mut found: Vec<(&Saved, &Highlight)> = self
            .matches
            .iter()
            .flat_map(|s| s.result.highlights.iter().map(move |h| (s, h)))
            .filter(|(_, h)| self.everyone || me.is_none_or(|id| id == h.player))
            .collect();
        found.sort_by(|a, b| b.1.score().total_cmp(&a.1.score()));
        // shortcut: only the best ones are listed, add pages when more matter
        found.truncate(100);
        let (times, chosen) = (&mut self.settings.clip, &mut self.chosen);
        let watch = ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| clips::list(ui, &found, times, chosen, true))
            .inner;
        if let Some((saved, h)) = watch.map(|i| found[i]) {
            let (id, round) = (saved.id.clone(), h.round);
            let parts = times.parts(&saved.result, h);
            self.open(&id);
            if let Some(saved) = self.matches.iter().find(|m| m.id == id) {
                self.detail.watch_clip(&saved.result, round, parts);
            }
        }
    }

    fn profile_page(&mut self, ui: &mut Ui) {
        ui.label(style::heading("Profile", 24.0));
        let Some(me) = self.me() else {
            ui.label(PICK_YOURSELF);
            return;
        };
        let mine = |m: &&Saved| m.result.team_of(me).is_some();
        let (small, full): (Vec<_>, Vec<_>) = self
            .matches
            .iter()
            .filter(mine)
            .partition(|m| m.result.is_wingman());
        let newest = self.matches.iter().find(mine);
        let Some(newest) = newest.map(|m| m.result.is_wingman()) else {
            ui.label("Your averages from all matches show up here.");
            return;
        };
        // Numbers from two against two are no measure for full teams.
        let mut wingman = self.wingman.unwrap_or(newest);
        if small.is_empty() || full.is_empty() {
            wingman = newest;
        }
        ui.horizontal(|ui| {
            if !small.is_empty() && !full.is_empty() {
                for (mode, name, games) in [(true, "Wingman", &small), (false, "5v5", &full)] {
                    let text = format!("{name} ({})", games.len());
                    if ui.selectable_label(wingman == mode, text).clicked() {
                        wingman = mode;
                        self.wingman = Some(mode);
                    }
                }
                ui.add_space(12.0);
            }
            profile::pick_rank(ui, &mut self.settings.rank);
        });
        ui.add_space(8.0);
        let games = if wingman { &small } else { &full };
        let watch = profile::show(ui, games, me, self.settings.rank);
        if let Some((id, tick)) = watch.map(|(game, tick)| (games[game].id.clone(), tick)) {
            self.watch(&id, tick);
        }
    }

    fn maps_page(&mut self, ui: &mut Ui) {
        ui.label(style::heading("Maps", 24.0));
        let Some(me) = self.me() else {
            ui.label(PICK_YOURSELF);
            return;
        };
        let mut played: Vec<(&str, usize)> = Vec::new();
        let mine = |m: &&Saved| m.result.team_of(me).is_some();
        for m in self.matches.iter().filter(mine) {
            match played.iter_mut().find(|(map, _)| *map == m.result.map) {
                Some((_, count)) => *count += 1,
                None => played.push((&m.result.map, 1)),
            }
        }
        played.sort_by_key(|(_, count)| std::cmp::Reverse(*count));
        let Some((most_played, _)) = played.first() else {
            ui.label("Your kills and deaths from all matches on a map show up here.");
            return;
        };
        if !played.iter().any(|(map, _)| *map == self.map) {
            self.map = (*most_played).to_owned();
        }
        ui.horizontal(|ui| {
            let label = ui.label(muted("Map"));
            ComboBox::from_id_salt("map")
                .selected_text(map_name(&self.map))
                .width(170.0)
                .show_ui(ui, |ui| {
                    for (map, count) in &played {
                        let text = format!("{} ({count})", map_name(map));
                        ui.selectable_value(&mut self.map, (*map).to_owned(), text);
                    }
                })
                .response
                .labelled_by(label.id);
            ui.add_space(12.0);
            ui.label(muted("Matches"));
            for (last, name) in [
                (5, "Last 5"),
                (10, "Last 10"),
                (20, "Last 20"),
                (usize::MAX, "All"),
            ] {
                ui.selectable_value(&mut self.last, last, name);
            }
        });
        let games: Vec<&Saved> = self
            .matches
            .iter()
            .filter(mine)
            .filter(|m| m.result.map == self.map)
            .take(self.last)
            .collect();
        let picture = self.pictures.get(&self.map);
        let height = ui.available_height();
        let watch = ScrollArea::vertical()
            .auto_shrink(false)
            .show(ui, |ui| self.heatmap.show(ui, &games, me, picture, height))
            .inner;
        if let Some((id, tick)) = watch.map(|(game, tick)| (games[game].id.clone(), tick)) {
            self.watch(&id, tick);
        }
    }

    /// Open a match in the 2D replay.
    fn watch(&mut self, id: &str, tick: i32) {
        self.open(id);
        if let Some(saved) = self.matches.iter().find(|m| m.id == id) {
            self.detail.watch(&saved.result, tick);
        }
    }

    fn confirm_delete(&mut self, ctx: &Context) {
        let Some(id) = self.deleting.clone() else {
            return;
        };
        let modal = Modal::new(Id::unique("delete")).show(ctx, |ui| {
            ui.set_max_width(320.0);
            ui.label(RichText::new("Delete this match?").heading());
            ui.add_space(8.0);
            ui.label(
                "This removes its stats and the unpacked copy of the demo. \
                 The file you imported stays where it is.",
            );
            ui.add_space(12.0);
            ui.horizontal(|ui| {
                if ui.button("Delete match").clicked() {
                    self.send(Job::Delete(id));
                    ui.close();
                }
                if ui.button("Keep it").clicked() {
                    ui.close();
                }
            });
        });
        if modal.should_close() {
            self.deleting = None;
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        self.show(ui);
    }
}

/// The only player who is in more matches than anybody else.
fn owner(matches: &[Saved]) -> Option<u64> {
    let mut played: HashMap<u64, usize> = HashMap::new();
    for p in matches.iter().flat_map(|m| m.result.players()) {
        *played.entry(p.steam_id).or_default() += 1;
    }
    let most = *played.values().max()?;
    let mut top = played.into_iter().filter(|(_, n)| *n == most);
    let (id, _) = top.next()?;
    (most > 1 && top.next().is_none()).then_some(id)
}

fn match_table(ui: &mut Ui, matches: &[Saved], me: Option<u64>) -> Option<usize> {
    let columns = [
        ("Result", "For the team of the player who is you"),
        ("Score", "Rounds won and lost"),
        ("K / D", "Kills and deaths"),
        ("ADR", "Average damage per round"),
        ("Impact", "Win chance added per round"),
        ("Highlights", "Your multi-kills, clutches and ninja defuses"),
        ("Played", "When the demo file was made"),
    ]
    .map(|(name, hint)| Column { name, hint });
    let rows: Vec<Row> = matches
        .iter()
        .map(|saved| {
            let m = &saved.result;
            let player = m.players().find(|p| Some(p.steam_id) == me);
            let [us, them] = score(m, me);
            let mut strip = None;
            let mut cells = Vec::new();
            if player.is_some() {
                let (word, color) = outcome(us, them);
                strip = Some(color);
                cells.push(Cell {
                    color,
                    ..Cell::plain(word.to_owned())
                });
            } else {
                cells.push(Cell::plain(String::new()));
            }
            cells.push(Cell::plain(format!("{us} : {them}")));
            let shown = player.map(|p| {
                let impact = m.points_per_round(p.steam_id, None, None);
                let clips = m.highlights.iter().filter(|h| h.player == p.steam_id);
                [
                    format!("{} / {}", p.kills, p.deaths),
                    format!("{:.1}", p.adr),
                    impact.map_or(String::new(), |i| format!("{i:+.1} %")),
                    clips.count().to_string(),
                ]
            });
            cells.extend(shown.unwrap_or_default().map(Cell::plain));
            cells.push(Cell {
                color: style::MUTED,
                ..Cell::plain(age(saved.file_time))
            });
            Row {
                name: map_name(&m.map),
                hint: "",
                strip,
                selected: false,
                cells,
            }
        })
        .collect();
    let look = Table {
        id: "matches",
        title: "Map",
        pill: None,
        name_width: 170.0,
        clickable: true,
    };
    ScrollArea::horizontal()
        .id_salt("matches")
        .show(ui, |ui| table(ui, &look, &columns, &rows))
        .inner
}

fn empty_page(ui: &mut Ui, busy: Option<&str>) {
    ui.vertical_centered(|ui| {
        ui.add_space(ui.available_height() * 0.35);
        if let Some(busy) = busy {
            ui.label(style::heading(busy, 20.0));
        } else {
            ui.label(style::heading("Drop a CS2 demo into this window", 20.0));
            ui.add_space(8.0);
            ui.label("Or get your last matches from Steam on the Import page.");
        }
    });
}
