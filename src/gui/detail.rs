use eframe::egui::{
    Align, Align2, Button, ComboBox, CursorIcon, FontId, Frame, Grid, Layout, Margin, Pos2, Rect,
    RichText, ScrollArea, Sense, TextWrapMode, Ui, UiBuilder, WidgetInfo, accesskit::Role, pos2,
    vec2,
};
use egui_plot::{Bar, BarChart, GridMark, HoverPosition, Legend, Line, Plot, PlotPoints};

use super::{
    Loaded,
    clips::{self, ClipTimes},
    heatmap::Heatmap,
    player::Player,
    radar::{Picture, Pictures},
    style::{self, muted},
    table::{Cell, Column, Row, Table, table},
    text::{age, clock, map_name, player_name, reason, score, side_name, weapon_name},
    videos::Chosen,
    worker::Job,
};
use crate::{
    model::{Cause, Impact, Kill, Match, PlayerStats, Ratio, Side, SideAim},
    replay::Replay,
    store::Saved,
    win_chance::knows_map,
    zones::place_name,
};

/// Jumps land this long before the moment itself.
const JUMP_SECS: f32 = 20.0;
/// The same in the 2D replay, where nothing has to load.
const WATCH_SECS: f32 = 8.0;

#[derive(Clone, Copy, Default, PartialEq)]
enum Tab {
    #[default]
    Overview,
    Aim,
    Utility,
    Trades,
    Impact,
    Mistakes,
    Highlights,
    Heatmap,
    Replay,
}

const TABS: [(Tab, &str); 9] = [
    (Tab::Overview, "Overview"),
    (Tab::Aim, "Aim"),
    (Tab::Utility, "Utility"),
    (Tab::Trades, "Trades"),
    (Tab::Impact, "Impact"),
    (Tab::Mistakes, "Mistakes"),
    (Tab::Highlights, "Highlights"),
    (Tab::Heatmap, "Heatmap"),
    (Tab::Replay, "2D replay"),
];

/// What the rest of the window should do.
pub enum Action {
    Delete,
    /// This player is the user.
    SetMe(u64),
}

/// What is shown of the selected match.
pub struct Detail {
    tab: Tab,
    player: Option<u64>,
    rifle: String,
    deaths: bool,
    missed_trades: bool,
    copied: Option<String>,
    heatmap: Heatmap,
    /// `None` until somebody wants to see it.
    replay: Option<Loaded<Box<Replay>>>,
    watched: Option<Player>,
}

impl Default for Detail {
    fn default() -> Self {
        Self {
            tab: Tab::default(),
            player: None,
            rifle: String::new(),
            deaths: true,
            missed_trades: true,
            copied: None,
            heatmap: Heatmap::default(),
            replay: None,
            watched: None,
        }
    }
}

impl Detail {
    pub fn add_replay(&mut self, replay: Result<Box<Replay>, String>) {
        self.replay = Some(match replay {
            Ok(replay) => Loaded::Ready(replay),
            Err(e) => Loaded::Missing(format!("The replay was not loaded: {e}")),
        });
    }

    /// Open the 2D replay shortly before a moment.
    pub fn watch(&mut self, m: &Match, tick: i32) {
        self.tab = Tab::Replay;
        let watched = self.watched.get_or_insert_with(|| Player::new(m));
        watched.jump(m, tick - (WATCH_SECS * m.tick_rate) as i32);
    }

