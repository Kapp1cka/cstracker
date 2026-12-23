use std::{
    fs::{self, File},
    io::{self, BufReader, BufWriter, Write},
    path::{self, Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::{
    analysis::analyze,
    model::Match,
    unpack::{Format, detect, unpack},
};

const AWPY_VERSION: &str = "3.7.0";
/// Raise whenever `Match` or any metric changes, so saved results are recomputed.
const ANALYSIS_VERSION: u32 = 10;

#[derive(Debug, Serialize, Deserialize)]
pub struct Saved {
    version: String,
    /// First half of the unpacked demo's SHA-256 checksum.
    pub id: String,
    /// Where the unpacked demo is, for `playdemo`.
    pub demo: PathBuf,
    /// When the imported file was last changed, in Unix seconds. Close to when
    /// the match was played, which demos do not say.
    pub file_time: u64,
    #[serde(rename = "match")]
    pub result: Match,
}

/// `matches/` holds results, `extracted/` demos that came compressed and
/// `maps/` downloaded geometry.
pub struct Store {
    matches: PathBuf,
    extracted: PathBuf,
    maps: PathBuf,
}

impl Store {
    pub fn open(dir: &Path) -> Result<Self> {
        let store = Self {
            matches: dir.join("matches"),
            extracted: dir.join("extracted"),
            maps: dir.join("maps"),
        };
        fs::create_dir_all(&store.matches)?;
        fs::create_dir_all(&store.extracted)?;
        Ok(store)
    }

    /// Analyze a demo or load its saved result. Never changes the given file.
    pub fn import(&self, path: &Path) -> Result<Saved> {
        let file = File::open(path)?;
        let time = unix_secs(file.metadata()?.modified()?);
        let mut reader = BufReader::with_capacity(1 << 20, file);
        let format = detect(&mut reader)?;
        if format == Format::Dem {
            let mut hash = HashWriter::new(io::sink());
            unpack(reader, format, &mut hash)?;
            return self.load_or_analyze(hash.id(), path::absolute(path)?, time);
        }

        let temp = self.extracted.join(format!("{}.tmp", std::process::id()));
        let imported = self.import_archive(reader, format, time, &temp);
        if imported.is_err() {
            let _ = fs::remove_file(&temp);
        }
        imported
    }

    fn import_archive(
        &self,
        reader: BufReader<File>,
        format: Format,
        time: u64,
        temp: &Path,
    ) -> Result<Saved> {
        let mut out = HashWriter::new(BufWriter::with_capacity(1 << 20, File::create(temp)?));
        unpack(reader, format, &mut out).context("the archive is damaged or incomplete")?;
        out.flush()?;
        ensure!(
            detect(&mut BufReader::new(File::open(temp)?)).ok() == Some(Format::Dem),
            "the archive does not contain a CS2 demo"
        );
        let id = out.id();
        let demo = path::absolute(self.extracted_path(&id))?;
        // Imported before, and CS2 may be playing that copy right now.
        if demo.exists() {
            fs::remove_file(temp)?;
        } else {
            fs::rename(temp, &demo)?;
        }
        let saved = self.load_or_analyze(id, demo.clone(), time);
        if saved.is_err() {
            let _ = fs::remove_file(demo);
        }
        saved
    }

    /// All saved matches, loaded one by one. Outdated results are recomputed
    /// from their demos, which takes seconds.
    pub fn list(&self) -> Result<impl Iterator<Item = (String, Result<Saved>)>> {
        let mut found = Vec::new();
        for entry in fs::read_dir(&self.matches)? {
            let path = entry?.path();
            if path.extension().is_some_and(|e| e == "json")
                && let Some(id) = path.file_stem().and_then(|s| s.to_str())
            {
                found.push(id.to_owned());
            }
        }
        Ok(found.into_iter().map(|id| {
            let saved = self.load(&id);
            (id, saved)
        }))
    }

    /// Where map pictures and geometry are kept.
    pub fn maps(&self) -> &Path {
        &self.maps
    }

    /// Remove the result and the extracted copy, but never the user's own file.
    pub fn delete(&self, id: &str) -> Result<()> {
        ensure!(
            id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()),
            "{id} is not a match id"
        );
        let extracted = self.extracted_path(id);
        if extracted.exists() {
            fs::remove_file(extracted)?;
        }
        fs::remove_file(self.match_path(id)).context("no such match")
    }

    fn load(&self, id: &str) -> Result<Saved> {
        let saved: Value = serde_json::from_slice(&fs::read(self.match_path(id))?)?;
        if saved["version"] == version() {
            return Ok(serde_json::from_value(saved)?);
        }
        let demo = PathBuf::from(saved["demo"].as_str().context("missing demo path")?);
        let time = match saved["file_time"].as_u64() {
            Some(time) => time,
            None => unix_secs(fs::metadata(&demo)?.modified()?),
        };
        self.analyze_and_save(id.to_owned(), demo, time)
    }

    fn load_or_analyze(&self, id: String, demo: PathBuf, time: u64) -> Result<Saved> {
        match self.load(&id) {
            Ok(saved) if saved.demo == demo => Ok(saved),
            // The same demo from a new place, keep the path that exists now.
            Ok(saved) => self.save(Saved { demo, ..saved }),
            Err(_) => self.analyze_and_save(id, demo, time),
        }
    }

    fn analyze_and_save(&self, id: String, demo: PathBuf, file_time: u64) -> Result<Saved> {
        let result = analyze(&demo, &self.maps)
            .with_context(|| format!("cannot read {}", demo.display()))?;
        self.save(Saved {
            version: version(),
            id,
            demo,
            file_time,
            result,
        })
    }

    fn save(&self, saved: Saved) -> Result<Saved> {
        let path = self.match_path(&saved.id);
        let temp = path.with_extension("tmp");
        fs::write(&temp, serde_json::to_vec(&saved)?)?;
        fs::rename(temp, path)?;
        Ok(saved)
    }

    fn match_path(&self, id: &str) -> PathBuf {
        self.matches.join(format!("{id}.json"))
    }

    fn extracted_path(&self, id: &str) -> PathBuf {
        self.extracted.join(format!("{id}.dem"))
    }
}

fn unix_secs(time: SystemTime) -> u64 {
    time.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn version() -> String {
    format!("{ANALYSIS_VERSION} awpy-{AWPY_VERSION}")
}

struct HashWriter<W> {
    inner: W,
    hash: Sha256,
}

impl<W: Write> HashWriter<W> {
    fn new(inner: W) -> Self {
        let hash = Sha256::new();
        Self { inner, hash }
    }

    fn id(self) -> String {
        let digest = self.hash.finalize();
        digest[..16].iter().map(|b| format!("{b:02x}")).collect()
    }
}

impl<W: Write> Write for HashWriter<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let n = self.inner.write(buf)?;
        self.hash.update(&buf[..n]);
        Ok(n)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn cache_version_matches_the_installed_parser() {
        let package = format!("name = \"awpy\"\nversion = \"{}\"", super::AWPY_VERSION);
        let lock = include_str!("../Cargo.lock").replace("\r\n", "\n");
        assert!(lock.contains(&package), "update AWPY_VERSION");
    }
}
