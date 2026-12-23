//! How likely CT are to win the round at a given moment.
//!
//! The model is catboost-round-win v3.0.0 by Peter Xenopoulos (MIT license,
//! github.com/pnxenopoulos/cs2-win-prob), exported to JSON. The inputs repeat
//! what awpy 3.7.0 computes in Python and must match the training data exactly.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    sync::LazyLock,
};

use anyhow::Result;
use awpy::{BombEvent, Context, Nav, NavArea, Parser, PathWeight, PlayerState};
use serde::Deserialize;

use crate::{
    aim::{Live, round_at},
    model::Side,
};

const RIFLES: [&str; 7] = [
    "ak47",
    "aug",
    "famas",
    "galilar",
    "m4a1",
    "m4a1_silencer",
    "sg556",
];
const SMGS: [&str; 7] = ["bizon", "mac10", "mp5sd", "mp7", "mp9", "p90", "ump45"];
/// What the model expects for unknown numbers.
const MISSING: f64 = -1.0;

#[derive(Deserialize)]
struct Model {
    inputs: Vec<String>,
    scale: f64,
    bias: f64,
    /// Used when nobody can stop a defuse that has enough time.
    uncontested_defuse: f64,
    trees: Vec<Tree>,
}

#[derive(Deserialize)]
struct Tree {
    /// Input index and the border it must exceed, lowest bit of the leaf first.
    splits: Vec<(usize, f32)>,
    leaves: Vec<f64>,
}

static MODEL: LazyLock<Model> = LazyLock::new(|| {
    serde_json::from_str(include_str!("win_chance/model.json")).expect("the bundled model is valid")
});

impl Model {
    fn predict(&self, inputs: &[f32]) -> f64 {
        let leaf = |tree: &Tree| {
            let bits = tree.splits.iter().enumerate();
            tree.leaves[bits.fold(0, |leaf, (bit, &(input, border))| {
                leaf | usize::from(inputs[input] > border) << bit
            })]
        };
        let sum: f64 = self.trees.iter().map(leaf).sum();
        1.0 / (1.0 + (-(sum * self.scale + self.bias)).exp())
    }
}

/// Whether the model learned from matches on this map.
pub fn knows_map(map: &str) -> bool {
    let name = format!("map={map}");
    MODEL.inputs.contains(&name)
}

pub type Point = [f64; 3];

/// Timers of a ticking bomb, in seconds.
#[derive(Clone, Copy, PartialEq)]
struct Clock {
    fuse: f32,
    defuse_length: Option<f32>,
    /// Time left on the bomb when the running defuse finishes.
    defuse_margin: Option<f32>,
}

pub struct WinChance<'a> {
    map: &'a str,
    tick_rate: f64,
    live: &'a [Live],
    plants: Vec<&'a BombEvent>,
    /// Every change of the timers.
    clocks: Vec<(i32, Option<Clock>)>,
    routes: Routes<'a>,
    /// Everyone at the ticks that were asked for.
    players: HashMap<i32, Vec<PlayerState>>,
}

impl<'a> WinChance<'a> {
    /// Reads the players at `ticks` and whatever `ct_at` needs for them.
    pub fn load(
        parser: &Parser,
        map: &'a str,
        nav: Option<&'a Nav>,
        live: &'a [Live],
        bomb: &'a [BombEvent],
        ticks: &HashSet<i32>,
    ) -> Result<Self> {
        let mut clocks: Vec<(i32, Option<Clock>)> = Vec::new();
        parser.run_to_end_filtered(&HashSet::from(["CPlantedC4"]), |ctx| {
            let now = clock(ctx);
            if clocks.last().is_none_or(|&(_, last)| last != now) {
                clocks.push((ctx.tick(), now));
            }
        })?;
        let mut chance = Self {
            map,
            tick_rate: f64::from(parser.tickrate()),
            live,
            plants: bomb.iter().filter(|b| b.event == "finish_plant").collect(),
            clocks,
            routes: Routes::new(nav),
            players: HashMap::new(),
        };
        let mut wanted = ticks.clone();
        for &tick in ticks {
            if let Some(plant) = chance.plant_before(tick) {
                let (now, before) = chance.movement_ticks(tick, plant.tick);
                wanted.insert(now);
                wanted.extend(before);
            }
        }
        if let (Some(&first), Some(&last)) = (wanted.iter().min(), wanted.iter().max()) {
            for p in parser.snapshots_query(None, &wanted, first, last)? {
                chance.players.entry(p.tick).or_default().push(p);
            }
        }
        Ok(chance)
    }

