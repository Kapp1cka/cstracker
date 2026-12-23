//! Where a player kills and dies, on the map and by zone.

use eframe::egui::{
    Align2, Color32, ColorImage, CursorIcon, FontId, Rect, Sense, Shape, Slider, Stroke,
    TextureHandle, TextureOptions, Ui, UiBuilder, WidgetInfo, accesskit::Role, epaint::RectShape,
    pos2, vec2,
};

use super::{
    Loaded,
    radar::{Picture, View},
    style::{self, muted},
    table::{Cell, Column, Row, Table, table},
    text::{map_name, side_name, time},
};
use crate::{
    maps::Radar,
    model::Side,
    store::Saved,
    zones::{Spot, place_name, spots, zones},
};

/// The end of the time slider, longer than any round.
const WHOLE_ROUND: f32 = 160.0;
/// Heat is computed for squares of 4 by 4 picture pixels.
const CELLS: usize = 256;
/// How far one spot warms its surroundings, in cells.
const SPREAD: f32 = 5.0;
const ZONES: f32 = 370.0;

/// Level and picture pixel.
type Point = (usize, [f32; 2]);

pub struct Heatmap {
    kills: bool,
    side: Option<Side>,
    secs: f32,
    zone: Option<String>,
    /// The heat of these points, one picture per level.
    heat: Option<(Vec<Point>, Vec<TextureHandle>)>,
}

impl Default for Heatmap {
    fn default() -> Self {
        Self {
            kills: false,
            side: None,
            secs: WHOLE_ROUND,
            zone: None,
            heat: None,
        }
    }
}

