//! Tek pencere, üç hal: panel, Hızlı Ayarlar'ın yanındaki aynı panel ve küçük gösterge.
//!
//! Panel, masanın loş bir çizimidir: ekranlar gerçek dizilişleriyle durur ve gerçek
//! parlaklıkları kadar ışık yayar. Üstteki sürgü hepsini, ekranın kendisi yalnız onu ayarlar.

use std::sync::Arc;
use std::sync::Mutex;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use eframe::egui::{self, Align2, Color32, CursorIcon, Id, Rect, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

use crate::engine::{Core, Screen, Status};
use crate::sys::{self, QuickSettings, Spot};
use crate::theme::{self, DESK, ROOM, TEXT, TEXT_DIM, TRACK};
use crate::tray::{Tray, TrayMsg};
use crate::widgets as w;
use crate::{keys, link, widget};

/// Genişlik Hızlı Ayarlar kartıyla aynıdır.
pub const W: f32 = 359.0;
/// Sürgü satırı, Hızlı Ayarlar'ın (kilitli) parlaklık satırıyla aynı hizaya gelir: o satır
/// kartın alt kenarından 135,5 mantıksal piksel yukarıdadır.
const ROW_FROM_BOTTOM: f32 = 135.5;
pub const H: f32 = 178.0;
const OSD: [f32; 2] = [260.0, 52.0];
const OSD_TIME: Duration = Duration::from_millis(1600);

/// Parlaklık tuşunun bir basışta değiştirdiği yüzde.
const KEY_STEP: f32 = 10.0;
/// Fare tekerleğinin bir çentiği.
const WHEEL_STEP: f32 = 2.0;

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Hidden,
    Panel((i32, i32)),
    Beside(QuickSettings),
    Osd(Instant),
}

/// Fareyle tutulan şey: ortak sürgü ya da tek bir ekran.
#[derive(Clone, Copy, PartialEq)]
enum Held {
    Nothing,
    All(f32),
    One([i32; 4], f32),
}

pub struct LumenApp {
    core: Arc<Core>,
    accent: Color32,
    hwnd: isize,
    tray: Option<Tray>,
    tray_rx: Receiver<TrayMsg>,
    /// Parlaklık tuşuna basıldı.
    key_rx: Receiver<()>,
    /// Lumen ikinci kez başlatıldı.
    show_rx: Receiver<()>,
    /// İzleyicinin gördüğü Hızlı Ayarlar durumu.
    qs_seen: Arc<Mutex<Option<QuickSettings>>>,
    autostart: bool,

    mode: Mode,
    /// Farklı DPI'lı ekrana geçişte Windows pencereyi yeniden boyutlar, winit de ilk karede
    /// pencere stilini baştan yazar; açılıştan sonra birkaç kare yerleşimi yinele.
    place_frames: u8,
    opened_at: Instant,
    was_focused: bool,
    /// Panelin (gösterge ve Hızlı Ayarlar kartı hariç) en son kapandığı an.
    panel_closed: Option<Instant>,
    held: Held,
    /// Hassas dokunmatik yüzeyde bir yüzdeye ulaşmayan tekerlek artığı.
    wheel_rest: f32,

    _guard: sys::InstanceGuard,
}

