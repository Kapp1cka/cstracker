use std::{env, fs, path::Path, sync::Arc};

use eframe::egui::{
    Align2, Button, Color32, Context, CornerRadius, FontData, FontDefinitions, FontFamily, FontId,
    Frame, Margin, Rect, Response, RichText, Stroke, TextStyle, Theme, Ui, Visuals, vec2,
};

use crate::model::Side;

pub const PAGE: Color32 = Color32::from_rgb(0x17, 0x16, 0x1c);
pub const SIDEBAR: Color32 = Color32::from_rgb(0x1e, 0x1c, 0x24);
pub const CARD: Color32 = Color32::from_rgb(0x23, 0x21, 0x2a);
pub const RAISED: Color32 = Color32::from_rgb(0x2e, 0x2b, 0x38);
pub const HOVERED: Color32 = Color32::from_rgb(0x3b, 0x37, 0x49);
pub const TEXT: Color32 = Color32::from_rgb(0xf1, 0xef, 0xf5);
pub const MUTED: Color32 = Color32::from_rgb(0xa6, 0xa2, 0xb3);
pub const ACCENT: Color32 = Color32::from_rgb(0xf8, 0x4f, 0x86);
pub const GOOD: Color32 = Color32::from_rgb(0x4c, 0xc9, 0xa2);
pub const WARN: Color32 = Color32::from_rgb(0xf2, 0xc1, 0x4e);
pub const BAD: Color32 = Color32::from_rgb(0xf5, 0x81, 0x64);

/// Side colors always mean T and CT.
pub fn side_color(side: Side) -> Color32 {
    match side {
        Side::T => Color32::from_rgb(0xe3, 0xa5, 0x3a),
        Side::Ct => Color32::from_rgb(0x5b, 0xa0, 0xf2),
    }
}

pub fn bold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("bold".into()))
}

pub fn apply(ctx: &Context) {
    // Poppins by Indian Type Foundry, SIL Open Font License.
    let mut fonts = FontDefinitions::default();
    // Player names use letters and symbols from everywhere. Windows has them all:
    // Cyrillic and Greek, symbols, Chinese and Japanese, Korean.
    let folder = env::var_os("WINDIR").map(|dir| Path::new(&dir).join("Fonts"));
    let mut fallback = Vec::new();
    for file in [
        "segoeuib.ttf",
        "segoeui.ttf",
        "seguisym.ttf",
        "msyh.ttc",
        "malgun.ttf",
    ] {
        if let Some(Ok(data)) = folder.as_ref().map(|dir| fs::read(dir.join(file))) {
            let data = Arc::new(FontData::from_owned(data));
            fonts.font_data.insert(file.to_owned(), data);
            fallback.push(file.to_owned());
        }
    }
    fallback.extend(fonts.families[&FontFamily::Proportional].clone());
    for (name, family, data) in [
        (
            "medium",
            FontFamily::Proportional,
            &include_bytes!("../../assets/fonts/Poppins-Medium.ttf")[..],
        ),
        (
            "bold",
            FontFamily::Name("bold".into()),
            &include_bytes!("../../assets/fonts/Poppins-Bold.ttf")[..],
        ),
    ] {
        let data = Arc::new(FontData::from_static(data));
        fonts.font_data.insert(name.to_owned(), data);
        let mut order = [vec![name.to_owned()], fallback.clone()].concat();
        if name != "bold" {
            order.retain(|file| file != "segoeuib.ttf");
        }
        fonts.families.insert(family, order);
    }
    ctx.set_fonts(fonts);

    ctx.set_theme(Theme::Dark);
    let mut visuals = Visuals::dark();
    visuals.panel_fill = PAGE;
    visuals.window_fill = CARD;
    visuals.window_stroke = Stroke::new(1.0, HOVERED);
    visuals.extreme_bg_color = Color32::from_rgb(0x12, 0x11, 0x16);
    visuals.faint_bg_color = Color32::from_rgb(0x2a, 0x27, 0x33);
    visuals.weak_text_color = Some(MUTED);
    visuals.selection.bg_fill = ACCENT.gamma_multiply(0.35);
    visuals.selection.stroke = Stroke::new(1.0, TEXT);
    visuals.hyperlink_color = ACCENT;
    let widgets = &mut visuals.widgets;
    widgets.noninteractive.bg_stroke = Stroke::new(1.0, RAISED);
    for (state, fill) in [
        (&mut widgets.noninteractive, CARD),
        (&mut widgets.inactive, RAISED),
        (&mut widgets.hovered, HOVERED),
        (&mut widgets.active, HOVERED),
        (&mut widgets.open, RAISED),
    ] {
        state.weak_bg_fill = fill;
        state.bg_fill = fill;
        state.fg_stroke.color = TEXT;
        state.corner_radius = CornerRadius::same(6);
    }
    // Checkboxes and slider rails, buttons have the weak one.
    widgets.inactive.bg_fill = Color32::from_rgb(0x4d, 0x48, 0x5c);
    ctx.set_visuals(visuals);
    ctx.all_styles_mut(|style| {
        for (kind, size) in [
            (TextStyle::Body, 14.0),
            (TextStyle::Button, 14.0),
            (TextStyle::Small, 12.0),
        ] {
            style.text_styles.insert(kind, FontId::proportional(size));
        }
        style.text_styles.insert(TextStyle::Heading, bold(18.0));
        style.spacing.window_margin = Margin::same(16);
        style.spacing.item_spacing = vec2(8.0, 6.0);
        // Centers labels on the buttons beside them.
        style.spacing.interact_size.y = 32.0;
        style.spacing.button_padding = vec2(11.0, 6.0);
    });
}

