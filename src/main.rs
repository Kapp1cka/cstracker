#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::Path;

use cstracker::gui::App;
use eframe::{NativeOptions, egui::ViewportBuilder};

fn main() -> eframe::Result {
    // shortcut: tied to this checkout, change when the exe is used elsewhere
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("data");
    let options = NativeOptions {
        viewport: ViewportBuilder::default()
            .with_inner_size([1240.0, 800.0])
            .with_min_inner_size([760.0, 480.0]),
        ..Default::default()
    };
    eframe::run_native(
        "CS Tracker",
        options,
        Box::new(move |cc| Ok(Box::new(App::new(&cc.egui_ctx, &data)?))),
    )
}
