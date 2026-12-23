//! Tables with a tile for every number, a bar behind it and a color.

use eframe::egui::{
    Align, Align2, Color32, CursorIcon, FontId, Layout, Rect, Sense, Ui, UiBuilder, WidgetInfo,
    accesskit::Role, pos2, text::LayoutJob, vec2,
};

use super::style;

const GAP: f32 = 2.0;
const HEAD: f32 = 42.0;
const ROW: f32 = 34.0;
const NARROWEST: f32 = 68.0;

pub struct Column {
    pub name: &'static str,
    pub hint: &'static str,
}

pub struct Cell {
    pub text: String,
    /// Smaller text before the number.
    pub detail: String,
    pub color: Color32,
    /// Part of the tile that is filled.
    pub bar: f32,
}

impl Cell {
    pub fn plain(text: String) -> Self {
        Self {
            text,
            detail: String::new(),
            color: style::TEXT,
            bar: 0.0,
        }
    }
}

pub struct Row {
    pub name: String,
    pub hint: &'static str,
    /// Color of the strip on the left.
    pub strip: Option<Color32>,
    pub selected: bool,
    pub cells: Vec<Cell>,
}

pub struct Table<'a> {
    pub id: &'a str,
    /// Over the names.
    pub title: &'a str,
    pub pill: Option<(&'a str, Color32)>,
    pub name_width: f32,
    pub clickable: bool,
}

/// Returns the index of a clicked row.
pub fn table(ui: &mut Ui, look: &Table, columns: &[Column], rows: &[Row]) -> Option<usize> {
    let &Table {
        id,
        title,
        pill,
        name_width,
        clickable,
    } = look;
    let count = columns.len().max(1) as f32;
    let width = ((ui.available_width() - name_width) / count).max(NARROWEST);
    let full = name_width + width * count;
    let height = HEAD + (ROW + GAP) * rows.len() as f32;
    let (area, _) = ui.allocate_exact_size(vec2(full, height), Sense::hover());
    let tile = |column: usize, top: f32, height: f32| {
        let left = area.left() + name_width + width * column as f32;
        Rect::from_min_size(pos2(left, top), vec2(width - GAP, height))
    };
    let name_tile = |top: f32, height: f32| {
        Rect::from_min_size(pos2(area.left(), top), vec2(name_width - GAP, height))
    };

    let head = name_tile(area.top(), HEAD);
    ui.painter().rect_filled(head, 4.0, style::RAISED);
    let inside = UiBuilder::new()
        .max_rect(head.shrink2(vec2(12.0, 0.0)))
        .layout(Layout::left_to_right(Align::Center));
    ui.scope_builder(inside, |ui| {
        ui.label(eframe::egui::RichText::new(title).size(13.0));
        if let Some((text, color)) = pill {
            style::pill(ui, text, color);
        }
    });
    for (i, column) in columns.iter().enumerate() {
        let rect = tile(i, area.top(), HEAD);
        ui.painter().rect_filled(rect, 4.0, style::RAISED);
        let font = FontId::proportional(12.0);
        let mut text = LayoutJob::simple(
            column.name.to_owned(),
            font,
            style::TEXT,
            rect.width() - 8.0,
        );
        text.halign = Align::Center;
        let text = ui.painter().layout_job(text);
        let top = rect.center().y - text.size().y / 2.0;
        ui.painter()
            .galley(pos2(rect.center().x, top), text, style::TEXT);
        let response = ui.interact(rect, ui.scope_id().with((id, column.name)), Sense::hover());
        response.widget_info(|| WidgetInfo::labeled(Role::ColumnHeader, true, column.name));
        response.on_hover_text(column.hint);
    }

    let mut clicked = None;
    for (i, row) in rows.iter().enumerate() {
        let top = area.top() + HEAD + GAP + (ROW + GAP) * i as f32;
        let whole = Rect::from_min_size(pos2(area.left(), top), vec2(full - GAP, ROW));
        let sense = if clickable {
            Sense::click()
        } else {
            Sense::hover()
        };
        let mut response = ui.interact(whole, ui.scope_id().with((id, i)), sense);
        if clickable {
            response = response.on_hover_cursor(CursorIcon::PointingHand);
            response.widget_info(|| {
                let cells = row.cells.iter().map(|c| c.text.as_str());
                let texts: Vec<&str> = [row.name.as_str()].into_iter().chain(cells).collect();
                WidgetInfo::selected(Role::Button, true, row.selected, texts.join(", "))
            });
        }
        if response.clicked() {
            clicked = Some(i);
        }
        let fill = if (clickable && response.hovered()) || row.selected || response.has_focus() {
            style::HOVERED
        } else {
            style::CARD
        };

        let name = name_tile(top, ROW);
        ui.painter().rect_filled(name, 4.0, fill);
        let mut text = name.shrink2(vec2(12.0, 0.0));
        if let Some(color) = row.strip {
            let strip = Rect::from_min_size(name.min, vec2(4.0, ROW));
            ui.painter().rect_filled(strip, 2.0, color);
        }
        text.set_right(name.right() - 4.0);
        let label = eframe::egui::Label::new(&row.name)
            .truncate()
            .selectable(false);
        ui.scope_builder(
            UiBuilder::new()
                .max_rect(text)
                .layout(Layout::left_to_right(Align::Center)),
            |ui| {
                let label = ui.add(label);
                if !row.hint.is_empty() {
                    label.on_hover_text(row.hint);
                }
            },
        );
        for (column, cell) in row.cells.iter().enumerate() {
            let rect = tile(column, top, ROW);
            ui.painter().rect_filled(rect, 4.0, fill);
            if cell.bar > 0.0 {
                let mut bar = rect;
                bar.set_width(rect.width() * cell.bar.min(1.0));
                ui.painter().rect_filled(bar, 4.0, style::RAISED);
            }
            let inner = rect.shrink2(vec2(9.0, 0.0));
            if cell.detail.is_empty() {
                let font = FontId::proportional(13.5);
                style::paint_text(
                    ui,
                    inner,
                    Align2::CENTER_CENTER,
                    &cell.text,
                    font,
                    cell.color,
                );
            } else {
                let font = FontId::proportional(13.5);
                style::paint_text(
                    ui,
                    inner,
                    Align2::RIGHT_CENTER,
                    &cell.text,
                    font,
                    cell.color,
                );
                let font = FontId::proportional(11.5);
                style::paint_text(
                    ui,
                    inner,
                    Align2::LEFT_CENTER,
                    &cell.detail,
                    font,
                    style::MUTED,
                );
            }
        }
    }
    ui.add_space(10.0);
    clicked
}