    /// Play parts of one round in the 2D replay.
    pub fn watch_clip(&mut self, m: &Match, round: i32, parts: Vec<[i32; 2]>) {
        self.tab = Tab::Replay;
        let watched = self.watched.get_or_insert_with(|| Player::new(m));
        watched.play_clip(m, round, parts);
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        saved: &Saved,
        me: Option<u64>,
        times: &mut ClipTimes,
        to_record: &mut Chosen,
        pictures: &mut Pictures,
    ) -> Option<Action> {
        let m = &saved.result;
        let known = |id: &u64| m.team_of(*id).is_some();
        let first = || m.players().next().map(|p| p.steam_id);
        let chosen = self.player.or(me).filter(known).or_else(first);
        let Some(player) = m.players().find(|p| Some(p.steam_id) == chosen) else {
            ui.label("Nobody played in this match.");
            let delete = ui.button("Delete match").clicked();
            return delete.then_some(Action::Delete);
        };
        let id = player.steam_id;

        if self.tab == Tab::Replay && self.replay.is_none() {
            self.replay = Some(Loaded::Loading);
            let _ = pictures.jobs.send(Job::Replay {
                id: saved.id.clone(),
                demo: saved.demo.clone(),
                spans: m.spans(),
                tick_rate: m.tick_rate,
            });
        }
        let picture = pictures.get(&m.map);
        let mut action = self
            .banner(ui, saved, id, picture)
            .then_some(Action::Delete);
        ui.add_space(10.0);

        if self.tab == Tab::Replay {
            self.show_replay(ui, m, picture);
            return action;
        }
        if self.tab != Tab::Highlights {
            ui.horizontal(|ui| {
                self.pick_player(ui, m, player);
                let button = Button::new("This is me");
                if me != Some(id)
                    && ui
                        .add(button)
                        .on_hover_text("Show this player first in every match")
                        .clicked()
                {
                    action = Some(Action::SetMe(id));
                }
            });
            ui.add_space(10.0);
        }
        let height = ui.available_height();
        ScrollArea::vertical()
            .id_salt(self.tab as u8)
            .auto_shrink(false)
            .show(ui, |ui| match self.tab {
                Tab::Overview => self.overview(ui, m, player),
                Tab::Aim => self.aim(ui, m, player),
                Tab::Utility => self.utility(ui, m, player),
                Tab::Trades => compare(ui, m, player, "Trades and opening duels", TRADES),
                Tab::Impact => impact(ui, m, player),
                Tab::Mistakes => self.mistakes(ui, saved, player),
                Tab::Highlights => {
                    let all: Vec<_> = m.highlights.iter().map(|h| (saved, h)).collect();
                    if let Some(i) = clips::list(ui, &all, times, to_record, false) {
                        let h = &m.highlights[i];
                        self.watch_clip(m, h.round, times.parts(m, h));
                    }
                }
                Tab::Heatmap => {
                    let spot = self.heatmap.show(ui, &[saved], id, picture, height);
                    if let Some((_, tick)) = spot {
                        self.watch(m, tick);
                    }
                }
                Tab::Replay => {}
            });
        action
    }

