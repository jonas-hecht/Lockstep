//! Local folder access: scanning with stability check, safe replace, backups.
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use anyhow::{bail, Context};

use crate::api::sha256_hex;
use crate::names::is_ignored;

/// A file must be unchanged for this long before it is uploaded.
pub const STABLE_AFTER: Duration = Duration::from_secs(3);
const KEEP_BACKUPS: usize = 20;

#[derive(Debug, Clone)]
pub struct LocalFile {
    pub hash: String,
    pub size: u64,
}

#[derive(Debug, Default)]
pub struct Scan {
    pub files: BTreeMap<String, LocalFile>,
    /// Files that are still being written; neither "present" nor "absent" this round.
    pub unstable: Vec<String>,
}

pub struct Folder {
    pub root: PathBuf,
    pub backups: PathBuf,
}

fn stat_key(m: &fs::Metadata) -> (u64, Option<SystemTime>) {
    (m.len(), m.modified().ok())
}

impl Folder {
    pub fn new(root: PathBuf, backups: PathBuf) -> Self {
        Folder { root, backups }
    }

    pub fn path(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    /// `written`: (size, mtime) of files sync itself wrote; they need no stability wait.
    pub fn scan(&self, written: &BTreeMap<String, (u64, SystemTime)>) -> anyhow::Result<Scan> {
        let mut scan = Scan::default();
        let now = SystemTime::now();
        for entry in fs::read_dir(&self.root).with_context(|| format!("cannot read {}", self.root.display()))? {
            let entry = entry?;
            let Ok(name) = entry.file_name().into_string() else { continue };
            if is_ignored(&name) {
                continue;
            }
            let meta = match fs::metadata(entry.path()) {
                Ok(m) if m.is_file() => m,
                _ => continue,
            };
            let mtime = meta.modified().unwrap_or(now);
            // (an mtime in the future counts as stable, otherwise such a file would never sync)
            let ours = written.get(&name) == Some(&(meta.len(), mtime));
            if !ours && now.duration_since(mtime).is_ok_and(|age| age < STABLE_AFTER) {
                scan.unstable.push(name);
                continue;
            }
            match self.read_stable(&name) {
                Ok(Some((data, _))) => {
                    scan.files.insert(name, LocalFile { hash: sha256_hex(&data), size: data.len() as u64 });
                }
                Ok(None) => scan.unstable.push(name),
                Err(e) => log::warn!("cannot read {name}: {e}"),
            }
        }
        Ok(scan)
    }

    /// Reads a file; returns None if it changed while reading.
    pub fn read_stable(&self, name: &str) -> anyhow::Result<Option<(Vec<u8>, String)>> {
        let path = self.path(name);
        let before = stat_key(&fs::metadata(&path)?);
        let data = fs::read(&path)?;
        let after = stat_key(&fs::metadata(&path)?);
        if before != after || after.0 != data.len() as u64 {
            return Ok(None);
        }
        let hash = sha256_hex(&data);
        Ok(Some((data, hash)))
    }

    /// Current hash of a file (None if it does not exist).
    pub fn current_hash(&self, name: &str) -> anyhow::Result<Option<String>> {
        match fs::read(self.path(name)) {
            Ok(d) => Ok(Some(sha256_hex(&d))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// Atomically replaces `name` with `data`, but only if its content still is `expected`
    /// (None = must not exist). The previous content is backed up first.
    pub fn replace(&self, name: &str, data: &[u8], expected: Option<&str>) -> anyhow::Result<(u64, SystemTime)> {
        let target = self.path(name);
        let tmp = self.root.join(format!(".lockstep-{}.part", std::process::id()));
        {
            let mut f = fs::File::create(&tmp)?;
            f.write_all(data)?;
            f.sync_all()?;
        }
        let result = (|| {
            if self.current_hash(name)?.as_deref() != expected {
                bail!("{name} changed locally during sync");
            }
            if expected.is_some() {
                self.backup(name)?;
            }
            fs::rename(&tmp, &target)?;
            fs::File::open(&self.root)?.sync_all()?;
            let meta = fs::metadata(&target)?;
            Ok((meta.len(), meta.modified()?))
        })();
        if result.is_err() {
            let _ = fs::remove_file(&tmp);
        }
        result
    }

    /// Deletes `name` (after backing it up) if its content still is `expected`.
    pub fn delete(&self, name: &str, expected: &str) -> anyhow::Result<()> {
        if self.current_hash(name)?.as_deref() != Some(expected) {
            bail!("{name} changed locally during sync");
        }
        self.backup(name)?;
        fs::remove_file(self.path(name))?;
        Ok(())
    }

    /// Copies the current file into the backup folder and prunes old backups.
    pub fn backup(&self, name: &str) -> anyhow::Result<PathBuf> {
        let data = fs::read(self.path(name))?;
        let dir = self.backups.join(name);
        fs::create_dir_all(&dir)?;
        let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
        let path = dir.join(format!("{stamp}-{}", &sha256_hex(&data)[..12]));
        let mut f = fs::File::create(&path)?;
        f.write_all(&data)?;
        f.sync_all()?;
        prune(&dir)?;
        Ok(path)
    }
}

fn prune(dir: &Path) -> anyhow::Result<()> {
    let mut entries: Vec<_> = fs::read_dir(dir)?.filter_map(|e| e.ok()).map(|e| e.path()).collect();
    entries.sort();
    while entries.len() > KEEP_BACKUPS {
        fs::remove_file(entries.remove(0))?;
    }
    Ok(())
}