impl LumenApp {
    pub fn new(cc: &eframe::CreationContext<'_>, start_hidden: bool, guard: sys::InstanceGuard) -> Self {
        let ctx = &cc.egui_ctx;
        theme::install_fonts(ctx);
        ctx.set_visuals(egui::Visuals::dark());

        let hwnd = match cc.window_handle().map(|h| h.as_raw()) {
            Ok(RawWindowHandle::Win32(h)) => h.hwnd.get(),
            _ => 0,
        };
        sys::style_window(hwnd);
        sys::set_cloak(hwnd, true); // bilerek açılana kadar görünmez

        let wake = {
            let ctx = ctx.clone();
            move || ctx.request_repaint()
        };
        let core = Core::start(wake.clone());
        link::serve(core.clone());
        std::thread::spawn(widget::setup::keep_current);

        let autostart = sys::autostart_enabled();
        let (tx, tray_rx) = channel();
        let tray = Tray::new(tx, wake.clone(), autostart);

        let (tx, key_rx) = channel();
        let (c, wk) = (core.clone(), wake.clone());
        keys::start(move |up| {
            c.nudge(if up { KEY_STEP } else { -KEY_STEP });
            let _ = tx.send(());
            wk();
        });

        let (tx, show_rx) = channel();
        if !start_hidden {
            let _ = tx.send(());
        }
        let wk = wake.clone();
        sys::listen_for_show(move || {
            let _ = tx.send(());
            wk();
        });

        // Hızlı Ayarlar izleyicisi: FindWindow + IsWindowVisible, ~8 kez/sn (ihmal edilebilir).
        let qs_seen = Arc::new(Mutex::new(None));
        let (seen, wk) = (qs_seen.clone(), wake.clone());
        let _ = std::thread::Builder::new().name("lumen-qs".into()).spawn(move || loop {
            let now = sys::quick_settings();
            if std::mem::replace(&mut *seen.lock().unwrap(), now) != now {
                wk();
            }
            std::thread::sleep(Duration::from_millis(120));
        });

        wake();
        let [r, g, b] = sys::accent_color();
        Self {
            core,
            accent: Color32::from_rgb(r, g, b),
            hwnd,
            tray,
            tray_rx,
            key_rx,
            show_rx,
            qs_seen,
            autostart,
            mode: Mode::Hidden,
            place_frames: 0,
            opened_at: Instant::now(),
            was_focused: false,
            panel_closed: None,
            held: Held::Nothing,
            wheel_rest: 0.0,
            _guard: guard,
        }
    }

    // ------------------------------------------------------------ pencere

    fn place(&self) {
        let (spot, size) = match self.mode {
            Mode::Hidden => return,
            Mode::Panel(anchor) => (Spot::Corner(anchor), [W, H]),
            Mode::Beside(qs) => (Spot::Beside(qs), [W, H]),
            Mode::Osd(_) => (Spot::BottomCenter, OSD),
        };
        sys::set_activatable(self.hwnd, matches!(self.mode, Mode::Panel(_)));
        sys::place(self.hwnd, spot, size);
    }

    fn open(&mut self, mode: Mode) {
        self.mode = mode;
        self.place_frames = 3;
        self.opened_at = Instant::now();
        self.was_focused = false;
        self.held = Held::Nothing;
        self.place();
        sys::show_window(self.hwnd, matches!(mode, Mode::Panel(_)));
        if !matches!(mode, Mode::Osd(_)) {
            self.core.refresh(); // monitörün kendi menüsünden yapılmış değişiklikleri yakala
        }
    }

    fn close(&mut self) {
        if let Mode::Panel(_) = self.mode {
            self.panel_closed = Some(Instant::now());
        }
        self.mode = Mode::Hidden;
        self.held = Held::Nothing;
        sys::hide_window(self.hwnd);
    }

    fn toggle_autostart(&mut self) {
        if sys::set_autostart(!self.autostart) {
            self.autostart = !self.autostart;
        }
        if let Some(t) = &self.tray {
            t.set_autostart_checked(self.autostart);
        }
    }

    /// Hızlı Ayarlar açılınca yanına yerleş, kapanınca kaybol.
    fn follow_quick_settings(&mut self) {
        let seen = *self.qs_seen.lock().unwrap();
        match (seen, self.mode) {
            (Some(qs), Mode::Hidden | Mode::Osd(_)) => self.open(Mode::Beside(qs)),
            (Some(qs), Mode::Beside(at)) if at != qs => {
                self.mode = Mode::Beside(qs);
                self.place_frames = 3;
                self.place();
            }
            (None, Mode::Beside(_)) => self.close(),
            _ => {}
        }
    }

