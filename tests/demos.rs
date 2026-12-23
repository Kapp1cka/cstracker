//! Runs against real demos in tests/demos (not in git). Expected numbers come
//! from the CS2 and FACEIT scoreboards.

use std::{
    fs,
    path::{Path, PathBuf},
};

use cstracker::{
    analysis::analyze,
    live::{Live, LiveMatch, LiveRound},
    maps::Radar,
    model::{Match, PlayerStats, Ratio, SideAim},
    replay::Replay,
    store::Store,
};

const PREMIER: &str = "match730_003860403370426630171_1176738261_441.dem";
const FACEIT: &str = "1-49c3a195-a1ef-4e45-8f9b-b07e11f2b6a2-1-1.dem.zst";

/// Shared with the app, so geometry is downloaded only once.
fn maps() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("data/maps")
}

fn demo(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/demos")
        .join(name)
}

fn new_store(name: &str) -> (Store, PathBuf) {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&dir);
    let store = Store::open(&dir).unwrap();
    fs::create_dir_all(dir.join("maps")).unwrap();
    // Without the shared archives the store just downloads its own.
    for archive in ["geometry.zip", "navs.zip", "callouts.json"] {
        let _ = fs::hard_link(maps().join(archive), dir.join("maps").join(archive));
    }
    (store, dir)
}

fn score(m: &Match) -> [u32; 2] {
    m.teams.each_ref().map(|t| t.score)
}

/// The list of kills must add up to the numbers from the scoreboard.
fn check_kills(m: &Match) {
    for p in m.teams.iter().flat_map(|t| &t.players) {
        let by_enemy = m.kills.iter().filter(|k| k.by_enemy());
        let kills = by_enemy.filter(|k| k.killer == Some(p.steam_id)).count();
        let deaths = m.kills.iter().filter(|k| k.victim == p.steam_id).count();
        assert_eq!(
            (kills, deaths),
            (p.kills as usize, p.deaths as usize),
            "{}",
            p.name
        );
        assert_eq!(p.utility.died_with_utility.all as usize, deaths);

        let smokes = m.smokes.iter().filter(|s| s.thrower == p.steam_id).count();
        assert!(smokes <= p.utility.smokes as usize, "{}", p.name);
    }
    for r in &m.rounds {
        let openings = m.kills.iter().filter(|k| k.round == r.num && k.opening);
        assert!(openings.count() <= 1);
    }
}

/// Compare with awpy 3.7.0 in Python, with plant support left to the planter.
/// `expected` goes from the best player to the worst.
fn check_impact(m: &Match, expected: [f32; 10]) {
    let sum = |p: &PlayerStats| -> f32 {
        let shares = m.impacts.iter().filter(|i| i.player == p.steam_id);
        shares.map(|i| i.points).sum()
    };
    let mut ours: Vec<f32> = m.players().map(sum).collect();
    ours.sort_by(|a, b| b.total_cmp(a));
    assert_eq!(ours.len(), expected.len());
    for (ours, points) in ours.iter().zip(expected) {
        assert!((ours - points).abs() < 0.02, "{ours} vs {points}");
    }
}

#[test]
fn mirage_matchmaking_surrender() {
    let m = analyze(&demo("mirage_mm_surrender.dem"), &maps()).unwrap();

    assert_eq!(m.map, "de_mirage");
    assert_eq!(m.tick_rate.round(), 64.0);
    assert_eq!(m.rounds.len(), 10);
    assert_eq!(score(&m), [8, 2]);
    assert_eq!(m.teams.each_ref().map(|t| t.players.len()), [5, 5]);

    let players = m.teams.iter().flat_map(|t| &t.players);
    let (kills, deaths) = players.fold((0, 0), |(k, d), p| (k + p.kills, d + p.deaths));
    assert_eq!((kills, deaths), (64, 64));
    check_kills(&m);
}

