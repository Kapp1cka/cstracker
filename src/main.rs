#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::{
    env,
    path::{Path, PathBuf},
};

use cstracker::gui::App;
use eframe::{NativeOptions, egui::ViewportBuilder};

fn main() -> eframe::Result {
    let options = NativeOptions {
        viewport: ViewportBuilder::default()
            .with_inner_size([1240.0, 800.0])
            .with_min_inner_size([760.0, 480.0]),
        ..Default::default()
    };
    eframe::run_native(
        "CS Tracker",
        options,
        Box::new(|cc| {
            let data = data_folder(&env::current_exe()?);
            Ok(Box::new(App::new(&cc.egui_ctx, &data)?))
        }),
    )
}

/// Next to the program, or in the project when cargo built it there.
fn data_folder(exe: &Path) -> PathBuf {
    let folder = exe.parent().unwrap_or(Path::new("."));
    let target = folder.parent().filter(|p| p.ends_with("target"));
    let project = target.and_then(Path::parent);
    project.unwrap_or(folder).join("data")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn data_is_in_the_project_or_next_to_a_downloaded_program() {
        let data = |exe| data_folder(Path::new(exe));
        let project = data(r"C:\cstracker\target\release\cstracker.exe");
        assert_eq!(project, Path::new(r"C:\cstracker\data"));
        let downloaded = data(r"C:\Games\CS Tracker\cstracker.exe");
        assert_eq!(downloaded, Path::new(r"C:\Games\CS Tracker\data"));
    }
}