    /// Panel Hızlı Ayarlar gibi davranır: Esc ya da başka yere tıklama kapatır.
    fn close_if_dismissed(&mut self, ui: &Ui) {
        let (focused, esc) = ui.input(|i| (i.viewport().focused == Some(true), i.key_pressed(egui::Key::Escape)));
        self.was_focused |= focused;
        // Windows odağı hiç vermediyse "başka yere tıklama" fark edilemez: kullanılmıyorsa kapat.
        let ignored = !self.was_focused
            && self.opened_at.elapsed() > Duration::from_secs(6)
            && !ui.rect_contains_pointer(ui.max_rect());
        if esc || ignored || (self.was_focused && !focused) {
            self.close();
        } else if !self.was_focused {
            ui.ctx().request_repaint_after(Duration::from_millis(500));
        }
    }

    /// Tekerlekten gelen tam yüzde; artığı sonraki harekete saklar.
    fn wheel(&mut self, ui: &Ui) -> f32 {
        self.wheel_rest += w::wheel_notches(ui) * WHEEL_STEP;
        let whole = self.wheel_rest.trunc();
        self.wheel_rest -= whole;
        whole
    }

    // ------------------------------------------------------------ çizim

    fn draw_panel(&mut self, ui: &mut Ui) {
        if !ui.input(|i| i.pointer.any_down()) {
            self.held = Held::Nothing;
        }
        let full = ui.max_rect();
        let screens = self.core.screens();
        let row = full.bottom() - ROW_FROM_BOTTOM;

        let desk = Rect::from_min_max(pos2(full.left(), row + 22.0), full.max);
        let over_screen = self.draw_desk(ui, desk, &screens);

        // Ortak sürgü
        let id = Id::unique("level");
        let level = match self.held {
            Held::All(v) => v,
            _ => ui.ctx().animate_value_with_time(id.with("anim"), self.core.level(), 0.18),
        };
        w::sun(ui.painter(), pos2(full.left() + 33.0, row), level, TEXT);
        let slot = Rect::from_x_y_ranges(full.left() + 46.0..=full.left() + 310.0, row - 15.0..=row + 15.0);
        if let Some(v) = w::slider(ui, slot, id, level, self.accent)
            && self.held != Held::All(v)
        {
            self.held = Held::All(v);
            self.core.set_level(v);
            ui.ctx().animate_value_with_time(id.with("anim"), v, 0.0);
        }
        let number = pos2(full.right() - 16.0, row);
        ui.painter().text(number, Align2::RIGHT_CENTER, format!("{level:.0}"), theme::semibold(17.0), TEXT);

        if !over_screen && ui.rect_contains_pointer(full) {
            let d = self.wheel(ui);
            if d != 0.0 {
                self.core.set_level(self.core.level() + d);
            }
        }
    }