#[test]
fn nuke_premier_matches_scoreboard() {
    let m = analyze(&demo(PREMIER), &maps()).unwrap();

    assert_eq!((m.map.as_str(), score(&m)), ("de_nuke", [9, 13]));
    let kda = m.teams.each_ref().map(|t| {
        let row = |p: &PlayerStats| (p.kills, p.assists, p.deaths);
        let mut rows: Vec<_> = t.players.iter().map(row).collect();
        rows.sort_by_key(|r| (-r.0, r.2));
        rows
    });
    // Kills, assists and deaths.
    let expected = [
        [
            (19, 5, 18),
            (16, 2, 17),
            (15, 5, 17),
            (15, 5, 19),
            (11, 2, 20),
        ],
        [
            (27, 1, 11),
            (22, 2, 15),
            (17, 5, 16),
            (14, 4, 18),
            // The scoreboard says 8 and 19. We add a flash assist it missed and
            // skip a death during freeze time, which no enemy caused.
            (7, 9, 18),
        ],
    ];
    assert_eq!(kda, expected.map(Vec::from));
    check_kills(&m);

    check_impact(
        &m,
        [
            361.34, 106.62, 30.14, 9.75, -8.78, -39.78, -44.54, -103.01, -128.10, -183.65,
        ],
    );

    let add = |a: Ratio, b: Ratio| (a.good + b.good, a.all + b.all);
    for p in m.teams.iter().flat_map(|t| &t.players) {
        let aim = p.aim.as_ref().unwrap();
        for of in [
            |a: &SideAim| a.accuracy,
            |a: &SideAim| a.head_accuracy,
            |a: &SideAim| a.counter_strafe,
            |a: &SideAim| a.spray_accuracy,
        ] {
            let total = of(&aim.total);
            assert_eq!(add(of(&aim.t), of(&aim.ct)), (total.good, total.all));
        }
        assert!((300.0..700.0).contains(&aim.total.ttd_ms.unwrap()), "{p:?}");
    }
    // One player can be far off with a few big flicks, but not all ten.
    let turned = m.duels.iter().map(|d| d.crosshair_deg);
    let average = turned.sum::<f32>() / m.duels.len() as f32;
    assert!((5.0..12.0).contains(&average), "{average}");
    assert!(m.duels.iter().all(|d| d.spotted_tick <= d.first_hit_tick));
}

#[test]
fn anubis_faceit_import_cache_and_delete() {
    let archive = demo(FACEIT);
    let (store, dir) = new_store("faceit");
    let saved = store.import(&archive).unwrap();
    let m = &saved.result;

    assert_eq!((m.map.as_str(), score(m)), ("de_anubis", [13, 7]));
    check_kills(m);
    let mut players: Vec<_> = m.players().collect();
    players.sort_by_key(|p| (-p.kills, p.deaths));
    // Kills, deaths, assists and ADR.
    let expected = [
        (20, 12, 2, 94.3),
        (19, 14, 2, 71.2),
        (18, 13, 2, 85.3),
        (17, 17, 2, 82.9),
        (15, 12, 4, 78.8),
        (15, 14, 3, 71.6),
        (14, 17, 12, 104.4),
        (13, 13, 1, 60.4),
        (9, 18, 7, 73.8),
        (7, 18, 8, 70.2),
    ];
    assert_eq!(players.len(), expected.len());
    for (p, (kills, deaths, assists, adr)) in players.into_iter().zip(expected) {
        let faceit_assists = p.assists - p.flash_assists;
        assert_eq!(
            (p.kills, p.deaths, faceit_assists),
            (kills, deaths, assists)
        );
        assert!((p.adr - adr).abs() < 0.11, "ADR {} vs {adr}", p.adr);
    }

    let json = dir.join("matches").join(format!("{}.json", saved.id));
    let edit = |from: &str, to: &str| {
        let text = fs::read_to_string(&json).unwrap();
        assert!(text.contains(from));
        fs::write(&json, text.replace(from, to)).unwrap();
    };
    let listed = || store.list().unwrap().next().unwrap().1.unwrap();

    // A current result is reused, an outdated one is computed again.
    edit("de_anubis", "from_cache");
    assert_eq!(listed().result.map, "from_cache");
    edit("awpy-", "old-");
    assert_eq!(listed().result, saved.result);

    // The unpacked demo is recognized as the same match.
    assert_eq!(store.import(&saved.demo).unwrap().id, saved.id);
    assert_eq!(store.list().unwrap().count(), 1);

    assert!(store.delete("../../Cargo").is_err());
    store.delete(&saved.id).unwrap();
    assert!(!saved.demo.exists() && !json.exists() && archive.exists());
}

