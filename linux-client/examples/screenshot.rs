//! Renders the window pages with sample data into PNGs (no display needed).
//! Usage: cargo run --example screenshot -- <out-dir>
use std::rc::Rc;

use slint::platform::software_renderer::{MinimalSoftwareWindow, PremultipliedRgbaColor, RepaintBufferType};
use slint::platform::{Platform, WindowAdapter};
use slint::{ComponentHandle, ModelRc, PhysicalSize, VecModel};

slint::include_modules!();

struct Offscreen(Rc<MinimalSoftwareWindow>);
impl Platform for Offscreen {
    fn create_window_adapter(&self) -> Result<Rc<dyn WindowAdapter>, slint::PlatformError> {
        Ok(self.0.clone())
    }
}

const W: u32 = 400;
const H: u32 = 540;
const SCALE: f32 = 1.5;

fn save(window: &MinimalSoftwareWindow, path: &str) {
    let (w, h) = ((W as f32 * SCALE) as u32, (H as f32 * SCALE) as u32);
    let mut buf = vec![PremultipliedRgbaColor::default(); (w * h) as usize];
    window.request_redraw();
    window.draw_if_needed(|r| {
        r.render(&mut buf, w as usize);
    });
    let mut rgba = Vec::with_capacity(buf.len() * 4);
    for p in &buf {
        // composite over white
        let a = p.alpha as u16;
        let c = |v: u8| (v as u16 + (255 - a)).min(255) as u8;
        rgba.extend_from_slice(&[c(p.red), c(p.green), c(p.blue), 255]);
    }
    let file = std::fs::File::create(path).unwrap();
    let mut enc = png::Encoder::new(std::io::BufWriter::new(file), w, h);
    enc.set_color(png::ColorType::Rgba);
    enc.set_depth(png::BitDepth::Eight);
    enc.write_header().unwrap().write_image_data(&rgba).unwrap();
    println!("wrote {path}");
}

fn main() {
    let out = std::env::args().nth(1).unwrap_or_else(|| ".".into());
    let window = MinimalSoftwareWindow::new(RepaintBufferType::NewBuffer);
    window.set_size(PhysicalSize::new((W as f32 * SCALE) as u32, (H as f32 * SCALE) as u32));
    window.dispatch_event(slint::platform::WindowEvent::ScaleFactorChanged { scale_factor: SCALE });
    slint::platform::set_platform(Box::new(Offscreen(window.clone()))).unwrap();

    let ui = AppWindow::new().unwrap();
    ui.show().unwrap();

    ui.set_status_kind("ok".into());
    ui.set_status_title("Up to date · synced 21:14".into());
    ui.set_files(ModelRc::new(VecModel::from(vec![
        FileItem { name: "Passwords.kdbx".into(), detail: "24 KB · changed 3 min ago by pixel-7a · created 2026-12-20".into(), state: "synced".into(), error: "".into() },
        FileItem { name: "Recovery codes.txt".into(), detail: "2 KB · changed today 09:12 by laptop · created 2026-11-02".into(), state: "synced".into(), error: "".into() },
        FileItem { name: "Work.kdbx".into(), detail: "".into(), state: "error".into(), error: "not uploaded, the local file looks damaged: File ends inside a data block".into() },
    ])));
    save(&window, &format!("{out}/linux-files.png"));

    ui.set_page(1);
    ui.set_server_url("https://lockstep.home.lan".into());
    ui.set_device_name("laptop".into());
    ui.set_folder("/home/jonas/Lockstep".into());
    ui.set_logged_in(true);
    ui.set_settings_message("Connected.".into());
    save(&window, &format!("{out}/linux-settings.png"));

    ui.set_page(2);
    ui.set_versions_file("Passwords.kdbx".into());
    ui.set_versions(ModelRc::new(VecModel::from(vec![
        VersionItem { id: 7, title: "2026-12-20 21:11:40".into(), detail: "pixel-7a · 24 KB · current".into(), restorable: false },
        VersionItem { id: 6, title: "2026-12-20 18:02:13".into(), detail: "laptop · 24 KB".into(), restorable: true },
        VersionItem { id: 5, title: "2026-12-19 22:47:01".into(), detail: "laptop · 23 KB".into(), restorable: true },
    ])));
    save(&window, &format!("{out}/linux-versions.png"));
}