    /// Returns whether the user wants to delete the match.
    fn banner(&mut self, ui: &mut Ui, saved: &Saved, id: u64, picture: &Loaded<Picture>) -> bool {
        const TABS_HEIGHT: f32 = 40.0;
        let m = &saved.result;
        let size = vec2(ui.available_width(), 126.0);
        let (area, _) = ui.allocate_exact_size(size, Sense::hover());
        ui.painter().rect_filled(area, 10.0, style::CARD);
        if let Loaded::Ready(picture) = picture {
            picture.backdrop(ui, area, 10.0);
        }
        let (top, tabs) = area.split_top_bottom_at_y(area.bottom() - TABS_HEIGHT);
        let shade = style::PAGE.gamma_multiply(0.72);
        let round = eframe::egui::CornerRadius {
            nw: 0,
            ne: 0,
            sw: 10,
            se: 10,
        };
        ui.painter().rect_filled(tabs, round, shade);

        let [us, them] = score(m, Some(id));
        let (result, color) = outcome(us, them);
        let mut delete = false;
        let inside = UiBuilder::new()
            .max_rect(top.shrink2(vec2(16.0, 14.0)))
            .layout(Layout::left_to_right(Align::Center));
        ui.scope_builder(inside, |ui| {
            Frame::new()
                .fill(style::PAGE.gamma_multiply(0.88))
                .corner_radius(8)
                .inner_margin(Margin::symmetric(16, 5))
                .show(ui, |ui| {
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        let result = RichText::new(result).font(style::bold(12.0));
                        ui.label(result.color(color));
                        ui.horizontal(|ui| {
                            ui.spacing_mut().item_spacing.x = 6.0;
                            let ours = style::heading(&us.to_string(), 24.0);
                            ui.label(ours.color(color));
                            ui.label(style::heading(&format!(": {them}"), 24.0));
                        });
                    });
                });
            ui.add_space(10.0);
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.add_space(4.0);
                ui.label(style::heading(&map_name(&m.map), 24.0));
                let players = m.teams.iter().map(|t| t.players.len().to_string());
                let format = players.collect::<Vec<_>>().join("v");
                let line = format!("{format}, {}", age(saved.file_time));
                ui.label(RichText::new(line).size(12.5));
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                delete = ui.button("Delete match").clicked();
            });
        });

        let inside = UiBuilder::new().max_rect(tabs.shrink2(vec2(8.0, 0.0)));
        ui.scope_builder(inside, |ui| {
            ScrollArea::horizontal()
                .id_salt("tabs")
                .scroll_bar_visibility(eframe::egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = 0.0;
                        for (tab, name) in TABS {
                            if tab_button(ui, self.tab == tab, name, TABS_HEIGHT) {
                                self.tab = tab;
                            }
                        }
                    });
                });
        });
        ui.advance_cursor_after_rect(area);
        delete
    }

    fn pick_player(&mut self, ui: &mut Ui, m: &Match, player: &PlayerStats) {
        let label = ui.label(muted("Player"));
        ComboBox::from_id_salt("player")
            .selected_text(&player.name)
            .width(190.0)
            .height(420.0)
            .show_ui(ui, |ui| {
                for p in m.players() {
                    ui.selectable_value(&mut self.player, Some(p.steam_id), &p.name);
                }
            })
            .response
            .labelled_by(label.id);
    }

    fn show_replay(&mut self, ui: &mut Ui, m: &Match, picture: &Loaded<Picture>) {
        let height = ui.available_height();
        let (Some(Loaded::Ready(replay)), Loaded::Ready(picture)) = (&self.replay, picture) else {
            let replay = self.replay.as_ref().and_then(Loaded::error);
            if let Some(error) = replay.or(picture.error()) {
                ui.label(error);
            } else {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("Reading the movement from the demo");
                });
            }
            return;
        };
        let watched = self.watched.get_or_insert_with(|| Player::new(m));
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            watched.show(ui, m, replay, picture, height);
        });
    }

    fn overview(&mut self, ui: &mut Ui, m: &Match, player: &PlayerStats) {
        let id = player.steam_id;
        tiles(ui, m, player);
        ui.add_space(12.0);
        let title = format!("Rounds of {}", player.name);
        if let Some(tick) = style::card(ui, &title, |ui| round_strip(ui, m, id)) {
            self.watch(m, tick + (WATCH_SECS * m.tick_rate) as i32);
        }

        let everyone: Vec<_> = m.players().map(|p| overview_values(m, p)).collect();
        let columns = OVERVIEW.map(|(name, hint, _)| Column { name, hint });
        // The winner first.
        let mut teams = [0, 1];
        teams.sort_by_key(|&t| std::cmp::Reverse(m.teams[t].score));
        for team in teams {
            let (us, them) = (m.teams[team].score, m.teams[1 - team].score);
            let (word, color) = match us.cmp(&them) {
                std::cmp::Ordering::Greater => ("WIN", style::GOOD),
                std::cmp::Ordering::Less => ("LOSS", style::BAD),
                std::cmp::Ordering::Equal => ("DRAW", style::WARN),
            };
            let players = &m.teams[team].players;
            let rows: Vec<Row> = players
                .iter()
                .map(|p| {
                    let values = overview_values(m, p).into_iter().enumerate();
                    let cells = values.map(|(i, (value, text))| {
                        let column = everyone.iter().filter_map(|v| v[i].0);
                        let most = column.clone().fold(0.0, f32::max);
                        let color = judge(value, mean(column), OVERVIEW[i].2);
                        let bar = match value {
                            Some(v) if v > 0.0 && most > 0.0 => v / most,
                            _ => 0.0,
                        };
                        Cell {
                            color,
                            bar,
                            ..Cell::plain(text)
                        }
                    });
                    Row {
                        name: p.name.clone(),
                        hint: "",
                        strip: Some(color),
                        selected: p.steam_id == id,
                        cells: cells.collect(),
                    }
                })
                .collect();
            let look = Table {
                id: ["team0", "team1"][team],
                title: ["Started T", "Started CT"][team],
                pill: Some((word, color)),
                name_width: 170.0,
                clickable: true,
            };
            let clicked = ScrollArea::horizontal()
                .id_salt(look.id)
                .show(ui, |ui| table(ui, &look, &columns, &rows))
                .inner;
            if let Some(i) = clicked {
                self.player = Some(players[i].steam_id);
            }
        }
        ui.label(muted(
            "Green is better and red is worse than the average of everyone in the match, \
             by a tenth or more.",
        ));
    }

    fn aim(&mut self, ui: &mut Ui, m: &Match, player: &PlayerStats) {
        let Some(aim) = &player.aim else {
            ui.label(
                "Aim stats need the walls of the map, and nobody published them for this one.",
            );
            return;
        };
        let everyone = || m.players().filter_map(|p| p.aim.as_ref());
        let rows: Vec<Row> = AIM
            .iter()
            .map(|stat| {
                let average = mean(everyone().filter_map(|a| (stat.get)(&a.total).0));
                let sides = [&aim.total, &aim.t, &aim.ct].map(|s| stat.cell(s, average));
                stat.row(sides, average)
            })
            .collect();
        stat_table(ui, "Aim", &["Match", "As T", "As CT", "Everyone"], &rows);
        ui.add_space(6.0);

        let mut rifles: Vec<&String> = aim.spray.keys().collect();
        rifles.sort_by_key(|&r| std::cmp::Reverse(aim.spray[r].iter().map(|b| b.all).sum::<u32>()));
        let Some(&most_used) = rifles.first() else {
            ui.label("No rifle shots at a visible enemy in this match.");
            return;
        };
        if !aim.spray.contains_key(&self.rifle) {
            self.rifle.clone_from(most_used);
        }
        style::card(ui, "Spray control", |ui| {
            ui.label(muted(
                "How often each bullet of a spray hits, with an enemy in view.",
            ));
            ui.horizontal_wrapped(|ui| {
                for rifle in rifles {
                    ui.selectable_value(&mut self.rifle, rifle.clone(), weapon_name(rifle));
                }
            });
            spray_chart(ui, m, player, &aim.spray[&self.rifle], &self.rifle);
        });
    }

    fn utility(&mut self, ui: &mut Ui, m: &Match, player: &PlayerStats) {
        compare(ui, m, player, "Grenades", UTILITY);
        ui.add_space(6.0);
        let mine = |s: &&crate::model::Smoke| s.thrower == player.steam_id;
        let smokes: Vec<_> = m.smokes.iter().filter(mine).collect();
        style::card(ui, "Smokes", |ui| {
            if smokes.is_empty() {
                ui.label("None thrown.");
                return;
            }
            Grid::new("smokes")
                .striped(true)
                .spacing(vec2(24.0, 5.0))
                .show(ui, |ui| {
                    for name in ["Round", "Side", "Time", "Position", "", ""] {
                        ui.label(muted(name));
                    }
                    ui.end_row();
                    for s in smokes {
                        ui.label(s.round.to_string());
                        ui.label(side_name(s.side));
                        ui.label(clock(m, s.round, s.tick));
                        ui.label(s.pos.map(|v| format!("{v:.0}")).join(", "));
                        self.watch_button(ui, m, s.tick);
                        self.copy_jump(ui, m, s.tick);
                        ui.end_row();
                    }
                });
        });
    }

    fn mistakes(&mut self, ui: &mut Ui, saved: &Saved, player: &PlayerStats) {
        let m = &saved.result;
        let id = player.steam_id;
        style::card(ui, "Deaths and missed trades", |ui| {
            if saved.demo.exists() {
                ui.horizontal_wrapped(|ui| {
                    let open = format!("playdemo \"{}\"", saved.demo.display());
                    self.copy_button(ui, "Copy demo command", open);
                    ui.label(muted(
                        "Open the demo with it in the CS2 console. Then paste a jump, \
                         which starts 20 seconds early.",
                    ));
                });
            } else {
                let gone = format!("The demo is no longer at {}.", saved.demo.display());
                ui.label(RichText::new(gone).color(style::BAD));
                ui.label("Import it again from its new place to use the jumps.");
            }
            ui.horizontal(|ui| {
                ui.checkbox(&mut self.deaths, "Deaths");
                ui.checkbox(&mut self.missed_trades, "Missed trades")
                    .on_hover_text(
                        "A teammate died nearby and nobody killed the enemy within 5 seconds",
                    );
            });
            ui.add_space(6.0);

            let wanted = |k: &&Kill| {
                (self.deaths && k.victim == id) || (self.missed_trades && missed_trade(k, id))
            };
            let shown: Vec<&Kill> = m.kills.iter().filter(wanted).collect();
            if shown.is_empty() {
                ui.label("Nothing to show.");
                return;
            }
            ScrollArea::horizontal().id_salt("mistakes").show(ui, |ui| {
                Grid::new("mistakes")
                    .striped(true)
                    .spacing(vec2(15.0, 6.0))
                    .show(ui, |ui| {
                        for name in ["Round", "Time", "", ""] {
                            ui.label(muted(name));
                        }
                        right(ui, |ui| ui.label(muted("Win chance")).on_hover_text(COST));
                        ui.label(muted("What happened"));
                        ui.end_row();
                        for k in shown {
                            ui.label(k.round.to_string());
                            ui.label(clock(m, k.round, k.tick));
                            self.watch_button(ui, m, k.tick);
                            self.copy_jump(ui, m, k.tick);
                            right(ui, |ui| ui.label(Unit::Points.show(cost(m, k))));
                            ui.vertical(|ui| {
                                ui.spacing_mut().item_spacing.y = 0.0;
                                ui.style_mut().wrap_mode = Some(TextWrapMode::Extend);
                                ui.label(what_happened(m, k, id));
                                ui.label(muted(&details(k, id)));
                            });
                            ui.end_row();
                        }
                    });
            });
        });
    }

    fn watch_button(&mut self, ui: &mut Ui, m: &Match, tick: i32) {
        if ui
            .button("Watch")
            .on_hover_text("In the 2D replay")
            .clicked()
        {
            self.watch(m, tick);
        }
    }

    fn copy_jump(&mut self, ui: &mut Ui, m: &Match, tick: i32) {
        let start = (tick - (JUMP_SECS * m.tick_rate) as i32).max(0);
        self.copy_button(ui, "Copy jump", format!("demo_gototick {start}"));
    }

    fn copy_button(&mut self, ui: &mut Ui, label: &str, command: String) {
        let copied = self.copied.as_ref() == Some(&command);
        // Same width in both states, so the row does not move.
        let text = if copied { "Copied" } else { label };
        let button = ui.add(Button::new(text).min_size(vec2(98.0, 0.0)));
        if button.on_hover_text(&command).clicked() {
            ui.ctx().copy_text(command.clone());
            self.copied = Some(command);
        }
    }
}

