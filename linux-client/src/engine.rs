//! The sync engine: one thread that owns all sync state and runs sync passes
//! (docs/protocol.md "Sync algorithm"). Other threads talk to it via `Msg`.
use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::anyhow;
use notify::Watcher;

use crate::api::{Api, ApiError, RemoteFile, Version};
use crate::config::{token, Config, Dirs, SyncState};
use crate::decide::{decide, Action};
use crate::local::{Folder, STABLE_AFTER};
use crate::names::{conflict_name, is_valid_file_name};
use crate::validate::validate_content;

const PERIODIC: Duration = Duration::from_secs(5 * 60);
const DEBOUNCE: Duration = Duration::from_millis(1500);
const MAX_RETRY_BACKOFF: Duration = Duration::from_secs(120);

pub enum Msg {
    LocalChange,
    RemoteChange,
    SyncNow,
    SetPaused(bool),
    /// Config (and maybe token) changed: rebuild API client, watcher, state.
    Reload,
    Restore { name: String, version: i64 },
    /// Asks for the version list; the answer is delivered through the callback.
    LoadVersions { name: String, reply: Box<dyn FnOnce(Result<Vec<Version>, String>) + Send> },
    Quit,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    NotConfigured,
    Idle,
    Syncing,
    Paused,
    Offline,
    Error,
}

#[derive(Debug, Clone, PartialEq)]
pub enum FileState {
    Synced,
    Pending,
    Error(String),
}

#[derive(Debug, Clone, PartialEq)]
pub struct FileRow {
    pub name: String,
    pub size: u64,
    pub modified_at: Option<i64>,
    pub modified_by: String,
    pub created_at: Option<i64>,
    pub version_count: i64,
    pub state: FileState,
}

#[derive(Debug, Clone)]
pub struct Status {
    pub phase: Phase,
    pub message: String,
    pub last_sync: Option<chrono::DateTime<chrono::Local>>,
    pub files: Vec<FileRow>,
    pub config: Config,
}

pub type SharedStatus = Arc<Mutex<Status>>;

/// Notifies the UI after every status change.
pub type OnStatus = Box<dyn Fn() + Send>;
/// Desktop notification (summary, body).
pub type Notify = Box<dyn Fn(&str, &str) + Send>;

pub struct Engine {
    dirs: Dirs,
    cfg: Config,
    api: Option<Api>,
    state: SyncState,
    status: SharedStatus,
    on_status: OnStatus,
    notify: Notify,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    watcher: Option<notify::RecommendedWatcher>,
    /// Incremented on every reload; the event listener thread exits when it changes.
    generation: Arc<AtomicU64>,
    file_errors: BTreeMap<String, String>,
    notified_errors: BTreeSet<String>,
    /// (size, mtime) of files this engine wrote itself.
    written: BTreeMap<String, (u64, std::time::SystemTime)>,
}

#[derive(Default)]
struct PassOutcome {
    retry: bool,
    unstable: bool,
}

enum PassError {
    Api(ApiError),
    Other(anyhow::Error),
}
impl From<ApiError> for PassError {
    fn from(e: ApiError) -> Self {
        PassError::Api(e)
    }
}
impl From<anyhow::Error> for PassError {
    fn from(e: anyhow::Error) -> Self {
        PassError::Other(e)
    }
}

impl Engine {
    pub fn new(dirs: Dirs, status: SharedStatus, on_status: OnStatus, notify: Notify, tx: Sender<Msg>, rx: Receiver<Msg>) -> Self {
        let cfg = Config::load(&dirs);
        let state = SyncState::load(&dirs, &cfg);
        Engine {
            dirs,
            cfg,
            api: None,
            state,
            status,
            on_status,
            notify,
            tx,
            rx,
            watcher: None,
            generation: Arc::new(AtomicU64::new(0)),
            file_errors: BTreeMap::new(),
            notified_errors: BTreeSet::new(),
            written: BTreeMap::new(),
        }
    }