    /// Masadaki ekranlar. İmleç bir ekranın üzerindeyse `true` döner.
    fn draw_desk(&mut self, ui: &mut Ui, area: Rect, screens: &[Screen]) -> bool {
        let p = ui.painter().clone();
        let ground = area.bottom() - 16.0;
        p.line_segment([pos2(area.left() + 20.0, ground), pos2(area.right() - 20.0, ground)], Stroke::new(1.0, DESK));

        if screens.is_empty() {
            p.text(area.center(), Align2::CENTER_CENTER, "Bağlı ekran yok", theme::regular(13.0), TEXT_DIM);
            return false;
        }

        // Gerçek masaüstü dizilişini alana sığdır.
        let bounds = |f: fn(i32, i32) -> i32, i: usize| screens.iter().map(|s| s.rect[i]).reduce(f).unwrap() as f32;
        let (left, top) = (bounds(i32::min, 0), bounds(i32::min, 1));
        let (right, bottom) = (bounds(i32::max, 2), bounds(i32::max, 3));
        let room = vec2(area.width() - 26.0, ground - 7.0 - area.top());
        let scale = (room.x / (right - left)).min(room.y / (bottom - top));
        let origin = pos2(area.center().x - (right - left) * scale / 2.0, ground - 7.0 - (bottom - top) * scale);
        let place = |r: &[i32; 4]| {
            let at = |x: i32, y: i32| origin + vec2(x as f32 - left, y as f32 - top) * scale;
            Rect::from_min_max(at(r[0], r[1]), at(r[2], r[3])).shrink(2.5)
        };

        // Önce bütün ışıklar, sonra ekranlar: komşunun ışığı ekranın üstüne düşmesin.
        let shown: Vec<(Rect, f32)> = screens
            .iter()
            .map(|s| {
                let v = match self.held {
                    Held::One(r, v) if r == s.rect => v,
                    _ => ui.ctx().animate_value_with_time(Id::unique(("screen", s.rect)), s.value, 0.22),
                };
                (place(&s.rect), if s.status == Status::Ready { v } else { 0.0 })
            })
            .collect();
        for (r, v) in &shown {
            let k = v / 100.0;
            w::glow(&p, r.center(), r.width() * 1.0, 0.8, theme::light(75.0), 0.34 * k);
            if (r.bottom() - (ground - 7.0)).abs() < 6.0 {
                w::glow(&p, pos2(r.center().x, ground), r.width() * 0.6, 0.16, theme::light(85.0), 0.6 * k);
                p.line_segment([pos2(r.center().x, r.bottom()), pos2(r.center().x, ground)], Stroke::new(5.0, DESK));
                p.line_segment([r.center_bottom() + vec2(-11.0, ground - r.bottom()), r.center_bottom() + vec2(11.0, ground - r.bottom())], Stroke::new(2.0, TRACK));
            }
        }

        let mut over = false;
        for (s, (r, v)) in screens.iter().zip(shown) {
            over |= self.draw_screen(ui, s, r, v);
        }
        over
    }

    fn draw_screen(&mut self, ui: &mut Ui, s: &Screen, r: Rect, v: f32) -> bool {
        let id = Id::unique(("screen", s.rect));
        let resp = ui.interact(r, id, Sense::drag());
        let ready = s.status == Status::Ready;

        if ready {
            if resp.dragged() {
                let from = if let Held::One(at, v) = self.held && at == s.rect { v } else { s.value };
                let to = (from - resp.drag_delta().y / r.height() * 100.0).clamp(0.0, 100.0);
                self.held = Held::One(s.rect, to);
                if to.round() != s.value.round() {
                    self.core.set_screen(s.rect, to);
                }
            }
            if resp.hovered() || resp.dragged() {
                ui.ctx().set_cursor_icon(CursorIcon::ResizeVertical);
                let d = self.wheel(ui);
                if d != 0.0 {
                    self.core.set_screen(s.rect, s.value + d);
                }
            }
        }

        let hover = ui.ctx().animate_bool_with_time(id.with("hover"), ready && (resp.hovered() || resp.dragged()), 0.12);
        let p = ui.painter();
        p.rect(r, 4.0, theme::light(v), Stroke::new(1.0 + 0.5 * hover, TRACK.lerp_to_gamma(self.accent, hover)), StrokeKind::Outside);

        let ink = theme::ink_on_light(v);
        let name = s.short_name();
        let big = (r.height() * 0.36).clamp(10.0, 22.0);
        let (value, note) = match s.status {
            Status::Ready => (format!("{v:.0}"), name),
            Status::Probing => ("…".into(), name),
            Status::Unsupported => ("—".into(), "DDC/CI kapalı"),
        };
        p.text(r.center() - vec2(0.0, r.height() * 0.10), Align2::CENTER_CENTER, value, theme::semibold(big), ink);
        let g = p.layout_no_wrap(note.into(), theme::regular(10.0), ink.gamma_multiply(0.8));
        if g.size().x < r.width() - 6.0 && r.height() > 40.0 {
            p.galley(pos2(r.center().x - g.size().x / 2.0, r.bottom() - g.size().y - 4.0), g, ink);
        }
        resp.hovered() || resp.dragged()
    }

