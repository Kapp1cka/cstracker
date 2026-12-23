use std::collections::HashMap;

use awpy::{Parser, PlayerState, Smoke, VisibilityMesh};

use crate::model::Side;

type Vec3 = [f32; 3];

/// Tangents of half the 16:9 field of view, 106 by 74 degrees.
const TAN_HALF_WIDTH: f32 = 1.333;
const TAN_HALF_HEIGHT: f32 = 0.75;
// Smoke size and timing were fitted to kills the game marks as through smoke.
const SMOKE_RADIUS: f32 = 144.0;
const SMOKE_BLOOM_TICKS: i32 = 32;
const SMOKE_FADE_TICKS: i32 = 64;

#[derive(Debug, Clone, Copy, Default)]
pub struct State {
    pub pos: Vec3,
    pub pitch: f32,
    pub yaw: f32,
    pub crouched: bool,
    /// `None` when dead or not in the game.
    pub side: Option<Side>,
}

/// Where everyone was on every tick, and what blocks their view.
pub struct World {
    first_tick: i32,
    players: HashMap<u64, Vec<State>>,
    smokes: Vec<Smoke>,
    mesh: VisibilityMesh,
}

#[derive(Default)]
struct Rows(Vec<(i32, u64, State)>);

impl Extend<PlayerState> for Rows {
    fn extend<I: IntoIterator<Item = PlayerState>>(&mut self, states: I) {
        self.0.extend(states.into_iter().filter_map(|p| {
            let state = State {
                pos: [p.x?, p.y?, p.z?],
                pitch: p.pitch,
                yaw: p.yaw,
                crouched: p.is_crouched,
                side: p.side.filter(|_| p.health > 0).and_then(Side::parse),
            };
            Some((p.tick, p.steamid.filter(|&id| id != 0)?, state))
        }));
    }
}

impl World {
    pub fn load(
        parser: &Parser,
        mesh: VisibilityMesh,
        smokes: Vec<Smoke>,
        first_tick: i32,
        last_tick: i32,
    ) -> awpy::Result<Self> {
        let len = usize::try_from(last_tick - first_tick + 1).unwrap_or(0);
        let mut players: HashMap<u64, Vec<State>> = HashMap::new();
        let none = Default::default();
        for rows in parser.snapshots_query_chunks::<Rows>(None, &none, first_tick, last_tick)? {
            for (tick, id, state) in rows.0 {
                let track = players
                    .entry(id)
                    .or_insert_with(|| vec![State::default(); len]);
                track[(tick - first_tick) as usize] = state;
            }
        }
        Ok(Self {
            first_tick,
            players,
            smokes,
            mesh,
        })
    }

    #[cfg(test)]
    pub fn open_field(players: HashMap<u64, Vec<State>>) -> Self {
        let mesh = awpy::Mesh {
            vertices: vec![[9e4; 3], [9e4, 9e4, 9.1e4], [9e4, 9.1e4, 9e4]],
            triangles: vec![[0, 1, 2]],
        };
        Self {
            first_tick: 0,
            players,
            smokes: Vec::new(),
            mesh: VisibilityMesh::build(mesh),
        }
    }

    /// State of a living player.
    pub fn at(&self, id: u64, tick: i32) -> Option<&State> {
        let index = usize::try_from(tick - self.first_tick).ok()?;
        self.players
            .get(&id)?
            .get(index)
            .filter(|s| s.side.is_some())
    }

    /// Distance travelled since the previous tick, without height.
    pub fn step(&self, id: u64, tick: i32) -> Option<f32> {
        let (now, before) = (self.at(id, tick)?, self.at(id, tick - 1)?);
        Some((now.pos[0] - before.pos[0]).hypot(now.pos[1] - before.pos[1]))
    }

    pub fn sees_any_enemy(&self, id: u64, tick: i32) -> bool {
        self.players
            .keys()
            .any(|&enemy| self.sees_enemy(id, enemy, tick))
    }

    pub fn sees_enemy(&self, id: u64, enemy: u64, tick: i32) -> bool {
        let (Some(viewer), Some(target)) = (self.at(id, tick), self.at(enemy, tick)) else {
            return false;
        };
        viewer.side != target.side && self.sees(viewer, target, tick)
    }

    fn sees(&self, viewer: &State, target: &State, tick: i32) -> bool {
        let eye = viewer.eye();
        body_points(eye, target).into_iter().any(|point| {
            in_view(viewer, sub(point, eye))
                && self.mesh.is_visible(eye, point)
                && !self.smoke_between(eye, point, tick)
        })
    }

    // shortcut: a smoke is a plain ball, improve when holes from grenades or
    // corners filled by smoke visibly skew the numbers
    fn smoke_between(&self, a: Vec3, b: Vec3, tick: i32) -> bool {
        self.smokes
            .iter()
            .filter(|s| {
                (s.start_tick + SMOKE_BLOOM_TICKS..s.end_tick - SMOKE_FADE_TICKS).contains(&tick)
            })
            .any(|s| crosses_ball(a, b, [s.x, s.y, s.z + SMOKE_RADIUS / 2.0]))
    }
}

impl State {
    fn eye(&self) -> Vec3 {
        let [x, y, z] = self.pos;
        [x, y, z + if self.crouched { 46.0 } else { 64.0 }]
    }

