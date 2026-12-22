//! Elle çizilmiş parçalar: sürgü, güneş ve ışık.

use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, TAU};

use eframe::egui::{
    Color32, CursorIcon, Event, Id, Mesh, MouseWheelUnit, Painter, Pos2, Rect, Sense, Shape, Stroke, Ui, pos2, vec2,
};

use crate::theme::{KNOB, TEXT_DIM, TRACK};

/// Sürgünün altındaki duraklar; üzerine tıklayınca tam o değere gider.
const STOPS: [f32; 3] = [25.0, 50.0, 75.0];
const KNOB_R: f32 = 10.0;

/// Fare tekerleği "çentik" sayısı (yukarı = pozitif).
pub fn wheel_notches(ui: &Ui) -> f32 {
    ui.input(|i| {
        let notch = |e: &Event| match e {
            Event::MouseWheel { unit: MouseWheelUnit::Point, delta, .. } => delta.y / 40.0,
            Event::MouseWheel { delta, .. } => delta.y,
            _ => 0.0,
        };
        i.events.iter().map(notch).sum()
    })
}

/// Windows 11 sürgüsü. Basılıyken seçilen değeri döndürür.
pub fn slider(ui: &mut Ui, rect: Rect, id: Id, value: f32, accent: Color32) -> Option<f32> {
    let resp = ui.interact(rect, id, Sense::click_and_drag());
    let (x0, x1, cy) = (rect.left() + KNOB_R, rect.right() - KNOB_R, rect.center().y);
    let x_of = |v: f32| x0 + (x1 - x0) * v / 100.0;

    let held = resp.is_pointer_button_down_on() || resp.dragged();
    let picked = resp.interact_pointer_pos().filter(|_| held).map(|p| {
        let stop = STOPS.into_iter().find(|s| !resp.dragged() && (x_of(*s) - p.x).abs() < 7.0);
        stop.unwrap_or(((p.x - x0) / (x1 - x0) * 100.0).clamp(0.0, 100.0))
    });
    let shown = picked.unwrap_or(value).clamp(0.0, 100.0);

    let hover = ui.ctx().animate_bool_with_time(id.with("hover"), resp.hovered() || held, 0.12);
    let press = ui.ctx().animate_bool_with_time(id.with("press"), held, 0.10);
    let p = ui.painter();
    p.rect_filled(Rect::from_x_y_ranges(x0..=x1, cy - 2.0..=cy + 2.0), 2.0, TRACK);
    p.rect_filled(Rect::from_x_y_ranges(x0..=x_of(shown), cy - 2.0..=cy + 2.0), 2.0, accent);
    for s in STOPS {
        p.circle_filled(pos2(x_of(s), cy + 12.0), 1.3, TEXT_DIM.gamma_multiply(0.35 + 0.45 * hover));
    }
    let knob = pos2(x_of(shown), cy);
    p.circle(knob, KNOB_R, KNOB, Stroke::new(1.0, Color32::from_gray(0x55)));
    p.circle_filled(knob, 5.5 + 1.5 * hover - 2.0 * press, accent);
    if resp.hovered() {
        ui.ctx().set_cursor_icon(CursorIcon::PointingHand);
    }
    picked
}

/// Merkezden dışa sönümlenen yumuşak ışık (`squash` ile basık elips).
pub fn glow(p: &Painter, center: Pos2, radius: f32, squash: f32, color: Color32, strength: f32) {
    if strength <= 0.01 {
        return;
    }
    const SEGS: u32 = 48;
    const RINGS: [(f32, f32); 4] = [(0.0, 1.0), (0.35, 0.55), (0.65, 0.22), (1.0, 0.0)];
    let mut mesh = Mesh::default();
    for (rf, a) in RINGS {
        for i in 0..SEGS {
            let (sin, cos) = (i as f32 / SEGS as f32 * TAU).sin_cos();
            let pos = center + vec2(cos, sin * squash) * radius * rf;
            mesh.colored_vertex(pos, color.gamma_multiply(a * strength.min(1.0)));
        }
    }
    for ring in 0..RINGS.len() as u32 - 1 {
        for i in 0..SEGS {
            let (a, b) = (ring * SEGS + i, ring * SEGS + (i + 1) % SEGS);
            mesh.add_triangle(a, b, a + SEGS);
            mesh.add_triangle(b, b + SEGS, a + SEGS);
        }
    }
    p.add(Shape::mesh(mesh));
}

/// Parlaklıkla büyüyen ve dönen güneş.
pub fn sun(p: &Painter, c: Pos2, level: f32, color: Color32) {
    let k = (level / 100.0).clamp(0.0, 1.0);
    let disk = 3.6 + 1.6 * k;
    p.circle_filled(c, disk, color);
    for i in 0..8 {
        let (sin, cos) = (i as f32 * TAU / 8.0 - FRAC_PI_2 + k * FRAC_PI_4).sin_cos();
        let dir = vec2(cos, sin);
        let ends = [c + dir * (disk + 2.4), c + dir * (disk + 3.2 + 3.4 * k)];
        p.line_segment(ends, Stroke::new(1.5, color));
        for e in ends {
            p.circle_filled(e, 0.75, color);
        }
    }
}
