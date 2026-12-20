//! Persistent configuration (~/.config/lockstep/config.toml), sync state and token storage.
use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::Context;
use serde::{Deserialize, Serialize};

pub struct Dirs {
    pub config: PathBuf,
    pub data: PathBuf,
}

impl Dirs {
    pub fn new() -> anyhow::Result<Self> {
        let d = directories::ProjectDirs::from("", "", "lockstep").context("no home directory")?;
        Ok(Dirs { config: d.config_dir().to_path_buf(), data: d.data_dir().to_path_buf() })
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq)]
pub struct Config {
    pub server_url: String,
    pub device_name: String,
    pub folder: PathBuf,
    /// PEM file of a private CA (e.g. Caddy's internal CA) if it is not in the system trust store.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ca_cert: Option<PathBuf>,
    #[serde(default)]
    pub paused: bool,
}

impl Config {
    pub fn is_complete(&self) -> bool {
        !self.server_url.is_empty() && !self.device_name.is_empty() && !self.folder.as_os_str().is_empty()
    }

    pub fn load(dirs: &Dirs) -> Config {
        let path = dirs.config.join("config.toml");
        match fs::read_to_string(&path) {
            Ok(s) => toml::from_str(&s).unwrap_or_else(|e| {
                log::error!("invalid {}: {e}", path.display());
                Config::default()
            }),
            Err(_) => Config::default(),
        }
    }

    pub fn save(&self, dirs: &Dirs) -> anyhow::Result<()> {
        write_atomic(&dirs.config.join("config.toml"), toml::to_string_pretty(self)?.as_bytes(), 0o600)
    }

    pub fn default_device_name() -> String {
        fs::read_to_string("/etc/hostname").map(|s| s.trim().to_string()).ok().filter(|s| !s.is_empty()).unwrap_or_else(|| "linux".into())
    }

    pub fn default_folder() -> PathBuf {
        directories::UserDirs::new().map(|u| u.home_dir().join("Lockstep")).unwrap_or_else(|| PathBuf::from("Lockstep"))
    }
}

/// Per-file base hashes: what both sides agreed on at the last sync.
#[derive(Debug, Default, Serialize, Deserialize)]
pub struct SyncState {
    pub server_url: String,
    pub folder: PathBuf,
    pub bases: BTreeMap<String, String>,
}

impl SyncState {
    /// Loads the state; it is discarded if it belongs to a different server or folder.
    pub fn load(dirs: &Dirs, cfg: &Config) -> SyncState {
        let fresh = || SyncState { server_url: cfg.server_url.clone(), folder: cfg.folder.clone(), bases: BTreeMap::new() };
        let Ok(data) = fs::read(dirs.data.join("state.json")) else { return fresh() };
        match serde_json::from_slice::<SyncState>(&data) {
            Ok(s) if s.server_url == cfg.server_url && s.folder == cfg.folder => s,
            _ => fresh(),
        }
    }

    pub fn save(&self, dirs: &Dirs) -> anyhow::Result<()> {
        write_atomic(&dirs.data.join("state.json"), &serde_json::to_vec_pretty(self)?, 0o600)
    }
}

/// Writes via temp file + fsync + rename so the target is always either old or new.
pub fn write_atomic(path: &Path, data: &[u8], mode: u32) -> anyhow::Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    let dir = path.parent().context("no parent dir")?;
    fs::create_dir_all(dir)?;
    let tmp = dir.join(format!(".{}.tmp", path.file_name().unwrap().to_string_lossy()));
    {
        let mut f = fs::OpenOptions::new().write(true).create(true).truncate(true).mode(mode).open(&tmp)?;
        f.write_all(data)?;
        f.sync_all()?;
    }
    fs::rename(&tmp, path)?;
    fs::File::open(dir)?.sync_all()?;
    Ok(())
}

/// Device token, kept in the Secret Service (KWallet) with a 0600 file as fallback.
pub mod token {
    use super::*;

    fn entry(server: &str) -> Option<keyring::Entry> {
        if std::env::var_os("LOCKSTEP_NO_KEYRING").is_some() {
            return None;
        }
        keyring::Entry::new("lockstep", server).ok()
    }

    fn file(dirs: &Dirs) -> PathBuf {
        dirs.config.join("token")
    }

    pub fn load(dirs: &Dirs, server: &str) -> Option<String> {
        if let Some(t) = entry(server).and_then(|e| e.get_password().ok()) {
            return Some(t);
        }
        fs::read_to_string(file(dirs)).ok().map(|s| s.trim().to_string()).filter(|s| !s.is_empty())
    }

    pub fn store(dirs: &Dirs, server: &str, token: &str) -> anyhow::Result<()> {
        match entry(server).map(|e| e.set_password(token)) {
            Some(Ok(())) => {
                let _ = fs::remove_file(file(dirs));
                Ok(())
            }
            other => {
                log::warn!("Secret Service unavailable ({:?}), storing token in a file", other.map(|r| r.err()));
                write_atomic(&file(dirs), token.as_bytes(), 0o600)
            }
        }
    }

    pub fn delete(dirs: &Dirs, server: &str) {
        if let Some(e) = entry(server) {
            let _ = e.delete_credential();
        }
        let _ = fs::remove_file(file(dirs));
    }
}
