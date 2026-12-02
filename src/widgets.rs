//! Elle çizilmiş Windows 11 tarzı bileşenler.

use std::f32::consts::{FRAC_PI_2, TAU};

use eframe::egui::{
    self, Align2, Color32, Event, Id, Mesh, MouseWheelUnit, Painter, Pos2, Rect, Response, Sense,
    Shape, Stroke, Ui, pos2, text::LayoutJob, vec2,
};

use crate::theme::{self, Theme};

pub fn with_alpha(c: Color32, a: f32) -> Color32 {
    let [r, g, b, _] = c.to_srgba_unmultiplied();
    Color32::from_rgba_unmultiplied(r, g, b, (a.clamp(0.0, 1.0) * 255.0) as u8)
}

pub fn lerp_color(a: Color32, b: Color32, t: f32) -> Color32 {
    let t = t.clamp(0.0, 1.0);
    let (a, b) = (a.to_srgba_unmultiplied(), b.to_srgba_unmultiplied());
    let m = |i: usize| (a[i] as f32 + (b[i] as f32 - a[i] as f32) * t).round() as u8;
    Color32::from_rgba_unmultiplied(m(0), m(1), m(2), m(3))
}

/// Tek satır, sığmazsa "…" ile kesilen metin. Çizilen genişliği döndürür.
pub fn text_trunc(p: &Painter, pos: Pos2, text: &str, font: egui::FontId, color: Color32, max_w: f32) -> f32 {
    let mut job = LayoutJob::single_section(
        text.to_owned(),
        egui::TextFormat { font_id: font, color, ..Default::default() },
    );
    job.wrap = egui::text::TextWrapping {
        max_width: max_w.max(10.0),
        max_rows: 1,
        break_anywhere: true,
        overflow_character: Some('…'),
    };
    let g = p.layout_job(job);
    let w = g.size().x;
    p.galley(pos, g, color);
    w
}

/// Fare tekerleği "çentik" sayısı (yukarı = pozitif).
pub fn wheel_notches(ui: &Ui) -> f32 {
    ui.input(|i| {
        i.events
            .iter()
            .map(|e| match e {
                Event::MouseWheel { unit, delta, .. } => {
                    let d = delta.y + delta.x;
                    match unit {
                        MouseWheelUnit::Line => d,
                        MouseWheelUnit::Page => d * 5.0,
                        _ => d / 40.0,
                    }
                }
                _ => 0.0,
            })
            .sum()
    })
}

pub struct SliderOut {
    pub value: Option<f32>,
    pub dragging: bool,
}

/// Windows 11 sürgüsü: 4 px ray, gri halka içinde vurgu renkli, nefes alan başparmak.
pub fn slider(ui: &mut Ui, rect: Rect, id: Id, value: f32, enabled: bool, th: &Theme) -> SliderOut {
    let resp = ui.interact(rect, id, if enabled { Sense::click_and_drag() } else { Sense::hover() });
    let r = 10.0;
    let (x0, x1) = (rect.left() + r, rect.right() - r);
    let mut out = SliderOut { value: None, dragging: false };

    if enabled && (resp.is_pointer_button_down_on() || resp.dragged()) {
        if let Some(p) = resp.interact_pointer_pos() {
            out.value = Some(((p.x - x0) / (x1 - x0) * 100.0).clamp(0.0, 100.0));
            out.dragging = true;
        }
    }

    let shown = out.value.unwrap_or(value).clamp(0.0, 100.0);
    paint_track(ui.painter(), rect, x0, x1, 0.0, shown, enabled, th);
    let hover = ui.ctx().animate_bool_with_time(id.with("hover"), enabled && (resp.hovered() || out.dragging), 0.12);
    let press = ui.ctx().animate_bool_with_time(id.with("press"), out.dragging, 0.10);
    let tx = x0 + (x1 - x0) * shown / 100.0;
    paint_thumb(ui.painter(), pos2(tx, rect.center().y), hover, press, enabled, th);
    if enabled && resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    out
}

fn paint_track(p: &Painter, rect: Rect, x0: f32, x1: f32, from: f32, to: f32, enabled: bool, th: &Theme) {
    let cy = rect.center().y;
    let track = Rect::from_min_max(pos2(x0, cy - 2.0), pos2(x1, cy + 2.0));
    p.rect_filled(track, 2.0, with_alpha(th.track, if enabled { 0.55 } else { 0.25 }));
    let a = x0 + (x1 - x0) * from / 100.0;
    let b = x0 + (x1 - x0) * to / 100.0;
    if b > a {
        let fill = if enabled { th.accent } else { th.text_faint };
        p.rect_filled(Rect::from_min_max(pos2(a, cy - 2.0), pos2(b, cy + 2.0)), 2.0, fill);
    }
}