    fn set_phase(&self, phase: Phase, message: impl Into<String>) {
        {
            let mut s = self.status.lock().unwrap();
            s.phase = phase;
            s.message = message.into();
            s.config = self.cfg.clone();
        }
        (self.on_status)();
    }

    fn folder(&self) -> Folder {
        Folder::new(self.cfg.folder.clone(), self.dirs.data.join("backups"))
    }

    fn reload(&mut self) {
        self.generation.fetch_add(1, Ordering::SeqCst);
        self.watcher = None;
        self.api = None;
        self.cfg = Config::load(&self.dirs);
        self.state = SyncState::load(&self.dirs, &self.cfg);
        self.file_errors.clear();
        self.status.lock().unwrap().files.clear();
        if !self.cfg.is_complete() {
            return self.set_phase(Phase::NotConfigured, "Not connected");
        }
        let Some(tok) = token::load(&self.dirs, &self.cfg.server_url) else {
            return self.set_phase(Phase::NotConfigured, "Not logged in");
        };
        match Api::new(&self.cfg.server_url, Some(tok), self.cfg.ca_cert.as_deref()) {
            Ok(api) => self.api = Some(api),
            Err(e) => return self.set_phase(Phase::Error, format!("Configuration error: {e}")),
        }
        if !self.cfg.folder.exists() && self.state.bases.is_empty()
            && let Err(e) = std::fs::create_dir_all(&self.cfg.folder) {
                return self.set_phase(Phase::Error, format!("Cannot create {}: {e}", self.cfg.folder.display()));
            }
        let tx = self.tx.clone();
        match notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
            if let Ok(ev) = res
                && !ev.kind.is_access() {
                    let _ = tx.send(Msg::LocalChange);
                }
        }) {
            Ok(mut w) => {
                if let Err(e) = w.watch(&self.cfg.folder, notify::RecursiveMode::NonRecursive) {
                    log::warn!("cannot watch folder: {e}");
                }
                self.watcher = Some(w);
            }
            Err(e) => log::warn!("cannot create watcher: {e}"),
        }
        self.spawn_listener();
        if self.cfg.paused {
            self.set_phase(Phase::Paused, "Sync paused");
        } else {
            self.set_phase(Phase::Idle, "Connecting…");
        }
    }

    /// Event-stream thread: turns server change events into `Msg::RemoteChange`.
    fn spawn_listener(&self) {
        let Some(api) = self.api.clone() else { return };
        let generation = self.generation.clone();
        let mine = generation.load(Ordering::SeqCst);
        let tx = self.tx.clone();
        std::thread::Builder::new()
            .name("events".into())
            .spawn(move || {
                let mut backoff = Duration::from_secs(2);
                while generation.load(Ordering::SeqCst) == mine {
                    let started = Instant::now();
                    let result = api.listen(
                        || {
                            let _ = tx.send(Msg::RemoteChange);
                        },
                        || generation.load(Ordering::SeqCst) == mine,
                    );
                    if generation.load(Ordering::SeqCst) != mine {
                        break;
                    }
                    if let Err(e) = result {
                        log::info!("event stream: {e}");
                    }
                    if started.elapsed() > Duration::from_secs(60) {
                        backoff = Duration::from_secs(2);
                    }
                    std::thread::sleep(backoff);
                    backoff = (backoff * 2).min(Duration::from_secs(60));
                }
            })
            .expect("spawn listener");
    }

    pub fn run(mut self) {
        self.reload();
        let mut next_sync: Option<Instant> = Some(Instant::now());
        let mut failures = 0u32;
        loop {
            let timeout = next_sync.map(|t| t.saturating_duration_since(Instant::now())).unwrap_or(PERIODIC);
            match self.rx.recv_timeout(timeout) {
                Ok(Msg::Quit) => break,
                Ok(Msg::LocalChange) => {
                    let at = Instant::now() + DEBOUNCE;
                    next_sync = Some(next_sync.map_or(at, |t| t.min(at)));
                }
                Ok(Msg::RemoteChange) | Ok(Msg::SyncNow) => next_sync = Some(Instant::now()),
                Ok(Msg::SetPaused(p)) => {
                    self.cfg.paused = p;
                    if let Err(e) = self.cfg.save(&self.dirs) {
                        log::error!("cannot save config: {e}");
                    }
                    if p {
                        self.set_phase(Phase::Paused, "Sync paused");
                    } else {
                        next_sync = Some(Instant::now());
                    }
                }
                Ok(Msg::Reload) => {
                    self.reload();
                    next_sync = Some(Instant::now());
                }
                Ok(Msg::Restore { name, version }) => {
                    if let Some(api) = &self.api {
                        match api.restore(&name, version) {
                            Ok(_) => (self.notify)("Version restored", &format!("{name} was restored. It will be synced to all devices.")),
                            Err(e) => (self.notify)("Restore failed", &format!("{name}: {e}")),
                        }
                    }
                    next_sync = Some(Instant::now());
                }
                Ok(Msg::LoadVersions { name, reply }) => match &self.api {
                    Some(api) => reply(api.versions(&name).map_err(|e| e.to_string())),
                    None => reply(Err("Not connected".into())),
                },
                Err(RecvTimeoutError::Timeout) => {
                    if self.cfg.paused || self.api.is_none() {
                        next_sync = None;
                        continue;
                    }
                    match self.sync() {
                        Ok(outcome) => {
                            failures = 0;
                            next_sync = Some(Instant::now() + if outcome.unstable { STABLE_AFTER } else { PERIODIC });
                        }
                        Err(()) => {
                            failures += 1;
                            let backoff = (Duration::from_secs(5) * 2u32.pow(failures.min(5))).min(MAX_RETRY_BACKOFF);
                            next_sync = Some(Instant::now() + backoff);
                        }
                    }
                }
                Err(RecvTimeoutError::Disconnected) => break,
            }
        }
        self.generation.fetch_add(1, Ordering::SeqCst);
    }

    /// Runs passes until nothing needs a retry. Err(()) = pass failed, status already set.
    fn sync(&mut self) -> Result<PassOutcome, ()> {
        self.set_phase(Phase::Syncing, "Syncing…");
        let mut outcome = PassOutcome::default();
        for attempt in 0..4 {
            match self.pass() {
                Ok(o) => {
                    outcome.unstable |= o.unstable;
                    if !o.retry {
                        break;
                    }
                    if attempt == 3 {
                        log::warn!("giving up retrying after repeated conflicts");
                    }
                }
                Err(PassError::Api(ApiError::Unauthorized(m))) => {
                    self.set_phase(Phase::Error, format!("Login expired or revoked ({m}). Please log in again."));
                    return Err(());
                }
                Err(PassError::Api(e)) => {
                    self.set_phase(Phase::Offline, e.to_string());
                    return Err(());
                }
                Err(PassError::Other(e)) => {
                    self.set_phase(Phase::Error, e.to_string());
                    return Err(());
                }
            }
        }
        self.status.lock().unwrap().last_sync = Some(chrono::Local::now());
        let errors: Vec<_> = self.file_errors.iter().map(|(n, e)| format!("{n}: {e}")).collect();
        if errors.is_empty() {
            self.set_phase(Phase::Idle, "All files are up to date");
        } else {
            self.set_phase(Phase::Error, errors.join("\n"));
        }
        Ok(outcome)
    }

    fn save_state(&self) -> Result<(), PassError> {
        self.state.save(&self.dirs).map_err(|e| PassError::Other(anyhow!("cannot save sync state: {e}")))
    }

    fn set_base(&mut self, name: &str, hash: Option<&str>) -> Result<(), PassError> {
        let changed = match hash {
            Some(h) => self.state.bases.insert(name.to_string(), h.to_string()).as_deref() != Some(h),
            None => self.state.bases.remove(name).is_some(),
        };
        if changed {
            self.save_state()?;
        }
        Ok(())
    }

    fn file_error(&mut self, name: &str, msg: String) {
        log::warn!("{name}: {msg}");
        if self.notified_errors.insert(format!("{name}\0{msg}")) {
            (self.notify)("Lockstep: file not synced", &format!("{name}: {msg}"));
        }
        self.file_errors.insert(name.to_string(), msg);
    }

    fn pass(&mut self) -> Result<PassOutcome, PassError> {
        let api = self.api.clone().ok_or_else(|| anyhow!("not connected"))?;
        let folder = self.folder();
        if !folder.root.is_dir() {
            return Err(anyhow!(
                "Sync folder {} is missing. Sync is stopped so that nothing gets deleted on the server.",
                folder.root.display()
            )
            .into());
        }
        let remote: BTreeMap<String, RemoteFile> = api.list()?.into_iter().map(|f| (f.name.clone(), f)).collect();
        let scan = folder.scan(&self.written)?;
        let mut outcome = PassOutcome { unstable: !scan.unstable.is_empty(), ..Default::default() };

        let mut names: BTreeSet<String> = scan.files.keys().cloned().collect();
        names.extend(remote.keys().cloned());
        names.extend(self.state.bases.keys().cloned());
        for u in &scan.unstable {
            names.remove(u);
        }
        self.file_errors.retain(|n, _| names.contains(n) || scan.unstable.contains(n));

        for name in names {
            if !is_valid_file_name(&name) {
                continue;
            }
            let local = scan.files.get(&name).map(|f| f.hash.clone());
            let rfile = remote.get(&name);
            let remote_hash = rfile.filter(|f| !f.deleted).and_then(|f| f.sha256.clone());
            let base = self.state.bases.get(&name).cloned();
            let action = decide(base.as_deref(), local.as_deref(), remote_hash.as_deref());
            if action != Action::InSync {
                log::info!("{name}: {action:?}");
            }
            match self.apply(&api, &folder, &name, action, base, local.clone(), remote_hash.clone()) {
                Ok(retry) => {
                    outcome.retry |= retry;
                    if !retry {
                        self.file_errors.remove(&name);
                    }
                }
                Err(PassError::Api(ApiError::Rejected(m))) => self.file_error(&name, m),
                Err(PassError::Api(ApiError::NotFound)) => outcome.retry = true,
                Err(PassError::Other(e)) => self.file_error(&name, e.to_string()),
                Err(e) => return Err(e),
            }
        }
        self.publish_files(&remote);
        Ok(outcome)
    }

    /// Executes one decision. Ok(true) = state changed on the server meanwhile, retry the pass.
    #[allow(clippy::too_many_arguments)]
    fn apply(
        &mut self,
        api: &Api,
        folder: &Folder,
        name: &str,
        action: Action,
        base: Option<String>,
        local: Option<String>,
        remote: Option<String>,
    ) -> Result<bool, PassError> {
        match action {
            Action::InSync => self.set_base(name, local.as_deref())?,
            Action::Download => {
                let r = remote.as_deref().unwrap();
                let data = api.download(name, Some(r))?;
                if let Err(e) = validate_content(name, &data) {
                    return Err(anyhow!("server copy failed validation ({}), not applied", e.message).into());
                }
                let stat = folder.replace(name, &data, local.as_deref())?;
                self.written.insert(name.to_string(), stat);
                self.set_base(name, Some(r))?;
            }
            Action::DeleteLocal => {
                folder.delete(name, local.as_deref().unwrap())?;
                self.set_base(name, None)?;
            }
            Action::Upload | Action::Create => {
                let Some((data, hash)) = folder.read_stable(name)? else { return Ok(true) };
                if Some(&hash) != local.as_ref() {
                    return Ok(true);
                }
                if let Err(e) = validate_content(name, &data) {
                    return Err(anyhow!("not uploaded, the local file looks damaged: {}", e.message).into());
                }
                let precondition = if action == Action::Upload { base.as_deref() } else { None };
                match api.upload(name, &data, precondition) {
                    Ok(_) => self.set_base(name, Some(&hash))?,
                    Err(ApiError::Conflict) => return Ok(true),
                    Err(e) => return Err(e.into()),
                }
            }
            Action::DeleteRemote => match api.delete(name, base.as_deref().unwrap()) {
                Ok(()) | Err(ApiError::NotFound) => self.set_base(name, None)?,
                Err(ApiError::Conflict) => return Ok(true),
                Err(e) => return Err(e.into()),
            },
            Action::Conflict => return self.resolve_conflict(api, folder, name, local.unwrap(), remote.unwrap()),
        }
        Ok(false)
    }

    /// Both sides changed: keep the local content as a conflict copy, then take the server's version.
    fn resolve_conflict(&mut self, api: &Api, folder: &Folder, name: &str, local: String, remote: String) -> Result<bool, PassError> {
        let Some((data, hash)) = folder.read_stable(name)? else { return Ok(true) };
        if hash != local {
            return Ok(true);
        }
        if validate_content(name, &data).is_ok() {
            let copy = conflict_name(name, &self.cfg.device_name, chrono::Local::now());
            match api.upload(&copy, &data, None) {
                Ok(_) | Err(ApiError::Conflict) => {}
                Err(e) => return Err(e.into()),
            }
            let stat = folder.replace(&copy, &data, None)?;
            self.written.insert(copy.clone(), stat);
            self.set_base(&copy, Some(&hash))?;
            (self.notify)(
                "Lockstep: conflict",
                &format!(
                    "{name} was changed here and on another device. Your version was saved as \"{copy}\". \
                     Merge it in KeePassXC via Database → Merge from database, then delete the copy."
                ),
            );
        } else {
            // The local copy is damaged and the server has a healthy one: heal locally.
            (self.notify)(
                "Lockstep: damaged local file replaced",
                &format!("The local {name} failed validation. It was backed up and replaced by the server's version."),
            );
        }
        let data = api.download(name, Some(&remote))?;
        validate_content(name, &data).map_err(|e| anyhow!("server copy failed validation ({}), not applied", e.message))?;
        let stat = folder.replace(name, &data, Some(&local))?;
        self.written.insert(name.to_string(), stat);
        self.set_base(name, Some(&remote))?;
        Ok(false)
    }

    fn publish_files(&self, remote: &BTreeMap<String, RemoteFile>) {
        let folder = self.folder();
        let mut rows = Vec::new();
        let scan = folder.scan(&self.written).unwrap_or_default();
        let mut names: BTreeSet<&String> = remote.iter().filter(|(_, f)| !f.deleted).map(|(n, _)| n).collect();
        names.extend(scan.files.keys());
        names.extend(scan.unstable.iter());
        for name in names {
            let r = remote.get(name).filter(|f| !f.deleted);
            let l = scan.files.get(name);
            let state = if let Some(e) = self.file_errors.get(name) {
                FileState::Error(e.clone())
            } else if l.is_some() && r.and_then(|r| r.sha256.as_ref()) == l.map(|l| &l.hash) {
                FileState::Synced
            } else {
                FileState::Pending
            };
            rows.push(FileRow {
                name: name.clone(),
                size: r.map(|r| r.size).or(l.map(|l| l.size)).unwrap_or(0),
                modified_at: r.map(|r| r.modified_at),
                modified_by: r.map(|r| r.modified_by.clone()).unwrap_or_default(),
                created_at: r.map(|r| r.created_at),
                version_count: r.map(|r| r.version_count).unwrap_or(0),
                state,
            });
        }
        self.status.lock().unwrap().files = rows;
    }
}

pub fn new_status() -> SharedStatus {
    Arc::new(Mutex::new(Status {
        phase: Phase::NotConfigured,
        message: String::new(),
        last_sync: None,
        files: Vec::new(),
        config: Config::default(),
    }))
}

#[cfg(test)]
#[path = "engine_tests.rs"]
mod tests;
