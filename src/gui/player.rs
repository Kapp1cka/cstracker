//! The 2D replay.

use std::collections::HashMap;

use eframe::egui::{
    Align, Align2, Button, Color32, ComboBox, CursorIcon, FontId, Key, Layout, Modifiers, Pos2,
    Rect, RichText, Sense, Shape, Slider, Stroke, Ui, UiBuilder, Vec2, WidgetInfo, accesskit::Role,
    pos2, vec2,
};

use super::{
    radar::{Picture, View},
    style,
    text::{player_name, reason, side_name, time, weapon_name},
};
use crate::{
    model::{Match, Side},
    replay::{FUSE_SECS, Frame, Replay},
};

/// Community measurements, Valve publishes no number.
const HEARING: f32 = 1100.0;
/// Slower players make no footsteps.
const LOUD_SPEED: f32 = 140.0;
const SMOKE_RADIUS: f32 = 144.0;
const FIRE_RADIUS: f32 = 130.0;
const FEED_SECS: f32 = 6.0;
const ROUND_SECS: f32 = 115.0;
const SPEEDS: [f32; 6] = [0.25, 0.5, 1.0, 2.0, 4.0, 8.0];
const SIDE_PANEL: f32 = 190.0;

pub struct Player {
    round: usize,
    tick: f32,
    playing: bool,
    speed: f32,
    zoom: f32,
    /// Dragged to, in picture pixels.
    center: Option<Pos2>,
    follow: Option<u64>,
    hearing: bool,
    /// Parts of a highlight that are left to play.
    clip: Vec<[i32; 2]>,
}

impl Player {
    pub fn new(m: &Match) -> Self {
        Self {
            round: 0,
            tick: m.rounds.first().map_or(0, |r| r.start_tick) as f32,
            playing: false,
            speed: 1.0,
            zoom: 1.0,
            center: None,
            follow: None,
            hearing: false,
            clip: Vec::new(),
        }
    }

    /// Go to a moment and play from there.
    pub fn jump(&mut self, m: &Match, tick: i32) {
        let started = |r: &crate::model::Round| r.start_tick <= tick;
        self.round = m.rounds.iter().rposition(started).unwrap_or(0);
        self.tick = tick as f32;
        self.playing = true;
        self.clip.clear();
    }

    /// Play only these parts, all from one round.
    pub fn play_clip(&mut self, m: &Match, round: i32, parts: Vec<[i32; 2]>) {
        let Some(index) = m.rounds.iter().position(|r| r.num == round) else {
            return;
        };
        self.round = index;
        self.playing = true;
        self.clip = parts;
        if let Some(&[start, _]) = self.clip.first() {
            self.tick = start.max(m.rounds[index].start_tick) as f32;
        }
    }

    fn go_to_round(&mut self, m: &Match, round: usize) {
        if let Some(r) = m.rounds.get(round) {
            self.round = round;
            self.tick = r.start_tick as f32;
            self.clip.clear();
        }
    }

    fn advance(&mut self, ui: &Ui, m: &Match, replay: &Replay) {
        if !self.playing {
            return;
        }
        // A frozen window must not skip a part of the round.
        let passed = ui.input(|i| i.stable_dt).min(0.1);
        self.tick += passed * m.tick_rate * self.speed;
        ui.ctx().request_repaint();

        if let Some(&[_, end]) = self.clip.first()
            && self.tick >= end as f32
        {
            self.clip.remove(0);
            match self.clip.first() {
                Some(&[start, _]) => self.tick = start as f32,
                None => self.playing = false,
            }
            return;
        }
        if self.tick > replay.rounds[self.round][1] as f32 {
            if self.round + 1 < replay.rounds.len() {
                self.go_to_round(m, self.round + 1);
            } else {
                self.tick = replay.rounds[self.round][1] as f32;
                self.playing = false;
            }
        }
    }

    fn keys(&mut self, ui: &Ui, m: &Match, replay: &Replay) {
        if ui.ctx().text_edit_focused() {
            return;
        }
        let pressed = |key| ui.input_mut(|i| i.consume_key(Modifiers::NONE, key));
        if pressed(Key::Space) {
            self.playing = !self.playing;
        }
        for (key, secs) in [(Key::ArrowLeft, -5.0), (Key::ArrowRight, 5.0)] {
            if pressed(key) {
                self.seek(replay, self.tick + secs * m.tick_rate);
            }
        }
    }

