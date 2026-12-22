//! Karttaki resimler: küçük PNG'ler, `data:` adresi olarak karta gömülür.

use eframe::egui::Color32;

use crate::engine::{Screen, Status};
use crate::theme::{self, DESK, ROOM, TRACK};

/// Çizim noktası başına piksel: kart yüksek DPI'da da pürüzsüz kalsın.
const SCALE: f32 = 2.0;

type Rgb = [f32; 3];

fn rgb(c: Color32) -> Rgb {
    [c.r() as f32, c.g() as f32, c.b() as f32]
}

struct Canvas {
    w: usize,
    h: usize,
    px: Vec<Rgb>,
}

impl Canvas {
    fn new(w: f32, h: f32) -> Self {
        let (w, h) = ((w * SCALE) as usize, (h * SCALE) as usize);
        Self { w, h, px: vec![rgb(ROOM); w * h] }
    }

    /// Her piksele `color` rengini `cover(x, y)` kadar karıştırır (0–1, koordinatlar mantıksal).
    fn paint(&mut self, color: Color32, cover: impl Fn(f32, f32) -> f32) {
        let c = rgb(color);
        for (i, p) in self.px.iter_mut().enumerate() {
            let a = cover(((i % self.w) as f32 + 0.5) / SCALE, ((i / self.w) as f32 + 0.5) / SCALE).clamp(0.0, 1.0);
            if a > 0.0 {
                *p = std::array::from_fn(|k| p[k] + (c[k] - p[k]) * a);
            }
        }
    }

    fn glow(&mut self, color: Color32, (cx, cy): (f32, f32), rx: f32, ry: f32, strength: f32) {
        self.paint(color, |x, y| {
            let d = ((x - cx) / rx).hypot((y - cy) / ry);
            strength * (1.0 - d).max(0.0).powi(2)
        });
    }

    fn rounded(&mut self, color: Color32, [l, t, r, b]: [f32; 4], radius: f32) {
        self.paint(color, |x, y| rounded_cover(x, y, [l, t, r, b], radius));
    }

    fn url(&self) -> String {
        let bytes: Vec<u8> = self.px.iter().flat_map(|p| p.map(|v| v.round() as u8)).collect();
        data_url(&png(self.w as u32, self.h as u32, png::ColorType::Rgb, &bytes))
    }
}

/// Yuvarlak köşeli dikdörtgenin kenarı yumuşatılmış kapsaması.
fn rounded_cover(x: f32, y: f32, [l, t, r, b]: [f32; 4], radius: f32) -> f32 {
    let dx = (l + radius - x).max(x - (r - radius));
    let dy = (t + radius - y).max(y - (b - radius));
    let d = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - radius;
    (0.5 - d * SCALE).clamp(0.0, 1.0)
}