impl Heatmap {
    /// All `games` are on one map. Returns the game and tick to watch.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        games: &[&Saved],
        player: u64,
        picture: &Loaded<Picture>,
        height: f32,
    ) -> Option<(usize, i32)> {
        self.filters(ui);
        let mut found = spots(games.iter().map(|g| &g.result), player);
        found.retain(|s| {
            self.side.is_none_or(|side| side == s.side)
                && (self.secs >= WHOLE_ROUND || s.secs <= self.secs)
        });
        let map = games.first().map_or("", |g| g.result.map.as_str());
        let summary = summary(&found, games.len(), map, self.secs, self.side);
        ui.label(style::heading(&summary, 15.0));
        ui.add_space(6.0);

        let height = (height - 90.0).max(320.0);
        let width = ui.available_width();
        // Below each other on a narrow window.
        let beside = width > 760.0;
        let map_width = if beside { width - ZONES - 12.0 } else { width };
        let (area, _) = ui.allocate_exact_size(
            vec2(if beside { width } else { map_width }, height),
            Sense::hover(),
        );
        let map_area = Rect::from_min_size(area.min, vec2(map_width, height));
        let watch = match picture {
            Loaded::Ready(picture) => self.map(ui, map_area, picture, &found),
            Loaded::Loading => {
                ui.put(map_area, eframe::egui::Spinner::new());
                None
            }
            Loaded::Missing(error) => {
                ui.put(map_area, eframe::egui::Label::new(error).wrap());
                None
            }
        };
        if beside {
            let min = pos2(area.right() - ZONES, area.top());
            let side = Rect::from_min_size(min, vec2(ZONES, height));
            ui.scope_builder(UiBuilder::new().max_rect(side), |ui| {
                eframe::egui::ScrollArea::vertical()
                    .id_salt("zones")
                    .show(ui, |ui| self.zone_table(ui, &found));
            });
            ui.advance_cursor_after_rect(area);
        } else {
            ui.add_space(8.0);
            self.zone_table(ui, &found);
        }
        watch
    }

    fn filters(&mut self, ui: &mut Ui) {
        ui.horizontal_wrapped(|ui| {
            ui.selectable_value(&mut self.kills, false, "Deaths");
            ui.selectable_value(&mut self.kills, true, "Kills");
            ui.add_space(4.0);
            for (side, name) in [(None, "Both"), (Some(Side::T), "T"), (Some(Side::Ct), "CT")] {
                ui.selectable_value(&mut self.side, side, name);
            }
            ui.add_space(4.0);
            let label = ui.label(muted("First"));
            let slider = Slider::new(&mut self.secs, 5.0..=WHOLE_ROUND)
                .step_by(5.0)
                .custom_formatter(|v, _| {
                    if v >= f64::from(WHOLE_ROUND) {
                        "whole round".to_owned()
                    } else {
                        format!("{v:.0} seconds")
                    }
                });
            ui.add(slider).labelled_by(label.id);
        });
    }

    fn map(
        &mut self,
        ui: &mut Ui,
        area: Rect,
        picture: &Picture,
        found: &[Spot],
    ) -> Option<(usize, i32)> {
        let view = View::new(picture, area, 1.0, None);
        view.draw(ui);
        let in_zone = |s: &&Spot| self.zone.is_none() || s.place == self.zone.as_deref();
        let shown: Vec<&Spot> = found
            .iter()
            .filter(|s| s.death != self.kills)
            .filter(in_zone)
            .collect();
        let points: Vec<Point> = shown.iter().map(|s| picture.radar.locate(s.pos)).collect();
        if self.heat.as_ref().is_none_or(|(of, _)| *of != points) {
            let load = |level| {
                let image = heat(&points, level);
                let name = format!("heat_{level}");
                ui.ctx().load_texture(name, image, TextureOptions::LINEAR)
            };
            self.heat = Some(((points.clone()), (0..view.panels.len()).map(load).collect()));
        }
        let everything = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
        for (level, texture) in self.heat.iter().flat_map(|(_, t)| t.iter().enumerate()) {
            let shape = RectShape::filled(view.picture_rect(level), 0.0, Color32::WHITE);
            ui.painter()
                .with_clip_rect(view.panels[level].intersect(ui.clip_rect()))
                .add(Shape::Rect(shape.with_texture(texture.id(), everything)));
        }

        let response = ui.interact(area, ui.scope_id().with("heat"), Sense::click());
        response.widget_info(|| {
            let what = if self.kills { "kills" } else { "deaths" };
            WidgetInfo::labeled(
                Role::Image,
                true,
                format!("Map with {} {what}", shown.len()),
            )
        });
        let mouse = response.hover_pos();
        let mut nearest: Option<(f32, &Spot)> = None;
        for &s in &shown {
            let (panel, at) = view.place(s.pos);
            let painter = ui.painter().with_clip_rect(panel.intersect(ui.clip_rect()));
            painter.circle_filled(at, 4.0, style::side_color(s.side));
            painter.circle_stroke(at, 4.0, Stroke::new(1.5, style::PAGE));
            let far = mouse.map_or(f32::MAX, |m| m.distance(at));
            if far < 10.0 && nearest.is_none_or(|(best, _)| far < best) {
                nearest = Some((far, s));
            }
        }
        if shown.is_empty() {
            let font = FontId::proportional(14.0);
            let text = "Nothing with these filters";
            ui.painter().text(
                area.center(),
                Align2::CENTER_CENTER,
                text,
                font,
                style::TEXT,
            );
        }
        let (_, spot) = nearest?;
        let what = if spot.death { "Died" } else { "Kill" };
        let place = spot.place.map(|p| format!(" from {}", place_name(p)));
        let place = match (spot.death, spot.place) {
            (true, Some(p)) => format!(" at {}", place_name(p)),
            _ => place.unwrap_or_default(),
        };
        let text = format!(
            "{what}{place}\nRound {} as {}, {}\nClick to watch",
            spot.round,
            side_name(spot.side),
            time(spot.secs),
        );
        let clicked = response.clicked();
        response
            .on_hover_cursor(CursorIcon::PointingHand)
            .on_hover_text_at_pointer(text);
        clicked.then_some((spot.game, spot.tick))
    }

    fn zone_table(&mut self, ui: &mut Ui, found: &[Spot]) {
        let zones = zones(found);
        let most = zones.iter().map(|z| z.deaths.max(z.kills)).max();
        let most = most.unwrap_or(0).max(1) as f32;
        let rows: Vec<Row> = zones
            .iter()
            .map(|z| {
                let counts = [z.deaths, z.untraded, z.kills];
                let cells = counts.map(|n| Cell {
                    bar: n as f32 / most,
                    ..Cell::plain(n.to_string())
                });
                Row {
                    name: place_name(z.name),
                    hint: "",
                    strip: None,
                    selected: self.zone.as_deref() == Some(z.name),
                    cells: cells.into(),
                }
            })
            .collect();
        let columns = [
            ("Deaths", "Where the player died"),
            (
                "Untraded",
                "Deaths with a teammate nearby who did not trade them",
            ),
            ("Kills", "Where the player killed from"),
        ]
        .map(|(name, hint)| Column { name, hint });
        let look = Table {
            id: "zones",
            title: "Zone",
            pill: None,
            name_width: 140.0,
            clickable: true,
        };
        if let Some(i) = table(ui, &look, &columns, &rows) {
            let name = zones[i].name;
            let again = self.zone.as_deref() == Some(name);
            self.zone = (!again).then(|| name.to_owned());
        }
        ui.label(muted("Click a zone to see only that one on the map."));
    }
}

