//! Görsel dil: loş bir oda. Kontroller Windows vurgu rengini, ekranlar gerçek ışığı taşır.

use std::sync::Arc;

use eframe::egui::{self, Color32, FontData, FontDefinitions, FontFamily, FontId};

pub const ROOM: Color32 = Color32::from_rgb(0x23, 0x21, 0x20);
pub const DESK: Color32 = Color32::from_rgb(0x3D, 0x39, 0x36);
pub const TRACK: Color32 = Color32::from_rgb(0x5C, 0x57, 0x53);
pub const KNOB: Color32 = Color32::from_rgb(0x45, 0x45, 0x45);
pub const TEXT: Color32 = Color32::from_rgb(0xFB, 0xF8, 0xF4);
pub const TEXT_DIM: Color32 = Color32::from_rgb(0xB4, 0xAC, 0xA5);
const INK: Color32 = Color32::from_rgb(0x1E, 0x17, 0x10);
const SCREEN_OFF: Color32 = Color32::from_rgb(0x15, 0x13, 0x12);
const SCREEN_MID: Color32 = Color32::from_rgb(0xB0, 0x7C, 0x4C);
const SCREEN_ON: Color32 = Color32::from_rgb(0xFF, 0xF3, 0xDF);

/// Verilen parlaklıkta (0–100) bir ekranın yaydığı ışığın rengi: kor, kehribar, gün ışığı.
pub fn light(level: f32) -> Color32 {
    let k = (level / 100.0).clamp(0.0, 1.0);
    if k < 0.5 {
        SCREEN_OFF.lerp_to_gamma(SCREEN_MID, k * 2.0)
    } else {
        SCREEN_MID.lerp_to_gamma(SCREEN_ON, k * 2.0 - 1.0)
    }
}

/// O ışığın üzerinde en iyi okunan yazı rengi.
pub fn ink_on_light(level: f32) -> Color32 {
    if level > 40.0 { INK } else { TEXT }
}

pub fn regular(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}
pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semibold".into()))
}

/// Segoe UI'yi yükler; bulunamazsa gömülü yazı tipi kalır.
pub fn install_fonts(ctx: &egui::Context) {
    let dir = std::path::PathBuf::from(std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into())).join("Fonts");
    let mut fonts = FontDefinitions::default();
    let mut names = fonts.families[&FontFamily::Proportional].clone();
    for (family, file) in [
        (FontFamily::Proportional, "segoeui.ttf"),
        (FontFamily::Name("semibold".into()), "seguisb.ttf"),
    ] {
        if let Ok(bytes) = std::fs::read(dir.join(file)) {
            fonts.font_data.insert(file.into(), Arc::new(FontData::from_owned(bytes)));
            names.insert(0, file.into());
        }
        fonts.families.insert(family, names.clone());
    }
    ctx.set_fonts(fonts);
}

// ------------------------------------------------------------------ tepsi ikonu

fn seg_dist(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let (vx, vy) = (bx - ax, by - ay);
    let (wx, wy) = (px - ax, py - ay);
    let t = ((wx * vx + wy * vy) / (vx * vx + vy * vy)).clamp(0.0, 1.0);
    (wx - vx * t).hypot(wy - vy * t)
}

/// Güneş ikonu: `level` (0–100) kadar ışın yanar, kalanlar soluk kalır.
/// Tepside parlaklığı bir bakışta okumaya yarar.
pub fn sun_rgba(size: u32, level: f32, color: [u8; 3]) -> Vec<u8> {
    let s = size as f32;
    let c = s / 2.0;
    let (r1, r2) = (s * 0.335, s * 0.455);
    let ray_w = (s * 0.085).max(1.2);
    let lit = (level / 100.0 * 8.0).ceil().clamp(1.0, 8.0) as usize;
    let coverage = |d: f32| (0.5 - d).clamp(0.0, 1.0); // kenar yumuşatma

    let mut out = Vec::with_capacity((size * size * 4) as usize);
    for y in 0..size {
        for x in 0..size {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let mut a = coverage((px - c).hypot(py - c) - s * 0.20);
            for i in 0..8 {
                let ang = i as f32 * std::f32::consts::TAU / 8.0 - std::f32::consts::FRAC_PI_2;
                let (dy, dx) = ang.sin_cos();
                let d = seg_dist(px, py, c + dx * r1, c + dy * r1, c + dx * r2, c + dy * r2) - ray_w / 2.0;
                a = a.max(coverage(d) * if i < lit { 1.0 } else { 0.32 });
            }
            out.extend([color[0], color[1], color[2], (a * 255.0).round() as u8]);
        }
    }
    out
}