/// Kartın tamamı: loş oda ve (`desk` verilirse) masadaki ekranlar.
/// `desk`: ekranların sığacağı alan [sol, üst, sağ, masa çizgisi].
pub fn room(w: f32, h: f32, level: f32, screens: &[Screen], desk: Option<[f32; 4]>) -> String {
    let mut c = Canvas::new(w, h);
    let k = level / 100.0;
    let light = theme::light(80.0);
    let Some([l, t, r, ground]) = desk.filter(|_| !screens.is_empty()) else {
        c.glow(light, (w * 0.9, 0.0), w * 0.9, h * 1.2, 0.35 * k);
        return c.url();
    };

    // Gerçek masaüstü dizilişini alana sığdır.
    let edge = |i: usize, f: fn(i32, i32) -> i32| screens.iter().map(|s| s.rect[i]).reduce(f).unwrap_or(0) as f32;
    let (x0, y0, x1, y1) = (edge(0, i32::min), edge(1, i32::min), edge(2, i32::max), edge(3, i32::max));
    let bottom = ground - 6.0;
    let scale = ((r - l) / (x1 - x0).max(1.0)).min((bottom - t) / (y1 - y0).max(1.0));
    let ox = (l + r) / 2.0 - (x1 - x0) * scale / 2.0;
    let oy = bottom - (y1 - y0) * scale;
    let shapes: Vec<([f32; 4], f32)> = screens
        .iter()
        .map(|s| {
            let [a, b, c, d] = s.rect.map(|v| v as f32);
            let at = [ox + (a - x0) * scale + 2.0, oy + (b - y0) * scale + 2.0, ox + (c - x0) * scale - 2.0, oy + (d - y0) * scale - 2.0];
            (at, if s.status == Status::Ready { s.value } else { 0.0 })
        })
        .collect();

    // Önce bütün ışıklar, sonra ekranlar: komşunun ışığı ekranın üstüne düşmesin.
    for (at, v) in &shapes {
        let (cx, cy, rw) = ((at[0] + at[2]) / 2.0, (at[1] + at[3]) / 2.0, at[2] - at[0]);
        c.glow(light, (cx, cy), rw * 1.25, rw * 1.0, 0.42 * v / 100.0);
        if bottom - at[3] < 6.0 {
            c.glow(light, (cx, ground), rw * 0.75, 11.0, 0.75 * v / 100.0);
            c.rounded(DESK, [cx - 2.5, at[3] - 1.0, cx + 2.5, ground], 0.5);
            c.rounded(TRACK, [cx - 10.0, ground - 1.5, cx + 10.0, ground + 0.5], 1.0);
        }
    }
    c.rounded(DESK, [l, ground, r, ground + 0.8], 0.4);
    for (at, v) in &shapes {
        let [a, b, x, y] = *at;
        c.rounded(TRACK, [a - 0.7, b - 0.7, x + 0.7, y + 0.7], 4.2);
        c.rounded(theme::light(*v), *at, 3.5);
    }
    c.url()
}

/// Işık çubuğunun bir basamağı: saydam zeminde yuvarlak köşeli dikdörtgen.
pub fn step(w: f32, h: f32, color: Color32, alpha: f32) -> String {
    let (pw, ph) = ((w * SCALE) as usize, (h * SCALE) as usize);
    let mut px = Vec::with_capacity(pw * ph * 4);
    for i in 0..pw * ph {
        let (x, y) = (((i % pw) as f32 + 0.5) / SCALE, ((i / pw) as f32 + 0.5) / SCALE);
        let a = rounded_cover(x, y, [1.5, 0.5, w - 1.5, h - 0.5], 4.0) * alpha;
        px.extend([color.r(), color.g(), color.b(), (a * 255.0) as u8]);
    }
    data_url(&png(pw as u32, ph as u32, png::ColorType::Rgba, &px))
}

pub fn png(w: u32, h: u32, kind: png::ColorType, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut e = png::Encoder::new(&mut out, w, h);
    e.set_color(kind);
    e.set_depth(png::BitDepth::Eight);
    // Belleğe yazım ve boyutlar veriyle uyumlu: hata beklenmez, olursa resim boş kalır.
    match e.write_header().and_then(|mut f| f.write_image_data(data)) {
        Ok(()) => out,
        Err(_) => Vec::new(),
    }
}

/// `data:image/png;base64,…`
fn data_url(png: &[u8]) -> String {
    const A: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut s = String::from("data:image/png;base64,");
    for c in png.chunks(3) {
        let n = u32::from_be_bytes([0, c[0], *c.get(1).unwrap_or(&0), *c.get(2).unwrap_or(&0)]);
        for i in 0..4 {
            s.push(if i <= c.len() { A[(n >> (18 - 6 * i)) as usize & 63] as char } else { '=' });
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64() {
        for (g, b) in [("f", "Zg=="), ("fo", "Zm8="), ("foo", "Zm9v"), ("foobar", "Zm9vYmFy")] {
            assert_eq!(data_url(g.as_bytes()).rsplit(',').next(), Some(b));
        }
    }
}
