//! KDE / StatusNotifierItem tray icon.
use std::sync::mpsc::Sender;

use ksni::menu::{MenuItem, StandardItem};
use slint::ComponentHandle;

use crate::engine::Msg;
use crate::AppWindow;

pub struct Tray {
    pub kind: &'static str,
    pub tooltip: String,
    pub paused: bool,
    pub tx: Sender<Msg>,
    pub ui: slint::Weak<AppWindow>,
    /// Icon theme dir with the monochrome SVGs (see `install_icons`).
    pub icon_theme_path: String,
}

const MONO_ICONS: [(&str, &str); 5] = [
    ("ok", include_str!("../icons/tray/lockstep-ok.svg")),
    ("sync", include_str!("../icons/tray/lockstep-sync.svg")),
    ("error", include_str!("../icons/tray/lockstep-error.svg")),
    ("paused", include_str!("../icons/tray/lockstep-paused.svg")),
    ("offline", include_str!("../icons/tray/lockstep-offline.svg")),
];

/// Writes the monochrome tray icons as a small icon theme to `<data>/icons` and returns that path.
/// The SVGs use KDE's color-scheme stylesheet, so Plasma draws them in the panel's text color.
/// (Plasma derives the app name from the path, which therefore must end in `lockstep/icons`.)
pub fn install_icons(data_dir: &std::path::Path) -> std::io::Result<String> {
    let base = data_dir.join("icons");
    let dir = base.join("hicolor/scalable/status");
    std::fs::create_dir_all(&dir)?;
    for (kind, svg) in MONO_ICONS {
        std::fs::write(dir.join(format!("lockstep-{kind}.svg")), svg)?;
    }
    Ok(base.to_string_lossy().into_owned())
}

fn icon_name(kind: &str) -> String {
    let kind = if MONO_ICONS.iter().any(|(k, _)| *k == kind) { kind } else { "offline" };
    format!("lockstep-{kind}")
}

fn icon(kind: &str) -> Vec<ksni::Icon> {
    macro_rules! set {
        ($k:literal) => {
            [
                &include_bytes!(concat!("../icons/tray-", $k, "-22.png"))[..],
                &include_bytes!(concat!("../icons/tray-", $k, "-32.png"))[..],
                &include_bytes!(concat!("../icons/tray-", $k, "-48.png"))[..],
                &include_bytes!(concat!("../icons/tray-", $k, "-64.png"))[..],
            ]
        };
    }
    let pngs = match kind {
        "ok" => set!("ok"),
        "sync" => set!("sync"),
        "error" => set!("error"),
        "paused" => set!("paused"),
        _ => set!("offline"),
    };
    pngs.iter().filter_map(|png| decode_argb(png)).collect()
}

/// PNG (RGBA) → ARGB32 in network byte order, as the SNI spec wants.
fn decode_argb(png_data: &[u8]) -> Option<ksni::Icon> {
    let mut decoder = png::Decoder::new(std::io::Cursor::new(png_data));
    decoder.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
    let mut reader = decoder.read_info().ok()?;
    let mut buf = vec![0; reader.output_buffer_size()?];
    let info = reader.next_frame(&mut buf).ok()?;
    if info.color_type != png::ColorType::Rgba {
        return None;
    }
    let mut data = Vec::with_capacity(buf.len());
    for px in buf[..info.buffer_size()].as_chunks::<4>().0 {
        data.extend_from_slice(&[px[3], px[0], px[1], px[2]]);
    }
    Some(ksni::Icon { width: info.width as i32, height: info.height as i32, data })
}

pub fn show_window(ui: &slint::Weak<AppWindow>, toggle: bool) {
    let _ = ui.upgrade_in_event_loop(move |w| {
        if toggle && w.window().is_visible() {
            let _ = w.hide();
        } else {
            w.set_page(0);
            let _ = w.show();
        }
    });
}

impl ksni::Tray for Tray {
    fn id(&self) -> String {
        "lockstep".into()
    }

    fn title(&self) -> String {
        "Lockstep".into()
    }

    fn category(&self) -> ksni::Category {
        ksni::Category::ApplicationStatus
    }

    fn status(&self) -> ksni::Status {
        if self.kind == "error" {
            ksni::Status::NeedsAttention
        } else {
            ksni::Status::Active
        }
    }

    fn icon_theme_path(&self) -> String {
        self.icon_theme_path.clone()
    }

    fn icon_name(&self) -> String {
        icon_name(self.kind)
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        icon(self.kind)
    }

    fn attention_icon_name(&self) -> String {
        icon_name("error")
    }

    fn attention_icon_pixmap(&self) -> Vec<ksni::Icon> {
        icon("error")
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip { title: "Lockstep".into(), description: self.tooltip.clone(), icon_name: String::new(), icon_pixmap: Vec::new() }
    }

    fn activate(&mut self, _x: i32, _y: i32) {
        show_window(&self.ui, true);
    }

    fn secondary_activate(&mut self, _x: i32, _y: i32) {
        let _ = self.tx.send(Msg::SyncNow);
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        vec![
            StandardItem { label: "Open Lockstep".into(), activate: Box::new(|t: &mut Self| show_window(&t.ui, false)), ..Default::default() }.into(),
            StandardItem {
                label: "Open folder".into(),
                icon_name: "folder".into(),
                activate: Box::new(|t: &mut Self| {
                    let _ = t.ui.upgrade_in_event_loop(|w| w.invoke_open_folder());
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Sync now".into(),
                icon_name: "view-refresh".into(),
                activate: Box::new(|t: &mut Self| {
                    let _ = t.tx.send(Msg::SyncNow);
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: if self.paused { "Resume sync".into() } else { "Pause sync".into() },
                icon_name: if self.paused { "media-playback-start".into() } else { "media-playback-pause".into() },
                activate: Box::new(|t: &mut Self| {
                    let _ = t.tx.send(Msg::SetPaused(!t.paused));
                }),
                ..Default::default()
            }
            .into(),
            MenuItem::Separator,
            StandardItem {
                label: "Settings…".into(),
                icon_name: "configure".into(),
                activate: Box::new(|t: &mut Self| {
                    let _ = t.ui.upgrade_in_event_loop(|w| {
                        w.set_page(1);
                        let _ = w.show();
                    });
                }),
                ..Default::default()
            }
            .into(),
            StandardItem {
                label: "Quit".into(),
                icon_name: "application-exit".into(),
                activate: Box::new(|t: &mut Self| {
                    let _ = t.ui.upgrade_in_event_loop(|w| w.invoke_quit());
                }),
                ..Default::default()
            }
            .into(),
        ]
    }
}
