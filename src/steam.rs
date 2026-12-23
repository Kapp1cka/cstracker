//! Finds the user's matchmaking matches and downloads their demos.
//!
//! Only Steam's game coordinator knows where a demo is. boiler-writter by AkiVer
//! (MIT license, github.com/akiver/boiler-writter) asks it through the Steam
//! client that is already running, so nobody has to type a password.

use std::{
    fs::{self, File},
    path::PathBuf,
    time::{Duration, UNIX_EPOCH},
};

use anyhow::{Context, Result, bail, ensure};
use awpy_proto::proto::{CDataGccStrike15V2MatchInfo, CMsgGccStrike15V2MatchList};
use prost::Message;
use sha2::{Digest, Sha256};

use crate::tools::{download, extract, hidden, is_running};

const HELPER_URL: &str = "https://github.com/akiver/boiler-writter/releases/download/v1.7.0/boiler-writter-win-1.7.0.zip";
/// Raise the version and the checksum together.
const HELPER_SHA256: &str = "eda6ce361215c4c0427332e55811ffd621755b264ae7df0f5385ef5916331141";

/// Steam sends the map as the number of a bit. The list comes from AkiVer's CS
/// Demo Manager (MIT license).
const MAPS: [(u32, &str); 20] = [
    (0, "de_warden"),
    (1, "de_dust2"),
    (2, "de_train"),
    (3, "de_ancient"),
    (4, "de_inferno"),
    (5, "de_nuke"),
    (6, "de_vertigo"),
    (7, "de_mirage"),
    (8, "cs_office"),
    (9, "de_poseidon"),
    (10, "de_eldorado"),
    (11, "de_sanctum"),
    (12, "de_cache"),
    (13, "de_stronghold"),
    (14, "de_boulder"),
    (15, "de_anubis"),
    (16, "de_tuscan"),
    (20, "de_overpass"),
    (21, "de_cbble"),
    (22, "de_canals"),
];

/// A match whose demo can be downloaded.
#[derive(Debug, Clone, PartialEq)]
pub struct SteamMatch {
    /// When it was played, in Unix seconds.
    pub time: u64,
    /// The user's team first.
    pub score: [i32; 2],
    /// `None` for maps newer than `MAPS`.
    pub map: Option<&'static str>,
    /// The user's kills and deaths.
    pub kills_deaths: Option<[i32; 2]>,
    url: String,
}

pub struct Steam {
    dir: PathBuf,
}

impl Steam {
    /// `dir` holds the helper program and unfinished downloads.
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    /// The last matches of whoever is logged in to Steam, newest first.
    pub fn recent(&self) -> Result<Vec<SteamMatch>> {
        self.ask(&[])
    }

    pub fn shared(&self, code: &str) -> Result<SteamMatch> {
        let code = ShareCode::parse(code).context("this is not a match share code")?;
        let ids = [
            code.match_id.to_string(),
            code.outcome_id.to_string(),
            code.token.to_string(),
        ];
        let found = self.ask(&ids)?.into_iter().next();
        found.context("Steam no longer has the demo of this match")
    }

    /// Where `download` puts the demo. It is the same every time.
    pub fn path(&self, m: &SteamMatch) -> PathBuf {
        let name = m.url.rsplit('/').next().unwrap_or_default();
        self.dir.join(format!("match730_{name}"))
    }

    /// `None` when Valve does not have the demo, any more or yet.
    pub fn download(&self, m: &SteamMatch) -> Result<Option<PathBuf>> {
        fs::create_dir_all(&self.dir)?;
        let path = self.path(m);
        if !download(&m.url, &path)? {
            return Ok(None);
        }
        // The import takes the time of the match from the file.
        let time = UNIX_EPOCH + Duration::from_secs(m.time);
        File::options()
            .write(true)
            .open(&path)?
            .set_modified(time)?;
        Ok(Some(path))
    }

