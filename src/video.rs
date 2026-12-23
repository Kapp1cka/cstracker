//! Records parts of demos in the real game and makes videos of them.
//!
//! HLAE (MIT license, github.com/advancedfx/advancedfx) starts a separate CS2
//! with `-insecure`, plays the demo and sends the picture straight to FFmpeg.
//! The game keeps its settings in our folder, so the user's own stay as they
//! are and nothing is written among the game files. How to start CS2 this way
//! comes from AkiVer's CS Demo Manager (MIT license).

use std::{
    collections::BTreeMap,
    ffi::OsString,
    fs,
    path::{Path, PathBuf},
    process::Stdio,
    sync::atomic::{AtomicBool, Ordering},
    thread::sleep,
    time::{Duration, Instant, SystemTime},
};

use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::tools::{cs2_folder, download, extract, file_name, hidden, is_running, kill, unzip};

/// Loading a map and jumping through a long demo takes a while.
const PATIENCE: Duration = Duration::from_secs(240);
const AUDIO_KBPS: u32 = 160;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Codec {
    Av1,
    H264,
    H265,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Encoder {
    Cpu,
    Nvidia,
    Amd,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Hud {
    Full,
    KillFeed,
    Hidden,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct VideoSettings {
    pub codec: Codec,
    pub encoder: Encoder,
    pub size: [u32; 2],
    pub fps: u32,
    pub limit_mib: Option<u32>,
    pub hud: Hud,
    pub xray: bool,
    pub sound: bool,
    pub cut_pauses: bool,
    /// One video of all clips.
    pub join: bool,
}

impl Default for VideoSettings {
    fn default() -> Self {
        Self {
            codec: Codec::H264,
            encoder: Encoder::Nvidia,
            size: [1920, 1080],
            fps: 60,
            limit_mib: None,
            hud: Hud::Full,
            xray: false,
            sound: true,
            cut_pauses: true,
            join: false,
        }
    }
}

/// Parts of one demo that belong together, seen by one player.
#[derive(Debug, Clone)]
pub struct Clip {
    pub name: String,
    pub demo: PathBuf,
    pub player: u64,
    /// First and last ticks.
    pub parts: Vec<[i32; 2]>,
    pub tick_rate: f32,
}

/// One recording.
struct Take {
    folder: PathBuf,
    ticks: [i32; 2],
    player: u64,
    secs: f32,
}

impl Take {
    fn video(&self) -> PathBuf {
        self.folder.join("video.mkv")
    }

    /// HLAE makes a folder for every start of a recording.
    fn sound(&self) -> PathBuf {
        self.folder.join("take0000").join("audio.wav")
    }
}

/// `dir` holds the programs and unfinished recordings, `videos` the results.
#[derive(Clone)]
pub struct Studio {
    dir: PathBuf,
    videos: PathBuf,
}

impl Studio {
    pub fn new(data: &Path) -> Self {
        Self {
            dir: data.join("studio"),
            videos: data.join("videos"),
        }
    }

    pub fn folder(&self) -> &Path {
        &self.videos
    }

    /// Finished videos with their sizes, newest first.
    pub fn videos(&self) -> Vec<(PathBuf, u64)> {
        let Ok(files) = fs::read_dir(&self.videos) else {
            return Vec::new();
        };
        let mut found: Vec<(SystemTime, PathBuf, u64)> = files
            .filter_map(|entry| {
                let path = entry.ok()?.path();
                let about = fs::metadata(&path).ok()?;
                let video = path.extension().is_some_and(|e| e == "mp4");
                video.then_some((about.modified().ok()?, path, about.len()))
            })
            .collect();
        found.sort_by_key(|(time, ..)| std::cmp::Reverse(*time));
        found
            .into_iter()
            .map(|(_, path, size)| (path, size))
            .collect()
    }

    /// The installed version of HLAE.
    pub fn hlae_version(&self) -> Option<String> {
        fs::read_to_string(self.dir.join("hlae/version.txt")).ok()
    }

    /// The newest one, because an update of CS2 usually breaks the old one.
    pub fn update_hlae(&self) -> Result<()> {
        ensure!(!is_running("cs2.exe")?, "close CS2 first");
        self.install("hlae", "advancedfx/advancedfx", "hlae_", ".zip", None)
    }

    /// Returns the new videos. `stop` ends the work early.
    pub fn export(
        &self,
        clips: &[Clip],
        settings: &VideoSettings,
        stop: &AtomicBool,
        progress: &dyn Fn(String),
    ) -> Result<Vec<PathBuf>> {
        ensure!(
            !is_running("cs2.exe")?,
            "close CS2 first, the recording needs its own"
        );
        ensure!(is_running("steam.exe")?, "start Steam first");
        for clip in clips {
            ensure!(
                clip.demo.is_file(),
                "the demo {} is gone",
                clip.demo.display()
            );
        }
        if self.hlae_version().is_none() {
            progress("Downloading HLAE".into());
            self.update_hlae()?;
        }
        if !self.ffmpeg().is_file() {
            progress("Downloading FFmpeg, about 120 MB".into());
            let program = "bin/ffmpeg.exe";
            let repo = "GyanD/codexffmpeg";
            self.install(
                "ffmpeg",
                repo,
                "ffmpeg-",
                "essentials_build.zip",
                Some(program),
            )?;
        }
        self.check_encoder(settings, stop)?;

        let work = self.dir.join("work");
        // Left behind by a crash.
        if work.exists() {
            fs::remove_dir_all(&work)?;
        }
        fs::create_dir_all(&work)?;
        let done = self.record_and_encode(clips, settings, stop, progress, &work);
        // FFmpeg and CS2 may hold the files for a moment longer. The next
        // export cleans up too.
        let _ = fs::remove_dir_all(&work);
        done
    }

    fn record_and_encode(
        &self,
        clips: &[Clip],
        settings: &VideoSettings,
        stop: &AtomicBool,
        progress: &dyn Fn(String),
        work: &Path,
    ) -> Result<Vec<PathBuf>> {
        let mut count = 0;
        let takes: Vec<Vec<Take>> = clips
            .iter()
            .map(|clip| {
                let parts = clip.parts.iter().map(|&[start, end]| {
                    count += 1;
                    // The recording needs a run-up.
                    let start = start.max(256);
                    Take {
                        folder: work.join(count.to_string()),
                        ticks: [start, end.max(start + 1)],
                        player: clip.player,
                        secs: (end - start).max(1) as f32 / clip.tick_rate,
                    }
                });
                parts.collect()
            })
            .collect();

        // CS2 starts once for every demo.
        let mut demos: BTreeMap<&Path, Vec<&Take>> = BTreeMap::new();
        for (clip, takes) in clips.iter().zip(&takes) {
            demos.entry(&clip.demo).or_default().extend(takes);
        }
        let mut before = 0;
        for (demo, mut takes) in demos {
            takes.sort_by_key(|t| t.ticks);
            let report = |recorded: usize| {
                let now = (before + recorded + 1).min(count);
                progress(format!("Recording {now} of {count} in CS2"));
            };
            self.record(demo, &takes, settings, stop, &report)?;
            before += takes.len();
        }

        fs::create_dir_all(&self.videos)?;
        let videos: Vec<(String, Vec<&Take>)> = if settings.join && clips.len() > 1 {
            let name = format!("{} and {} more", clips[0].name, clips.len() - 1);
            vec![(name, takes.iter().flatten().collect())]
        } else {
            let names = clips.iter().map(|c| c.name.clone());
            names
                .zip(takes.iter().map(|t| t.iter().collect()))
                .collect()
        };
        let mut finished = Vec::new();
        for (i, (name, takes)) in videos.iter().enumerate() {
            progress(format!("Encoding video {} of {}", i + 1, videos.len()));
            let temp = work.join("video.mp4");
            self.encode(takes, settings, stop, &temp)?;
            let to = free_name(&self.videos, &file_name(name), "mp4");
            fs::rename(&temp, &to)?;
            finished.push(to);
        }
        Ok(finished)
    }

    fn record(
        &self,
        demo: &Path,
        takes: &[&Take],
        settings: &VideoSettings,
        stop: &AtomicBool,
        report: &dyn Fn(usize),
    ) -> Result<()> {
        let hlae = self.dir.join("hlae");
        let ffmpeg = hlae.join("ffmpeg");
        fs::create_dir_all(&ffmpeg)?;
        let place = format!("[Ffmpeg]\r\nPath={}\r\n", self.ffmpeg().display());
        fs::write(ffmpeg.join("ffmpeg.ini"), place)?;
        // Scripts in this folder load by name, which saves nested quotes.
        let scripts = hlae.join("resources/AfxHookSource2/snippets");
        fs::create_dir_all(&scripts)?;
        fs::write(scripts.join("cstracker.js"), script(takes, settings))?;
        let config = self.dir.join("cs2");
        fs::create_dir_all(&config)?;

        report(0);
        let [width, height] = settings.size;
        let options = format!(
            "-steam -insecure -novid -afxDisableSteamStorage -sw -w {width} -h {height} \
             +mirv_script_load cstracker.js +playdemo \"{}\"",
            demo.display()
        );
        // Only HLAE itself was started by us, it hands the game over and ends.
        let mut starter = hidden(&hlae.join("HLAE.exe"))
            .args(["-noGui", "-autoStart", "-noConfig", "-customLoader"])
            .arg("-hookDllPath")
            .arg(hlae.join(r"x64\AfxHookSource2.dll"))
            .arg("-programPath")
            .arg(cs2_folder()?.join(r"bin\win64\cs2.exe"))
            .args(["-cmdLine", &options])
            .env("USRLOCALCSGO", &config)
            .envs([
                ("SteamClientLaunch", "1"),
                ("SteamGameId", "730"),
                ("SteamAppId", "730"),
                ("SteamOverlayGameId", "730"),
            ])
            .spawn()
            .context("cannot start HLAE")?;
        let since = Instant::now();
        let started = loop {
            if let Some(status) = starter.try_wait()? {
                break status.success();
            }
            // On an error it waits for a click in a window nobody sees.
            if stop.load(Ordering::Relaxed) || since.elapsed() > Duration::from_secs(60) {
                starter.kill()?;
                starter.wait()?;
                break false;
            }
            sleep(Duration::from_millis(100));
        };
        if !started && is_running("cs2.exe")? {
            kill("cs2.exe")?;
        }
        ensure!(started, "HLAE could not start CS2, try to update HLAE");

        let watched = watch_game(takes, stop, report);
        if watched.is_err() && is_running("cs2.exe")? {
            kill("cs2.exe")?;
            // Until then it holds the recordings.
            sleep(Duration::from_secs(2));
        }
        watched?;
        let missing = takes.iter().filter(|t| size(&t.video()) == 0).count();
        ensure!(
            missing == 0,
            "CS2 closed before it recorded everything ({missing} of {} clips are missing). \
             After an update of CS2, HLAE needs an update too",
            takes.len()
        );
        Ok(())
    }

    fn encode(
        &self,
        takes: &[&Take],
        settings: &VideoSettings,
        stop: &AtomicBool,
        to: &Path,
    ) -> Result<()> {
        let secs: f32 = takes.iter().map(|t| t.secs).sum();
        let sound = settings.sound && takes.iter().all(|t| size(&t.sound()) > 0);
        let Some(mib) = settings.limit_mib else {
            return self.ffmpeg_run(&encode_args(takes, settings, sound, None, to), stop);
        };
        let limit = u64::from(mib) << 20;
        let mut kbps = video_kbps(limit, secs, sound);
        // Encoders only aim at a size.
        for _ in 0..4 {
            self.ffmpeg_run(&encode_args(takes, settings, sound, Some(kbps), to), stop)?;
            let size = size(to);
            if size <= limit {
                return Ok(());
            }
            kbps = (kbps as f64 * limit as f64 / size as f64 * 0.93) as u32;
        }
        bail!("{secs:.0} seconds of video do not fit into {mib} MiB")
    }

    /// Fails before CS2 starts, not after minutes of recording.
    fn check_encoder(&self, settings: &VideoSettings, stop: &AtomicBool) -> Result<()> {
        let name = encoder_name(settings);
        let mut args: Vec<OsString> = ["-f", "lavfi", "-i", "color=s=640x360:d=0.1"]
            .map(Into::into)
            .to_vec();
        args.extend(["-c:v", name, "-pix_fmt", "yuv420p", "-f", "null", "-"].map(Into::into));
        self.ffmpeg_run(&args, stop).with_context(|| {
            format!(
                "this computer cannot encode with {name}, \
                 choose another codec or the processor on the Videos page"
            )
        })
    }

    fn ffmpeg(&self) -> PathBuf {
        self.dir.join("ffmpeg").join("ffmpeg.exe")
    }

    fn ffmpeg_run(&self, args: &[OsString], stop: &AtomicBool) -> Result<()> {
        fs::create_dir_all(&self.dir)?;
        // A file never fills up like a pipe would.
        let log = self.dir.join("ffmpeg.log");
        let mut ffmpeg = hidden(&self.ffmpeg())
            .args(["-hide_banner", "-loglevel", "error", "-nostdin", "-y"])
            .args(args)
            .stdout(Stdio::null())
            .stderr(fs::File::create(&log)?)
            .spawn()
            .context("cannot start FFmpeg")?;
        let status = loop {
            if let Some(status) = ffmpeg.try_wait()? {
                break status;
            }
            if stop.load(Ordering::Relaxed) {
                ffmpeg.kill()?;
                ffmpeg.wait()?;
                bail!("cancelled");
            }
            sleep(Duration::from_millis(100));
        };
        let log = fs::read(&log)?;
        let log = String::from_utf8_lossy(&log);
        ensure!(
            status.success(),
            "FFmpeg failed: {}",
            log.lines().next().unwrap_or("no reason given")
        );
        Ok(())
    }

    /// The latest release on GitHub: one program out of it, or everything.
    fn install(
        &self,
        name: &str,
        repo: &str,
        prefix: &str,
        ending: &str,
        program: Option<&str>,
    ) -> Result<()> {
        fs::create_dir_all(&self.dir)?;
        let new = self.dir.join(format!("{name}.new"));
        if new.exists() {
            fs::remove_dir_all(&new)?;
        }
        fs::create_dir(&new)?;
        let about = new.join("release.json");
        let url = format!("https://api.github.com/repos/{repo}/releases/latest");
        ensure!(download(&url, &about)?, "{name} has no release");
        let release: Value = serde_json::from_slice(&fs::read(&about)?)?;
        fs::remove_file(about)?;
        let (file, url, checksum) = find_asset(&release, prefix, ending)
            .with_context(|| format!("no {name} to download"))?;

        let archive = new.join("download.zip");
        ensure!(download(url, &archive)?, "{name} is no longer available");
        let found = Sha256::digest(fs::read(&archive)?);
        let found: String = found.iter().map(|b| format!("{b:02x}")).collect();
        ensure!(found == checksum, "the downloaded {name} is damaged");
        let unpacked = match program {
            Some(program) => {
                let inside = format!("{}/{program}", file.trim_end_matches(".zip"));
                let ok = extract(&archive, &inside, &new)?;
                if ok {
                    let program = new.join(&inside);
                    let place = new.join(program.file_name().context("bad program name")?);
                    fs::rename(program, place)?;
                    fs::remove_dir_all(new.join(file.trim_end_matches(".zip")))?;
                }
                ok
            }
            None => unzip(&archive, &new)?,
        };
        ensure!(unpacked, "cannot unpack {name}");
        fs::remove_file(archive)?;
        let version = release["tag_name"].as_str().unwrap_or("unknown version");
        fs::write(new.join("version.txt"), version)?;

        let old = self.dir.join(name);
        if old.exists() {
            fs::remove_dir_all(&old)?;
        }
        fs::rename(new, old)?;
        Ok(())
    }
}

/// Name, address and SHA-256 checksum of a file in a GitHub release.
fn find_asset<'a>(
    release: &'a Value,
    prefix: &str,
    ending: &str,
) -> Option<(&'a str, &'a str, &'a str)> {
    let assets = release["assets"].as_array()?;
    assets.iter().find_map(|a| {
        let name = a["name"].as_str()?;
        let url = a["browser_download_url"].as_str()?;
        let checksum = a["digest"].as_str()?.strip_prefix("sha256:")?;
        (name.starts_with(prefix) && name.ends_with(ending)).then_some((name, url, checksum))
    })
}

/// Wait until the game closes itself after the last take.
fn watch_game(takes: &[&Take], stop: &AtomicBool, report: &dyn Fn(usize)) -> Result<()> {
    let mut last = (0, 0);
    let mut moved = Instant::now();
    loop {
        sleep(Duration::from_secs(1));
        if stop.load(Ordering::Relaxed) {
            bail!("cancelled");
        }
        if !is_running("cs2.exe")? {
            return Ok(());
        }
        let sizes = takes.iter().map(|t| size(&t.video()));
        let started = sizes.clone().filter(|size| *size > 0).count();
        let now = (started, sizes.sum::<u64>());
        if now != last {
            (last, moved) = (now, Instant::now());
            report(started.saturating_sub(1));
        }
        ensure!(
            moved.elapsed() < PATIENCE,
            "CS2 stopped recording. After an update of CS2, HLAE needs an update too"
        );
    }
}

fn size(path: &Path) -> u64 {
    fs::metadata(path).map_or(0, |about| about.len())
}

/// Never replaces a video.
fn free_name(folder: &Path, name: &str, ending: &str) -> PathBuf {
    let mut path = folder.join(format!("{name}.{ending}"));
    let mut n = 2;
    while path.exists() {
        path = folder.join(format!("{name} ({n}).{ending}"));
        n += 1;
    }
    path
}

/// `takes` in the order of the demo.
fn script(takes: &[&Take], settings: &VideoSettings) -> String {
    let on = |yes: bool| u8::from(yes);
    let setup = [
        "sv_cheats 1".to_owned(),
        "volume 1".to_owned(),
        "engine_no_focus_sleep 0".to_owned(),
        "tv_listen_voice_indices 0".to_owned(),
        "tv_listen_voice_indices_h 0".to_owned(),
        "cl_hud_telemetry_frametime_show 0".to_owned(),
        "cl_hud_telemetry_net_misdelivery_show 0".to_owned(),
        "cl_hud_telemetry_ping_show 0".to_owned(),
        "cl_hud_telemetry_serverrecvmargin_graph_show 0".to_owned(),
        "cl_trueview_show_status 0".to_owned(),
        "demo_ui_mode 0".to_owned(),
        "r_show_build_info 0".to_owned(),
        format!("spec_show_xray {}", on(settings.xray)),
        format!("cl_drawhud {}", on(settings.hud != Hud::Hidden)),
        format!(
            "cl_draw_only_deathnotices {}",
            on(settings.hud == Hud::KillFeed)
        ),
        "mirv_streams record screen enabled 1".to_owned(),
        format!("mirv_streams record startMovieWav {}", on(settings.sound)),
        format!("mirv_streams record fps {}", settings.fps),
    ];
    let takes: Vec<Value> = takes
        .iter()
        .map(|take| {
            let path = |p: &Path| p.to_string_lossy().replace('\\', "/");
            let folder = path(&take.folder);
            // Every take is its own preset, named after its folder.
            let name = folder.rsplit('/').next().unwrap_or_default();
            // Almost lossless and fast, the final encoding comes later.
            let preset = format!(
                "mirv_streams settings add ffmpeg take{name} \"-vf \
                 scale=out_color_matrix=bt709:out_range=tv,setsar=1 -c:v libx264 \
                 -preset ultrafast -crf 10 -pix_fmt yuv420p {{QUOTE}}{}{{QUOTE}}\"",
                path(&take.video())
            );
            json!({
                "start": take.ticks[0],
                "end": take.ticks[1],
                "player": take.player.to_string(),
                "setup": [
                    format!("mirv_streams record name \"{folder}\""),
                    preset,
                    format!("mirv_streams record screen settings take{name}"),
                ],
            })
        })
        .collect();
    let job = json!({ "setup": setup, "takes": takes });
    format!("const job = {job};\n{}", include_str!("record.js"))
}

/// Leaves a little for the container.
fn video_kbps(limit: u64, secs: f32, sound: bool) -> u32 {
    let total = limit as f32 * 8.0 / 1000.0 * 0.95 / secs.max(0.1);
    let audio = if sound { AUDIO_KBPS } else { 0 };
    // More than this is wasted.
    (total - audio as f32).clamp(100.0, 60_000.0) as u32
}

fn encoder_name(settings: &VideoSettings) -> &'static str {
    match (settings.codec, settings.encoder) {
        (Codec::Av1, Encoder::Cpu) => "libaom-av1",
        (Codec::Av1, Encoder::Nvidia) => "av1_nvenc",
        (Codec::Av1, Encoder::Amd) => "av1_amf",
        (Codec::H264, Encoder::Cpu) => "libx264",
        (Codec::H264, Encoder::Nvidia) => "h264_nvenc",
        (Codec::H264, Encoder::Amd) => "h264_amf",
        (Codec::H265, Encoder::Cpu) => "libx265",
        (Codec::H265, Encoder::Nvidia) => "hevc_nvenc",
        (Codec::H265, Encoder::Amd) => "hevc_amf",
    }
}

/// Without `kbps` the picture just has to look good.
fn encode_args(
    takes: &[&Take],
    settings: &VideoSettings,
    sound: bool,
    kbps: Option<u32>,
    to: &Path,
) -> Vec<OsString> {
    let mut args: Vec<OsString> = Vec::new();
    let mut filter = String::new();
    let mut joined = String::new();
    let each = if sound { 2 } else { 1 };
    for (i, take) in takes.iter().enumerate() {
        args.extend(["-i".into(), take.video().into()]);
        joined += &format!("[{}:v]", i * each);
        if sound {
            args.extend(["-i".into(), take.sound().into()]);
            // A longer sound would freeze the picture between two takes.
            filter += &format!("[{}:a]atrim=0:{:.3}[a{i}];", i * each + 1, take.secs);
            joined += &format!("[a{i}]");
        }
    }
    let [w, h] = settings.size;
    // CS2 makes its window smaller when it does not fit on the screen.
    filter += &format!(
        "{joined}concat=n={}:v=1:a={}[v]{};\
         [v]scale={w}:{h}:force_original_aspect_ratio=decrease,\
         pad={w}:{h}:-1:-1,setsar=1,format=yuv420p[out]",
        takes.len(),
        u8::from(sound),
        if sound { "[a]" } else { "" },
    );
    args.extend(["-filter_complex".into(), filter.into()]);
    args.extend(["-map", "[out]", "-c:v", encoder_name(settings)].map(Into::into));

    let text = |args: &mut Vec<OsString>, more: &str| {
        args.extend(more.split(' ').map(Into::into));
    };
    text(
        &mut args,
        match (settings.encoder, settings.codec) {
            (Encoder::Cpu, Codec::Av1) => "-usage good -cpu-used 6 -row-mt 1 -tiles 4x2",
            (Encoder::Cpu, _) => "-preset medium",
            (Encoder::Nvidia, _) => "-preset p6 -rc vbr",
            (Encoder::Amd, _) => "-quality quality -rc vbr_peak",
        },
    );
    let quality = match (settings.encoder, settings.codec) {
        (Encoder::Cpu, Codec::Av1) => "-crf 28 -b:v 0",
        (Encoder::Cpu, Codec::H264) => "-crf 18",
        (Encoder::Cpu, Codec::H265) => "-crf 20",
        (Encoder::Nvidia, Codec::Av1) => "-cq 28 -b:v 0",
        (Encoder::Nvidia, _) => "-cq 21 -b:v 0",
        // Quality numbers of AMD encoders differ with every codec.
        (Encoder::Amd, _) => "",
    };
    match kbps {
        None if !quality.is_empty() => text(&mut args, quality),
        _ => {
            let good = (w * h) as f32 * settings.fps as f32 * 0.2 / 1000.0;
            let kbps = kbps.unwrap_or(good as u32);
            let buffer = kbps * 2;
            text(
                &mut args,
                &format!("-b:v {kbps}k -maxrate {kbps}k -bufsize {buffer}k"),
            );
        }
    }
    if settings.codec == Codec::H265 {
        // Other players do not recognize it in this container.
        text(&mut args, "-tag:v hvc1");
    }
    if sound {
        text(&mut args, &format!("-map [a] -c:a aac -b:a {AUDIO_KBPS}k"));
    }
    text(
        &mut args,
        "-colorspace bt709 -color_primaries bt709 -color_trc bt709 -movflags +faststart",
    );
    args.push(to.into());
    args
}

#[cfg(test)]
mod tests {
    use super::*;

    fn take(n: u32) -> Take {
        Take {
            folder: Path::new(r"C:\data\work").join(n.to_string()),
            ticks: [1000, 1640],
            player: 76561199050039174,
            secs: 10.0,
        }
    }

    #[test]
    fn script_holds_everything_the_game_needs() {
        let settings = VideoSettings {
            hud: Hud::KillFeed,
            ..Default::default()
        };
        let text = script(&[&take(7)], &settings);
        let job = text.lines().next().unwrap();
        let job = job.strip_prefix("const job = ").unwrap();
        let job: Value = serde_json::from_str(job.trim_end_matches(';')).unwrap();
        // A number this long loses digits in JavaScript.
        assert_eq!(job["takes"][0]["player"], "76561199050039174");
        let setup = job["setup"].as_array().unwrap();
        assert!(setup.contains(&json!("cl_draw_only_deathnotices 1")));
        let preset = job["takes"][0]["setup"][1].as_str().unwrap();
        assert!(preset.contains("{QUOTE}C:/data/work/7/video.mkv{QUOTE}"));
        // The game cuts longer commands.
        assert!(preset.len() < 400);
    }

    #[test]
    fn size_limit_counts_with_sound() {
        // 10 MiB for 20 seconds are 4194 kbps.
        assert_eq!(video_kbps(10 << 20, 20.0, false), 3984);
        assert_eq!(video_kbps(10 << 20, 20.0, true), 3824);
        assert_eq!(video_kbps(100 << 20, 1.0, true), 60_000);
    }

    #[test]
    fn takes_are_joined_with_their_sound() {
        let (a, b) = (take(1), take(2));
        let settings = VideoSettings::default();
        let args = encode_args(&[&a, &b], &settings, true, None, Path::new("x.mp4"));
        let filter = args
            .iter()
            .find_map(|a| a.to_str().filter(|a| a.contains("concat")));
        let filter = filter.unwrap();
        assert!(filter.starts_with("[1:a]atrim=0:10.000[a0];[3:a]atrim"));
        assert!(filter.contains("[0:v][a0][2:v][a1]concat=n=2:v=1:a=1[v][a];[v]scale"));
    }

    #[test]
    fn only_files_with_a_checksum_are_downloaded() {
        let release = json!({ "assets": [
            { "name": "hlae_1.zip.asc", "browser_download_url": "a", "digest": "sha256:1" },
            { "name": "hlae_1.zip", "browser_download_url": "b", "digest": null },
            { "name": "hlae_2.zip", "browser_download_url": "c", "digest": "sha256:3" },
        ]});
        let found = find_asset(&release, "hlae_", ".zip");
        assert_eq!(found, Some(("hlae_2.zip", "c", "3")));
    }
}
