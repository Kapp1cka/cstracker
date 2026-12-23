//! Saves clips while the user plays, without touching the game.
//!
//! CS2 itself reports the state of the match to an address on this computer
//! (Game State Integration), and OBS keeps the last seconds in its replay
//! buffer. After the match is imported, its clips get names, and the ones that
//! hold no highlight are deleted.

use std::{
    fs,
    io::{BufRead, BufReader, ErrorKind, Read, Write},
    net::{Ipv4Addr, TcpListener, TcpStream},
    path::{Path, PathBuf},
    sync::{
        Mutex, MutexGuard, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
    thread::sleep,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, bail, ensure};
use data_encoding::BASE64;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tungstenite::{Message, WebSocket};

use crate::{
    gui::text::{map_name, weapon_name},
    model::Match,
    store::Saved,
    tools::{cs2_folder, file_name},
};

const PORT: u16 = 37730;
const CONFIG: &str = "gamestate_integration_cstracker.cfg";
/// What happens right after a round belongs to the clip.
const TAIL: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LiveSettings {
    pub on: bool,
    /// Rounds with 3 kills are always saved, won ones already with this many.
    pub kills_if_won: u32,
    /// Delete clips without a highlight once the match is imported.
    pub clean: bool,
    pub obs_port: u16,
    pub obs_password: String,
    /// Proves that a message comes from the game.
    pub token: String,
}

impl Default for LiveSettings {
    fn default() -> Self {
        Self {
            on: false,
            kills_if_won: 2,
            clean: true,
            obs_port: 4455,
            obs_password: String::new(),
            token: String::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LiveMatch {
    pub map: String,
    pub player: u64,
    /// In Unix seconds.
    pub started: u64,
    pub rounds: Vec<LiveRound>,
    /// The imported match this turned out to be.
    pub id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LiveRound {
    pub num: i32,
    pub kills: u32,
    pub won: bool,
    pub clip: Option<PathBuf>,
    /// What the imported match says about the clip.
    pub tag: Option<String>,
}

impl LiveMatch {
    /// Two matches on one map differ in at least some rounds.
    fn is(&self, m: &Match) -> bool {
        let Some(team) = m.team_of(self.player) else {
            return false;
        };
        let agree = self.rounds.iter().filter(|live| {
            let kills = m
                .kills
                .iter()
                .filter(|k| k.round == live.num && k.killer == Some(self.player) && k.by_enemy());
            let round = m.rounds.iter().find(|r| r.num == live.num);
            round.is_some_and(|r| (r.winner == team) == live.won)
                && kills.count() == live.kills as usize
        });
        // The game reports a kill too much or too little now and then.
        self.map == m.map && self.rounds.len() >= 5 && agree.count() * 10 >= self.rounds.len() * 9
    }
}

struct State {
    matches: Vec<LiveMatch>,
    clean: bool,
}

/// Everything that was recorded, kept in one file.
pub struct Live {
    path: PathBuf,
    state: Mutex<State>,
}

impl Live {
    pub fn open(data: &Path) -> Result<Self> {
        let path = data.join("live.json");
        let matches = match fs::read(&path) {
            Ok(json) => serde_json::from_slice(&json).context("cannot read live.json")?,
            Err(_) => Vec::new(),
        };
        let state = State {
            matches,
            clean: false,
        };
        Ok(Self {
            path,
            state: Mutex::new(state),
        })
    }

    pub fn matches(&self) -> Vec<LiveMatch> {
        self.lock().matches.clone()
    }

    pub fn set_clean(&self, clean: bool) {
        self.lock().clean = clean;
    }

    /// Name the clips of an imported match. Returns whether there were any.
    pub fn tag(&self, saved: &Saved) -> Result<bool> {
        let mut state = self.lock();
        let clean = state.clean;
        let m = &saved.result;
        let mut found = state.matches.iter_mut().rev();
        let Some(live) = found.find(|live| live.id.is_none() && live.is(m)) else {
            return Ok(false);
        };
        live.id = Some(saved.id.clone());
        for round in &mut live.rounds {
            let Some(clip) = round.clip.clone() else {
                continue;
            };
            let tag = tag(m, live.player, round.num);
            if tag.is_none() && clean {
                match fs::remove_file(&clip) {
                    Err(e) if e.kind() != ErrorKind::NotFound => {
                        return Err(e).with_context(|| format!("cannot delete {}", clip.display()));
                    }
                    _ => round.clip = None,
                }
                continue;
            }
            let tag = tag.unwrap_or_else(|| "no highlight".to_owned());
            let name = format!("{} r{} {tag}", map_name(&m.map), round.num);
            let mut to = clip.with_file_name(file_name(&name));
            if let Some(ending) = clip.extension() {
                to = to.with_added_extension(ending);
            }
            // The user may have moved the clip, or keeps one with this name.
            if clip.exists() && !to.exists() && fs::rename(&clip, &to).is_ok() {
                round.clip = Some(to);
            }
            round.tag = Some(tag);
        }
        self.save(&state)?;
        Ok(true)
    }

    /// Receive the state of the game until `stop`.
    pub fn listen(
        &self,
        settings: &LiveSettings,
        // Not whenever the app starts, the user may just look at a match.
        check_now: bool,
        stop: &AtomicBool,
        changed: &dyn Fn(Vec<LiveMatch>),
        failed: &dyn Fn(String),
    ) -> Result<()> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, PORT))
            .context("another program, maybe a second CS Tracker, listens to the game")?;
        listener.set_nonblocking(true)?;
        let check_obs = || {
            if let Err(e) = Obs::connect(settings).and_then(|mut obs| obs.start_buffer()) {
                failed(format!("Live clips cannot be saved: {e:#}"));
            }
        };
        if check_now {
            check_obs();
        }
        let mut game = Game::default();
        let mut over: Option<Instant> = None;
        while !stop.load(Ordering::Relaxed) {
            match listener.accept() {
                Ok((stream, _)) => {
                    // Whatever is not the game is ignored.
                    let Ok(message) = receive(stream) else {
                        continue;
                    };
                    if message["auth"]["token"] != settings.token.as_str() {
                        continue;
                    }
                    match game.update(&message) {
                        Some(News::Match) => check_obs(),
                        Some(News::RoundOver) => over = Some(Instant::now()),
                        None => {}
                    }
                }
                Err(e) if e.kind() == ErrorKind::WouldBlock => sleep(Duration::from_millis(50)),
                Err(e) => return Err(e.into()),
            }
            if over.is_some_and(|at| at.elapsed() >= TAIL) {
                over = None;
                let mut round = game.round();
                if round.kills >= 3 || round.won && round.kills >= settings.kills_if_won {
                    match Obs::connect(settings).and_then(|mut obs| obs.save()) {
                        Ok(path) => round.clip = Some(path),
                        Err(e) => {
                            failed(format!("The clip of round {} is lost: {e:#}", round.num));
                        }
                    }
                }
                self.add(&game, round)?;
                changed(self.matches());
            }
        }
        Ok(())
    }

    fn add(&self, game: &Game, round: LiveRound) -> Result<()> {
        let mut state = self.lock();
        let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
        let goes_on = |m: &&mut LiveMatch| {
            m.map == game.map
                && m.player == game.player
                && m.id.is_none()
                && m.rounds.last().is_some_and(|last| last.num < round.num)
                // Three hours is more than any match with overtimes.
                && now.saturating_sub(m.started) < 3 * 3600
        };
        match state.matches.last_mut().filter(goes_on) {
            Some(m) => m.rounds.push(round),
            None => state.matches.push(LiveMatch {
                map: game.map.clone(),
                player: game.player,
                started: now,
                rounds: vec![round],
                id: None,
            }),
        }
        self.save(&state)
    }

    fn save(&self, state: &State) -> Result<()> {
        let temp = self.path.with_extension("tmp");
        fs::write(&temp, serde_json::to_vec(&state.matches)?)?;
        fs::rename(temp, &self.path).context("cannot save live.json")
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// "4K, 1v2 clutch, 75 % HS, AK-47", or `None` when it is no highlight.
fn tag(m: &Match, player: u64, round: i32) -> Option<String> {
    let mut highlights = m.highlights.iter();
    let h = highlights.find(|h| h.player == player && h.round == round)?;
    let mut parts = vec![h.title()];
    if let Some(percent) = (h.headshots * 100).checked_div(h.kills) {
        parts.push(format!("{percent} % HS"));
    }
    for kill in &m.kills {
        let weapon = weapon_name(&kill.weapon);
        if kill.round == round && kill.killer == Some(player) && !parts.contains(&weapon) {
            parts.push(weapon);
        }
    }
    Some(parts.join(", "))
}

#[derive(Debug, PartialEq)]
enum News {
    Match,
    RoundOver,
}

/// What the game said so far.
#[derive(Default)]
struct Game {
    map: String,
    player: u64,
    num: i32,
    kills: u32,
    team: String,
    winner: String,
    live: bool,
}

impl Game {
    fn update(&mut self, message: &Value) -> Option<News> {
        let map = &message["map"];
        let round = &message["round"];
        // Outside of a match these are missing.
        let (name, phase) = (map["name"].as_str()?, round["phase"].as_str()?);
        if map["phase"] == "warmup" {
            self.live = false;
            return None;
        }
        self.player = message["provider"]["steamid"].as_str()?.parse().ok()?;
        let mut news = None;
        if phase == "live" && !self.live {
            // The score changes when the round ends, so it counts the ones before.
            let num = 1 + number(&map["team_ct"]["score"]) + number(&map["team_t"]["score"]);
            if name != self.map || num <= self.num {
                news = Some(News::Match);
            }
            *self = Self {
                map: name.to_owned(),
                player: self.player,
                num,
                live: true,
                ..Self::default()
            };
        }
        // After death this is somebody else.
        let me = &message["player"];
        if self.num > 0 && phase != "freezetime" && me["steamid"] == message["provider"]["steamid"]
        {
            let kills = number(&me["state"]["round_kills"]);
            self.kills = self.kills.max(kills.unsigned_abs());
            if let Some(team) = me["team"].as_str() {
                self.team = team.to_owned();
            }
        }
        if phase == "over" && self.live {
            self.live = false;
            self.winner = round["win_team"].as_str().unwrap_or_default().to_owned();
            news = Some(News::RoundOver);
        }
        news
    }

    fn round(&self) -> LiveRound {
        LiveRound {
            num: self.num,
            kills: self.kills,
            won: !self.team.is_empty() && self.team == self.winner,
            clip: None,
            tag: None,
        }
    }
}

/// The game is not consistent about quotes around numbers.
fn number(value: &Value) -> i32 {
    let text = value.as_str().and_then(|s| s.parse().ok());
    value.as_i64().or(text).unwrap_or(0) as i32
}

fn receive(mut stream: TcpStream) -> Result<Value> {
    stream.set_nonblocking(false)?;
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    stream.set_write_timeout(Some(Duration::from_secs(2)))?;
    let message = read_post(&stream);
    stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")?;
    message
}

fn read_post(stream: impl Read) -> Result<Value> {
    // Far more than the game ever sends.
    let mut reader = BufReader::new(stream.take(1 << 20));
    let mut length = 0;
    let mut line = String::new();
    loop {
        line.clear();
        ensure!(reader.read_line(&mut line)? > 0, "unfinished message");
        if line.trim().is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse()?;
        }
    }
    Ok(serde_json::from_reader(reader.take(length))?)
}

/// Tells the game where to report. It reads the file when it starts.
pub fn connect_game(token: &str) -> Result<()> {
    let text = format!(
        r#""CS Tracker"
{{
	"uri" "http://127.0.0.1:{PORT}"
	"timeout" "5.0"
	"buffer" "0.1"
	"throttle" "0.1"
	"heartbeat" "30.0"
	"auth" {{ "token" "{token}" }}
	"data"
	{{
		"provider" "1"
		"map" "1"
		"round" "1"
		"player_id" "1"
		"player_state" "1"
	}}
}}
"#
    );
    fs::write(config_path()?, text).context("cannot write into the cfg folder of CS2")
}

pub fn disconnect_game() -> Result<()> {
    match fs::remove_file(config_path()?) {
        Err(e) if e.kind() != ErrorKind::NotFound => Err(e.into()),
        _ => Ok(()),
    }
}

fn config_path() -> Result<PathBuf> {
    Ok(cs2_folder()?.join("csgo").join("cfg").join(CONFIG))
}

/// A connection to obs-websocket, version 5 of its protocol.
struct Obs(WebSocket<TcpStream>);

impl Obs {
    fn connect(settings: &LiveSettings) -> Result<Self> {
        let port = settings.obs_port;
        let stream =
            TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, port).into(), Duration::from_secs(2))
                .context(
                    "OBS does not answer. Start it and turn on Tools > WebSocket Server Settings",
                )?;
        stream.set_read_timeout(Some(Duration::from_secs(10)))?;
        stream.set_write_timeout(Some(Duration::from_secs(10)))?;
        let address = format!("ws://127.0.0.1:{port}");
        let (socket, _) = tungstenite::client(address, stream)
            .ok()
            .with_context(|| format!("the program on port {port} is not OBS"))?;
        let mut obs = Self(socket);
        let hello = obs.wait_for(0)?;
        // Only events about outputs, which tell where a clip was saved.
        let mut answer = json!({ "rpcVersion": 1, "eventSubscriptions": 1 << 6 });
        let auth = &hello["authentication"];
        if let (Some(salt), Some(challenge)) = (auth["salt"].as_str(), auth["challenge"].as_str()) {
            answer["authentication"] = proof(&settings.obs_password, salt, challenge).into();
        }
        obs.send(1, answer)?;
        obs.wait_for(2)
            .context("OBS refused the connection, check the password")?;
        Ok(obs)
    }

    fn start_buffer(&mut self) -> Result<()> {
        let hint = "turn on the replay buffer in OBS, in Settings > Output";
        let status = self.ask("GetReplayBufferStatus").context(hint)?;
        if status["outputActive"] != true {
            self.ask("StartReplayBuffer").context(hint)?;
        }
        Ok(())
    }

    /// Returns the new file.
    fn save(&mut self) -> Result<PathBuf> {
        self.ask("SaveReplayBuffer")
            .context("the replay buffer of OBS is not running")?;
        loop {
            let event = self.wait_for(5)?;
            if event["eventType"] == "ReplayBufferSaved" {
                let path = event["eventData"]["savedReplayPath"].as_str();
                return Ok(path.context("OBS did not say where the clip is")?.into());
            }
        }
    }

    fn ask(&mut self, request: &str) -> Result<Value> {
        self.send(6, json!({ "requestType": request, "requestId": request }))?;
        let mut answer = self.wait_for(7)?;
        let status = &answer["requestStatus"];
        if status["result"] != true {
            let comment = status["comment"].as_str().unwrap_or("no reason given");
            bail!("OBS answered: {comment}");
        }
        Ok(answer["responseData"].take())
    }

    fn send(&mut self, op: u8, data: Value) -> Result<()> {
        let message = json!({ "op": op, "d": data }).to_string();
        Ok(self.0.send(Message::text(message))?)
    }

    fn wait_for(&mut self, op: u8) -> Result<Value> {
        loop {
            match self.0.read()? {
                Message::Text(text) => {
                    let mut message: Value = serde_json::from_str(&text)?;
                    if message["op"] == op {
                        return Ok(message["d"].take());
                    }
                }
                Message::Close(_) => bail!("OBS closed the connection"),
                _ => {}
            }
        }
    }
}

/// Shows that we know the password without sending it.
fn proof(password: &str, salt: &str, challenge: &str) -> String {
    let secret = BASE64.encode(&Sha256::digest(format!("{password}{salt}")));
    BASE64.encode(&Sha256::digest(format!("{secret}{challenge}")))
}

#[cfg(test)]
mod tests {
    use std::thread;

    use super::*;

    #[test]
    fn password_proof_matches_the_obs_documentation() {
        let proof = proof(
            "supersecretpassword",
            "lM1GncleQOaCu9lT1yeUZhFYnqhsLLP1G5lAGo3ixaI=",
            "+IxH4CnCiqpX1rM9scsNynZzbOe4KhDeYcTNS3PDaeY=",
        );
        assert_eq!(proof, "1Ct943GAT+6YQUUX47Ia/ncufilbe6+oD6lY+5kaCu4=");
    }

    #[test]
    fn reads_what_the_game_posts() {
        let post = "POST / HTTP/1.1\r\nHost: x\r\ncontent-length: 7\r\n\r\n{\"a\":1}more";
        assert_eq!(read_post(post.as_bytes()).unwrap()["a"], 1);
        assert!(read_post(&b"POST / HTTP/1.1\r\n"[..]).is_err());
    }

    fn says(phase: &str, score: i32, who: &str, kills: i32) -> Value {
        json!({
            "provider": { "steamid": "76" },
            "map": { "name": "de_nuke", "phase": "live",
                     "team_ct": { "score": score }, "team_t": { "score": "2" } },
            "round": { "phase": phase, "win_team": "CT" },
            "player": { "steamid": who, "team": if who == "76" { "CT" } else { "T" },
                        "state": { "round_kills": kills } },
        })
    }

    #[test]
    fn follows_a_round_past_the_own_death() {
        let mut game = Game::default();
        // Started in the middle of a match, nothing is known about this round.
        assert_eq!(game.update(&says("over", 1, "76", 4)), None);
        assert_eq!(game.update(&says("freezetime", 1, "76", 0)), None);
        assert_eq!(game.update(&says("live", 1, "76", 0)), Some(News::Match));
        assert_eq!(game.update(&says("live", 1, "76", 3)), None);
        // Dead and watching somebody with more kills.
        assert_eq!(game.update(&says("live", 1, "77", 5)), None);
        assert_eq!(
            game.update(&says("over", 2, "77", 5)),
            Some(News::RoundOver)
        );
        assert_eq!(game.update(&says("over", 2, "77", 5)), None);
        let round = game.round();
        assert_eq!((round.num, round.kills, round.won), (4, 3, true));
        assert_eq!(game.update(&says("live", 2, "76", 0)), None);
        assert_eq!(game.round().num, 5);
        // A new match on the same map.
        game.update(&says("over", 3, "76", 0));
        assert_eq!(game.update(&says("live", 0, "76", 0)), Some(News::Match));
    }

    #[test]
    fn obs_saves_a_clip() {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let settings = LiveSettings {
            obs_port: server.local_addr().unwrap().port(),
            obs_password: "pass".into(),
            ..Default::default()
        };
        let obs = thread::spawn(move || {
            let mut socket = tungstenite::accept(server.accept().unwrap().0).unwrap();
            let say = |socket: &mut WebSocket<_>, v: Value| {
                socket.send(Message::text(v.to_string())).unwrap();
            };
            let auth = json!({ "salt": "s", "challenge": "c" });
            say(
                &mut socket,
                json!({ "op": 0, "d": { "authentication": auth } }),
            );
            let hear = |socket: &mut WebSocket<TcpStream>| -> Value {
                serde_json::from_str(socket.read().unwrap().to_text().unwrap()).unwrap()
            };
            let identify = hear(&mut socket);
            assert_eq!(identify["d"]["authentication"], proof("pass", "s", "c"));
            say(&mut socket, json!({ "op": 2, "d": {} }));
            assert_eq!(hear(&mut socket)["d"]["requestType"], "SaveReplayBuffer");
            let ok = json!({ "result": true, "code": 100 });
            say(
                &mut socket,
                json!({ "op": 7, "d": { "requestStatus": ok } }),
            );
            let event = json!({ "eventType": "ReplayBufferSaved",
                                "eventData": { "savedReplayPath": "C:/clips/a.mkv" } });
            say(&mut socket, json!({ "op": 5, "d": event }));
        });
        let saved = Obs::connect(&settings).unwrap().save().unwrap();
        assert_eq!(saved, Path::new("C:/clips/a.mkv"));
        obs.join().unwrap();
    }
}
