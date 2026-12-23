mod impact;
mod mistakes;
mod overview;

use eframe::egui::{
    Align, Align2, Button, ComboBox, CursorIcon, FontId, Frame, Grid, Layout, Margin, Pos2, Rect,
    RichText, ScrollArea, Sense, TextWrapMode, Ui, UiBuilder, WidgetInfo, accesskit::Role, pos2,
    vec2,
};

use super::{
    Loaded,
    charts::{impact_chart, spray_chart},
    clips::{self, ClipTimes},
    heatmap::Heatmap,
    player::Player,
    profile::pick_rank,
    radar::{Picture, Pictures},
    stats::{
        ACCURACY, AIM, AIM_SCORE, COUNTER_STRAFE, CROSSHAIR, IMPACT, TRADE_KILLS, TTD, UTILITY,
        UTILITY_SCORE, Unit, compare, judge, mean, out_of, stat_table,
    },
    style::{self, muted},
    table::{Cell, Column, Row, Table, table},
    text::{age, clock, map_name, player_name, reason, score, side_name, weapon_name},
    videos::Chosen,
    worker::Job,
};
use crate::{
    model::{Cause, Kill, Match, PlayerStats, Ratio, Side},
    rating::{self, Rank},
    replay::Replay,
    store::Saved,
    win_chance::knows_map,
    zones::place_name,
};
use mistakes::Moments;
pub use overview::{Tile, tile_row};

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
    Impact,
    Mistakes,
    Highlights,
    Heatmap,
    Replay,
}

const TABS: [(Tab, &str); 8] = [
    (Tab::Overview, "Overview"),
    (Tab::Aim, "Aim"),
    (Tab::Utility, "Utility"),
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
#[derive(Default)]
pub struct Detail {
    tab: Tab,
    /// Aim stats are compared with its average player.
    pub rank: Rank,
    player: Option<u64>,
    rifle: String,
    moments: Moments,
    all_moments: bool,
    copied: Option<String>,
    heatmap: Heatmap,
    /// `None` until somebody wants to see it.
    replay: Option<Loaded<Box<Replay>>>,
    watched: Option<Player>,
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
                Tab::Impact => impact::impact(ui, m, player),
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

    fn aim(&mut self, ui: &mut Ui, m: &Match, player: &PlayerStats) {
        let Some(aim) = &player.aim else {
            ui.label(
                "Aim stats need the walls of the map, and nobody published them for this one.",
            );
            return;
        };
        let everyone = || m.players().filter_map(|p| p.aim.as_ref());
        let ours = Some(rating::aim(&aim.total));
        let average = mean(everyone().map(|a| rating::aim(&a.total)));
        let mut tiles = vec![Tile {
            color: judge(ours, Some(self.rank.aim_score()), Some(true)),
            ..score_tile("Aim score", AIM_SCORE, ours, average)
        }];
        tiles.extend(Rank::ALL.map(|rank| Tile {
            name: rank.name(),
            hint: "Aim score of an average player of this rank, from Leetify's numbers",
            value: Unit::Score.show(Some(rank.aim_score())),
            below: "average".to_owned(),
            color: if rank == self.rank {
                style::TEXT
            } else {
                style::MUTED
            },
        }));
        tile_row(ui, &tiles);
        ui.add_space(12.0);
        ui.horizontal(|ui| pick_rank(ui, &mut self.rank));
        let rows: Vec<Row> = AIM
            .iter()
            .zip(self.rank.aim())
            .map(|(stat, rank)| {
                let mean = mean(everyone().filter_map(|a| (stat.get)(&a.total).0));
                let everyone = Cell {
                    color: style::MUTED,
                    ..Cell::plain(stat.unit.show(mean))
                };
                let [total, t, ct] =
                    [&aim.total, &aim.t, &aim.ct].map(|s| stat.cell(s, Some(rank)));
                stat.row([total, t, ct, everyone], Some(rank))
            })
            .collect();
        let columns = ["Match", "As T", "As CT", "Everyone", "Rank"];
        stat_table(ui, "Aim", &columns, &rows);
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
        let (ours, parts) = rating::utility(m, player);
        let everyone: Vec<_> = m.players().map(|p| rating::utility(m, p)).collect();
        let average = mean(everyone.iter().map(|e| e.0));
        let mut tiles = vec![score_tile(
            "Utility score",
            UTILITY_SCORE,
            Some(ours),
            average,
        )];
        for (i, (name, hint)) in rating::UTILITY_PARTS.into_iter().enumerate() {
            let average = mean(everyone.iter().map(|e| e.1[i]));
            tiles.push(score_tile(name, hint, Some(parts[i]), average));
        }
        tile_row(ui, &tiles);
        ui.add_space(12.0);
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

fn score_tile(
    name: &'static str,
    hint: &'static str,
    value: Option<f32>,
    average: Option<f32>,
) -> Tile {
    Tile {
        name,
        hint,
        value: Unit::Score.show(value),
        below: format!("everyone {}", Unit::Score.show(average)),
        color: judge(value, average, Some(true)),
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