pub fn outcome(us: u32, them: u32) -> (&'static str, eframe::egui::Color32) {
    match us.cmp(&them) {
        std::cmp::Ordering::Greater => ("VICTORY", style::GOOD),
        std::cmp::Ordering::Less => ("DEFEAT", style::BAD),
        std::cmp::Ordering::Equal => ("DRAW", style::WARN),
    }
}

fn tab_button(ui: &mut Ui, selected: bool, name: &str, height: f32) -> bool {
    let color = if selected { style::ACCENT } else { style::TEXT };
    let font = FontId::proportional(13.5);
    let text = ui.painter().layout_no_wrap(name.to_owned(), font, color);
    let size = vec2(text.size().x + 24.0, height);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    let response = response.on_hover_cursor(CursorIcon::PointingHand);
    response.widget_info(|| WidgetInfo::selected(Role::Tab, true, selected, name));
    if response.hovered() || response.has_focus() {
        ui.painter()
            .rect_filled(rect, 4.0, style::HOVERED.gamma_multiply(0.6));
    }
    let at = Align2::CENTER_CENTER.align_size_within_rect(text.size(), rect);
    ui.painter().galley(at.min, text, color);
    if selected {
        let (_, line) = rect.split_top_bottom_at_y(rect.bottom() - 3.0);
        ui.painter()
            .rect_filled(line.shrink2(vec2(10.0, 0.0)), 1.5, color);
        response.scroll_to_me(None);
    }
    response.clicked()
}

