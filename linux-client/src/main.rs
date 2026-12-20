//! Lockstep Linux client: tray icon + small window, sync engine in the background.
mod api;
mod config;
mod decide;
mod engine;
mod local;
mod names;
mod tray;
mod validate;

use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc::{self, Sender};

use chrono::{DateTime, Local, TimeZone};
use ksni::blocking::TrayMethods;
use slint::{ComponentHandle, ModelRc, SharedString, VecModel};

use api::Api;
use config::{token, Config, Dirs};
use engine::{Engine, FileState, Msg, Phase, SharedStatus, Status};

slint::include_modules!();

fn human_size(n: u64) -> String {
    match n {
        n if n < 1024 => format!("{n} B"),
        n if n < 1024 * 1024 => format!("{:.0} KB", n as f64 / 1024.0),
        n => format!("{:.1} MB", n as f64 / 1024.0 / 1024.0),
    }
}

fn ago(ms: i64) -> String {
    let Some(t) = Local.timestamp_millis_opt(ms).single() else { return String::new() };
    let secs = (Local::now() - t).num_seconds();
    match secs {
        s if s < 60 => "just now".into(),
        s if s < 3600 => format!("{} min ago", s / 60),
        _ if t.date_naive() == Local::now().date_naive() => format!("today {}", t.format("%H:%M")),
        _ => t.format("%Y-%m-%d %H:%M").to_string(),
    }
}

fn date(ms: i64) -> String {
    Local.timestamp_millis_opt(ms).single().map(|t| t.format("%Y-%m-%d").to_string()).unwrap_or_default()
}

fn kind_and_title(s: &Status) -> (&'static str, String) {
    let synced = |t: &Option<DateTime<Local>>| t.map(|t| format!(" · synced {}", t.format("%H:%M"))).unwrap_or_default();
    match s.phase {
        Phase::NotConfigured => ("setup", s.message.clone()),
        Phase::Idle => ("ok", format!("Up to date{}", synced(&s.last_sync))),
        Phase::Syncing => ("sync", "Syncing…".into()),
        Phase::Paused => ("paused", "Sync paused".into()),
        Phase::Offline => ("offline", "Server not reachable".into()),
        Phase::Error => ("error", "Needs attention".into()),
    }
}

fn file_items(s: &Status) -> Vec<FileItem> {
    s.files
        .iter()
        .map(|f| {
            let mut parts = vec![human_size(f.size)];
            if let Some(m) = f.modified_at {
                parts.push(format!("changed {} by {}", ago(m), f.modified_by));
            }
            if let Some(c) = f.created_at {
                parts.push(format!("created {}", date(c)));
            }
            let (state, error) = match &f.state {
                FileState::Synced => ("synced", String::new()),
                FileState::Pending => ("pending", String::new()),
                FileState::Error(e) => ("error", e.clone()),
            };
            FileItem { name: f.name.clone().into(), detail: parts.join(" · ").into(), state: state.into(), error: error.into() }
        })
        .collect()
}

fn notify(summary: &str, body: &str, icon: &str) {
    if let Err(e) = notify_rust::Notification::new().appname("Lockstep").summary(summary).body(body).icon(icon).show() {
        log::warn!("notification failed: {e}");
    }
}

