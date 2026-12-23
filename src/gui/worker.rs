use std::{
    collections::BTreeSet,
    fs,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, RecvTimeoutError, Sender, channel},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use anyhow::{Context as _, Result, bail};
use eframe::egui::Context;

use crate::{
    live::{Live, LiveMatch, LiveSettings, connect_game, disconnect_game},
    maps::Radar,
    replay::Replay,
    steam::{Steam, SteamMatch},
    store::{Saved, Store},
    tools::is_running,
    video::{Clip, Studio, VideoSettings},
};

const NOT_IMPORTED: &str = "The match was not imported";
const NO_DEMO: &str = "Valve no longer has the demo, it keeps them for about a month";
/// How often to look whether CS2 was closed.
const CHECK: Duration = Duration::from_secs(20);

pub enum Job {
    /// Report every saved match.
    Load,
    Import(PathBuf),
    /// Import demos from a folder, except the ones already seen.
    Scan(PathBuf, BTreeSet<PathBuf>),
    /// Ask Steam for the last matches.
    Recent,
    Download(SteamMatch),
    ShareCode(String),
    /// Import played matches by itself, except the ones already seen. `None`
    /// stops it.
    Auto(Option<BTreeSet<PathBuf>>),
    Delete(String),
    /// Read the movement in a match, by its id, from the demo.
    Replay {
        id: String,
        demo: PathBuf,
        spans: Vec<[i32; 2]>,
        tick_rate: f32,
    },
    /// Load the picture of a map.
    Radar(String),
    /// Make videos of the clips until `stop`.
    Export {
        clips: Vec<Clip>,
        settings: VideoSettings,
        stop: Arc<AtomicBool>,
    },
    UpdateHlae,
    /// Start or stop saving clips while the user plays.
    Live {
        settings: LiveSettings,
        /// The user just did it, unlike at the start of the app.
        changed: bool,
    },
}

pub enum Event {
    /// What is going on, or `None` when idle.
    Busy(Option<String>),
    Loaded(Box<Saved>),
    /// A saved match that cannot be shown.
    Broken(String, String),
    Imported(PathBuf, Box<Saved>),
    /// Matches with the place their demos are downloaded to.
    Recent(Vec<(PathBuf, SteamMatch)>),
    /// A download is over, successful or not.
    Downloaded(PathBuf),
    /// Not to be imported again without the user.
    Seen(PathBuf),
    Deleted(String),
    Replay(String, Result<Box<Replay>, String>),
    Radar(String, Result<Option<Radar>, String>),
    /// How far the videos are.
    Working(String),
    WorkDone,
    Live(Vec<LiveMatch>),
    /// The live mode stopped by itself.
    LiveOff(String),
    Failed(String),
}

/// When to ask Steam for new matches.
struct Auto {
    seen: BTreeSet<PathBuf>,
    playing: bool,
    due: Vec<Instant>,
}

impl Auto {
    fn new(seen: BTreeSet<PathBuf>, now: Instant) -> Self {
        Self {
            seen,
            playing: false,
            due: vec![now],
        }
    }

    fn is_due(&mut self, playing: bool, steam: impl Fn() -> bool, now: Instant) -> bool {
        if playing {
            self.playing = true;
            return false;
        }
        if self.playing {
            self.playing = false;
            // The demo of a match that just ended may take a while.
            self.due = [1, 10].map(|m| now + Duration::from_secs(m * 60)).into();
        }
        let due = self.due.iter().any(|time| *time <= now) && steam();
        if due {
            self.due.retain(|time| *time > now);
        }
        due
    }
}