/// Name, explanation and whether more is better.
const OVERVIEW: [(&str, &str, Option<bool>); 11] = [
    ("K", "Kills", Some(true)),
    ("D", "Deaths", Some(false)),
    ("A", "Assists, including flash assists", Some(true)),
    ("ADR", "Average damage per round", Some(true)),
    ("Impact", IMPACT, Some(true)),
    ("Crosshair", CROSSHAIR, Some(false)),
    ("Time to damage", TTD, Some(false)),
    ("Counter-strafing", COUNTER_STRAFE, Some(true)),
    ("Accuracy", ACCURACY, Some(true)),
    (
        "Opening duels",
        "First kills out of first kills and first deaths",
        None,
    ),
    ("Trade kills", TRADE_KILLS, None),
];

/// The number to compare and how it reads, for each column of `OVERVIEW`.
fn overview_values(m: &Match, p: &PlayerStats) -> [(Option<f32>, String); 11] {
    let aim = p.aim.as_ref().map(|a| &a.total);
    let count = |n: i32| (Some(n as f32), n.to_string());
    let show = |unit: Unit, value| (value, unit.show(value));
    let of = |r: Ratio| (Some(r.good as f32), out_of(r));
    [
        count(p.kills),
        count(p.deaths),
        count(p.assists),
        (Some(p.adr), format!("{:.1}", p.adr)),
        show(Unit::Points, m.points_per_round(p.steam_id, None, None)),
        show(Unit::Degrees, aim.and_then(|a| a.crosshair_deg)),
        show(Unit::Ms, aim.and_then(|a| a.ttd_ms)),
        show(Unit::Percent, aim.and_then(|a| a.counter_strafe.percent())),
        show(Unit::Percent, aim.and_then(|a| a.accuracy.percent())),
        of(p.opening_duels),
        of(p.trade_kills),
    ]
}