fn paint_thumb(p: &Painter, c: Pos2, hover: f32, press: f32, enabled: bool, th: &Theme) {
    p.circle_filled(c, 10.0, th.thumb);
    p.circle_stroke(c, 10.0, Stroke::new(1.0, Color32::from_gray(0x55)));
    let inner = 5.5 + 1.5 * hover - 2.0 * press;
    p.circle_filled(c, inner, if enabled { th.accent } else { th.text_faint });
}

pub struct RangeOut {
    pub value: Option<(f32, f32)>,
    pub dragging: bool,
}

/// İki başparmaklı aralık sürgüsü (alt/üst sınır).
pub fn range_slider(ui: &mut Ui, rect: Rect, id: Id, lo: f32, hi: f32, th: &Theme) -> RangeOut {
    let resp = ui.interact(rect, id, Sense::click_and_drag());
    let r = 10.0;
    let (x0, x1) = (rect.left() + r, rect.right() - r);
    let to_v = |x: f32| ((x - x0) / (x1 - x0) * 100.0).clamp(0.0, 100.0);
    let mut out = RangeOut { value: None, dragging: false };
    let which_id = id.with("which");

    if resp.is_pointer_button_down_on() || resp.dragged() {
        if let Some(p) = resp.interact_pointer_pos() {
            let v = to_v(p.x);
            let which: u8 = ui.data_mut(|d| {
                *d.get_temp_mut_or_insert_with(which_id, || if (v - lo).abs() <= (v - hi).abs() { 0 } else { 1 })
            });
            out.value = Some(if which == 0 { (v.min(hi - 5.0).max(0.0), hi) } else { (lo, v.max(lo + 5.0).min(100.0)) });
            out.dragging = true;
        }
    } else {
        ui.data_mut(|d| d.remove::<u8>(which_id));
    }

    let (a, b) = out.value.unwrap_or((lo, hi));
    paint_track(ui.painter(), rect, x0, x1, a, b, true, th);
    let hover = ui.ctx().animate_bool_with_time(id.with("hover"), resp.hovered() || out.dragging, 0.12);
    for v in [a, b] {
        paint_thumb(ui.painter(), pos2(x0 + (x1 - x0) * v / 100.0, rect.center().y), hover, 0.0, true, th);
    }
    out
}

/// Windows 11 açma/kapama anahtarı. Tıklanınca `true`.
pub fn toggle(ui: &mut Ui, rect: Rect, id: Id, on: bool, th: &Theme) -> bool {
    let resp = ui.interact(rect, id, Sense::click());
    let t = ui.ctx().animate_bool_with_time(id.with("t"), on, 0.16);
    let hover = ui.ctx().animate_bool_with_time(id.with("h"), resp.hovered(), 0.1);
    let p = ui.painter();
    let rr = rect.height() / 2.0;
    let fill = lerp_color(Color32::TRANSPARENT, th.accent, t);
    p.rect_filled(rect, rr, fill);
    if t < 1.0 {
        p.rect_stroke(rect, rr, Stroke::new(1.0, with_alpha(th.text_dim, 1.0 - t)), egui::StrokeKind::Inside);
    }
    let knob_r = 5.0 + 1.0 * hover;
    let x = rect.left() + rr + (rect.width() - 2.0 * rr) * t;
    let knob = lerp_color(th.text_dim, Color32::from_gray(0x10), t);
    p.circle_filled(pos2(x, rect.center().y), knob_r, knob);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp.clicked()
}

/// Simge düğmesi (başlık çubuğu vb.).
pub fn icon_button(ui: &mut Ui, rect: Rect, id: Id, glyph: &str, color: Color32, th: &Theme) -> Response {
    let resp = ui.interact(rect, id, Sense::click());
    let hover = ui.ctx().animate_bool_with_time(id.with("h"), resp.hovered(), 0.1);
    let p = ui.painter();
    if hover > 0.0 {
        let a = if resp.is_pointer_button_down_on() { 0.04 } else { 0.08 * hover };
        p.rect_filled(rect, 5.0, with_alpha(Color32::WHITE, a));
    }
    glyph_at(p, rect.center(), glyph, 14.0, color, th);
    resp
}

/// Fluent simgesini çizer; ikon fontu yoksa sade bir nokta koyar.
pub fn glyph_at(p: &Painter, c: Pos2, glyph: &str, size: f32, color: Color32, th: &Theme) {
    if th.has_icons {
        p.text(c, Align2::CENTER_CENTER, glyph, theme::icon(size), color);
    } else {
        p.circle_stroke(c, size * 0.3, Stroke::new(1.5, color));
    }
}