/// Runs jobs one after another, away from the window. Stops when every sender
/// is dropped.
pub fn start(
    store: Store,
    steam: Steam,
    studio: Studio,
    live: Live,
    ctx: Context,
) -> (Sender<Job>, Receiver<Event>) {
    let live = Arc::new(live);
    let (jobs, job_queue) = channel();
    let (event_queue, events) = channel();
    thread::spawn(move || {
        // Sending fails only when the window is gone and nobody is interested.
        let send = move |event| {
            let _ = event_queue.send(event);
            ctx.request_repaint();
        };
        let mut listener: Option<(Arc<AtomicBool>, JoinHandle<()>)> = None;
        let mut auto: Option<Auto> = None;
        loop {
            let job = match job_queue.recv_timeout(CHECK) {
                Ok(Job::Auto(seen)) => {
                    auto = seen.map(|seen| Auto::new(seen, Instant::now()));
                    continue;
                }
                Ok(job) => job,
                Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) => {
                    let Some(auto) = &mut auto else { continue };
                    let steam_runs = || is_running("steam.exe").unwrap_or(false);
                    if auto.is_due(is_playing(), steam_runs, Instant::now()) {
                        let send = |event| report(&live, event, &send);
                        if let Err(e) = import_new(&store, &steam, &mut auto.seen, &send) {
                            send(Event::Failed(format!("{e:#}")));
                        }
                        send(Event::Busy(None));
                    }
                    continue;
                }
            };
            // Somebody is looking at an empty place, so these do not wait for
            // imports.
            if matches!(job, Job::Replay { .. } | Job::Radar(_)) {
                let (send, maps) = (send.clone(), store.maps().to_owned());
                thread::spawn(move || load_view(job, &maps, &send));
                continue;
            }
            // Nor do imports wait for minutes of recording.
            if matches!(job, Job::Export { .. } | Job::UpdateHlae) {
                let (send, studio) = (send.clone(), studio.clone());
                thread::spawn(move || {
                    if let Err(e) = make_videos(&studio, job, &send) {
                        send(Event::Failed(format!("{e:#}")));
                    }
                    send(Event::WorkDone);
                });
                continue;
            }
            if let Job::Live { settings, changed } = job {
                // Only one can listen at a time.
                if let Some((stop, thread)) = listener.take() {
                    stop.store(true, Ordering::Relaxed);
                    let _ = thread.join();
                }
                listener = go_live(live.clone(), settings, changed, send.clone());
                continue;
            }
            if let Err(e) = run(&store, &steam, &live, job, &send) {
                send(Event::Failed(format!("{e:#}")));
            }
            send(Event::Busy(None));
        }
    });
    (jobs, events)
}

fn make_videos(studio: &Studio, job: Job, send: &impl Fn(Event)) -> Result<()> {
    if let Job::Export {
        clips,
        settings,
        stop,
    } = job
    {
        let progress = |status| send(Event::Working(status));
        let made = studio.export(&clips, &settings, &stop, &progress);
        // The user knows why there are no videos.
        if stop.load(Ordering::Relaxed) {
            return Ok(());
        }
        made.context("The videos were not made")?;
    } else {
        studio.update_hlae().context("HLAE was not updated")?;
    }
    Ok(())
}

fn go_live(
    live: Arc<Live>,
    settings: LiveSettings,
    changed: bool,
    send: impl Fn(Event) + Send + 'static,
) -> Option<(Arc<AtomicBool>, JoinHandle<()>)> {
    live.set_clean(settings.clean);
    if changed {
        let connected = if settings.on {
            connect_game(&settings.token)
        } else {
            disconnect_game()
        };
        if let Err(e) = connected {
            send(Event::LiveOff(format!("Live clips do not work: {e:#}")));
            return None;
        }
    }
    if !settings.on {
        return None;
    }
    let stop = Arc::new(AtomicBool::new(false));
    let stopped = stop.clone();
    let thread = thread::spawn(move || {
        let changes = |matches| send(Event::Live(matches));
        let failed = |error| send(Event::Failed(error));
        if let Err(e) = live.listen(&settings, changed, &stopped, &changes, &failed) {
            send(Event::LiveOff(format!("Live clips stopped: {e:#}")));
        }
    });
    Some((stop, thread))
}

fn load_view(job: Job, maps: &Path, send: &impl Fn(Event)) {
    match job {
        Job::Replay {
            id,
            demo,
            spans,
            tick_rate,
        } => {
            let replay = Replay::load(&demo, &spans, tick_rate);
            let replay = replay.map(Box::new).map_err(|e| format!("{e:#}"));
            send(Event::Replay(id, replay));
        }
        Job::Radar(map) => {
            let radar = Radar::load(maps, &map).map_err(|e| format!("{e:#}"));
            send(Event::Radar(map, radar));
        }
        _ => {}
    }
}

fn run(store: &Store, steam: &Steam, live: &Live, job: Job, send: &impl Fn(Event)) -> Result<()> {
    let send = &|event| report(live, event, send);
    match job {
        Job::Load => {
            send(Event::Busy(Some("Loading matches".into())));
            for (id, saved) in store.list()? {
                send(match saved {
                    Ok(saved) => Event::Loaded(Box::new(saved)),
                    Err(e) => Event::Broken(id, format!("{e:#}")),
                });
            }
        }
        Job::Import(path) => import(store, path, send),
        Job::Scan(folder, seen) => {
            for path in find_demos(&folder)? {
                if !seen.contains(&path) {
                    import(store, path, send);
                }
            }
        }
        Job::Recent => {
            send(Event::Busy(Some("Asking Steam".into())));
            let found = steam.recent().context("Steam matches were not loaded")?;
            let found = found.into_iter();
            send(Event::Recent(found.map(|m| (steam.path(&m), m)).collect()));
        }
        Job::Download(found) => {
            let done = import_from_steam(store, steam, &found, send);
            send(Event::Downloaded(steam.path(&found)));
            if !done? {
                bail!("{NOT_IMPORTED}: {NO_DEMO}");
            }
        }
        Job::ShareCode(code) => {
            send(Event::Busy(Some("Asking Steam".into())));
            let found = steam.shared(&code).context(NOT_IMPORTED)?;
            if !import_from_steam(store, steam, &found, send)? {
                bail!("{NOT_IMPORTED}: {NO_DEMO}");
            }
        }
        Job::Delete(id) => {
            store.delete(&id)?;
            send(Event::Deleted(id));
        }
        // These never get here.
        Job::Replay { .. }
        | Job::Radar(_)
        | Job::Auto(_)
        | Job::Export { .. }
        | Job::UpdateHlae
        | Job::Live { .. } => {}
    }
    Ok(())
}

