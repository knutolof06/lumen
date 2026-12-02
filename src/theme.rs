//! Görsel dil: Windows 11 Hızlı Ayarlar'ın koyu flyout'u + kullanıcının vurgu rengi.

use std::sync::Arc;

use eframe::egui::{self, Color32, FontData, FontDefinitions, FontFamily, FontId};

#[derive(Clone)]
pub struct Theme {
    pub accent: Color32,
    pub bg: Color32,
    pub footer: Color32,
    pub card: Color32,
    pub card_hover: Color32,
    pub border: Color32,
    pub text: Color32,
    pub text_dim: Color32,
    pub text_faint: Color32,
    pub track: Color32,
    pub thumb: Color32,
    pub has_icons: bool,
}

impl Theme {
    pub fn new(accent: [u8; 3], has_icons: bool) -> Self {
        let a = Color32::from_rgb(accent[0], accent[1], accent[2]);
        Self {
            accent: a,
            bg: Color32::from_rgb(0x24, 0x24, 0x24),
            footer: Color32::from_rgb(0x1C, 0x1C, 0x1C),
            card: Color32::from_rgb(0x2D, 0x2D, 0x2D),
            card_hover: Color32::from_rgb(0x32, 0x32, 0x32),
            border: Color32::from_rgb(0x38, 0x38, 0x38),
            text: Color32::from_rgb(0xFF, 0xFF, 0xFF),
            text_dim: Color32::from_rgb(0xC5, 0xC5, 0xC5),
            text_faint: Color32::from_rgb(0x8A, 0x8A, 0x8A),
            track: Color32::from_rgb(0x9A, 0x9A, 0x9A),
            thumb: Color32::from_rgb(0x45, 0x45, 0x45),
            has_icons,
        }
    }
}

pub fn regular(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}
pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semibold".into()))
}
pub fn light(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("light".into()))
}
pub fn icon(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("icons".into()))
}

/// Segoe Fluent Icons kod noktaları (Hızlı Ayarlar'daki simgelerin aynısı).
pub mod ic {
    pub const MONITOR: &str = "\u{E7F4}";
    pub const LINK: &str = "\u{E71B}";
    pub const PIN: &str = "\u{E718}";
    pub const PINNED: &str = "\u{E840}";
    pub const CLOSE: &str = "\u{E8BB}";
    pub const REFRESH: &str = "\u{E72C}";
    pub const CHEVRON_DOWN: &str = "\u{E70D}";
    pub const CHEVRON_UP: &str = "\u{E70E}";
    pub const MOON: &str = "\u{E708}";
    pub const MOVIE: &str = "\u{E714}";
    pub const READ: &str = "\u{E736}";
    pub const SUN: &str = "\u{E706}";
    pub const WARNING: &str = "\u{E7BA}";
    pub const POWER: &str = "\u{E7E8}";
}

fn read_font(dir: &std::path::Path, names: &[&str]) -> Option<Vec<u8>> {
    names.iter().find_map(|n| std::fs::read(dir.join(n)).ok())
}

/// Sistem fontlarını yükler. Fluent ikon fontu bulunduysa `true` döner.
pub fn install_fonts(ctx: &egui::Context) -> bool {
    let windir = std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into());
    let dir = std::path::PathBuf::from(windir).join("Fonts");
    let mut fonts = FontDefinitions::default();

    let mut add = |key: &str, files: &[&str], family: FontFamily, primary: bool| -> bool {
        let Some(bytes) = read_font(&dir, files) else { return false };
        fonts.font_data.insert(key.to_owned(), Arc::new(FontData::from_owned(bytes)));
        let list = fonts.families.entry(family).or_default();
        if primary {
            list.insert(0, key.to_owned());
        } else {
            list.push(key.to_owned());
        }
        true
    };

    add("segoe", &["segoeui.ttf"], FontFamily::Proportional, true);
    let has_icons = add("icons", &["SegoeIcons.ttf", "segmdl2.ttf"], FontFamily::Name("icons".into()), true);
    let sb = add("segoe-sb", &["seguisb.ttf", "segoeuib.ttf"], FontFamily::Name("semibold".into()), true);
    let lt = add("segoe-light", &["segoeuil.ttf", "segoeuisl.ttf"], FontFamily::Name("light".into()), true);

    // Her ailenin bir yedeği olsun (eksik font = panik yerine varsayılan yazı).
    let fallback: Vec<String> = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    for (fam, ok) in [("semibold", sb), ("light", lt), ("icons", has_icons)] {
        let list = fonts.families.entry(FontFamily::Name(fam.into())).or_default();
        if !ok || fam != "icons" {
            list.extend(fallback.iter().cloned());
        }
    }

    ctx.set_fonts(fonts);
    has_icons
}

// ------------------------------------------------------------------ ikon çizimi

/// İşaretli uzaklık alanından kenar yumuşatmalı kapsama.
fn coverage(d: f32) -> f32 {
    (0.5 - d).clamp(0.0, 1.0)
}

fn seg_dist(px: f32, py: f32, ax: f32, ay: f32, bx: f32, by: f32) -> f32 {
    let (vx, vy) = (bx - ax, by - ay);
    let (wx, wy) = (px - ax, py - ay);
    let t = ((wx * vx + wy * vy) / (vx * vx + vy * vy)).clamp(0.0, 1.0);
    let (dx, dy) = (wx - vx * t, wy - vy * t);
    (dx * dx + dy * dy).sqrt()
}

/// Güneş ikonu: `level` (0–100) kadar ışın yanar, kalanlar soluk kalır.
/// Tray'de parlaklığı bir bakışta okumaya yarar.
pub fn sun_rgba(size: u32, level: f32, color: [u8; 3]) -> Vec<u8> {
    let s = size as f32;
    let c = s / 2.0;
    let disk_r = s * 0.20;
    let (r1, r2) = (s * 0.335, s * 0.455);
    let ray_w = (s * 0.085).max(1.2);
    let lit = ((level / 100.0) * 8.0).ceil().clamp(1.0, 8.0) as usize;

    let mut out = vec![0u8; (size * size * 4) as usize];
    for y in 0..size {
        for x in 0..size {
            let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
            let d = ((px - c).powi(2) + (py - c).powi(2)).sqrt() - disk_r;
            let mut a = coverage(d);
            for i in 0..8 {
                let ang = (i as f32) * std::f32::consts::TAU / 8.0 - std::f32::consts::FRAC_PI_2;
                let (dx, dy) = (ang.cos(), ang.sin());
                let dist = seg_dist(px, py, c + dx * r1, c + dy * r1, c + dx * r2, c + dy * r2) - ray_w / 2.0;
                let strength = if i < lit { 1.0 } else { 0.32 };
                a = a.max(coverage(dist) * strength);
            }
            let o = ((y * size + x) * 4) as usize;
            out[o] = color[0];
            out[o + 1] = color[1];
            out[o + 2] = color[2];
            out[o + 3] = (a * 255.0).round() as u8;
        }
    }
    out
}