/// "Last 10 games on Mirage: 14 deaths in the first 25 s, most at Window (6)"
fn summary(found: &[Spot], games: usize, map: &str, secs: f32, side: Option<Side>) -> String {
    let deaths: Vec<Spot> = found.iter().filter(|s| s.death).cloned().collect();
    let mut text = match games {
        1 => format!("{} deaths", deaths.len()),
        _ => format!(
            "Last {games} games on {}: {} deaths",
            map_name(map),
            deaths.len()
        ),
    };
    if let Some(side) = side {
        text += &format!(" as {}", side_name(side));
    }
    if secs < WHOLE_ROUND {
        text += &format!(" in the first {secs:.0} s");
    }
    let top: Vec<String> = zones(&deaths)
        .iter()
        .filter(|z| z.deaths > 1)
        .take(2)
        .map(|z| format!("{} ({})", place_name(z.name), z.deaths))
        .collect();
    if !top.is_empty() {
        text += &format!(", most at {}", top.join(" and "));
    }
    text
}

/// One hue that gets brighter and denser where more points are.
fn heat(points: &[Point], level: usize) -> ColorImage {
    let mut cells = vec![0.0_f32; CELLS * CELLS];
    let scale = CELLS as f32 / Radar::SIZE;
    for (_, [x, y]) in points.iter().filter(|(l, _)| *l == level) {
        let (x, y) = (x * scale, y * scale);
        let reach = SPREAD * 3.0;
        let range = |at: f32| {
            let last = CELLS as f32 - 1.0;
            (at - reach).clamp(0.0, last) as usize..=(at + reach).clamp(0.0, last) as usize
        };
        for row in range(y) {
            for column in range(x) {
                let far = (column as f32 - x).powi(2) + (row as f32 - y).powi(2);
                cells[row * CELLS + column] += (-far / (2.0 * SPREAD * SPREAD)).exp();
            }
        }
    }
    // One lonely spot must not look like a hot zone.
    let hottest = cells.iter().copied().fold(3.0, f32::max);
    let color = |heat: &f32| {
        let part = heat / hottest;
        let color = style::ACCENT.lerp_to_gamma(Color32::from_rgb(0xff, 0xd9, 0xe5), part * 0.7);
        color.gamma_multiply(part.sqrt() * 0.85)
    };
    ColorImage::new([CELLS, CELLS], cells.iter().map(color).collect())
}