/// The most important numbers of one player.
fn tiles(ui: &mut Ui, m: &Match, player: &PlayerStats) {
    const SHOWN: [usize; 5] = [3, 4, 5, 6, 7];
    let values = overview_values(m, player);
    let everyone: Vec<_> = m.players().map(|p| overview_values(m, p)).collect();
    let mut tiles = vec![(
        "Kills / deaths / assists",
        format!("{} / {} / {}", player.kills, player.deaths, player.assists),
        format!(
            "K/D {:.2}",
            player.kills as f32 / player.deaths.max(1) as f32
        ),
        style::TEXT,
    )];
    for i in SHOWN {
        let (name, _, higher) = OVERVIEW[i];
        let average = mean(everyone.iter().filter_map(|v| v[i].0));
        let unit = match name {
            "Impact" => Unit::Points,
            "Crosshair" => Unit::Degrees,
            "Time to damage" => Unit::Ms,
            "Counter-strafing" => Unit::Percent,
            _ => Unit::Count,
        };
        tiles.push((
            name,
            values[i].1.clone(),
            format!("everyone {}", unit.show(average)),
            judge(values[i].0, average, higher),
        ));
    }
    const GAP: f32 = 8.0;
    let columns = if ui.available_width() > 800.0 { 6 } else { 3 };
    let width = (ui.available_width() - GAP * (columns as f32 - 1.0)) / columns as f32;
    for line in tiles.chunks(columns) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = GAP;
            for (name, value, below, color) in line {
                let (rect, _) = ui.allocate_exact_size(vec2(width, 82.0), Sense::hover());
                ui.painter().rect_filled(rect, 8.0, style::CARD);
                let inside = UiBuilder::new()
                    .max_rect(rect.shrink2(vec2(12.0, 9.0)))
                    .layout(Layout::top_down(Align::LEFT));
                let ui = &mut ui.new_child(inside);
                ui.spacing_mut().item_spacing.y = 0.0;
                ui.label(RichText::new(*name).size(12.0).color(style::MUTED));
                ui.label(style::heading(value, 20.0).color(*color));
                ui.label(RichText::new(below).size(11.5).color(style::MUTED));
            }
        });
    }
}