/// Whatever comes in may be a match with live clips.
fn report(live: &Live, event: Event, send: &impl Fn(Event)) {
    if let Event::Loaded(saved) | Event::Imported(_, saved) = &event {
        match live.tag(saved) {
            Ok(true) => send(Event::Live(live.matches())),
            Ok(false) => {}
            Err(e) => send(Event::Failed(format!("Live clips were not named: {e:#}"))),
        }
    }
    send(event);
}

/// Rather wait than take power from the game.
fn is_playing() -> bool {
    is_running("cs2.exe").unwrap_or(true)
}

fn import_new(
    store: &Store,
    steam: &Steam,
    seen: &mut BTreeSet<PathBuf>,
    send: &impl Fn(Event),
) -> Result<()> {
    send(Event::Busy(Some("Looking for new matches".into())));
    let found = steam.recent().context("New matches were not imported")?;
    let found: Vec<(PathBuf, SteamMatch)> =
        found.into_iter().map(|m| (steam.path(&m), m)).collect();
    send(Event::Recent(found.clone()));
    for (path, m) in found {
        if seen.contains(&path) {
            continue;
        }
        // The rest comes after the game.
        if is_playing() {
            break;
        }
        // A demo that is missing now may come later.
        if import_from_steam(store, steam, &m, send)? {
            // Also a broken one, which would fail every time.
            seen.insert(path.clone());
            send(Event::Seen(path));
        }
    }
    Ok(())
}

/// Returns whether Valve had the demo.
fn import_from_steam(
    store: &Store,
    steam: &Steam,
    found: &SteamMatch,
    send: &impl Fn(Event),
) -> Result<bool> {
    send(Event::Busy(Some("Downloading a match".into())));
    let Some(archive) = steam.download(found).context(NOT_IMPORTED)? else {
        return Ok(false);
    };
    import(store, archive.clone(), send);
    // The import keeps an unpacked copy.
    fs::remove_file(archive)?;
    Ok(true)
}

fn import(store: &Store, path: PathBuf, send: &impl Fn(Event)) {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    send(Event::Busy(Some(format!("Analyzing {name}"))));
    send(match store.import(&path) {
        Ok(saved) => Event::Imported(path, Box::new(saved)),
        Err(e) => Event::Failed(format!("{name} was not imported: {e:#}")),
    });
}

fn find_demos(folder: &Path) -> Result<Vec<PathBuf>> {
    let mut demos = Vec::new();
    for entry in fs::read_dir(folder)
        .map_err(|e| anyhow::anyhow!("cannot read the folder {}: {e}", folder.display()))?
    {
        let path = entry?.path();
        let name = path.to_string_lossy().to_lowercase();
        if [".dem", ".dem.gz", ".dem.bz2", ".dem.zst"]
            .iter()
            .any(|ending| name.ends_with(ending))
        {
            demos.push(path);
        }
    }
    demos.sort();
    Ok(demos)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn asks_steam_at_the_start_and_after_the_game() {
        let start = Instant::now();
        let at = |secs| start + Duration::from_secs(secs);
        let mut auto = Auto::new(BTreeSet::new(), start);
        // Waits for Steam, then asks once.
        assert!(!auto.is_due(false, || false, at(0)));
        assert!(auto.is_due(false, || true, at(20)));
        assert!(!auto.is_due(false, || true, at(40)));
        // Never during the game, twice after it.
        assert!(!auto.is_due(true, || true, at(100)));
        assert!(!auto.is_due(false, || true, at(1000)));
        assert!(auto.is_due(false, || true, at(1060)));
        assert!(!auto.is_due(false, || true, at(1080)));
        // Another game in between starts the wait again.
        assert!(!auto.is_due(true, || true, at(1700)));
        assert!(!auto.is_due(false, || true, at(1720)));
        assert!(auto.is_due(false, || true, at(1780)));
        assert!(auto.is_due(false, || true, at(2320)));
        assert!(!auto.is_due(false, || true, at(9000)));
    }
}