fn main() -> anyhow::Result<()> {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("lockstep=info,warn")).init();
    let dirs = Dirs::new()?;
    std::fs::create_dir_all(&dirs.data)?;

    // Single instance.
    let lock = std::fs::File::create(dirs.data.join("lock"))?;
    if lock.try_lock().is_err() {
        eprintln!("Lockstep is already running.");
        return Ok(());
    }

    let icon_path = dirs.data.join("lockstep.png");
    std::fs::write(&icon_path, include_bytes!("../icons/lockstep-128.png"))?;
    let icon_path = icon_path.to_string_lossy().to_string();

    let ui = AppWindow::new()?;
    // Lets KDE match the window to lockstep.desktop (taskbar icon). Needs the backend that
    // AppWindow::new() starts, and must happen before the window is first shown.
    slint::set_xdg_app_id("lockstep")?;
    let status = engine::new_status();
    let (tx, rx) = mpsc::channel::<Msg>();

    // Settings fields from the saved config.
    let cfg = Config::load(&dirs);
    ui.set_server_url(cfg.server_url.clone().into());
    ui.set_device_name(if cfg.device_name.is_empty() { Config::default_device_name() } else { cfg.device_name.clone() }.into());
    let folder = if cfg.folder.as_os_str().is_empty() { Config::default_folder() } else { cfg.folder.clone() };
    ui.set_folder(folder.to_string_lossy().to_string().into());
    let logged_in = cfg.is_complete() && token::load(&dirs, &cfg.server_url).is_some();
    ui.set_logged_in(logged_in);

    let icon_theme_path = tray::install_icons(&dirs.data).unwrap_or_else(|e| {
        log::warn!("cannot write tray icons: {e}");
        String::new()
    });
    let tray = tray::Tray { kind: "offline", tooltip: "Starting…".into(), paused: cfg.paused, tx: tx.clone(), ui: ui.as_weak(), icon_theme_path }
        .spawn()
        .map_err(|e| anyhow::anyhow!("cannot create tray icon: {e}"))?;

    // Engine → UI + tray.
    let on_status: engine::OnStatus = {
        let status = status.clone();
        let ui = ui.as_weak();
        let tray = tray.clone();
        Box::new(move || {
            let s = status.lock().unwrap().clone();
            let (kind, title) = kind_and_title(&s);
            let detail = if matches!(s.phase, Phase::Error | Phase::Offline) { s.message.clone() } else { String::new() };
            let tooltip = if detail.is_empty() { title.clone() } else { format!("{title}\n{detail}") };
            let paused = s.config.paused;
            tray.update(|t| {
                t.kind = kind;
                t.tooltip = tooltip;
                t.paused = paused;
            });
            let items = file_items(&s);
            let _ = ui.upgrade_in_event_loop(move |w| {
                w.set_status_kind(kind.into());
                w.set_status_title(title.into());
                w.set_status_detail(detail.into());
                w.set_paused(paused);
                w.set_files(ModelRc::new(VecModel::from(items)));
            });
        })
    };
    let notifier: engine::Notify = {
        let icon = icon_path.clone();
        Box::new(move |s, b| notify(s, b, &icon))
    };
    let engine = Engine::new(Dirs::new()?, status.clone(), on_status, notifier, tx.clone(), rx);
    let engine_thread = std::thread::Builder::new().name("sync".into()).spawn(move || engine.run())?;

    wire_callbacks(&ui, &tx, status);

    if !logged_in {
        ui.set_page(1);
        ui.show()?;
    }
    slint::run_event_loop_until_quit()?;
    let _ = tx.send(Msg::Quit);
    let _ = engine_thread.join();
    tray.shutdown().wait();
    Ok(())
}

