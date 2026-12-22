//! Lumen — Windows Hızlı Ayarlar parlaklık sürgüsünü tüm ekranlara yayan parlaklık kontrolcüsü.
//!
//! Kullanım:
//!   lumen.exe            paneli açarak başlar
//!   lumen.exe --tray     yalnızca tepside başlar (Windows açılışı için)
//!   lumen.exe --probe    ekranları ve DDC/CI / WMI desteğini konsola yazar
//!   lumen.exe --widget-ekle | --widget-kaldir    Windows widget'ını kurar / kaldırır

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app;
mod config;
mod ddc;
mod engine;
mod keys;
mod link;
mod monitors;
mod sys;
mod theme;
mod tray;
mod widget;
mod widgets;
mod wmi_brightness;

use std::sync::Arc;

use eframe::egui;

fn main() -> eframe::Result {
    let args: Vec<String> = std::env::args().skip(1).collect();

    if args.iter().any(|a| a == "--probe") {
        sys::attach_parent_console();
        probe();
        return Ok(());
    }

    let widget_job: Option<fn() -> Result<(), String>> = match args.first().map(String::as_str) {
        Some("--widget") => {
            let _ = widget::run(); // Windows widget panosu başlattı
            return Ok(());
        }
        Some("--widget-ekle") => Some(widget::setup::install),
        Some("--widget-kaldir") => Some(widget::setup::remove),
        _ => None,
    };
    if let Some(job) = widget_job {
        sys::attach_parent_console();
        let result = job();
        println!("{}", result.as_ref().err().map_or("Tamam.", String::as_str));
        std::process::exit(result.is_err() as i32);
    }

    let start_hidden = args.iter().any(|a| a == "--tray");
    let Some(guard) = sys::acquire_single_instance() else {
        // Zaten çalışıyor: mevcut pencereyi öne getir.
        sys::signal_existing_instance();
        return Ok(());
    };

    let icon = egui::IconData { rgba: theme::sun_rgba(64, 100.0, sys::accent_color()), width: 64, height: 64 };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Lumen")
            .with_inner_size([app::W, app::H])
            .with_decorations(false)
            .with_resizable(false)
            .with_taskbar(false)
            .with_always_on_top()
            .with_visible(false)
            .with_active(!start_hidden) // tepside başlarken odağı çalmasın
            .with_icon(Arc::new(icon)),
        ..Default::default()
    };

    eframe::run_native(
        "Lumen",
        options,
        Box::new(move |cc| Ok(Box::new(app::LumenApp::new(cc, start_hidden, guard)))),
    )
}

fn probe() {
    use monitors::Kind;
    println!("Lumen tanılama\n");
    let list = monitors::enumerate();
    if list.is_empty() {
        println!("Aktif ekran bulunamadı.");
    }
    // Hızlı Ayarlar sürgüsünün kaynağı: dahili panel masaüstünde olmasa da WMI'de yaşar.
    if !list.iter().any(|m| m.kind == Kind::Internal) {
        let s = match wmi_brightness::InternalPanel::open("") {
            Some(p) => match p.read() {
                Some(v) => format!("WMI  %{v}  ({}, masaüstünde kapalı)", p.instance()),
                None => format!("WMI  okunamadı  ({})", p.instance()),
            },
            None => "WMI  yok: Hızlı Ayarlar sürgüsü bu cihazda bulunmuyor".into(),
        };
        println!("[{:6}] {:<22} {s}", "windows", "Windows parlaklığı");
    }
    for m in list {
        let (kind, reading) = match m.kind {
            Kind::Internal => {
                let r = wmi_brightness::InternalPanel::open(&m.instance_prefix)
                    .map(|p| (p.instance().to_string(), p.read()));
                let s = match r {
                    Some((inst, Some(v))) => format!("WMI  %{v}  ({inst})"),
                    Some((inst, None)) => format!("WMI  okunamadı  ({inst})"),
                    None => "WMI  desteklenmiyor".into(),
                };
                ("dahili", s)
            }
            Kind::External => {
                let s = match ddc::PhysicalMonitor::open(m.hmonitor, m.phys_index).and_then(|p| p.read()) {
                    Some((cur, max)) => format!("DDC/CI  {cur}/{max}  (%{:.0})", cur as f32 * 100.0 / max as f32),
                    None => "DDC/CI  yanıt yok".into(),
                };
                ("harici", s)
            }
        };
        println!("[{kind:6}] {:<22} {reading}", m.name);
        println!("         anahtar: {}", m.key);
    }
}