    fn forward(&self) -> Vec3 {
        let (sp, cp) = self.pitch.to_radians().sin_cos();
        let (sy, cy) = self.yaw.to_radians().sin_cos();
        [cp * cy, cp * sy, -sp]
    }

    /// Angle in degrees between two view directions.
    pub fn turn_to(&self, other: &State) -> f32 {
        let (a, b) = (self.forward(), other.forward());
        // Precise for tiny angles too, unlike acos of the dot product.
        let half = norm(sub(a, b)) / 2.0;
        (2.0 * half.min(1.0).asin()).to_degrees()
    }
}

/// Head, chest, feet and both shoulders as seen from `eye`.
fn body_points(eye: Vec3, target: &State) -> [Vec3; 5] {
    let [x, y, z] = target.pos;
    let (head, chest) = if target.crouched {
        (44.0, 28.0)
    } else {
        (62.0, 44.0)
    };
    let (dx, dy) = (x - eye[0], y - eye[1]);
    let scale = 13.0 / dx.hypot(dy).max(1.0);
    let (sx, sy) = (-dy * scale, dx * scale);
    [
        [x, y, z + head],
        [x, y, z + chest],
        [x, y, z + 6.0],
        [x + sx, y + sy, z + chest],
        [x - sx, y - sy, z + chest],
    ]
}

fn in_view(viewer: &State, to: Vec3) -> bool {
    let (sp, cp) = viewer.pitch.to_radians().sin_cos();
    let (sy, cy) = viewer.yaw.to_radians().sin_cos();
    let depth = dot(to, viewer.forward());
    depth > 0.0
        && dot(to, [sy, -cy, 0.0]).abs() <= depth * TAN_HALF_WIDTH
        && dot(to, [cy * sp, sy * sp, cp]).abs() <= depth * TAN_HALF_HEIGHT
}

fn crosses_ball(a: Vec3, b: Vec3, center: Vec3) -> bool {
    let (line, to_center) = (sub(b, a), sub(center, a));
    let along = (dot(to_center, line) / dot(line, line).max(1e-6)).clamp(0.0, 1.0);
    norm(sub(to_center, line.map(|v| v * along))) < SMOKE_RADIUS
}

fn sub(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: Vec3, b: Vec3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn norm(a: Vec3) -> f32 {
    dot(a, a).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn looking(pitch: f32, yaw: f32) -> State {
        State {
            pitch,
            yaw,
            ..Default::default()
        }
    }

    /// The game marks kills through smoke and walls itself, so it can check us.
    #[test]
    fn visibility_agrees_with_the_kill_feed() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
        // [not seen, seen]
        let (mut clear, mut smoked) = ([0; 2], [0; 2]);
        for (map, demo) in [
            (
                "de_nuke",
                "match730_003860403370426630171_1176738261_441.dem",
            ),
            ("de_mirage", "mirage_mm_surrender.dem"),
        ] {
            let parser = Parser::from_file(&root.join("tests/demos").join(demo)).unwrap();
            let mesh = crate::maps::load_mesh(&root.join("data/maps"), map);
            let kills = parser.kills().unwrap();
            let last = kills.last().unwrap().tick;
            let world = World::load(
                &parser,
                mesh.unwrap().unwrap(),
                parser.smokes().unwrap(),
                0,
                last,
            )
            .unwrap();
            for k in kills {
                let (Some(killer), Some(victim)) = (k.attacker_steamid, k.victim_steamid) else {
                    continue;
                };
                let bullet = !["world", "inferno", "hegrenade"].contains(&k.weapon.as_str());
                if bullet && k.attacker_side != k.victim_side && k.penetrated == 0 {
                    let seen = world.sees_enemy(killer, victim, k.tick - 1);
                    let group = if k.thrusmoke { &mut smoked } else { &mut clear };
                    group[usize::from(seen)] += 1;
                }
            }
        }
        assert!(clear[1] > 200 && clear[0] <= 4, "clear {clear:?}");
        // The mark is generous and includes kills past the edge of a smoke.
        assert!(smoked[0] >= 6, "smoked {smoked:?}");
    }

    #[test]
    fn field_of_view_is_wider_than_tall() {
        let ahead = looking(0.0, 90.0);
        assert!(in_view(&ahead, [0.0, 100.0, 0.0]));
        assert!(!in_view(&ahead, [0.0, -100.0, 0.0]));
        // 50 degrees off is visible to the side but not above.
        assert!(in_view(&ahead, [119.0, 100.0, 0.0]));
        assert!(!in_view(&ahead, [0.0, 100.0, 119.0]));
        // Positive pitch looks down.
        assert!(in_view(&looking(50.0, 90.0), [0.0, 100.0, -119.0]));
    }

    #[test]
    fn turning_is_measured_in_degrees() {
        assert!((looking(0.0, 179.0).turn_to(&looking(0.0, -179.0)) - 2.0).abs() < 0.01);
        assert!((looking(-5.0, 30.0).turn_to(&looking(5.0, 30.0)) - 10.0).abs() < 0.01);
    }

    #[test]
    fn smoke_blocks_only_lines_through_it() {
        let center = [0.0, 500.0, 0.0];
        assert!(crosses_ball([0.0; 3], [0.0, 1000.0, 0.0], center));
        assert!(!crosses_ball([0.0; 3], [0.0, 300.0, 0.0], center));
        assert!(!crosses_ball(
            [200.0, 0.0, 0.0],
            [200.0, 1000.0, 0.0],
            center
        ));
    }
}
