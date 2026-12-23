//! Clicks through the window with a real demo from tests/demos (not in git).

use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    thread::sleep,
    time::{Duration, Instant},
};

use cstracker::gui::App;
use eframe::egui::{DroppedFile, OutputCommand};
use egui_kittest::{Harness, kittest::Queryable};

#[derive(Debug)]
struct Dropped(PathBuf);

impl DroppedFile for Dropped {
    fn path(&self) -> &Path {
        &self.0
    }

    fn bytes(&self) -> Result<Vec<u8>, String> {
        fs::read(&self.0).map_err(|e| e.to_string())
    }
}

fn wait_for(harness: &mut Harness<App>, label: &str) {
    let start = Instant::now();
    while harness.query_all_by_label_contains(label).count() == 0 {
        assert!(start.elapsed() < Duration::from_secs(60), "no {label}");
        sleep(Duration::from_millis(50));
        harness.step();
    }
}

fn click(harness: &mut Harness<App>, label: &str) {
    harness
        .get_all_by_label_contains(label)
        .next()
        .unwrap()
        .click();
    harness.step();
    harness.step();
}

#[test]
fn scan_a_folder_find_a_mistake_and_delete_the_match() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("gui");
    let _ = fs::remove_dir_all(&dir);
    let (data, demos) = (dir.join("data"), dir.join("demos"));
    fs::create_dir_all(data.join("maps")).unwrap();
    fs::create_dir_all(&demos).unwrap();
    for archive in [
        "geometry.zip",
        "navs.zip",
        "images.zip",
        "map_data.json",
        "callouts.json",
    ] {
        let shared = root.join("data/maps").join(archive);
        let _ = fs::hard_link(shared, data.join("maps").join(archive));
    }
    let demo = demos.join("nuke.dem");
    let source = "tests/demos/match730_003860403370426630171_1176738261_441.dem";
    fs::copy(root.join(source), &demo).unwrap();
    fs::write(demos.join("notes.txt"), "not a demo").unwrap();
    let settings = serde_json::json!({ "me": 76561199050039174_u64 });
    fs::write(data.join("settings.json"), settings.to_string()).unwrap();

    let open = || {
        Harness::builder()
            .with_size([1240.0, 800.0])
            .allow_missing_glyphs()
            .build_eframe(|cc| App::new(&cc.egui_ctx, &data).unwrap())
    };
    let mut app = open();
    wait_for(&mut app, "Drop a CS2 demo");
    let folder = Arc::new(Dropped(demos));
    app.input_mut().dropped_files.push(folder);
    // The imported match opens by itself.
    wait_for(&mut app, "DEFEAT");
    wait_for(&mut app, "Counter-strafing");

    click(&mut app, "Aim");
    wait_for(&mut app, "Aim score");
    click(&mut app, "Utility");
    wait_for(&mut app, "Utility score");
    click(&mut app, "Impact");
    wait_for(&mut app, "Round by round");
    click(&mut app, "Mistakes");
    wait_for(&mut app, "Killed by");
    click(&mut app, "In CS2");
    // One step only, the next one would forget what was copied.
    app.get_by_label("Copy jump").click();
    app.step();
    let copied = app
        .output()
        .platform_output
        .commands
        .iter()
        .find_map(|c| match c {
            OutputCommand::CopyText(text) => Some(text.clone()),
            _ => None,
        });
    let tick = copied
        .as_deref()
        .and_then(|c| c.strip_prefix("demo_gototick "));
    assert!(tick.unwrap().parse::<i32>().unwrap() > 0);

    // Every kill can be watched, and the replay shows who is still alive.
    click(&mut app, "Watch");
    wait_for(&mut app, "Hearing range");
    let alive = |app: &Harness<App>| app.query_all_by_label_contains(" HP").count();
    assert!(alive(&app) > 0 && alive(&app) <= 10);
    click(&mut app, "Pause");
    click(&mut app, "Round 1");
    assert_eq!(alive(&app), 10);

    // The first Highlights button leaves the match.
    click(&mut app, "Highlights");
    wait_for(&mut app, "ninja defuse");
    // Ticked clips can be recorded, here only up to the button.
    click(&mut app, "Add ");
    wait_for(&mut app, "Record 1 clip");
    click(&mut app, "Clear");
    assert_eq!(app.query_all_by_label_contains("Record 1").count(), 0);
    click(&mut app, "Watch");
    wait_for(&mut app, "Pause");
    click(&mut app, "Videos");
    wait_for(&mut app, "Nothing recorded yet");
    click(&mut app, "Live clips");
    wait_for(&mut app, "Nothing saved yet");
    click(&mut app, "Profile");
    wait_for(&mut app, "Aim score: ");
    wait_for(&mut app, "1 against ");
    wait_for(&mut app, "Nothing repeats itself yet");
    wait_for(&mut app, "not enough matches to compare yet");
    click(&mut app, "Maps");
    wait_for(&mut app, "17 deaths");
    wait_for(&mut app, "Map with 17 deaths");

    click(&mut app, "Matches");
    wait_for(&mut app, "Nuke, DEFEAT, 9 : 13");
    click(&mut app, "Nuke, DEFEAT");
    click(&mut app, "Delete match");
    wait_for(&mut app, "Delete this match?");
    app.get_all_by_label("Delete match").last().unwrap().click();
    wait_for(&mut app, "Drop a CS2 demo");
    assert!(demo.exists());
    drop(app);

    // The next start does not bring the deleted match back.
    let mut app = open();
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(1) {
        app.step();
        sleep(Duration::from_millis(50));
    }
    assert_eq!(app.query_all_by_label_contains("Nuke").count(), 0);
}