pub fn sidebar() -> Frame {
    Frame::new()
        .fill(SIDEBAR)
        .inner_margin(Margin::symmetric(10, 16))
}

/// Along the bottom of a page.
pub fn bar() -> Frame {
    Frame::new()
        .fill(RAISED)
        .corner_radius(8)
        .inner_margin(Margin::symmetric(12, 10))
}

pub fn page() -> Frame {
    Frame::new().fill(PAGE).inner_margin(Margin::same(16))
}

pub fn heading(text: &str, size: f32) -> RichText {
    RichText::new(text).font(bold(size)).color(TEXT)
}

pub fn muted(text: &str) -> RichText {
    RichText::new(text).size(12.5).color(MUTED)
}

/// A panel with a title bar, as wide as it can be.
pub fn card<R>(ui: &mut Ui, title: &str, add: impl FnOnce(&mut Ui) -> R) -> R {
    let result = Frame::new()
        .fill(CARD)
        .corner_radius(8)
        .show(ui, |ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            Frame::new()
                .fill(RAISED)
                .corner_radius(CornerRadius {
                    nw: 8,
                    ne: 8,
                    sw: 0,
                    se: 0,
                })
                .inner_margin(Margin::symmetric(14, 8))
                .show(ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.label(heading(title, 15.0));
                });
            Frame::new()
                .inner_margin(Margin::same(14))
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing.y = 6.0;
                    ui.set_width(ui.available_width());
                    add(ui)
                })
                .inner
        })
        .inner;
    ui.add_space(12.0);
    result
}

/// The button that most people came for.
pub fn primary(text: &str) -> Button<'_> {
    Button::new(RichText::new(text).font(bold(13.5))).fill(ACCENT.gamma_multiply(0.75))
}

/// A small label on a tinted background.
pub fn pill(ui: &mut Ui, text: &str, color: Color32) -> Response {
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_owned(), bold(11.5), color);
    let label = eframe::egui::Label::new(RichText::new(text).font(bold(11.5)).color(color));
    let size = galley.size() + vec2(14.0, 6.0);
    let (rect, _) = ui.allocate_exact_size(size, eframe::egui::Sense::hover());
    ui.painter().rect_filled(rect, 4.0, tint(color));
    ui.put(rect, label)
}

/// A dark version of a color for backgrounds.
pub fn tint(color: Color32) -> Color32 {
    CARD.lerp_to_gamma(color, 0.2)
}

/// Text painted into a place that is already there, cut off when too long.
pub fn paint_text(ui: &Ui, rect: Rect, align: Align2, text: &str, font: FontId, color: Color32) {
    let galley = ui.painter().layout_no_wrap(text.to_owned(), font, color);
    let at = align.align_size_within_rect(galley.size(), rect);
    ui.painter()
        .with_clip_rect(rect.intersect(ui.clip_rect()))
        .galley(at.min, galley, color);
}