    pub fn players(&self, tick: i32, side: Side) -> impl Iterator<Item = &PlayerState> {
        let players = self.players.get(&tick).into_iter().flatten();
        players.filter(move |p| p.side.and_then(Side::parse) == Some(side))
    }

    /// From 0 to 1. Missing outside of rounds and without player positions.
    pub fn ct_at(&self, tick: i32) -> Option<f64> {
        let round = round_at(self.live, tick)?;
        self.players.get(&tick)?;
        let plant = self.plant_before(tick);
        let elapsed = f64::from(tick - plant.map_or(round.start, |p| p.tick)) / self.tick_rate;
        let bomb = plant.and_then(|p| point(p.x, p.y, p.z));

        let mut inputs = Inputs(Vec::with_capacity(MODEL.inputs.len()));
        while let Some(map) = MODEL.inputs[inputs.0.len()].strip_prefix("map=") {
            inputs.0.push(f32::from(map == self.map));
        }
        inputs.flag("phase=bomb_not_planted", plant.is_none());
        inputs.flag("phase=bomb_planted", plant.is_some());
        inputs.put("time_since_phase_start", elapsed);

        let team = |side| self.players(tick, side);
        let alive = |side| team(side).filter(|p| p.health > 0);
        for (name, side) in [("t", Side::T), ("ct", Side::Ct)] {
            let count = |test: &dyn Fn(&PlayerState) -> bool| {
                alive(side).filter(|p| test(p)).count() as f64
            };
            let sum = |of: fn(&PlayerState) -> i32| f64::from(alive(side).map(of).sum::<i32>());
            let mut put = |what: &str, value| inputs.put(&format!("{name}_{what}"), value);
            put("dead", (team(side).count() - alive(side).count()) as f64);
            for (from, to) in [(0, 24), (25, 49), (50, 74), (75, 100)] {
                let range = from..=to;
                put(
                    &format!("health_{from}_{to}"),
                    count(&|p| range.contains(&p.health)),
                );
                put(
                    &format!("armor_{from}_{to}"),
                    count(&|p| range.contains(&p.armor)),
                );
            }
            put("helmets", count(&|p| p.has_helmet));
            put("fire_grenades", sum(|p| p.fire_grenades));
            put("smoke_grenades", sum(|p| p.smoke_grenades));
            put("he_grenades", sum(|p| p.he_grenades));
            put("equipment_value", sum(|p| p.equipment_value));
            let holds = |p: &PlayerState, list: &[&str]| {
                p.primary_weapon
                    .is_some_and(|weapon| list.contains(&weapon))
            };
            put("rifles", count(&|p| holds(p, &RIFLES)));
            put("smgs", count(&|p| holds(p, &SMGS)));
            put("awps", count(&|p| holds(p, &["awp"])));
        }
        let kits = alive(Side::Ct).filter(|p| p.has_defuser).count();
        inputs.put("ct_defuse_kits", kits as f64);

        let hp = |side| f64::from(alive(side).map(|p| p.health).sum::<i32>());
        inputs.put("t_live_hp", hp(Side::T));
        inputs.put("ct_live_hp", hp(Side::Ct));
        let flashbangs = |side| f64::from(alive(side).map(|p| p.flashbangs).sum::<i32>());
        inputs.put("t_flashbangs", flashbangs(Side::T));
        inputs.put("ct_flashbangs", flashbangs(Side::Ct));
        let site = plant.and_then(|p| p.bombsite.as_deref());
        inputs.flag("bombsite=A", site == Some("A"));
        inputs.flag("bombsite=B", site == Some("B"));
        let defusing = plant.is_some() && alive(Side::Ct).any(|p| p.is_defusing);
        inputs.flag("defuse_in_progress", defusing);
        let nearest = |side| {
            let distances = alive(side).filter_map(|p| Some(distance(position(p)?, bomb?)));
            distances.reduce(f64::min)
        };
        inputs.maybe("ct_distance_to_bomb", nearest(Side::Ct));
        inputs.maybe("t_distance_to_bomb", nearest(Side::T));

        let clock = plant.and_then(|_| {
            let next = self.clocks.partition_point(|&(t, _)| t <= tick);
            self.clocks[..next].last()?.1
        });
        let left = clock.map(|c| f64::from(c.fuse) - elapsed);
        let margin = clock.and_then(|c| c.defuse_margin).map(f64::from);
        let length = clock.and_then(|c| c.defuse_length).map(f64::from);
        let run = plant
            .zip(bomb)
            .map(|(plant, bomb)| self.run_to_bomb(tick, plant.tick, bomb))
            .unwrap_or_default();
        inputs.maybe("bomb_seconds_left", left);
        inputs.maybe("defuse_seconds_left", left.zip(margin).map(|(l, m)| l - m));
        inputs.maybe("active_defuse_margin", margin);
        inputs.maybe("active_defuse_duration", length);
        inputs.maybe("nearest_ct_closing_speed", run.nearest_speed);
        inputs.maybe("fastest_defuser_closing_speed", run.fastest_speed);
        inputs.maybe(
            "new_defuse_margin",
            left.zip(run.eta).map(|(l, eta)| l - eta),
        );
        inputs.maybe(
            "defuse_eta_uses_nav",
            run.uses_nav.map(|nav| f64::from(u8::from(nav))),
        );
        debug_assert_eq!(inputs.0.len(), MODEL.inputs.len());

        let positive = |v: Option<f64>| v.is_some_and(|v| v > 0.0);
        let uncontested = defusing
            && team(Side::T).count() >= 5
            && alive(Side::T).next().is_none()
            && [length, margin, left].into_iter().all(positive);
        Some(if uncontested {
            MODEL.uncontested_defuse
        } else {
            MODEL.predict(&inputs.0)
        })
    }