/// Every round as a block above the line when won and below it when lost, in
/// the color of the side that won. Kills of the player are below. Returns the
/// start of a clicked round.
fn round_strip(ui: &mut Ui, m: &Match, id: u64) -> Option<i32> {
    const BLOCK: f32 = 18.0;
    const NAMES: f32 = 44.0;
    let ours = m.team_of(id).unwrap_or(0);
    let count = m.rounds.len().max(1) as f32;
    let width = ((ui.available_width() - NAMES) / count).min(40.0);
    let muted = |ui: &Ui, at: Pos2, align, text: &str| {
        let font = FontId::proportional(12.0);
        ui.painter().text(at, align, text, font, style::MUTED);
    };
    let (area, _) = ui.allocate_exact_size(
        vec2(NAMES + width * count, 2.0 * BLOCK + 38.0),
        Sense::hover(),
    );
    let middle = area.top() + BLOCK + 1.0;
    let won_row = pos2(area.left(), middle - BLOCK / 2.0);
    muted(ui, won_row, Align2::LEFT_CENTER, "Won");
    let lost_row = pos2(area.left(), middle + BLOCK / 2.0);
    muted(ui, lost_row, Align2::LEFT_CENTER, "Lost");
    let kills_row = pos2(area.left(), area.top() + 2.0 * BLOCK + 11.0);
    muted(ui, kills_row, Align2::LEFT_CENTER, "Kills");

    let mut clicked = None;
    for (i, r) in m.rounds.iter().enumerate() {
        let left = area.left() + NAMES + width * i as f32;
        let cell = Rect::from_min_size(pos2(left, area.top()), vec2(width, area.height()));
        let won = r.winner == ours;
        let in_round = || m.kills.iter().filter(|k| k.round == r.num);
        let kills = in_round()
            .filter(|k| k.killer == Some(id) && k.by_enemy())
            .count();
        let death = in_round().find(|k| k.victim == id);
        let died = death.map_or("Survived".to_owned(), |k| {
            format!("Died at {}", clock(m, r.num, k.tick))
        });
        let text = format!(
            "Round {} as {}\n{}, {}\nKills: {kills}\n{died}\nImpact: {}\nClick to watch",
            r.num,
            side_name(m.side_of(ours, r)),
            if won { "Won" } else { "Lost" },
            reason(r),
            Unit::Points.show(Some(m.points_in(id, r.num, None))),
        );
        let response = ui
            .interact(cell, ui.scope_id().with(("round", i)), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        response.widget_info(|| {
            WidgetInfo::labeled(Role::Button, true, format!("Watch round {}", r.num))
        });
        if response.hovered() || response.has_focus() {
            ui.painter().rect_filled(cell, 4.0, style::HOVERED);
        }
        if response.on_hover_text(text).clicked() {
            clicked = Some(r.start_tick);
        }

        let top = if won {
            middle - BLOCK - 1.0
        } else {
            middle + 1.0
        };
        let block = Rect::from_min_size(pos2(left + 1.0, top), vec2(width - 2.0, BLOCK));
        ui.painter()
            .rect_filled(block, 3.0, style::side_color(r.winner_side));
        for dot in 0..kills {
            let x = cell.center().x + (dot as f32 - (kills as f32 - 1.0) / 2.0) * 6.0;
            ui.painter()
                .circle_filled(pos2(x, kills_row.y), 2.2, style::TEXT);
        }
        let number = pos2(cell.center().x, area.bottom());
        muted(ui, number, Align2::CENTER_BOTTOM, &r.num.to_string());
    }
    ui.horizontal(|ui| {
        for (side, text) in [(Side::T, "T won"), (Side::Ct, "CT won")] {
            let (square, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
            ui.painter()
                .rect_filled(square, 2.0, style::side_color(side));
            ui.label(style::muted(text));
        }
    });
    clicked
}

fn impact(ui: &mut Ui, m: &Match, player: &PlayerStats) {
    ui.label(muted(IMPACT));
    if !knows_map(&m.map) {
        ui.label("The win chance model never saw this map, so this is a rough guess.");
    } else if m.is_wingman() {
        ui.label("The win chance model learned from 5v5 matches, so this is a rough guess.");
    }
    ui.add_space(6.0);
    let rows: Vec<Row> = CAUSES
        .iter()
        .map(|(cause, name, hint)| {
            let cells = [None, Some(Side::T), Some(Side::Ct)].map(|side| {
                let points = m.points_per_round(player.steam_id, side, *cause);
                let color = match points {
                    Some(p) if p >= 0.05 => style::GOOD,
                    Some(p) if p <= -0.05 => style::BAD,
                    _ => style::TEXT,
                };
                Cell {
                    color,
                    ..Cell::plain(Unit::Points.show(points))
                }
            });
            Row {
                name: (*name).to_owned(),
                hint,
                strip: None,
                selected: false,
                cells: cells.into(),
            }
        })
        .collect();
    stat_table(ui, "Per round", &["Match", "As T", "As CT"], &rows);
    ui.add_space(6.0);
    style::card(ui, "Round by round", |ui| impact_chart(ui, m, player));
}

fn compare(ui: &mut Ui, m: &Match, player: &PlayerStats, title: &str, stats: &[Stat<PlayerStats>]) {
    let rows: Vec<Row> = stats
        .iter()
        .map(|stat| {
            let average = mean(m.players().filter_map(|p| (stat.get)(p).0));
            stat.row([stat.cell(player, average)], average)
        })
        .collect();
    stat_table(ui, title, &["Match", "Everyone"], &rows);
}

fn stat_table(ui: &mut Ui, title: &str, columns: &[&'static str], rows: &[Row]) {
    let columns: Vec<Column> = columns
        .iter()
        .map(|&name| Column {
            name,
            hint: match name {
                "Everyone" => "Average of all players in the match",
                "Match" => "All rounds",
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

impl<T> Stat<T> {
    fn cell(&self, of: &T, average: Option<f32>) -> Cell {
        let (value, detail) = (self.get)(of);
        Cell {
            detail,
            color: judge(value, average, self.higher),
            ..Cell::plain(self.unit.show(value))
        }
    }

    fn row<const N: usize>(&self, cells: [Cell; N], average: Option<f32>) -> Row {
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

/// Colors a value that is better or worse than the average by a tenth.
pub fn judge(
    value: Option<f32>,
    average: Option<f32>,
    higher: Option<bool>,
) -> eframe::egui::Color32 {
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

fn impact_chart(ui: &mut Ui, m: &Match, player: &PlayerStats) {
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

fn spray_chart(ui: &mut Ui, m: &Match, player: &PlayerStats, bullets: &[Ratio], rifle: &str) {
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

pub const CROSSHAIR: &str = "How far you turned between seeing an enemy and hitting them. \
    Median, lower is better.";
pub const TTD: &str = "Time from seeing an enemy to hitting them. Median of duels under 1 second.";
pub const COUNTER_STRAFE: &str = "Rifle shots at a visible enemy fired slower than 34 % of top speed, \
    without shots while crouched.";
const ACCURACY: &str = "Shots that hit, out of those fired with an enemy in view.";
const TRADE_KILLS: &str = "Teammates who died a short walk from you and whose killer you \
    killed within 5 seconds.";

const IMPACT: &str = "How much the player changed the team's chance to win, on average per round.";
const COST: &str = "How much the death lowered the team's chance to win the round.";

type CauseRow = (Option<Cause>, &'static str, &'static str);

const CAUSES: &[CauseRow] = &[
    (
        Some(Cause::Fight),
        "Fights",
        "Damage and kills, minus damage taken and deaths.",
    ),
    (
        Some(Cause::Trade),
        "Trades",
        "Kills that avenged a teammate within 5.25 seconds, minus deaths to such kills. \
            The avenged teammate gets a share.",
    ),
    (
        Some(Cause::Flash),
        "Flash assists",
        "A quarter of a kill for whoever blinded the victim.",
    ),
    (
        Some(Cause::Bomb),
        "Bomb",
        "Plants, defuses and explosions. Defuses and explosions are split among the team.",
    ),
    (
        Some(Cause::Clock),
        "Time running out",
        "Split among everyone who survived the round.",
    ),
    (None, "Total", "All of the above."),
];

#[derive(Clone, Copy)]
pub enum Unit {
    Percent,
    /// A gain or loss in percentage points.
    Points,
    Degrees,
    Ms,
    Secs,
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
            Self::Count if v.fract() == 0.0 => format!("{v:.0}"),
            Self::Count => format!("{v:.1}"),
        }
    }
}

/// A stat with the numbers behind it.
pub type Value = (Option<f32>, String);

struct Stat<T> {
    name: &'static str,
    hint: &'static str,
    unit: Unit,
    /// Whether more is better, if either is.
    higher: Option<bool>,
    get: fn(&T) -> Value,
}

const AIM: &[Stat<SideAim>] = &[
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

const UTILITY: &[Stat<PlayerStats>] = &[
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

const TRADES: &[Stat<PlayerStats>] = &[
    Stat {
        name: "Trade kills",
        hint: TRADE_KILLS,
        unit: Unit::Percent,
        higher: Some(true),
        get: |p| share(p.trade_kills),
    },
    Stat {
        name: "Your deaths traded",
        hint: "Deaths with a teammate a short walk away, and how many of them were avenged \
            within 5 seconds.",
        unit: Unit::Percent,
        higher: Some(true),
        get: |p| share(p.traded_deaths),
    },
    Stat {
        name: "Opening duels won",
        hint: "Rounds where you got the first kill or were the first to die.",
        unit: Unit::Percent,
        higher: Some(true),
        get: |p| share(p.opening_duels),
    },
    Stat {
        name: "Rounds won after your opening kill",
        hint: "What the first kill was worth.",
        unit: Unit::Percent,
        higher: Some(true),
        get: |p| share(p.won_after_opening_kill),
    },
    Stat {
        name: "Rounds won after your opening death",
        hint: "How often the team recovered.",
        unit: Unit::Percent,
        higher: Some(true),
        get: |p| share(p.won_after_opening_death),
    },
];

fn right<R>(ui: &mut Ui, add: impl FnOnce(&mut Ui) -> R) {
    ui.with_layout(Layout::right_to_left(Align::Center), add);
}

pub fn share(r: Ratio) -> Value {
    let detail = if r.all > 0 { out_of(r) } else { String::new() };
    (r.percent(), detail)
}

fn per(sum: u32, count: u32) -> Value {
    if count == 0 {
        return (None, "none thrown".to_owned());
    }
    (
        Some(sum as f32 / count as f32),
        format!("{sum} from {count}"),
    )
}

fn out_of(r: Ratio) -> String {
    format!("{} of {}", r.good, r.all)
}

fn mean(values: impl Iterator<Item = f32>) -> Option<f32> {
    let values: Vec<f32> = values.collect();
    (!values.is_empty()).then(|| values.iter().sum::<f32>() / values.len() as f32)
}

/// Win chance the victim's team lost with this death.
fn cost(m: &Match, k: &Kill) -> Option<f32> {
    let fights = |i: &&Impact| matches!(i.cause, Cause::Fight | Cause::Trade) && i.points < 0.0;
    let at_death = m
        .impacts
        .iter()
        .filter(|i| i.tick == k.tick && i.player == k.victim);
    at_death.filter(fights).map(|i| i.points).reduce(f32::min)
}

fn missed_trade(k: &Kill, id: u64) -> bool {
    k.traded_by.is_none() && k.could_trade.contains(&id)
}

fn what_happened(m: &Match, k: &Kill, id: u64) -> String {
    let name = |id| player_name(m, id);
    let weapon = weapon_name(&k.weapon);
    if k.victim != id {
        let killer = k.killer.map_or("nobody", name);
        return format!("{} died nearby to {killer} ({weapon})", name(k.victim));
    }
    match k.killer {
        Some(killer) if killer == id => format!("Killed yourself ({weapon})"),
        Some(killer) if k.by_enemy() => format!("Killed by {} ({weapon})", name(killer)),
        Some(killer) => format!("Killed by teammate {} ({weapon})", name(killer)),
        None => "Died without a killer".to_owned(),
    }
}

fn details(k: &Kill, id: u64) -> String {
    if k.victim != id {
        return "Not traded".to_owned();
    }
    let mut details = Vec::new();
    details.extend(k.place.as_deref().map(place_name));
    if k.opening {
        details.push("first death of the round".to_owned());
    }
    if k.traded_by.is_some() {
        details.push("traded".to_owned());
    } else if !k.could_trade.is_empty() {
        details.push(format!("not traded by {} nearby", k.could_trade.len()));
    }
    if !k.unused.is_empty() {
        details.push(format!("unused {}", k.unused.join(", ")));
    }
    let mut text = details.join(" · ");
    if let Some(first) = text.get_mut(..1) {
        first.make_ascii_uppercase();
    }
    text
}