/// Players must die in the replay when and where the list of kills says.
#[test]
fn replay_agrees_with_the_kills() {
    let path = demo("mirage_mm_surrender.dem");
    let m = analyze(&path, &maps()).unwrap();
    let replay = Replay::load(&path, &m.spans(), m.tick_rate).unwrap();
    let radar = Radar::load(&maps(), &m.map).unwrap().unwrap();
    assert_eq!(replay.rounds.len(), m.rounds.len());
    assert!(!replay.flights.is_empty() && !replay.smokes.is_empty());

    for r in &m.rounds {
        // Somebody left before the last round, which is why the team gave up.
        let players = if r.num == 10 { 9 } else { 10 };
        let alive = replay.at(r.start_tick as f32).len();
        assert_eq!(alive, players, "round {}", r.num);
    }
    for k in &m.kills {
        let alive = |tick: i32| {
            replay
                .at(tick as f32)
                .into_iter()
                .find(|(id, _)| *id == k.victim)
        };
        assert!(alive(k.tick + 8).is_none(), "{k:?}");
        let (_, frame) = alive(k.tick - 8).unwrap();
        let died = k.victim_pos.unwrap();
        let far = (frame.pos[0] - died[0]).hypot(frame.pos[1] - died[1]);
        assert!(far < 60.0, "{far} units away: {k:?}");
        assert!(k.place.is_some());

        let (level, [x, y]) = radar.locate(died);
        let pixel = radar.levels[level].get_pixel(x as u32, y as u32);
        assert!(pixel[3] > 0, "died outside of the map: {k:?}");
    }
}

#[test]
fn deleting_a_raw_demo_keeps_the_file() {
    let path = demo("mirage_mm_surrender.dem");
    let (store, _) = new_store("raw");
    let saved = store.import(&path).unwrap();
    assert_eq!(saved.demo, path);
    store.delete(&saved.id).unwrap();
    assert!(path.exists());
    assert_eq!(store.list().unwrap().count(), 0);
}

#[test]
fn bad_archive_leaves_nothing_behind() {
    let (store, dir) = new_store("bad");
    let bad = dir.join("cut.dem.zst");
    fs::write(&bad, &fs::read(demo(FACEIT)).unwrap()[..5_000_000]).unwrap();
    assert!(store.import(&bad).is_err());
    assert_eq!(fs::read_dir(dir.join("extracted")).unwrap().count(), 0);
    assert_eq!(store.list().unwrap().count(), 0);
}

#[test]
fn live_clips_are_named_and_sorted_out() {
    const ME: u64 = 76561199050039174;
    let (store, dir) = new_store("live");
    let saved = store.import(&demo(PREMIER)).unwrap();
    let m = &saved.result;
    let team = m.team_of(ME).unwrap();
    let mine = |num: i32| {
        m.highlights
            .iter()
            .any(|h| h.player == ME && h.round == num)
    };
    let rounds: Vec<LiveRound> = m
        .rounds
        .iter()
        .map(|r| {
            let clip = dir.join(format!("Replay {}.mkv", r.num));
            fs::write(&clip, "video").unwrap();
            let kills = |k: &&cstracker::model::Kill| {
                k.round == r.num && k.killer == Some(ME) && k.by_enemy()
            };
            LiveRound {
                num: r.num,
                kills: m.kills.iter().filter(kills).count() as u32,
                won: r.winner == team,
                clip: Some(clip),
                tag: None,
            }
        })
        .collect();
    let real = LiveMatch {
        map: m.map.clone(),
        player: ME,
        started: 0,
        rounds,
        id: None,
    };
    // Another match on the same map keeps its clips.
    let mut other = real.clone();
    for round in &mut other.rounds {
        round.kills += 1;
    }
    let file = serde_json::to_vec(&[&real, &other]).unwrap();
    fs::write(dir.join("live.json"), file).unwrap();

    let live = Live::open(&dir).unwrap();
    live.set_clean(true);
    assert!(live.tag(&saved).unwrap());
    let after = Live::open(&dir).unwrap().matches();
    assert_eq!(after[1], other);
    assert_eq!(after[0].id.as_ref(), Some(&saved.id));
    for (before, round) in real.rounds.iter().zip(&after[0].rounds) {
        assert_eq!(round.clip.is_some(), mine(round.num), "round {}", round.num);
        assert!(!before.clip.as_ref().unwrap().exists());
        if let Some(clip) = &round.clip {
            let name = clip.file_name().unwrap().to_str().unwrap();
            assert!(clip.exists() && name.starts_with(&format!("Nuke r{} ", round.num)));
            assert!(name.ends_with(".mkv") && name.contains(round.tag.as_ref().unwrap()));
        }
    }
    assert!(after[0].rounds.iter().any(|r| r.clip.is_some()));
    // A match gets its clips only once.
    assert!(!live.tag(&saved).unwrap());
}