    /// The bomb that is down at `tick`.
    fn plant_before(&self, tick: i32) -> Option<&'a BombEvent> {
        let start = round_at(self.live, tick)?.start;
        let plant = self.plants.iter().find(|p| p.tick >= start)?;
        (plant.tick <= tick).then_some(plant)
    }

    /// The model saw movement every half second after the plant, compared with
    /// two seconds earlier.
    fn movement_ticks(&self, tick: i32, planted: i32) -> (i32, Option<i32>) {
        let step = self.half_second();
        let now = tick - (tick - planted) % step;
        (now, Some(now - 4 * step).filter(|&t| t >= planted))
    }

    fn half_second(&self) -> i32 {
        ((self.tick_rate / 2.0 + 0.5) as i32).max(1)
    }

    fn run_to_bomb(&self, tick: i32, planted: i32, bomb: Point) -> Run {
        let (now, before) = self.movement_ticks(tick, planted);
        let alive = |tick| {
            let players = self.players(tick, Side::Ct).filter(|p| p.health > 0);
            players.filter_map(|p| Some((p, position(p)?)))
        };
        let earlier: HashMap<u64, f64> = before
            .into_iter()
            .flat_map(alive)
            .filter_map(|(p, pos)| Some((p.steamid.filter(|&id| id != 0)?, distance(pos, bomb))))
            .collect();
        let secs = f64::from(4 * self.half_second()) / self.tick_rate;

        let mut run = Run::default();
        let mut nearest = f64::INFINITY;
        for (p, pos) in alive(now) {
            let direct = distance(pos, bomb);
            let speed = p
                .steamid
                .and_then(|id| Some((earlier.get(&id)? - direct) / secs));
            if direct < nearest {
                nearest = direct;
                run.nearest_speed = speed;
            }
            let route = self.routes.length(pos, bomb);
            // Running speed is 250 units per second, defusing works from 64 units.
            let eta = (route.unwrap_or(direct) - 64.0).max(0.0) / 250.0
                + if p.has_defuser { 5.0 } else { 10.0 };
            if run.eta.is_none_or(|best| eta < best) {
                run.eta = Some(eta);
                run.fastest_speed = speed;
                run.uses_nav = Some(route.is_some());
            }
        }
        run
    }
}

/// CT players on their way to the bomb.
#[derive(Default)]
struct Run {
    nearest_speed: Option<f64>,
    /// Seconds until the fastest player could finish a defuse.
    eta: Option<f64>,
    fastest_speed: Option<f64>,
    uses_nav: Option<bool>,
}

struct Inputs(Vec<f32>);

impl Inputs {
    fn put(&mut self, name: &str, value: f64) {
        debug_assert_eq!(MODEL.inputs[self.0.len()], name);
        self.0.push(value as f32);
    }

    fn flag(&mut self, name: &str, value: bool) {
        self.put(name, f64::from(u8::from(value)));
    }