    fn seek(&mut self, replay: &Replay, tick: f32) {
        let [first, last] = replay.rounds[self.round];
        self.tick = tick.clamp(first as f32, last as f32);
        self.clip.clear();
    }

    /// `height` is what the window has left.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        m: &Match,
        replay: &Replay,
        picture: &Picture,
        height: f32,
    ) {
        self.round = self.round.min(replay.rounds.len() - 1);
        self.keys(ui, m, replay);
        self.advance(ui, m, replay);

        let height = (height - 126.0).max(300.0);
        let (area, _) = ui.allocate_exact_size(vec2(ui.available_width(), height), Sense::hover());
        // On a narrow window the map matters more.
        let sides = if area.width() > 760.0 {
            SIDE_PANEL
        } else {
            0.0
        };
        let map = area.shrink2(vec2(sides, 0.0));
        self.map(ui, map, m, replay, picture);
        if sides > 0.0 {
            let width = vec2(sides - 8.0, height);
            for (team, min) in [(0, area.min), (1, pos2(area.right() - width.x, area.top()))] {
                let panel = Rect::from_min_size(min, width);
                ui.scope_builder(UiBuilder::new().max_rect(panel), |ui| {
                    ui.set_clip_rect(panel.intersect(ui.clip_rect()));
                    self.team(ui, m, replay, team);
                });
            }
        }
        ui.advance_cursor_after_rect(area);
        ui.add_space(6.0);
        self.timeline(ui, m, replay);
        self.controls(ui, m);
        self.rounds(ui, m);
    }

    fn map(&mut self, ui: &mut Ui, area: Rect, m: &Match, replay: &Replay, picture: &Picture) {
        let players = replay.at(self.tick);
        let followed = players.iter().find(|(id, _)| Some(*id) == self.follow);
        let center = match followed {
            Some((_, frame)) => {
                let (_, [x, y]) = picture.radar.locate(frame.pos);
                Some(pos2(x, y))
            }
            None => self.center,
        };
        let zoom = if followed.is_some() {
            self.zoom.max(2.0)
        } else {
            self.zoom
        };
        let view = View::new(picture, area, zoom, center.filter(|_| zoom > 1.0));

        let response = ui.interact(area, ui.scope_id().with("map"), Sense::click_and_drag());
        response.widget_info(|| WidgetInfo::labeled(Role::Canvas, true, "Map"));
        if response.hovered() {
            let scroll = ui.input_mut(|i| std::mem::take(&mut i.smooth_scroll_delta.y));
            self.zoom = (self.zoom * (scroll * 0.004).exp()).clamp(1.0, 8.0);
        }
        if response.dragged() && self.zoom > 1.0 {
            self.follow = None;
            let from = center.unwrap_or(view.center());
            self.center = Some(from - response.drag_delta() / view.zoom);
        }
        if response.double_clicked() {
            (self.zoom, self.center, self.follow) = (1.0, None, None);
        }
        view.draw(ui);
        self.utility(ui, &view, m, replay);
        self.bomb(ui, &view, m, replay);
        self.bodies(ui, &view, m);
        for (id, frame) in &players {
            self.draw_player(ui, &view, m, replay, *id, frame);
        }
        self.clock(ui, area, m, replay, &players);
        self.feed(ui, area, m);
    }

    fn secs_since(&self, m: &Match, tick: i32) -> f32 {
        (self.tick - tick as f32) / m.tick_rate
    }

    fn utility(&self, ui: &Ui, view: &View, m: &Match, replay: &Replay) {
        let now = self.tick as i32;
        let started = m.rounds[self.round].start_tick;
        let grey = Color32::from_rgb(0xc9, 0xc9, 0xd2);
        let orange = Color32::from_rgb(0xf0, 0x6a, 0x2a);
        let smokes = replay.smokes.iter().map(|s| {
            let pos = [s.x, s.y, s.z];
            (s.start_tick, s.end_tick, pos, SMOKE_RADIUS, grey)
        });
        let fires = replay.fires.iter().map(|f| {
            let pos = [f.x, f.y, f.z];
            (f.start_tick, f.end_tick, pos, FIRE_RADIUS, orange)
        });
        for (start, end, pos, radius, color) in smokes.chain(fires) {
            if start < started || !(start..=end).contains(&now) {
                continue;
            }
            let (panel, at) = view.place(pos);
            let painter = ui.painter().with_clip_rect(panel);
            let radius = view.length(radius);
            painter.circle_filled(at, radius, color.gamma_multiply(0.45));
            painter.circle_stroke(at, radius, Stroke::new(1.0, color.gamma_multiply(0.8)));
            let left = (end - now) as f32 / m.tick_rate;
            let font = FontId::proportional(11.0);
            painter.text(
                at,
                Align2::CENTER_CENTER,
                format!("{left:.0}"),
                font,
                Color32::WHITE,
            );
        }

        for flight in &replay.flights {
            let (Some(&(from, _)), Some(&(to, end))) = (flight.path.first(), flight.path.last())
            else {
                continue;
            };
            if from < started || from > now {
                continue;
            }
            let color = match flight.kind.as_str() {
                "he" => Color32::from_rgb(0xf5, 0x81, 0x64),
                "flashbang" => Color32::WHITE,
                "molotov" => orange,
                _ => grey,
            };
            if now <= to {
                let flown = flight.path.iter().take_while(|(tick, _)| *tick <= now);
                let points: Vec<(Rect, Pos2)> = flown.map(|(_, pos)| view.place(*pos)).collect();
                let Some(&(panel, last)) = points.last() else {
                    continue;
                };
                let painter = ui.painter().with_clip_rect(panel);
                let trail: Vec<Pos2> = points
                    .iter()
                    .filter(|p| p.0 == panel)
                    .map(|p| p.1)
                    .collect();
                painter.line(trail, Stroke::new(1.5, color.gamma_multiply(0.5)));
                painter.circle_filled(last, 3.5, color);
            } else if matches!(flight.kind.as_str(), "he" | "flashbang") {
                let age = (now - to) as f32 / m.tick_rate / 0.4;
                if age < 1.0 {
                    let (panel, at) = view.place(end);
                    ui.painter().with_clip_rect(panel).circle_filled(
                        at,
                        view.length(120.0 + 200.0 * age),
                        color.gamma_multiply(0.7 * (1.0 - age)),
                    );
                }
            }
        }
    }

    /// When the bomb was planted in this round, if it was before now.
    fn planted<'a>(&self, m: &Match, replay: &'a Replay) -> Option<&'a awpy::BombEvent> {
        self.last_bomb_event(m, replay, &["finish_plant"])
    }

    fn last_bomb_event<'a>(
        &self,
        m: &Match,
        replay: &'a Replay,
        names: &[&str],
    ) -> Option<&'a awpy::BombEvent> {
        let started = m.rounds[self.round].start_tick;
        replay.bomb.iter().rfind(|b| {
            names.contains(&b.event.as_str()) && b.tick >= started && b.tick as f32 <= self.tick
        })
    }

    fn bomb(&self, ui: &Ui, view: &View, m: &Match, replay: &Replay) {
        // Players carry it at other times.
        let names = ["finish_plant", "defuse", "drop", "pickup"];
        let Some(last) = self.last_bomb_event(m, replay, &names) else {
            return;
        };
        let (Some(x), Some(y), Some(z)) = (last.x, last.y, last.z) else {
            return;
        };
        if last.event == "pickup" {
            return;
        }
        let color = match last.event.as_str() {
            "finish_plant" => style::BAD,
            "defuse" => style::GOOD,
            _ => style::side_color(Side::T),
        };
        let (panel, at) = view.place([x, y, z]);
        let painter = ui.painter().with_clip_rect(panel);
        let rect = Rect::from_center_size(at, vec2(11.0, 8.0));
        painter.rect_filled(rect, 2.0, color);
        if last.event == "finish_plant" {
            let beat = self.secs_since(m, last.tick).fract();
            let ring = Stroke::new(1.5, color.gamma_multiply(1.0 - beat));
            painter.circle_stroke(at, 8.0 + 12.0 * beat, ring);
        }
    }

    fn bodies(&self, ui: &Ui, view: &View, m: &Match) {
        let round = m.rounds[self.round].num;
        for k in m.kills.iter().filter(|k| k.round == round) {
            let Some(pos) = k.victim_pos.filter(|_| k.tick as f32 <= self.tick) else {
                continue;
            };
            let (panel, at) = view.place(pos);
            let color = style::side_color(k.victim_side).gamma_multiply(0.7);
            for corner in [vec2(4.0, 4.0), vec2(4.0, -4.0)] {
                ui.painter()
                    .with_clip_rect(panel)
                    .line_segment([at - corner, at + corner], Stroke::new(2.0, color));
            }
        }
    }

    fn draw_player(
        &self,
        ui: &Ui,
        view: &View,
        m: &Match,
        replay: &Replay,
        id: u64,
        frame: &Frame,
    ) {
        const RADIUS: f32 = 7.0;
        let (panel, at) = view.place(frame.pos);
        let painter = ui.painter().with_clip_rect(panel);
        let color = style::side_color(frame.side);
        // Screens count down where the game counts up.
        let look = Vec2::angled(-frame.yaw.to_radians());

        if self.hearing && frame.speed > LOUD_SPEED && !frame.sneaking {
            let radius = view.length(HEARING);
            painter.circle_stroke(at, radius, Stroke::new(1.0, color.gamma_multiply(0.45)));
        }
        let fired = replay
            .shots
            .iter()
            .any(|s| s.player == id && (0.0..0.12).contains(&self.secs_since(m, s.tick)));
        if fired {
            let far = at + look * view.length(1200.0);
            painter.line_segment(
                [at, far],
                Stroke::new(1.5, Color32::WHITE.gamma_multiply(0.6)),
            );
        }
        let side = look.rot90() * 5.5;
        let tip = at + look * (RADIUS + 7.0);
        let base = at + look * (RADIUS - 2.0);
        painter.add(Shape::convex_polygon(
            vec![tip, base + side, base - side],
            color,
            Stroke::NONE,
        ));
        let fill = if frame.blinded { Color32::WHITE } else { color };
        painter.circle_filled(at, RADIUS, fill);
        // What is missing of the health is dark.
        let lost = 1.0 - (frame.health as f32 / 100.0).clamp(0.0, 1.0);
        let mut cover = Rect::from_center_size(at, Vec2::splat(RADIUS * 2.0 - 2.0));
        cover.set_bottom(cover.top() + cover.height() * lost);
        painter
            .with_clip_rect(cover.intersect(panel))
            .circle_filled(at, RADIUS - 1.0, style::PAGE.gamma_multiply(0.75));
        let outline = if self.follow == Some(id) {
            Stroke::new(2.5, style::ACCENT)
        } else {
            Stroke::new(1.0, style::PAGE)
        };
        painter.circle_stroke(at, RADIUS, outline);
        if frame.bomb {
            let bag = Rect::from_center_size(at + vec2(RADIUS, -RADIUS), vec2(7.0, 6.0));
            painter.rect_filled(bag, 1.5, style::BAD);
        }
        let name = player_name(m, id);
        let font = FontId::proportional(11.0);
        let below = at + vec2(0.0, RADIUS + 3.0);
        for (offset, color) in [(vec2(1.0, 1.0), style::PAGE), (Vec2::ZERO, style::TEXT)] {
            painter.text(
                below + offset,
                Align2::CENTER_TOP,
                name,
                font.clone(),
                color,
            );
        }
    }

    fn clock(&self, ui: &Ui, area: Rect, m: &Match, replay: &Replay, players: &[(u64, Frame)]) {
        let round = &m.rounds[self.round];
        let mut lines = Vec::new();
        let over = self.tick >= round.end_tick as f32;
        let planted = self.planted(m, replay);
        if over {
            let color = style::side_color(round.winner_side);
            let text = format!("{} won, {}", side_name(round.winner_side), reason(round));
            lines.push((text, color));
        } else if let Some(plant) = planted {
            let left = (FUSE_SECS - self.secs_since(m, plant.tick)).max(0.0);
            lines.push((format!("Bomb {left:.1} s"), style::BAD));
        } else {
            let left = (ROUND_SECS - self.secs_since(m, round.start_tick)).max(0.0);
            lines.push((time(left), style::TEXT));
        }
        if let Some((id, frame)) = players.iter().find(|(_, f)| f.defusing && !over)
            && let Some(start) = replay.defusing_since(*id, self.tick)
        {
            let needed = if frame.kit { 5.0 } else { 10.0 };
            let left = (needed - self.secs_since(m, start)).max(0.0);
            lines.push((format!("Defuse {left:.1} s"), style::side_color(Side::Ct)));
        }
        let mut top = area.top() + 8.0;
        for (text, color) in lines {
            let galley = ui.painter().layout_no_wrap(text, style::bold(16.0), color);
            let size = galley.size() + vec2(20.0, 6.0);
            // The other corner belongs to the list of kills.
            let rect = Rect::from_min_size(pos2(area.left() + 8.0, top), size);
            ui.painter()
                .rect_filled(rect, 6.0, style::PAGE.gamma_multiply(0.85));
            ui.painter()
                .galley(rect.min + vec2(10.0, 3.0), galley, color);
            top = rect.bottom() + 4.0;
        }
    }

    fn feed(&self, ui: &Ui, area: Rect, m: &Match) {
        let round = m.rounds[self.round].num;
        let recent = m
            .kills
            .iter()
            .filter(|k| k.round == round && (0.0..FEED_SECS).contains(&self.secs_since(m, k.tick)));
        let mut top = area.top() + 8.0;
        for k in recent {
            let font = FontId::proportional(12.0);
            let layout =
                |text: String, color| ui.painter().layout_no_wrap(text, font.clone(), color);
            let color = |side: Option<Side>| side.map_or(style::MUTED, style::side_color);
            let weapon = if k.headshot {
                format!("{}, head", weapon_name(&k.weapon))
            } else {
                weapon_name(&k.weapon)
            };
            let parts = [
                layout(
                    k.killer.map_or("", |id| player_name(m, id)).to_owned(),
                    color(k.killer_side),
                ),
                layout(weapon, style::MUTED),
                layout(
                    player_name(m, k.victim).to_owned(),
                    color(Some(k.victim_side)),
                ),
            ];
            let width: f32 = parts.iter().map(|p| p.size().x + 8.0).sum::<f32>() + 8.0;
            let min = pos2(area.right() - width - 8.0, top);
            let rect = Rect::from_min_size(min, vec2(width, 22.0));
            ui.painter()
                .rect_filled(rect, 4.0, style::PAGE.gamma_multiply(0.85));
            let mut left = rect.left() + 8.0;
            for part in parts {
                let next = left + part.size().x + 8.0;
                let y = rect.center().y - part.size().y / 2.0;
                ui.painter().galley(pos2(left, y), part, style::TEXT);
                left = next;
            }
            top = rect.bottom() + 4.0;
        }
    }

    fn team(&mut self, ui: &mut Ui, m: &Match, replay: &Replay, team: usize) {
        let round = &m.rounds[self.round];
        let side = m.side_of(team, round);
        let color = style::side_color(side);
        let won = m.rounds[..self.round].iter().filter(|r| r.winner == team);
        ui.horizontal(|ui| {
            ui.label(style::heading(side_name(side), 16.0).color(color));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.label(style::heading(&won.count().to_string(), 16.0));
            });
        });
        ui.spacing_mut().item_spacing.y = 5.0;
        let alive: HashMap<u64, Frame> = replay.at(self.tick).into_iter().collect();
        for p in &m.teams[team].players {
            let id = p.steam_id;
            let last = replay.last_seen(id, self.round, self.tick);
            let Some(frame) = alive.get(&id).copied().or(last) else {
                continue;
            };
            let dead = !alive.contains_key(&id);
            let size = vec2(ui.available_width(), 74.0);
            let (rect, response) = ui.allocate_exact_size(size, Sense::click());
            let followed = self.follow == Some(id);
            let response = response
                .on_hover_cursor(CursorIcon::PointingHand)
                .on_hover_text(if followed { "Stop following" } else { "Follow" });
            response.widget_info(|| {
                let health = if dead {
                    "dead".to_owned()
                } else {
                    format!("{} HP", frame.health)
                };
                let text = format!("Follow {}, {health}", p.name);
                WidgetInfo::selected(Role::Button, true, followed, text)
            });
            if response.clicked() {
                self.follow = (!followed).then_some(id);
            }
            let fill = if followed || response.hovered() || response.has_focus() {
                style::HOVERED
            } else {
                style::CARD
            };
            ui.painter().rect_filled(rect, 6.0, fill);
            let faded = |c: Color32| if dead { c.gamma_multiply(0.4) } else { c };
            let inner = rect.shrink2(vec2(10.0, 6.0));
            let line = |i: f32| {
                Rect::from_min_size(inner.min + vec2(0.0, i * 17.0), vec2(inner.width(), 16.0))
            };
            let small = FontId::proportional(11.5);
            let health = if dead {
                "Dead".to_owned()
            } else {
                frame.health.to_string()
            };
            let mut name = line(0.0);
            name.set_right(name.right() - 34.0);
            let font = FontId::proportional(13.0);
            style::paint_text(
                ui,
                name,
                Align2::LEFT_CENTER,
                &p.name,
                font,
                faded(style::TEXT),
            );
            let right = Align2::RIGHT_CENTER;
            style::paint_text(
                ui,
                line(0.0),
                right,
                &health,
                small.clone(),
                faded(style::TEXT),
            );
            if dead {
                continue;
            }
            let bar = Rect::from_min_size(line(1.0).min + vec2(0.0, 2.0), vec2(inner.width(), 4.0));
            ui.painter().rect_filled(bar, 2.0, style::PAGE);
            let mut full = bar;
            full.set_width(bar.width() * (frame.health as f32 / 100.0).clamp(0.0, 1.0));
            ui.painter().rect_filled(full, 2.0, color);
            let gear = [
                (frame.armor > 0).then(|| {
                    let helmet = if frame.helmet { " + helmet" } else { "" };
                    format!("Armor {}{helmet}", frame.armor)
                }),
                frame.kit.then(|| "kit".to_owned()),
                frame.bomb.then(|| "bomb".to_owned()),
            ];
            let gear = gear.into_iter().flatten().collect::<Vec<_>>().join(", ");
            let below = line(1.7);
            let weapon = weapon_name(frame.weapon);
            style::paint_text(
                ui,
                below,
                Align2::LEFT_CENTER,
                &weapon,
                small.clone(),
                style::TEXT,
            );
            let money = format!("${}", frame.money);
            style::paint_text(ui, below, right, &money, small.clone(), style::TEXT);
            style::paint_text(
                ui,
                line(2.7),
                Align2::LEFT_CENTER,
                &gear,
                small,
                style::MUTED,
            );
        }
    }

    fn timeline(&mut self, ui: &mut Ui, m: &Match, replay: &Replay) {
        let size = vec2(ui.available_width(), 26.0);
        let (rect, response) = ui.allocate_exact_size(size, Sense::click_and_drag());
        response.widget_info(|| WidgetInfo::labeled(Role::Slider, true, "Time in the round"));
        let [first, last] = replay.rounds[self.round];
        let bar = Rect::from_center_size(rect.center(), vec2(rect.width() - 12.0, 6.0));
        let part =
            |tick: f32| ((tick - first as f32) / (last - first).max(1) as f32).clamp(0.0, 1.0);
        let x = |tick: f32| bar.left() + bar.width() * part(tick);
        if let Some(at) = response.interact_pointer_pos() {
            let part = ((at.x - bar.left()) / bar.width()).clamp(0.0, 1.0);
            self.seek(replay, first as f32 + part * (last - first) as f32);
        }
        ui.painter().rect_filled(bar, 3.0, style::RAISED);
        for &[from, to] in &self.clip {
            let part = Rect::from_x_y_ranges(x(from as f32)..=x(to as f32), bar.y_range());
            ui.painter().rect_filled(part, 3.0, style::HOVERED);
        }
        let done = Rect::from_x_y_ranges(bar.left()..=x(self.tick), bar.y_range());
        ui.painter().rect_filled(done, 3.0, style::ACCENT);

        let round = m.rounds[self.round].num;
        let mark = |tick: i32, color| {
            let at = pos2(x(tick as f32), rect.center().y);
            let line = [at - vec2(0.0, 10.0), at + vec2(0.0, 10.0)];
            ui.painter().line_segment(line, Stroke::new(2.5, color));
        };
        let mut nearest: Option<(f32, String)> = None;
        let mut hint = |tick: i32, text: String| {
            let Some(at) = response.hover_pos() else {
                return;
            };
            let far = (x(tick as f32) - at.x).abs();
            if far < 6.0 && nearest.as_ref().is_none_or(|(best, _)| far < *best) {
                nearest = Some((far, text));
            }
        };
        for k in m.kills.iter().filter(|k| k.round == round) {
            mark(k.tick, style::side_color(k.victim_side));
            let killer = k.killer.map_or("Nobody", |id| player_name(m, id));
            hint(
                k.tick,
                format!("{killer} killed {}", player_name(m, k.victim)),
            );
        }
        for b in &replay.bomb {
            let text = match b.event.as_str() {
                "finish_plant" => "Bomb planted",
                "defuse" => "Bomb defused",
                _ => continue,
            };
            if (first..=last).contains(&b.tick) {
                mark(b.tick, style::TEXT);
                hint(b.tick, text.to_owned());
            }
        }
        ui.painter()
            .circle_filled(pos2(x(self.tick), rect.center().y), 7.0, style::TEXT);
        if let Some((_, text)) = nearest {
            response.on_hover_text(text);
        }
    }

    fn controls(&mut self, ui: &mut Ui, m: &Match) {
        ui.horizontal(|ui| {
            let text = if self.playing { "Pause" } else { "Play" };
            let button = Button::new(RichText::new(text).font(style::bold(14.0)))
                .fill(style::ACCENT.gamma_multiply(0.75))
                .min_size(vec2(72.0, 0.0));
            if ui.add(button).on_hover_text("Space").clicked() {
                self.playing = !self.playing;
            }
            let secs = self.secs_since(m, m.rounds[self.round].start_tick);
            ui.add_sized([44.0, 20.0], eframe::egui::Label::new(time(secs.max(0.0))));
            for speed in SPEEDS {
                ui.selectable_value(&mut self.speed, speed, format!("{speed}×"));
            }
            let name = self.follow.map_or("Nobody", |id| player_name(m, id));
            let label = ui.label(style::muted("Follow"));
            ComboBox::from_id_salt("follow")
                .selected_text(name)
                .width(130.0)
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.follow, None, "Nobody");
                    for p in m.players() {
                        ui.selectable_value(&mut self.follow, Some(p.steam_id), &p.name);
                    }
                })
                .response
                .labelled_by(label.id);
            ui.checkbox(&mut self.hearing, "Hearing range")
                .on_hover_text(
                    "How far running footsteps carry, about 1100 units. \
                 Measured by players, Valve publishes no number.",
                );
            let label = ui.label(style::muted("Zoom"));
            let zoom = Slider::new(&mut self.zoom, 1.0..=8.0)
                .logarithmic(true)
                .show_value(false);
            ui.add(zoom)
                .on_hover_text("Scroll and drag on the map, double-click to reset")
                .labelled_by(label.id);
        });
    }

    fn rounds(&mut self, ui: &mut Ui, m: &Match) {
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 3.0;
            let count = m.rounds.len() as f32;
            let width = ((ui.available_width() - 3.0 * count) / count).min(36.0);
            let mut wanted = None;
            for (i, r) in m.rounds.iter().enumerate() {
                let color = style::side_color(r.winner_side);
                let (rect, response) = ui.allocate_exact_size(vec2(width, 24.0), Sense::click());
                let current = i == self.round;
                response.widget_info(|| {
                    WidgetInfo::selected(Role::Button, true, current, format!("Round {}", r.num))
                });
                let fill = if current { color } else { style::tint(color) };
                ui.painter().rect_filled(rect, 4.0, fill);
                let text = if current { style::PAGE } else { color };
                let at = rect.center();
                let font = style::bold(12.0);
                ui.painter()
                    .text(at, Align2::CENTER_CENTER, r.num.to_string(), font, text);
                let hint = format!(
                    "Round {}: {} won, {}",
                    r.num,
                    side_name(r.winner_side),
                    reason(r)
                );
                if response
                    .on_hover_cursor(CursorIcon::PointingHand)
                    .on_hover_text(hint)
                    .clicked()
                {
                    wanted = Some(i);
                }
            }
            if let Some(round) = wanted {
                self.go_to_round(m, round);
            }
        });
    }
}