    fn ask(&self, ids: &[String]) -> Result<Vec<SteamMatch>> {
        // Steam lets only one program talk to the coordinator. Do not even try,
        // so that a running game is never disturbed.
        ensure!(
            !is_running("cs2.exe")?,
            "close CS2 first, Steam does not answer while the game is running"
        );
        let helper = self.helper()?;
        let folder = helper.parent().context("bad helper path")?;
        // Given by name only, the helper cannot open paths with special letters.
        let answer = folder.join("matches.bin");
        if answer.exists() {
            fs::remove_file(&answer)?;
        }
        let output = hidden(&helper)
            .current_dir(folder)
            .arg("matches.bin")
            .args(ids)
            .output()
            .context("cannot start boiler-writter")?;
        match output.status.code() {
            Some(0) => {}
            Some(3) => bail!("Steam did not answer, try again in a minute"),
            Some(4) => bail!("Steam did not answer, is CS2 running on another computer?"),
            Some(5..=7) => bail!("start Steam, log in and make sure it is online"),
            Some(8) if ids.is_empty() => return Ok(Vec::new()),
            Some(8) => bail!("Steam no longer knows this match"),
            code => bail!(
                "boiler-writter failed with code {code:?}: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ),
        }
        let list = CMsgGccStrike15V2MatchList::decode(fs::read(answer)?.as_slice())
            .context("cannot read the answer from Steam")?;
        let mut matches: Vec<SteamMatch> = list
            .matches
            .iter()
            .filter_map(|m| read_match(m, list.accountid))
            .collect();
        matches.sort_by_key(|m| std::cmp::Reverse(m.time));
        Ok(matches)
    }

    /// Downloaded once and checked, because it runs as a program.
    fn helper(&self) -> Result<PathBuf> {
        let folder = self.dir.join("boiler-writter-1.7.0");
        let program = folder.join("bin").join("boiler-writter.exe");
        if program.exists() {
            return Ok(program);
        }
        fs::create_dir_all(&folder)?;
        let archive = folder.join("download.zip");
        ensure!(
            download(HELPER_URL, &archive)?,
            "boiler-writter is no longer available"
        );
        let checksum = Sha256::digest(fs::read(&archive)?);
        let checksum: String = checksum.iter().map(|b| format!("{b:02x}")).collect();
        let safe = checksum == HELPER_SHA256;
        let unpacked = safe && extract(&archive, "bin", &folder)?;
        fs::remove_file(&archive)?;
        ensure!(
            safe,
            "the downloaded boiler-writter is not the expected file"
        );
        ensure!(unpacked, "cannot unpack boiler-writter");
        Ok(program)
    }
}

/// `None` for matches without a demo.
fn read_match(m: &CDataGccStrike15V2MatchInfo, me: Option<u32>) -> Option<SteamMatch> {
    let last = m.roundstats_legacy.as_ref().or(m.roundstatsall.last())?;
    // After the last round this field holds the address of the demo.
    let url = last.map.as_deref().filter(|url| is_demo_url(url))?;
    let mut score = [0, 1].map(|team| last.team_scores.get(team).copied().unwrap_or(0));
    let players = last.reservation.as_ref()?;
    let place = players.account_ids.iter().position(|&id| Some(id) == me);
    if place.is_some_and(|place| place >= 5) {
        score.reverse();
    }
    Some(SteamMatch {
        time: u64::from(m.matchtime?),
        score,
        map: map_name(players.game_type()),
        kills_deaths: place.and_then(|i| Some([*last.kills.get(i)?, *last.deaths.get(i)?])),
        url: url.to_owned(),
    })
}

/// The lowest byte is the game mode, the bits above it stand for maps.
fn map_name(game_type: u32) -> Option<&'static str> {
    const WINGMAN: u32 = 10;
    let map = game_type >> 8;
    if game_type & 0xff == WINGMAN && map == 1 << 7 {
        return Some("de_debris");
    }
    MAPS.iter()
        .find(|&&(bit, _)| map == 1 << bit)
        .map(|&(_, name)| name)
}

/// The address comes from outside and ends up in a command and a file name.
fn is_demo_url(url: &str) -> bool {
    let Some((server, name)) = url
        .strip_prefix("http://")
        .or_else(|| url.strip_prefix("https://"))
        .and_then(|rest| rest.split_once("/730/"))
    else {
        return false;
    };
    let safe = |text: &str| {
        text.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
    };
    server.ends_with(".valve.net") && name.ends_with(".dem.bz2") && safe(server) && safe(name)
}

/// What a code like CSGO-xxxxx-xxxxx-xxxxx-xxxxx-xxxxx stands for.
#[derive(Debug, PartialEq)]
struct ShareCode {
    match_id: u64,
    outcome_id: u64,
    token: u16,
}