    fn maybe(&mut self, name: &str, value: Option<f64>) {
        self.put(name, value.unwrap_or(MISSING));
    }
}

/// Walking distances on a map.
pub struct Routes<'a> {
    nav: Option<&'a Nav>,
    /// Between the centers of two areas.
    between: RefCell<HashMap<(u32, u32), Option<f64>>>,
}

impl<'a> Routes<'a> {
    pub fn new(nav: Option<&'a Nav>) -> Self {
        Self {
            nav,
            between: RefCell::default(),
        }
    }

    /// `None` when somebody stands off the known ground or no way leads there.
    pub fn length(&self, from: Point, to: Point) -> Option<f64> {
        self.through(from, self.area(from)?, to, self.area(to)?)
    }

    /// Like `length`, but from the closest ground when somebody is off it.
    /// Infinite when no way leads there, `None` without a known map.
    pub fn walk(&self, from: Point, to: Point) -> Option<f64> {
        let nav = self.nav?;
        let closest = |p: Point| {
            let away = |a: &NavArea| {
                let points = a.corners.iter().copied().chain([a.centroid()]);
                let distances = points.map(|c| distance(p, c.map(f64::from)));
                distances.fold(f64::INFINITY, f64::min)
            };
            let area = nav.areas.iter().map(|a| (away(a), a.area_id));
            area.min_by(|a, b| a.0.total_cmp(&b.0)).map(|(_, id)| id)
        };
        let area = |p: Point| self.area(p).or_else(|| closest(p));
        let way = self.through(from, area(from)?, to, area(to)?);
        Some(way.unwrap_or(f64::INFINITY))
    }

    /// The ground under somebody's feet.
    fn area(&self, p: Point) -> Option<u32> {
        let nav = self.nav?;
        let id = nav.find_area(p.map(|v| v as f32))?;
        let height = f64::from(nav.area(id)?.centroid()[2]);
        ((p[2] - height).abs() <= 64.0).then_some(id)
    }

    fn through(&self, from: Point, start: u32, to: Point, end: u32) -> Option<f64> {
        let nav = self.nav?;
        let center = |id| Some(nav.area(id)?.centroid().map(f64::from));
        if start == end {
            return Some(distance(from, to));
        }
        let mut between = self.between.borrow_mut();
        let middle = *between.entry((start, end)).or_insert_with(|| {
            let path = nav.find_path(start, end, PathWeight::Distance);
            let centers: Vec<Point> = path.into_iter().filter_map(center).collect();
            let steps = centers.windows(2).map(|w| distance(w[0], w[1])).sum();
            (!centers.is_empty()).then_some(steps)
        });
        Some(distance(from, center(start)?) + middle? + distance(center(end)?, to))
    }
}

fn point(x: Option<f32>, y: Option<f32>, z: Option<f32>) -> Option<Point> {
    let point = [x?, y?, z?];
    let finite = point.iter().all(|v| v.is_finite());
    finite.then(|| point.map(f64::from))
}

pub fn position(p: &PlayerState) -> Option<Point> {
    point(p.x, p.y, p.z)
}

fn distance(a: Point, b: Point) -> f64 {
    let square = |i: usize| (a[i] - b[i]).powi(2);
    (square(0) + square(1) + square(2)).sqrt()
}

fn clock(ctx: &Context) -> Option<Clock> {
    let serializer = ctx.serializers().get("CPlantedC4")?;
    let key = |name| serializer.resolve_field_key(name);
    let entities = ctx.entities();
    let (_, bomb) = entities.iter().find(|(_, e)| {
        e.active && e.class_name.as_ref() == "CPlantedC4" && e.get_bool(key("m_bBombTicking"))
    })?;
    let seconds = |name| {
        let field = key(name);
        bomb.field_value(field)?;
        Some(bomb.get_f32(field)).filter(|v| v.is_finite() && *v > 0.0)
    };
    let mut clock = Clock {
        fuse: seconds("m_flTimerLength")?,
        defuse_length: None,
        defuse_margin: None,
    };
    if bomb.get_bool(key("m_bBeingDefused")) {
        clock.defuse_length = seconds("m_flDefuseLength");
        clock.defuse_margin = seconds("m_flC4Blow")
            .zip(seconds("m_flDefuseCountDown"))
            .map(|(blow, done)| blow - done);
    }
    Some(clock)
}
