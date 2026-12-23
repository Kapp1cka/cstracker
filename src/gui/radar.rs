//! The overview picture of a map, one panel per level.

use std::{collections::HashMap, sync::mpsc::Sender};

use eframe::egui::{
    Color32, ColorImage, Context, Pos2, Rect, Shape, TextureHandle, TextureOptions, Ui, Vec2,
    epaint::RectShape, pos2, vec2,
};

use super::{Loaded, style, worker::Job};
use crate::maps::Radar;

/// Pictures of all maps that were needed so far.
pub struct Pictures {
    pub jobs: Sender<Job>,
    maps: HashMap<String, Loaded<Picture>>,
}

impl Pictures {
    pub fn new(jobs: Sender<Job>) -> Self {
        Self {
            jobs,
            maps: HashMap::new(),
        }
    }

    pub fn get(&mut self, map: &str) -> &Loaded<Picture> {
        self.maps.entry(map.to_owned()).or_insert_with(|| {
            let _ = self.jobs.send(Job::Radar(map.to_owned()));
            Loaded::Loading
        })
    }

    pub fn add(&mut self, ctx: &Context, map: String, radar: Result<Option<Radar>, String>) {
        let loaded = match radar {
            Ok(Some(radar)) => Loaded::Ready(Picture::new(ctx, &map, radar)),
            Ok(None) => Loaded::Missing("Nobody published a picture of this map.".into()),
            Err(e) => Loaded::Missing(format!("The map picture was not loaded: {e}")),
        };
        self.maps.insert(map, loaded);
    }
}

pub struct Picture {
    pub radar: Radar,
    levels: Vec<TextureHandle>,
    /// The part of the picture with something on it, in pixels.
    used: Rect,
}

impl Picture {
    pub fn new(ctx: &Context, name: &str, mut radar: Radar) -> Self {
        let load = |name: String, image: &image::RgbaImage| {
            let size = [image.width() as usize, image.height() as usize];
            let pixels = ColorImage::from_rgba_unmultiplied(size, image.as_raw());
            ctx.load_texture(name, pixels, TextureOptions::LINEAR)
        };
        let mut used = Rect::NOTHING;
        for level in &mut radar.levels {
            let (width, height) = level.dimensions();
            for (x, y, pixel) in level.enumerate_pixels_mut() {
                if !(4..width - 4).contains(&x) || !(4..height - 4).contains(&y) {
                    // Some pictures have a faint frame.
                    pixel[3] = 0;
                } else if pixel[3] > 60 {
                    used.extend_with(pos2(x as f32, y as f32));
                }
            }
        }
        let whole = Rect::from_min_size(Pos2::ZERO, Vec2::splat(Radar::SIZE));
        let used = if used.is_positive() {
            used.expand(24.0).intersect(whole)
        } else {
            whole
        };
        // Only needed on the graphics card from now on.
        let images = std::mem::take(&mut radar.levels).into_iter().enumerate();
        let levels = images.map(|(i, image)| load(format!("{name}_{i}"), &image));
        Self {
            levels: levels.collect(),
            used,
            radar,
        }
    }
}

impl Picture {
    /// A dark strip through the middle of the map.
    pub fn backdrop(&self, ui: &Ui, rect: Rect, radius: f32) {
        let used = self.used;
        let height = used.width() * rect.height() / rect.width();
        let strip = Rect::from_center_size(used.center(), vec2(used.width(), height));
        let part = strip.scale_from_center(0.9);
        let part = Rect::from_min_max(
            pos2(part.left() / Radar::SIZE, part.top() / Radar::SIZE),
            pos2(part.right() / Radar::SIZE, part.bottom() / Radar::SIZE),
        );
        let shape = RectShape::filled(rect, radius, Color32::from_gray(80));
        let shape = shape.with_texture(self.levels[0].id(), part);
        ui.painter().add(Shape::Rect(shape));
    }
}

/// How map positions become places on the screen.
pub struct View<'a> {
    picture: &'a Picture,
    /// One per level.
    pub panels: Vec<Rect>,
    /// Picture pixels in the middle of every panel.
    center: Pos2,
    /// Points on the screen per picture pixel.
    pub zoom: f32,
}

impl<'a> View<'a> {
    /// `center` is in picture pixels.
    pub fn new(picture: &'a Picture, area: Rect, zoom: f32, center: Option<Pos2>) -> Self {
        const GAP: f32 = 8.0;
        let count = picture.levels.len().max(1) as f32;
        let used = picture.used.size();
        let fit = |size: Vec2| (size.x / used.x).min(size.y / used.y);
        let beside = vec2((area.width() - GAP * (count - 1.0)) / count, area.height());
        let below = vec2(area.width(), (area.height() - GAP * (count - 1.0)) / count);
        let (size, step) = if fit(beside) >= fit(below) {
            (beside, vec2(beside.x + GAP, 0.0))
        } else {
            (below, vec2(0.0, below.y + GAP))
        };
        Self {
            picture,
            panels: (0..picture.levels.len())
                .map(|i| Rect::from_min_size(area.min + step * i as f32, size))
                .collect(),
            center: center.unwrap_or(picture.used.center()),
            zoom: fit(size) * zoom,
        }
    }

    pub fn draw(&self, ui: &Ui) {
        for (level, &panel) in self.panels.iter().enumerate() {
            ui.painter().rect_filled(panel, 8.0, style::SIDEBAR);
            self.draw_level(ui, level, panel);
            if self.panels.len() > 1 {
                let name = ["Upper level", "Lower level"][level.min(1)];
                let font = eframe::egui::FontId::proportional(12.0);
                let align = eframe::egui::Align2::LEFT_BOTTOM;
                let at = panel.shrink(8.0);
                style::paint_text(ui, at, align, name, font, style::MUTED);
            }
        }
    }

    fn draw_level(&self, ui: &Ui, level: usize, panel: Rect) {
        let min = self.on_panel(panel, Pos2::ZERO);
        let rect = Rect::from_min_size(min, Vec2::splat(Radar::SIZE * self.zoom));
        let everything = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
        ui.painter()
            .with_clip_rect(panel.intersect(ui.clip_rect()))
            .image(
                self.picture.levels[level].id(),
                rect,
                everything,
                // Darker, so that everything on top stands out.
                Color32::from_gray(150),
            );
    }

    fn on_panel(&self, panel: Rect, pixel: Pos2) -> Pos2 {
        panel.center() + (pixel - self.center) * self.zoom
    }

    /// Panel and place on the screen of a position in the game.
    pub fn place(&self, pos: [f32; 3]) -> (Rect, Pos2) {
        let (level, [x, y]) = self.picture.radar.locate(pos);
        let panel = self.panels[level.min(self.panels.len() - 1)];
        (panel, self.on_panel(panel, pos2(x, y)))
    }

    /// Picture pixels in the middle.
    pub fn center(&self) -> Pos2 {
        self.center
    }

    /// Where the whole picture of a level is.
    pub fn picture_rect(&self, level: usize) -> Rect {
        let min = self.on_panel(self.panels[level], Pos2::ZERO);
        Rect::from_min_size(min, Vec2::splat(Radar::SIZE * self.zoom))
    }

    /// Length on the screen of a distance in the game.
    pub fn length(&self, units: f32) -> f32 {
        units / self.picture.radar.scale * self.zoom
    }
}