fn wire_callbacks(ui: &AppWindow, tx: &Sender<Msg>, status: SharedStatus) {
    let t = tx.clone();
    ui.on_sync_now(move || {
        let _ = t.send(Msg::SyncNow);
    });

    let (t, w) = (tx.clone(), ui.as_weak());
    ui.on_toggle_pause(move || {
        if let Some(w) = w.upgrade() {
            let _ = t.send(Msg::SetPaused(!w.get_paused()));
        }
    });

    let w = ui.as_weak();
    ui.on_open_folder(move || {
        if let Some(w) = w.upgrade() {
            let folder = PathBuf::from(w.get_folder().as_str());
            if let Err(e) = open::that_detached(&folder) {
                log::warn!("cannot open folder: {e}");
            }
        }
    });

    let t = tx.clone();
    ui.on_quit(move || {
        let _ = t.send(Msg::Quit);
        let _ = slint::quit_event_loop();
    });

    let (t, w) = (tx.clone(), ui.as_weak());
    ui.on_show_versions(move |name| {
        let Some(win) = w.upgrade() else { return };
        win.set_versions_file(name.clone());
        win.set_versions(ModelRc::new(VecModel::from(Vec::<VersionItem>::new())));
        win.set_versions_message("Loading…".into());
        win.set_page(2);
        let w2 = w.clone();
        let reply = Box::new(move |result: Result<Vec<api::Version>, String>| {
            let _ = w2.upgrade_in_event_loop(move |win| match result {
                Ok(versions) => {
                    let items: Vec<VersionItem> = versions
                        .iter()
                        .enumerate()
                        .map(|(i, v)| {
                            let when = Local
                                .timestamp_millis_opt(v.created_at)
                                .single()
                                .map(|t| t.format("%Y-%m-%d %H:%M:%S").to_string())
                                .unwrap_or_default();
                            let detail = if v.deleted {
                                format!("deleted by {}", v.device_name)
                            } else {
                                format!("{} · {}{}", v.device_name, human_size(v.size), if i == 0 { " · current" } else { "" })
                            };
                            VersionItem { id: v.id as i32, title: when.into(), detail: detail.into(), restorable: i > 0 && !v.deleted }
                        })
                        .collect();
                    win.set_versions_message(SharedString::default());
                    win.set_versions(ModelRc::new(VecModel::from(items)));
                }
                Err(e) => win.set_versions_message(format!("Cannot load versions: {e}").into()),
            });
        });
        let _ = t.send(Msg::LoadVersions { name: name.to_string(), reply });
    });

    let (t, w) = (tx.clone(), ui.as_weak());
    ui.on_restore(move |name, id| {
        let _ = t.send(Msg::Restore { name: name.to_string(), version: id as i64 });
        if let Some(w) = w.upgrade() {
            w.set_page(0);
        }
    });

    let (t, w) = (tx.clone(), ui.as_weak());
    ui.on_connect(move || {
        let Some(win) = w.upgrade() else { return };
        let url = win.get_server_url().trim().trim_end_matches('/').to_string();
        let device = win.get_device_name().trim().to_string();
        let folder = PathBuf::from(win.get_folder().trim());
        let password = win.get_password().to_string();
        let fail = |msg: &str| {
            win.set_settings_error(true);
            win.set_settings_message(msg.into());
        };
        if !(url.starts_with("http://") || url.starts_with("https://")) {
            return fail("The server URL must start with https:// (or http://).");
        }
        if device.is_empty() {
            return fail("Please enter a device name.");
        }
        if !folder.is_absolute() {
            return fail("The sync folder must be an absolute path.");
        }
        win.set_busy(true);
        win.set_settings_message("Connecting…".into());
        win.set_settings_error(false);
        let (t, w) = (t.clone(), w.clone());
        std::thread::spawn(move || {
            let result = (|| -> anyhow::Result<()> {
                let dirs = Dirs::new()?;
                let old = Config::load(&dirs);
                let cfg = Config { server_url: url.clone(), device_name: device.clone(), folder, ca_cert: old.ca_cert.clone(), paused: old.paused };
                let api = Api::new(&url, None, cfg.ca_cert.as_deref())?;
                if !password.is_empty() {
                    let tok = api.login(&password, &device)?;
                    token::store(&dirs, &url, &tok)?;
                } else if token::load(&dirs, &url).is_none() {
                    anyhow::bail!("Please enter the server password.");
                }
                cfg.save(&dirs)?;
                Ok(())
            })();
            let _ = t.send(Msg::Reload);
            let _ = w.upgrade_in_event_loop(move |win| {
                win.set_busy(false);
                match result {
                    Ok(()) => {
                        win.set_password(SharedString::default());
                        win.set_logged_in(true);
                        win.set_settings_error(false);
                        win.set_settings_message("Connected.".into());
                        win.set_page(0);
                    }
                    Err(e) => {
                        win.set_settings_error(true);
                        win.set_settings_message(e.to_string().into());
                    }
                }
            });
        });
    });

    let (t, w) = (tx.clone(), ui.as_weak());
    ui.on_logout(move || {
        let dirs = match Dirs::new() {
            Ok(d) => d,
            Err(_) => return,
        };
        let cfg = Config::load(&dirs);
        if let Some(tok) = token::load(&dirs, &cfg.server_url)
            && let Ok(api) = Api::new(&cfg.server_url, Some(tok), cfg.ca_cert.as_deref()) {
                let _ = api.logout();
            }
        token::delete(&dirs, &cfg.server_url);
        let _ = t.send(Msg::Reload);
        if let Some(w) = w.upgrade() {
            w.set_logged_in(false);
            w.set_settings_error(false);
            w.set_settings_message("Logged out.".into());
        }
    });

    // Keep status live: re-render relative times once a minute.
    let timer = Rc::new(slint::Timer::default());
    let w = ui.as_weak();
    timer.start(slint::TimerMode::Repeated, std::time::Duration::from_secs(60), move || {
        if let Some(w) = w.upgrade() {
            let s = status.lock().unwrap().clone();
            w.set_files(ModelRc::new(VecModel::from(file_items(&s))));
        }
    });
    std::mem::forget(timer);
}