impl ShareCode {
    /// Also finds the code inside a whole `steam://` link.
    fn parse(text: &str) -> Option<Self> {
        const LETTERS: &[u8] = b"ABCDEFGHJKLMNOPQRSTUVWXYZabcdefhijkmnopqrstuvwxyz23456789";
        let code = &text[text.find("CSGO-")? + 5..];
        let letters: Vec<u8> = code.trim().bytes().filter(|&b| b != b'-').collect();
        if letters.len() != 25 {
            return None;
        }
        // A number in base 57, last letter first, stored in 18 bytes.
        let mut bytes = [0u8; 18];
        for letter in letters.iter().rev() {
            let mut carry = LETTERS.iter().position(|l| l == letter)?;
            for byte in bytes.iter_mut().rev() {
                carry += usize::from(*byte) * LETTERS.len();
                *byte = carry as u8;
                carry >>= 8;
            }
            if carry > 0 {
                return None;
            }
        }
        Some(Self {
            match_id: u64::from_le_bytes(bytes[..8].try_into().ok()?),
            outcome_id: u64::from_le_bytes(bytes[8..16].try_into().ok()?),
            token: u16::from_le_bytes(bytes[16..].try_into().ok()?),
        })
    }
}

pub fn is_share_code(text: &str) -> bool {
    ShareCode::parse(text).is_some()
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use awpy_proto::proto::{
        CMsgGccStrike15V2MatchmakingGc2ServerReserve as Reserve,
        CMsgGccStrike15V2MatchmakingServerRoundStats as RoundStats,
    };

    use super::*;

    #[test]
    fn reads_share_codes() {
        // The example from github.com/akiver/csgo-sharecode.
        let expected = ShareCode {
            match_id: 3230642215713767580,
            outcome_id: 3230647599455273103,
            token: 55788,
        };
        let code = "CSGO-GADqf-jjyJ8-cSP2r-smZRo-TO2xK";
        assert_eq!(ShareCode::parse(code).as_ref(), Some(&expected));
        let link = format!("steam://rungame/730/76561202255233023/+csgo_download_match%20{code}\n");
        assert_eq!(ShareCode::parse(&link), Some(expected));

        for wrong in [
            "",
            "CSGO-",
            "CSGO-GADqf-jjyJ8-cSP2r-smZRo",
            "CSGO-GADqf-jjyJ8-cSP2r-smZRo-TO2x0",
            "CSGO-99999-99999-99999-99999-99999",
            "CSGO-GADqf-jjyJ8-cSP2r-smZRo-TO2ž",
        ] {
            assert_eq!(ShareCode::parse(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn reads_matches_with_the_users_score_first() {
        let url = "http://replay441.valve.net/730/003860403370426630171_1176738261.dem.bz2";
        let info = |url: &str| CDataGccStrike15V2MatchInfo {
            matchtime: Some(1_700_000_000),
            roundstatsall: vec![
                RoundStats::default(),
                RoundStats {
                    map: Some(url.into()),
                    team_scores: vec![13, 9],
                    kills: (20..30).collect(),
                    deaths: (10..20).collect(),
                    reservation: Some(Reserve {
                        account_ids: (1..=10).collect(),
                        game_type: Some(0x2008),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let found = |me| read_match(&info(url), Some(me)).unwrap();
        assert_eq!((found(5).score, found(6).score), ([13, 9], [9, 13]));
        assert_eq!(found(6).kills_deaths, Some([25, 15]));
        assert_eq!(found(6).map, Some("de_nuke"));
        assert_eq!(map_name(0x2000000a), Some("de_cbble"));
        assert_eq!(map_name(0x8008), Some("de_mirage"));
        assert_eq!(map_name(0x800a), Some("de_debris"));
        assert_eq!(map_name(0x8000000a), None);

        let steam = Steam::new("steam".into());
        let found = read_match(&info(url), None).unwrap();
        let name = "match730_003860403370426630171_1176738261.dem.bz2";
        assert_eq!(steam.path(&found), Path::new("steam").join(name));

        for wrong in [
            "",
            "http://example.com/730/1_2.dem.bz2",
            "http://example.com/.valve.net/730/1_2.dem.bz2",
            "http://replay1.valve.net/730/../../x.dem.bz2",
            "file:///730/1_2.dem.bz2",
        ] {
            assert_eq!(read_match(&info(wrong), None), None, "{wrong}");
        }
    }
}