    /// Tuşla değiştirince beliren gösterge: ışık soldan sağa dolar.
    fn draw_osd(&self, ui: &Ui) {
        let full = ui.max_rect();
        let p = ui.painter();
        let v = ui.ctx().animate_value_with_time(Id::unique("osd"), self.core.level(), 0.15);
        let edge = full.left() + full.width() * v / 100.0;
        let lit = Rect::from_min_max(full.min, pos2(edge, full.bottom()));
        p.rect_filled(lit, 0.0, theme::light(v));
        // Aynı yazı iki kez: ışığın içindeki kısmı koyu, dışındaki kısmı açık.
        let ink = theme::ink_on_light(v);
        for (clip, color) in [(lit, ink), (Rect::from_min_max(pos2(edge, full.top()), full.max), TEXT)] {
            let p = p.with_clip_rect(clip);
            w::sun(&p, pos2(full.left() + 28.0, full.center().y), v, color);
            p.text(pos2(full.right() - 20.0, full.center().y), Align2::RIGHT_CENTER, format!("{v:.0}"), theme::semibold(20.0), color);
        }
    }
}

impl eframe::App for LumenApp {
    /// Pencere gizliyken de çalışır.
    fn logic(&mut self, _ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.show_rx.try_iter().count() > 0 {
            self.open(Mode::Panel(sys::cursor_pos()));
        }
        while let Ok(msg) = self.tray_rx.try_recv() {
            match msg {
                TrayMsg::Toggle(at) => {
                    // Tepsiye tıklamak paneli odak kaybıyla zaten kapatmış olabilir.
                    let just_closed = self.panel_closed.is_some_and(|t| t.elapsed() < Duration::from_millis(400));
                    match self.mode {
                        Mode::Panel(_) => self.close(),
                        _ if !just_closed => self.open(Mode::Panel(at)),
                        _ => {}
                    }
                }
                TrayMsg::Autostart => self.toggle_autostart(),
                TrayMsg::Widget => {
                    std::thread::spawn(widget::setup::toggle);
                }
                TrayMsg::Quit => {
                    self.core.save_if_dirty();
                    self.tray = None; // tepsi ikonunu temizle
                    std::process::exit(0);
                }
            }
        }
        if self.key_rx.try_iter().count() > 0 {
            match self.mode {
                Mode::Hidden => self.open(Mode::Osd(Instant::now() + OSD_TIME)),
                Mode::Osd(_) => self.mode = Mode::Osd(Instant::now() + OSD_TIME),
                _ => {} // panel açık, değer zaten görünüyor
            }
        }

        self.follow_quick_settings();
        match self.mode {
            Mode::Osd(until) if Instant::now() >= until => self.close(),
            // eframe ilk kareden sonra pencereyi kendisi gösterir; bilerek açılmadıysa gizle.
            Mode::Hidden if sys::is_window_visible(self.hwnd) => sys::hide_window(self.hwnd),
            _ => {}
        }

        if let Some(t) = &mut self.tray {
            t.update(self.core.level());
        }
        if self.held == Held::Nothing {
            self.core.save_if_dirty();
        }
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if ctx.input(|i| i.viewport().close_requested()) {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose); // çıkış yalnız tepsiden
            self.close();
        }
        if let Mode::Panel(_) = self.mode {
            self.close_if_dismissed(ui);
        }
        ui.painter().rect_filled(ui.max_rect(), 0.0, ROOM);
        match self.mode {
            Mode::Hidden => ctx.request_repaint(), // logic() bir tur daha dönüp pencereyi gizlesin
            Mode::Panel(_) | Mode::Beside(_) => self.draw_panel(ui),
            Mode::Osd(until) => {
                self.draw_osd(ui);
                ctx.request_repaint_after(until.saturating_duration_since(Instant::now()));
            }
        }
        if self.place_frames > 0 {
            self.place_frames -= 1;
            self.place();
            ctx.request_repaint();
        }
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        ROOM.to_normalized_gamma_f32()
    }
}
