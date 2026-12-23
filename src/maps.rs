use std::{
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::Mutex,
};

use anyhow::{Context, Result, ensure};
use awpy::{Nav, VisibilityMesh};
use image::RgbaImage;
use serde::{Deserialize, de::DeserializeOwned};

use crate::tools::{download, extract};

const DATA_URL: &str = "https://github.com/pnxenopoulos/awpy-data/releases/latest/download";
/// A spot this close to a named place still belongs to it.
const NEARBY: f32 = 200.0;

/// Walls of a map, or `None` when nobody publishes them (workshop maps).
pub fn load_mesh(dir: &Path, map: &str) -> Result<Option<VisibilityMesh>> {
    let file = find(dir, "geometry.zip", map, &format!("{map}.mesh"))?;
    Ok(file.map(|f| VisibilityMesh::from_file(&f)).transpose()?)
}

/// Where players can walk, or `None` like `load_mesh`.
pub fn load_nav(dir: &Path, map: &str) -> Result<Option<Nav>> {
    let file = find(dir, "navs.zip", map, &format!("{map}.nav"))?;
    Ok(file.map(|f| Nav::from_file(&f)).transpose()?)
}

/// The names the game shows for parts of a map.
#[derive(Default)]
pub struct Places(Vec<Place>);

#[derive(Deserialize)]
struct Place {
    name: String,
    /// The place is behind all of them: normal and distance.
    planes: Vec<[f32; 4]>,
}

impl Places {
    pub fn load(dir: &Path, map: &str) -> Result<Self> {
        Ok(Self(lookup(dir, "callouts.json", map)?.unwrap_or_default()))
    }

    /// `pos` is at the player's feet.
    pub fn at(&self, [x, y, z]: [f32; 3]) -> Option<&str> {
        // The lowest parts of the ground are often just below the volume.
        let z = z + 30.0;
        let outside = |p: &Place| {
            let distances = p
                .planes
                .iter()
                .map(|[a, b, c, d]| a * x + b * y + c * z - d);
            distances.fold(0.0, f32::max)
        };
        self.0
            .iter()
            .map(|p| (outside(p), p.name.as_str()))
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .filter(|(distance, _)| *distance <= NEARBY)
            .map(|(_, name)| name)
    }
}

/// The overview picture of a map from the game, and how to find places on it.
pub struct Radar {
    /// The main level, then the one below it if the map has two.
    pub levels: Vec<RgbaImage>,
    /// Feet below this height are on the lower level.
    split: f32,
    corner: [f32; 2],
    /// Game units per pixel.
    pub scale: f32,
}

#[derive(Deserialize)]
struct MapData {
    pos_x: f32,
    pos_y: f32,
    scale: f32,
    #[serde(default)]
    verticalsections: HashMap<String, Section>,
}

#[derive(Deserialize)]
struct Section {
    #[serde(rename = "AltitudeMax")]
    top: String,
}

impl Radar {
    /// Side of the picture in pixels.
    pub const SIZE: f32 = 1024.0;

    pub fn load(dir: &Path, map: &str) -> Result<Option<Self>> {
        let Some(data) = lookup::<MapData>(dir, "map_data.json", map)? else {
            return Ok(None);
        };
        let mut names = vec![format!("radars/{map}.png")];
        let lower = data.verticalsections.get("lower");
        if lower.is_some() {
            names.push(format!("radars/{map}_lower.png"));
        }
        let mut levels = Vec::new();
        for name in names {
            let Some(file) = find(dir, "images.zip", map, &name)? else {
                return Ok(None);
            };
            levels.push(image::open(file)?.into_rgba8());
        }
        Ok(Some(Self {
            levels,
            split: match lower {
                Some(section) => section.top.parse().context("bad map height")?,
                None => f32::MIN,
            },
            corner: [data.pos_x, data.pos_y],
            scale: data.scale,
        }))
    }

    /// The level and the pixel on it.
    pub fn locate(&self, pos: [f32; 3]) -> (usize, [f32; 2]) {
        let x = (pos[0] - self.corner[0]) / self.scale;
        let y = (self.corner[1] - pos[1]) / self.scale;
        (usize::from(pos[2] < self.split), [x, y])
    }
}

fn is_map_name(map: &str) -> bool {
    !map.is_empty() && map.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

/// Files are downloaded by one thread at a time.
static DOWNLOADING: Mutex<()> = Mutex::new(());

/// One map from a file that describes all of them.
fn lookup<T: DeserializeOwned>(dir: &Path, name: &str, map: &str) -> Result<Option<T>> {
    let _guard = DOWNLOADING.lock().unwrap_or_else(|e| e.into_inner());
    let file = dir.join(name);
    let read = || -> Result<Option<T>> {
        let mut maps: HashMap<String, serde_json::Value> =
            serde_json::from_slice(&fs::read(&file)?)?;
        Ok(maps.remove(map).map(serde_json::from_value).transpose()?)
    };
    if let Ok(Some(found)) = read() {
        return Ok(Some(found));
    }
    // Missing, damaged, or older than the map.
    fs::create_dir_all(dir)?;
    let url = format!("{DATA_URL}/{name}");
    ensure!(download(&url, &file)?, "cannot find {url}");
    read()
}

/// The archive with all maps is downloaded once and kept in `dir`.
fn find(dir: &Path, archive: &str, map: &str, name: &str) -> Result<Option<PathBuf>> {
    let _guard = DOWNLOADING.lock().unwrap_or_else(|e| e.into_inner());

    // The name comes from the demo and ends up in a path and a command.
    if !is_map_name(map) {
        return Ok(None);
    }
    let file = dir.join(name);
    if !file.exists() {
        fs::create_dir_all(dir)?;
        let url = format!("{DATA_URL}/{archive}");
        let archive = dir.join(archive);
        if !archive.exists() || !extract(&archive, name, dir)? {
            // A map newer than our archive needs a fresh one too.
            ensure!(download(&url, &archive)?, "cannot find {url}");
            if !extract(&archive, name, dir)? {
                return Ok(None);
            }
        }
    }
    Ok(Some(file))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_level_and_place_of_a_spot() {
        let radar = Radar {
            levels: Vec::new(),
            split: -495.0,
            corner: [-3453.0, 2887.0],
            scale: 7.0,
        };
        assert_eq!(radar.locate([-3453.0, 2887.0, 0.0]), (0, [0.0, 0.0]));
        assert_eq!(radar.locate([-2753.0, 2187.0, -600.0]), (1, [100.0, 100.0]));

        // A slab between x = 0 and x = 100.
        let slab = |name: &str, from: f32| Place {
            name: name.into(),
            planes: vec![[1.0, 0.0, 0.0, from + 100.0], [-1.0, 0.0, 0.0, -from]],
        };
        let places = Places(vec![slab("Ramp", 0.0), slab("Hut", 500.0)]);
        assert_eq!(places.at([50.0, 0.0, 0.0]), Some("Ramp"));
        assert_eq!(places.at([450.0, 0.0, 0.0]), Some("Hut"));
        assert_eq!(places.at([-300.0, 0.0, 0.0]), None);
    }
}