/// "Bağlı / Serbest" hapı.
pub fn link_pill(ui: &mut Ui, rect: Rect, id: Id, linked: bool, th: &Theme) -> bool {
    let resp = ui.interact(rect, id, Sense::click());
    let t = ui.ctx().animate_bool_with_time(id.with("t"), linked, 0.18);
    let hover = ui.ctx().animate_bool_with_time(id.with("h"), resp.hovered(), 0.1);
    let p = ui.painter();
    let rr = rect.height() / 2.0;
    p.rect_filled(rect, rr, lerp_color(with_alpha(Color32::WHITE, 0.04 + 0.04 * hover), with_alpha(th.accent, 0.20 + 0.08 * hover), t));
    p.rect_stroke(
        rect,
        rr,
        Stroke::new(1.0, lerp_color(with_alpha(Color32::WHITE, 0.10), with_alpha(th.accent, 0.55), t)),
        egui::StrokeKind::Inside,
    );
    let color = lerp_color(th.text_faint, th.accent, t);
    let label = if linked { "Bağlı" } else { "Serbest" };
    glyph_at(p, pos2(rect.left() + 15.0, rect.center().y), theme::ic::LINK, 12.0, color, th);
    p.text(pos2(rect.left() + 27.0, rect.center().y), Align2::LEFT_CENTER, label, theme::semibold(12.0), lerp_color(th.text_dim, th.accent, t));
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    resp.on_hover_text(if linked {
        "Hızlı Ayarlar sürgüsünü takip ediyor. Tıklayınca serbest kalır."
    } else {
        "Bağımsız. Tıklayınca Hızlı Ayarlar sürgüsüne bağlanır."
    })
    .clicked()
}

/// Merkezden dışa sönümlenen yumuşak ışıma.
pub fn radial_glow(p: &Painter, center: Pos2, radius: f32, color: Color32, strength: f32) {
    if strength <= 0.01 {
        return;
    }
    let mut mesh = Mesh::default();
    let segs = 64;
    let rings = [(0.0, 1.0), (0.35, 0.55), (0.65, 0.22), (1.0, 0.0)];
    for (rf, a) in rings {
        for i in 0..segs {
            let ang = i as f32 / segs as f32 * TAU;
            let pos = center + vec2(ang.cos(), ang.sin()) * radius * rf;
            mesh.colored_vertex(pos, with_alpha(color, a * strength));
        }
    }
    for ring in 0..rings.len() as u32 - 1 {
        for i in 0..segs {
            let j = (i + 1) % segs;
            let (a, b) = (ring * segs + i, ring * segs + j);
            let (c, d) = (a + segs, b + segs);
            mesh.add_triangle(a, b, c);
            mesh.add_triangle(b, d, c);
        }
    }
    p.add(Shape::mesh(mesh));
}

/// Parlaklıkla büyüyen, ısınan ve dönen güneş.
pub fn sun(p: &Painter, c: Pos2, level: f32, th: &Theme, scale: f32) {
    let k = (level / 100.0).clamp(0.0, 1.0);
    let warm = lerp_color(Color32::from_gray(0xB8), th.accent, 0.35 + 0.65 * k);
    let disk = (7.0 + 4.0 * k) * scale;
    p.circle_filled(c, disk, warm);
    let rot = k * std::f32::consts::FRAC_PI_4;
    let w = 2.4 * scale;
    for i in 0..8 {
        let ang = i as f32 * TAU / 8.0 - FRAC_PI_2 + rot;
        let dir = vec2(ang.cos(), ang.sin());
        let a = c + dir * (disk + 4.0 * scale);
        let b = c + dir * (disk + (5.0 + 8.0 * k) * scale);
        p.line_segment([a, b], Stroke::new(w, warm));
        p.circle_filled(a, w / 2.0, warm);
        p.circle_filled(b, w / 2.0, warm);
    }
}

/// Dönen yükleniyor halkası.
pub fn spinner(ui: &Ui, c: Pos2, r: f32, color: Color32) {
    let t = ui.input(|i| i.time) as f32;
    let start = t * 5.0;
    let n = 24;
    let pts: Vec<Pos2> = (0..=n)
        .map(|i| {
            let a = start + i as f32 / n as f32 * 4.2;
            c + vec2(a.cos(), a.sin()) * r
        })
        .collect();
    ui.painter().add(Shape::line(pts, Stroke::new(2.0, color)));
    ui.ctx().request_repaint();
}
