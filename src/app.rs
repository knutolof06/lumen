//! Flyout arayüzü: Hızlı Ayarlar'ın hemen üstünde açılan koyu panel.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::sync::Arc;
use std::time::{Duration, Instant};

use eframe::egui::{self, Align2, Color32, Id, Rect, Sense, Stroke, Ui, pos2, vec2};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

use crate::config::{Config, KeyAction};
use crate::keys::{self, KeyEvent, Keys};
use crate::engine::{Core, Slot, Status};
use crate::sys;
use crate::theme::{self, Theme, ic};
use crate::tray::{SCENES, Tray, TrayMsg};
use crate::widgets::{self as w, lerp_color, with_alpha};

pub const W: f32 = 360.0;
const PAD: f32 = 12.0;
const HEADER_H: f32 = 52.0;
const HERO_H: f32 = 158.0;
const SECTION_H: f32 = 30.0;
const CARD_H: f32 = 98.0;
const CARD_EXTRA: f32 = 58.0;
const GAP: f32 = 8.0;
const EMPTY_H: f32 = 64.0;
const SCENES_H: f32 = 62.0;
const FOOTER_H: f32 = 50.0;
const KEYS_H: f32 = 52.0;
const OSD_W: f32 = 300.0;
const OSD_H: f32 = 56.0;
/// Hızlı Ayarlar'ın yanındaki kart: genişlik Hızlı Ayarlar kartıyla aynı.
const QS_W: f32 = 359.0;
/// Yükseklik, sürgü satırımız Hızlı Ayarlar'ın (gri) parlaklık satırıyla aynı hizaya
/// gelecek şekilde seçildi: o satır kartın alt kenarından 135,5 mantıksal piksel yukarıda.
const QS_H: f32 = 222.0;
const QS_ROW_FROM_BOTTOM: f32 = 135.5;

pub struct LumenApp {
    core: Arc<Core>,
    th: Theme,
    hwnd: isize,
    tray: Option<Tray>,
    rx: Receiver<TrayMsg>,
    show_flag: Arc<AtomicBool>,
    start_hidden: bool,
    first_logic: bool,

    visible: bool,
    was_focused: bool,
    hidden_at: Option<Instant>,
    anchor: (i32, i32),
    placed_h: f32,
    place_frames: u8,

    expanded: HashSet<String>,
    drag_master: Option<f32>,
    drag_ext: HashMap<String, f32>,
    drag_range: HashMap<String, (f32, f32)>,
    toasts: HashMap<String, (String, Instant)>,
    autostart: bool,

    keys: Arc<Keys>,
    key_rx: Receiver<KeyEvent>,
    osd_until: Option<Instant>,
    key_msgs: HashMap<KeyAction, (String, bool, Instant)>,

    /// İzleyici iş parçacığının gördüğü Hızlı Ayarlar durumu.
    qs_seen: Arc<std::sync::Mutex<Option<sys::QuickSettings>>>,
    /// Lumen kartı şu an Hızlı Ayarlar'ın yanında mı (ve hangi konuma göre yerleşti)?
    qs_attached: Option<sys::QuickSettings>,
    /// Farklı DPI'lı monitöre geçişte Windows pencereyi yeniden boyutlar; birkaç kare tekrar yerleştir.
    qs_place_frames: u8,

    _guard: sys::InstanceGuard,
}

impl LumenApp {
    pub fn new(cc: &eframe::CreationContext<'_>, start_hidden: bool, guard: sys::InstanceGuard) -> Self {
        let ctx = cc.egui_ctx.clone();
        let has_icons = theme::install_fonts(&ctx);
        let th = Theme::new(sys::accent_color(), has_icons);

        let mut visuals = egui::Visuals::dark();
        visuals.window_fill = Color32::from_rgb(0x2B, 0x2B, 0x2B);
        visuals.panel_fill = th.bg;
        ctx.set_visuals(visuals);

        let hwnd = match cc.window_handle().map(|h| h.as_raw()) {
            Ok(RawWindowHandle::Win32(h)) => h.hwnd.get(),
            _ => 0,
        };
        if hwnd != 0 {
            sys::style_window(hwnd);
            sys::set_cloak(hwnd, true); // show()/gösterge/kart açana kadar görünmez
        }

        let c = ctx.clone();
        let core = Core::start(Config::load(), move || c.request_repaint());

        let (tx, rx) = channel();
        let c = ctx.clone();
        let autostart = sys::autostart_enabled();
        let tray = Tray::new(tx, move || c.request_repaint(), autostart);

        let (ktx, key_rx) = channel();
        let c = ctx.clone();
        let keys = keys::start(core.clone(), ktx, move || c.request_repaint());

        // Hızlı Ayarlar izleyicisi: FindWindow + IsWindowVisible, ~8 kez/sn (ihmal edilebilir maliyet).
        let qs_seen = Arc::new(std::sync::Mutex::new(None));
        {
            let seen = qs_seen.clone();
            let c = ctx.clone();
            let _ = std::thread::Builder::new().name("lumen-qs".into()).spawn(move || loop {
                let now = sys::quick_settings();
                let changed = {
                    let mut g = seen.lock().unwrap();
                    let ch = *g != now;
                    *g = now;
                    ch
                };
                if changed {
                    c.request_repaint();
                }
                std::thread::sleep(Duration::from_millis(120));
            });
        }

        let show_flag = Arc::new(AtomicBool::new(false));
        {
            let f = show_flag.clone();
            let c = ctx.clone();
            sys::listen_for_show(move || {
                f.store(true, Ordering::SeqCst);
                c.request_repaint();
            });
        }

        ctx.request_repaint();
        Self {
            core,
            th,
            hwnd,
            tray,
            rx,
            show_flag,
            start_hidden,
            first_logic: true,
            visible: false,
            was_focused: false,
            hidden_at: None,
            anchor: sys::cursor_pos(),
            placed_h: 0.0,
            place_frames: 0,
            expanded: HashSet::new(),
            drag_master: None,
            drag_ext: HashMap::new(),
            drag_range: HashMap::new(),
            toasts: HashMap::new(),
            autostart,
            keys,
            key_rx,
            osd_until: None,
            key_msgs: HashMap::new(),
            qs_seen,
            qs_attached: None,
            qs_place_frames: 0,
            _guard: guard,
        }
    }

    // ------------------------------------------------------------ pencere

    fn desired_height(&self) -> f32 {
        let exts = self.core.externals();
        let mut h = HEADER_H + HERO_H + GAP + SECTION_H;
        if exts.is_empty() {
            h += EMPTY_H + GAP;
        } else {
            for s in &exts {
                let extra = if self.expanded.contains(&s.info.key) { CARD_EXTRA } else { 0.0 };
                h += CARD_H + extra + GAP;
            }
        }
        h + SECTION_H + KEYS_H + SECTION_H + SCENES_H + PAD + FOOTER_H
    }

    fn show(&mut self, ctx: &egui::Context, anchor: (i32, i32)) {
        if self.hwnd == 0 {
            return;
        }
        self.anchor = anchor;
        let h = self.desired_height();
        sys::set_noactivate(self.hwnd, false);
        sys::place_flyout(self.hwnd, W, h, anchor);
        self.placed_h = h;
        sys::show_window(self.hwnd);
        self.visible = true;
        self.was_focused = false;
        self.place_frames = 3;
        self.osd_until = None;
        self.qs_attached = None;
        // Monitörün kendi menüsünden yapılmış değişiklikleri yakala.
        self.core.refresh();
        ctx.request_repaint();
    }

    /// Pencere şu an bilerek mi ekranda? (flyout, gösterge ya da Hızlı Ayarlar kartı)
    fn has_mode(&self) -> bool {
        self.visible || self.osd_until.is_some() || self.qs_attached.is_some()
    }

    fn hide(&mut self) {
        if !self.visible {
            return;
        }
        sys::hide_window(self.hwnd);
        self.visible = false;
        self.was_focused = false;
        self.hidden_at = Some(Instant::now());
        self.drag_master = None;
        self.drag_ext.clear();
        self.drag_range.clear();
        self.core.save_if_dirty();
    }

    fn toggle_autostart(&mut self) {
        let want = !self.autostart;
        if sys::set_autostart(want) {
            self.autostart = want;
        }
        if let Some(t) = &self.tray {
            t.set_autostart_checked(self.autostart);
        }
    }

    fn handle_window_state(&mut self, ctx: &egui::Context) {
        let (focused, close, esc) = ctx.input(|i| {
            (i.viewport().focused, i.viewport().close_requested(), i.key_pressed(egui::Key::Escape))
        });
        if close {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.hide();
            return;
        }
        // Öğretme modunda Esc "atamayı kaldır" demektir, paneli kapatmaz.
        let learning_recent = self.keys.learning().is_some()
            || self.key_msgs.values().any(|(_, _, t)| t.elapsed() < Duration::from_millis(600));
        if esc && !learning_recent {
            self.hide();
            return;
        }
        // Hızlı Ayarlar gibi: başka yere tıklanınca kapan (sabitlenmediyse).
        match focused {
            Some(true) => self.was_focused = true,
            Some(false) if self.was_focused && !self.core.pinned() => self.hide(),
            _ => {}
        }
    }

    // ------------------------------------------------------------ bölümler

    fn header(&mut self, ui: &mut Ui, full: Rect, y: f32) -> f32 {
        let th = &self.th.clone();
        let p = ui.painter().clone();
        let cy = y + HEADER_H / 2.0 + 2.0;
        w::sun(&p, pos2(full.left() + PAD + 12.0, cy), 100.0, th, 0.5);
        let g = p.layout_no_wrap("Lumen".into(), theme::semibold(15.0), th.text);
        let tx = full.left() + PAD + 30.0;
        p.galley(pos2(tx, cy - g.size().y / 2.0), g.clone(), th.text);
        p.text(pos2(tx + g.size().x + 8.0, cy + 1.0), Align2::LEFT_CENTER, "parlaklık", theme::regular(12.0), th.text_faint);

        let size = vec2(32.0, 32.0);
        let mut x = full.right() - PAD - size.x;
        let close = Rect::from_min_size(pos2(x, cy - 16.0), size);
        if w::icon_button(ui, close, Id::unique("btn-close"), ic::CLOSE, th.text_dim, th)
            .on_hover_text("Gizle (Esc)")
            .clicked()
        {
            self.hide();
        }
        x -= size.x + 2.0;
        let pinned = self.core.pinned();
        let pin = Rect::from_min_size(pos2(x, cy - 16.0), size);
        let (glyph, col) = if pinned { (ic::PINNED, th.accent) } else { (ic::PIN, th.text_dim) };
        let tip = if pinned { "Sabitlendi: odak kaybında kapanmaz" } else { "Sabitle" };
        if w::icon_button(ui, pin, Id::unique("btn-pin"), glyph, col, th).on_hover_text(tip).clicked() {
            self.core.set_pinned(!pinned);
        }
        x -= size.x + 2.0;
        let refresh = Rect::from_min_size(pos2(x, cy - 16.0), size);
        if w::icon_button(ui, refresh, Id::unique("btn-refresh"), ic::REFRESH, th.text_dim, th)
            .on_hover_text("Ekranları yeniden tara")
            .clicked()
        {
            self.core.rescan();
        }
        y + HEADER_H
    }

    fn hero(&mut self, ui: &mut Ui, full: Rect, y: f32) -> f32 {
        let ctx = ui.ctx().clone();
        let th = &self.th.clone();
        let rect = Rect::from_min_size(pos2(full.left() + PAD, y), vec2(W - 2.0 * PAD, HERO_H));
        let p = ui.painter().clone();
        p.rect(rect, 8.0, th.card, Stroke::new(1.0, th.border), egui::StrokeKind::Inside);

        let internal = self.core.internal();
        let master = self.drag_master.unwrap_or_else(|| self.core.master());
        let animated = ctx.animate_value_with_time(Id::unique("hero-anim"), master, 0.22);
        let shown = if self.drag_master.is_some() { master } else { animated };

        // Parlaklıkla güçlenen ışıma + dönen güneş
        let sc = pos2(rect.left() + 52.0, rect.top() + 60.0);
        w::radial_glow(&p.with_clip_rect(rect.shrink(1.0)), sc, 70.0, th.accent, 0.08 + 0.42 * shown / 100.0);
        w::sun(&p, sc, shown, th, 1.3);

        // Büyük yüzde
        let nx = rect.left() + 106.0;
        let g = p.layout_no_wrap(format!("{shown:.0}"), theme::light(50.0), th.text);
        p.galley(pos2(nx, rect.top() + 6.0), g.clone(), th.text);
        p.text(pos2(nx + g.size().x + 3.0, rect.top() + 22.0), Align2::LEFT_TOP, "%", theme::semibold(18.0), th.text_dim);

        let title = if internal.is_some() { "Windows parlaklığı" } else { "Tüm ekranlar" };
        p.text(pos2(nx + 2.0, rect.top() + 76.0), Align2::LEFT_TOP, title, theme::semibold(13.0), th.text);

        // Senkron durumu: Windows'tan değişiklik gelince nabız atan nokta
        let linked_n = self
            .core
            .externals()
            .iter()
            .filter(|s| s.status() != Status::Unsupported && self.core.monitor_cfg(&s.info.key).linked)
            .count();
        let dot = pos2(nx + 6.0, rect.top() + 104.0);
        let pulse = self
            .core
            .last_system_event()
            .map(|t| t.elapsed().as_secs_f32())
            .filter(|s| *s < 1.6);
        p.circle_filled(dot, 3.5, if internal.is_some() { th.accent } else { th.text_faint });
        if let Some(s) = pulse {
            let k = s / 1.6;
            p.circle_stroke(dot, 3.5 + 10.0 * k, Stroke::new(1.5, with_alpha(th.accent, 1.0 - k)));
            ctx.request_repaint();
        }
        let status = match (&internal, pulse.is_some()) {
            (Some(_), true) => "Senkronlandı",
            (Some(_), false) => "Hızlı Ayarlar",
            (None, _) => "Ana sürgü",
        };
        let status = format!("{status}  ·  {linked_n} ekran bağlı");
        let sx = nx + 16.0;
        w::text_trunc(&p, pos2(sx, rect.top() + 96.0), &status, theme::regular(12.0), th.text_dim, rect.right() - 14.0 - sx);

        // Ana sürgü
        let srect = Rect::from_min_max(pos2(rect.left() + 14.0, rect.top() + 122.0), pos2(rect.right() - 14.0, rect.top() + 148.0));
        let out = w::slider(ui, srect, Id::unique("hero-slider"), shown, true, th);
        match out.value {
            Some(v) => {
                if self.drag_master.is_none_or(|d| (d - v).abs() >= 0.5) {
                    self.core.cancel_fade();
                    self.core.set_master(v);
                }
                self.drag_master = Some(v);
            }
            None => self.drag_master = None,
        }
        if ui.rect_contains_pointer(rect) {
            let n = w::wheel_notches(ui);
            if n.abs() > 0.01 {
                self.core.cancel_fade();
                self.core.set_master((master + n * 2.0).clamp(0.0, 100.0).round());
            }
        }
        y + HERO_H + GAP
    }

    fn section(&self, ui: &Ui, full: Rect, y: f32, title: &str, right: Option<String>) {
        let p = ui.painter();
        let cy = y + SECTION_H * 0.58;
        p.text(pos2(full.left() + PAD + 4.0, cy), Align2::LEFT_CENTER, title, theme::semibold(12.0), self.th.text_dim);
        if let Some(r) = right {
            p.text(pos2(full.right() - PAD - 4.0, cy), Align2::RIGHT_CENTER, r, theme::regular(12.0), self.th.text_faint);
        }
    }

    fn monitors(&mut self, ui: &mut Ui, full: Rect, mut y: f32) -> f32 {
        let exts = self.core.externals();
        let hint = (!exts.is_empty()).then(|| format!("{} harici", exts.len()));
        self.section(ui, full, y, "Ekranlar", hint);
        y += SECTION_H;

        if exts.is_empty() {
            let th = &self.th.clone();
            let rect = Rect::from_min_size(pos2(full.left() + PAD, y), vec2(W - 2.0 * PAD, EMPTY_H));
            let p = ui.painter();
            p.rect(rect, 8.0, th.card, Stroke::new(1.0, th.border), egui::StrokeKind::Inside);
            w::glyph_at(p, pos2(rect.left() + 32.0, rect.center().y), ic::MONITOR, 18.0, th.text_faint, th);
            p.text(pos2(rect.left() + 56.0, rect.center().y - 9.0), Align2::LEFT_CENTER, "Harici monitör yok", theme::semibold(13.0), th.text);
            p.text(pos2(rect.left() + 56.0, rect.center().y + 10.0), Align2::LEFT_CENTER, "Bağladığınızda burada otomatik belirir", theme::regular(12.0), th.text_faint);
            return y + EMPTY_H + GAP;
        }

        for s in exts {
            y = self.card(ui, full, y, &s) + GAP;
        }
        y
    }

    fn card(&mut self, ui: &mut Ui, full: Rect, y: f32, s: &Arc<Slot>) -> f32 {
        let ctx = ui.ctx().clone();
        let th = &self.th.clone();
        let key = s.info.key.clone();
        let expanded = self.expanded.contains(&key);
        let ext_t = ctx.animate_bool_with_time(Id::unique(("exp", &key)), expanded, 0.18);
        let h = CARD_H + CARD_EXTRA * ext_t;
        let rect = Rect::from_min_size(pos2(full.left() + PAD, y), vec2(W - 2.0 * PAD, h));
        let p = ui.painter().clone();

        let hov = ctx.animate_bool_with_time(Id::unique(("card-h", &key)), ui.rect_contains_pointer(rect), 0.12);
        p.rect(rect, 8.0, lerp_color(th.card, th.card_hover, hov), Stroke::new(1.0, th.border), egui::StrokeKind::Inside);

        let status = s.status();
        let cfg = self.core.monitor_cfg(&key);
        let ready = status == Status::Ready;

        // Simge kutusu
        let ib = Rect::from_min_size(pos2(rect.left() + 14.0, rect.top() + 14.0), vec2(36.0, 36.0));
        p.rect_filled(ib, 6.0, with_alpha(Color32::WHITE, 0.05));
        let (glyph, icol) = match status {
            Status::Unsupported => (ic::WARNING, th.text_faint),
            _ if cfg.linked => (ic::MONITOR, th.accent),
            _ => (ic::MONITOR, th.text_dim),
        };
        w::glyph_at(&p, ib.center(), glyph, 18.0, icol, th);

        // Bağlı / Serbest hapı
        let pill = Rect::from_min_size(pos2(rect.right() - 14.0 - 80.0, rect.top() + 19.0), vec2(80.0, 26.0));
        match status {
            Status::Ready => {
                if w::link_pill(ui, pill, Id::unique(("pill", &key)), cfg.linked, th) {
                    self.core.set_linked(&key, !cfg.linked);
                    self.toasts.remove(&key);
                }
            }
            Status::Probing => w::spinner(ui, pos2(pill.right() - 12.0, pill.center().y), 7.0, th.text_faint),
            Status::Unsupported => {}
        }

        // Ad + alt başlık
        let tx = rect.left() + 60.0;
        w::text_trunc(&p, pos2(tx, rect.top() + 13.0), &s.info.name, theme::semibold(14.0), th.text, pill.left() - 8.0 - tx);
        let toast = self.toasts.get(&key).filter(|(_, t)| t.elapsed() < Duration::from_millis(2600)).map(|(m, _)| m.clone());
        let (sub, sub_col) = match (&toast, status) {
            (Some(m), _) => (m.clone(), th.accent),
            (None, Status::Probing) => ("DDC/CI ile bağlanıyor…".to_string(), th.text_faint),
            (None, Status::Unsupported) => ("DDC/CI yanıt vermiyor".to_string(), th.text_faint),
            (None, Status::Ready) if cfg.linked && cfg.is_full_range() => ("Hızlı Ayarlar'ı izliyor".to_string(), th.text_dim),
            (None, Status::Ready) if cfg.linked => {
                (format!("Hızlı Ayarlar'ı izliyor  ·  %{:.0}–%{:.0}", cfg.lo, cfg.hi), th.text_dim)
            }
            (None, Status::Ready) => ("Serbest mod  ·  DDC/CI".to_string(), th.text_dim),
        };
        if toast.is_some() {
            ctx.request_repaint_after(Duration::from_millis(200));
        }
        w::text_trunc(&p, pos2(tx, rect.top() + 34.0), &sub, theme::regular(12.0), sub_col, pill.left() - 8.0 - tx);

        let ry = rect.top() + 74.0;
        if status == Status::Unsupported {
            p.text(pos2(rect.left() + 14.0, ry), Align2::LEFT_CENTER, "Monitör menüsünden DDC/CI'ı açıp yeniden tarayın", theme::regular(12.0), th.text_faint);
            let b = Rect::from_center_size(pos2(rect.right() - 14.0 - 13.0, ry), vec2(28.0, 28.0));
            if w::icon_button(ui, b, Id::unique(("retry", &key)), ic::REFRESH, th.text_dim, th).on_hover_text("Yeniden tara").clicked() {
                self.core.rescan();
            }
            return y + h;
        }

        // Sürgü + değer + açılır ok
        let chevron = Rect::from_center_size(pos2(rect.right() - 14.0 - 13.0, ry), vec2(26.0, 26.0));
        let value_right = chevron.left() - 4.0;
        let srect = Rect::from_min_max(pos2(rect.left() + 10.0, ry - 13.0), pos2(value_right - 38.0, ry + 13.0));
        let val = match self.drag_ext.get(&key) {
            Some(v) => *v,
            None => ctx.animate_value_with_time(Id::unique(("val", &key)), s.value().unwrap_or(0.0), 0.25),
        };
        let out = w::slider(ui, srect, Id::unique(("slider", &key)), val, ready, th);
        let mut manual: Option<f32> = None;
        match out.value {
            Some(v) => {
                if self.drag_ext.get(&key).is_none_or(|d| (d - v).abs() >= 0.5) {
                    manual = Some(v);
                }
                self.drag_ext.insert(key.clone(), v);
            }
            None => {
                self.drag_ext.remove(&key);
            }
        }
        if ready && ui.rect_contains_pointer(rect) && !ui.rect_contains_pointer(Rect::from_min_max(rect.min, pos2(rect.right(), rect.top() + 56.0))) {
            let n = w::wheel_notches(ui);
            if n.abs() > 0.01 {
                manual = Some((s.value().unwrap_or(0.0) + n * 2.0).clamp(0.0, 100.0).round());
            }
        }
        if let Some(v) = manual {
            if cfg.linked {
                // Elle oynamak = bu ekranı serbest bırakmak.
                self.core.set_linked(&key, false);
                self.toasts.insert(key.clone(), ("Serbest moda geçti".into(), Instant::now()));
            }
            self.core.set_monitor(&key, v);
        }
        let shown = self.drag_ext.get(&key).copied().unwrap_or(val);
        p.text(pos2(value_right, ry), Align2::RIGHT_CENTER, format!("%{shown:.0}"), theme::semibold(13.0), if ready { th.text } else { th.text_faint });

        let cg = if expanded { ic::CHEVRON_UP } else { ic::CHEVRON_DOWN };
        if w::icon_button(ui, chevron, Id::unique(("chev", &key)), cg, th.text_dim, th)
            .on_hover_text("Senkron aralığı")
            .clicked()
        {
            if expanded {
                self.expanded.remove(&key);
            } else {
                self.expanded.insert(key.clone());
            }
        }

        // Açılır bölüm: Hızlı Ayarlar %0–100 → bu monitörün alt–üst sınırı
        if ext_t > 0.01 {
            let clip = p.with_clip_rect(rect.shrink(1.0));
            let top = rect.top() + CARD_H;
            clip.line_segment(
                [pos2(rect.left() + 14.0, top - 4.0), pos2(rect.right() - 14.0, top - 4.0)],
                Stroke::new(1.0, with_alpha(Color32::WHITE, 0.06 * ext_t)),
            );
            let (lo, hi) = self.drag_range.get(&key).copied().unwrap_or((cfg.lo, cfg.hi));
            let fade = |c: Color32| with_alpha(c, ext_t);
            clip.text(pos2(rect.left() + 14.0, top + 12.0), Align2::LEFT_CENTER, "Senkron aralığı", theme::semibold(12.0), fade(th.text_dim));
            clip.text(pos2(rect.right() - 14.0, top + 12.0), Align2::RIGHT_CENTER, format!("%{lo:.0} – %{hi:.0}"), theme::regular(12.0), fade(th.text));
            if ext_t > 0.9 {
                let rr = Rect::from_min_max(pos2(rect.left() + 10.0, top + 24.0), pos2(rect.right() - 10.0, top + 50.0));
                let out = w::range_slider(ui, rr, Id::unique(("range", &key)), cfg.lo, cfg.hi, th);
                match out.value {
                    Some((a, b)) => {
                        if self.drag_range.get(&key).is_none_or(|(x, y)| (x - a).abs() >= 0.5 || (y - b).abs() >= 0.5) {
                            self.core.set_range(&key, a.round(), b.round());
                        }
                        self.drag_range.insert(key.clone(), (a.round(), b.round()));
                    }
                    None => {
                        self.drag_range.remove(&key);
                    }
                }
            }
        }
        y + h
    }

    fn scenes(&mut self, ui: &mut Ui, full: Rect, y: f32) -> f32 {
        self.section(ui, full, y, "Sahneler", None);
        let y = y + SECTION_H;
        let th = &self.th.clone();
        let gap = 8.0;
        let bw = (W - 2.0 * PAD - 3.0 * gap) / 4.0;
        let master = self.core.master();
        for (i, (name, glyph, value)) in SCENES.iter().enumerate() {
            let rect = Rect::from_min_size(pos2(full.left() + PAD + i as f32 * (bw + gap), y), vec2(bw, SCENES_H));
            let id = Id::unique(("scene", i));
            let resp = ui.interact(rect, id, Sense::click());
            let hov = ui.ctx().animate_bool_with_time(id.with("h"), resp.hovered(), 0.12);
            let active = ui.ctx().animate_bool_with_time(id.with("a"), (master - value).abs() < 1.5, 0.2);
            let p = ui.painter();
            let fill = lerp_color(lerp_color(th.card, th.card_hover, hov), lerp_color(th.card, th.accent, 0.16), active);
            p.rect(rect, 8.0, fill, Stroke::new(1.0, lerp_color(th.border, th.accent, active * 0.8)), egui::StrokeKind::Inside);
            w::glyph_at(p, pos2(rect.center().x, rect.top() + 23.0), glyph, 18.0, lerp_color(th.text_dim, th.accent, active), th);
            p.text(pos2(rect.center().x, rect.top() + 46.0), Align2::CENTER_CENTER, *name, theme::regular(12.0), th.text);
            if resp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if resp.on_hover_text(format!("Tüm ekranlar  ·  %{value:.0}")).clicked() {
                self.core.fade_to(*value);
            }
        }
        y + SCENES_H
    }

    /// Hızlı Ayarlar açılınca kartı yanına koy, kapanınca kaldır.
    fn sync_quick_settings(&mut self, ctx: &egui::Context) {
        if self.hwnd == 0 {
            return;
        }
        let seen = *self.qs_seen.lock().unwrap();
        match (seen, self.qs_attached) {
            // Flyout açıkken kart çıkmaz (flyout zaten aynı işi görüyor).
            (Some(qs), attached) if !self.visible => {
                if attached != Some(qs) {
                    if attached.is_none() {
                        // Odak almasın: Hızlı Ayarlar odağı kaybederse kendini kapatır.
                        sys::set_noactivate(self.hwnd, true);
                        self.osd_until = None;
                    }
                    sys::place_beside_quick_settings(self.hwnd, &qs, QS_W, QS_H);
                    sys::show_window_noactivate(self.hwnd);
                    self.qs_attached = Some(qs);
                    self.qs_place_frames = 3;
                    ctx.request_repaint();
                }
            }
            (None, Some(_)) => {
                self.qs_attached = None;
                self.drag_master = None;
                if !self.visible && self.osd_until.is_none() {
                    sys::hide_window(self.hwnd);
                }
            }
            _ => {}
        }
    }

    /// Hızlı Ayarlar'ın yanındaki kart: oradaki (gri, kilitli) parlaklık satırının çalışan eşi.
    fn draw_quick_settings_card(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let th = &self.th.clone();
        let full = ui.max_rect();
        let p = ui.painter().clone();
        // Hızlı Ayarlar kartının iki tonu: üst bölüm biraz açık, sürgü bölümü koyu.
        p.rect_filled(full, 0.0, Color32::from_rgb(0x2C, 0x2C, 0x2C));
        let split = full.top() + 50.0;
        p.rect_filled(Rect::from_min_max(pos2(full.left(), split), full.max), 0.0, Color32::from_rgb(0x24, 0x24, 0x24));
        p.line_segment([pos2(full.left(), split), pos2(full.right(), split)], Stroke::new(1.0, Color32::from_gray(0x3A)));

        let master = self.drag_master.unwrap_or_else(|| self.core.master());
        let anim = ctx.animate_value_with_time(Id::unique("qs-anim"), master, 0.2);
        let shown = if self.drag_master.is_some() { master } else { anim };

        // Başlık
        let ty = full.top() + 25.0;
        w::sun(&p, pos2(full.left() + 33.0, ty), shown, th, 0.45);
        p.text(pos2(full.left() + 56.0, ty), Align2::LEFT_CENTER, "Ekran parlaklığı", theme::semibold(14.0), th.text);
        let linked = self
            .core
            .externals()
            .iter()
            .filter(|s| s.status() == Status::Ready && self.core.monitor_cfg(&s.info.key).linked)
            .count();
        p.text(pos2(full.right() - 20.0, ty), Align2::RIGHT_CENTER, format!("{linked} ekran · Lumen"), theme::regular(12.0), th.text_faint);

        // Hızlı Ayarlar'daki satırın birebir düzeni: simge x≈33, sürgü 56–300 (mantıksal).
        let ry = full.bottom() - QS_ROW_FROM_BOTTOM;
        w::glyph_at(&p, pos2(full.left() + 33.0, ry), ic::SUN, 18.0, th.text, th);
        let srect = Rect::from_min_max(pos2(full.left() + 46.0, ry - 14.0), pos2(full.left() + 310.0, ry + 14.0));
        let out = w::slider(ui, srect, Id::unique("qs-slider"), shown, true, th);
        match out.value {
            Some(v) => {
                if self.drag_master.is_none_or(|d| (d - v).abs() >= 0.5) {
                    self.core.cancel_fade();
                    self.core.set_master(v);
                }
                self.drag_master = Some(v);
            }
            None => self.drag_master = None,
        }
        p.text(pos2(full.right() - 18.0, ry), Align2::RIGHT_CENTER, format!("{shown:.0}"), theme::semibold(14.0), th.text);

        // Monitörler: ad + ince çubuk + değer (bağlı olanlar vurgu renginde).
        let exts = self.core.externals();
        let mut y = ry + 34.0;
        if exts.is_empty() {
            p.text(pos2(full.left() + 56.0, y), Align2::LEFT_CENTER, "Harici monitör yok", theme::regular(12.0), th.text_faint);
        }
        let max_rows = 3usize;
        for (i, s) in exts.iter().enumerate() {
            if i == max_rows {
                p.text(pos2(full.left() + 56.0, y), Align2::LEFT_CENTER, format!("+{} ekran daha", exts.len() - max_rows), theme::regular(12.0), th.text_faint);
                break;
            }
            let cfg = self.core.monitor_cfg(&s.info.key);
            let ok = s.status() == Status::Ready;
            let v = ctx.animate_value_with_time(Id::unique(("qs-mon", &s.info.key)), s.value().unwrap_or(0.0), 0.25);
            let col = if !ok { th.text_faint } else if cfg.linked { th.accent } else { th.text_dim };
            w::glyph_at(&p, pos2(full.left() + 33.0, y), ic::MONITOR, 13.0, col, th);
            w::text_trunc(&p, pos2(full.left() + 56.0, y - 8.0), &s.info.name, theme::regular(12.5), th.text_dim, 150.0);
            let (bx0, bx1) = (full.left() + 216.0, full.left() + 300.0);
            p.rect_filled(Rect::from_min_max(pos2(bx0, y - 1.5), pos2(bx1, y + 1.5)), 1.5, with_alpha(th.track, 0.35));
            if ok {
                let x = bx0 + (bx1 - bx0) * v / 100.0;
                p.rect_filled(Rect::from_min_max(pos2(bx0, y - 1.5), pos2(x, y + 1.5)), 1.5, col);
            }
            let label = if !ok { "—".to_string() } else if cfg.linked { format!("{v:.0}") } else { format!("{v:.0} · serbest") };
            p.text(pos2(full.right() - 18.0, y), Align2::RIGHT_CENTER, label, theme::regular(12.0), if ok { th.text_dim } else { th.text_faint });
            y += 26.0;
        }

        if ui.rect_contains_pointer(full) {
            let n = w::wheel_notches(ui);
            if n.abs() > 0.01 {
                self.core.cancel_fade();
                self.core.set_master((master + n * 2.0).clamp(0.0, 100.0).round());
            }
        }
    }

    /// Windows'un parlaklık göstergesinin yerine geçen küçük OSD.
    fn draw_osd(&mut self, ui: &mut Ui) {
        let th = &self.th;
        let full = ui.max_rect();
        let p = ui.painter();
        p.rect_filled(full, 0.0, Color32::from_rgb(0x2B, 0x2B, 0x2B));
        let v = ui.ctx().animate_value_with_time(Id::unique("osd-val"), self.core.master(), 0.15);
        let cy = full.center().y;
        w::radial_glow(p, pos2(full.left() + 30.0, cy), 30.0, th.accent, 0.10 + 0.35 * v / 100.0);
        w::sun(p, pos2(full.left() + 30.0, cy), v, th, 0.62);
        let x0 = full.left() + 60.0;
        let x1 = full.right() - 58.0;
        let bar = Rect::from_min_max(pos2(x0, cy - 2.0), pos2(x1, cy + 2.0));
        p.rect_filled(bar, 2.0, with_alpha(th.track, 0.45));
        let fill = Rect::from_min_max(bar.min, pos2(x0 + (x1 - x0) * v / 100.0, bar.max.y));
        p.rect_filled(fill, 2.0, th.accent);
        p.text(pos2(full.right() - 18.0, cy), Align2::RIGHT_CENTER, format!("{v:.0}"), theme::semibold(16.0), th.text);
    }

    /// Parlaklık tuşları: öğret / kaldır.
    fn keys_section(&mut self, ui: &mut Ui, full: Rect, y: f32) -> f32 {
        let step = self.core.key_step();
        self.section(ui, full, y, "Parlaklık tuşları", Some(format!("adım %{step:.0}")));
        let y = y + SECTION_H;
        let th = &self.th.clone();
        let gap = 8.0;
        let bw = (W - 2.0 * PAD - gap) / 2.0;
        let learning = self.keys.learning();
        let t = ui.input(|i| i.time) as f32;

        for (i, (action, sign, name)) in [(KeyAction::Down, "−", "Azalt"), (KeyAction::Up, "+", "Artır")].into_iter().enumerate() {
            let rect = Rect::from_min_size(pos2(full.left() + PAD + i as f32 * (bw + gap), y), vec2(bw, KEYS_H));
            let id = Id::unique(("keychip", i));
            let resp = ui.interact(rect, id, Sense::click());
            let hov = ui.ctx().animate_bool_with_time(id.with("h"), resp.hovered(), 0.12);
            let is_learning = learning == Some(action);
            let p = ui.painter();

            let border = if is_learning {
                // Dinlerken nefes alan vurgu çerçevesi
                with_alpha(th.accent, 0.55 + 0.45 * (t * 4.0).sin().abs())
            } else {
                th.border
            };
            p.rect(rect, 8.0, lerp_color(th.card, th.card_hover, hov), Stroke::new(1.0, border), egui::StrokeKind::Inside);

            let badge = pos2(rect.left() + 22.0, rect.center().y);
            p.circle_filled(badge, 12.0, with_alpha(th.accent, if is_learning { 0.35 } else { 0.16 }));
            p.text(badge, Align2::CENTER_CENTER, sign, theme::semibold(16.0), th.accent);

            let tx = rect.left() + 42.0;
            let max_w = rect.right() - 10.0 - tx;
            let msg = self.key_msgs.get(&action).filter(|(_, _, at)| at.elapsed() < Duration::from_secs(4)).cloned();
            let (line2, col2) = if is_learning {
                ("Tuşa basın…  (Esc: kaldır)".to_string(), th.accent)
            } else if let Some((m, err, _)) = msg {
                ui.ctx().request_repaint_after(Duration::from_millis(250));
                (m, if err { Color32::from_rgb(0xFF, 0x99, 0x80) } else { th.accent })
            } else {
                match self.core.binding(action) {
                    Some(b) => (b.label, th.text),
                    None => ("Standart tuş".to_string(), th.text_dim),
                }
            };
            w::text_trunc(p, pos2(tx, rect.top() + 8.0), name, theme::regular(12.0), th.text_faint, max_w);
            w::text_trunc(p, pos2(tx, rect.top() + 26.0), &line2, theme::semibold(12.5), col2, max_w);
            if is_learning {
                ui.ctx().request_repaint();
            }
            if resp.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            let tip = "Tıklayın ve klavyedeki tuşa basın (Fn kombinasyonları dahil).\n\
                       Esc: atamayı kaldırır. Standart ekran parlaklığı tuşları her zaman çalışır.";
            if resp.on_hover_text(tip).clicked() {
                self.key_msgs.remove(&action);
                if is_learning {
                    self.keys.cancel_learn();
                } else {
                    self.keys.start_learn(action);
                }
            }
        }
        y + KEYS_H
    }

    fn footer(&mut self, ui: &mut Ui, full: Rect) {
        let rect = Rect::from_min_max(pos2(full.left(), full.bottom() - FOOTER_H), full.max);
        let cy = rect.center().y;
        {
            let th = &self.th.clone();
            let p = ui.painter();
            p.rect_filled(rect, 0.0, th.footer);
            p.line_segment([rect.left_top(), rect.right_top()], Stroke::new(1.0, Color32::from_gray(0x30)));
            w::glyph_at(p, pos2(rect.left() + PAD + 10.0, cy), ic::POWER, 14.0, th.text_dim, th);
            p.text(pos2(rect.left() + PAD + 28.0, cy), Align2::LEFT_CENTER, "Windows ile başlat", theme::regular(13.0), th.text);
        }
        let t = Rect::from_min_size(pos2(rect.right() - PAD - 40.0, cy - 10.0), vec2(40.0, 20.0));
        if w::toggle(ui, t, Id::unique("autostart"), self.autostart, &self.th) {
            self.toggle_autostart();
        }
    }
}

impl eframe::App for LumenApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if self.first_logic {
            self.first_logic = false;
            if !self.start_hidden {
                self.show(ctx, sys::cursor_pos());
            }
        }
        if self.show_flag.swap(false, Ordering::SeqCst) {
            self.show(ctx, sys::cursor_pos());
        }
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                TrayMsg::Toggle(pos) => {
                    let just_hidden = self.hidden_at.is_some_and(|t| t.elapsed() < Duration::from_millis(400));
                    if self.visible {
                        self.hide();
                    } else if !just_hidden {
                        self.show(ctx, pos);
                    }
                }
                TrayMsg::Open => self.show(ctx, sys::cursor_pos()),
                TrayMsg::Scene(v) => self.core.fade_to(v),
                TrayMsg::Autostart => self.toggle_autostart(),
                TrayMsg::Quit => {
                    self.core.save_if_dirty();
                    self.tray = None; // tepsi ikonunu temizle
                    std::process::exit(0);
                }
            }
        }

        while let Ok(ev) = self.key_rx.try_recv() {
            match ev {
                KeyEvent::Fired => {
                    // Flyout açıksa zaten görünüyor; değilse Windows OSD'si gibi gösterge çıkar.
                    // Kart Hızlı Ayarlar'ın yanında açıksa değer zaten orada görünüyor.
                    if !self.visible && self.qs_attached.is_none() && self.core.osd_enabled() && self.hwnd != 0 {
                        if self.osd_until.is_none() {
                            sys::set_noactivate(self.hwnd, true);
                            sys::place_osd(self.hwnd, OSD_W, OSD_H);
                            sys::show_window_noactivate(self.hwnd);
                        }
                        self.osd_until = Some(Instant::now() + Duration::from_millis(1600));
                        ctx.request_repaint();
                    }
                }
                KeyEvent::Learned(a, label) => {
                    let msg = match label {
                        Some(l) => l,
                        None => "Kaldırıldı".to_string(),
                    };
                    self.key_msgs.insert(a, (msg, false, Instant::now()));
                }
                KeyEvent::LearnTimeout(a) => {
                    self.key_msgs.insert(a, ("Tuş ulaşmadı".into(), true, Instant::now()));
                }
                KeyEvent::NeedModifier(a) => {
                    self.key_msgs.insert(a, ("Ctrl veya Alt ile basın".into(), true, Instant::now()));
                }
                KeyEvent::Conflict(a, l) => {
                    self.key_msgs.insert(a, (format!("{l} meşgul"), true, Instant::now()));
                }
            }
        }

        self.sync_quick_settings(ctx);

        if !self.visible && self.osd_until.is_some_and(|t| Instant::now() >= t) {
            self.osd_until = None;
            sys::hide_window(self.hwnd);
        }

        // Açık bir mod yokken pencere görünürse (eframe ilk kareden sonra kendisi gösterir)
        // hemen gizle: aksi halde ekranda kimsenin kapatmadığı boş bir panel kalır.
        if !self.has_mode() && self.hwnd != 0 && sys::is_window_visible(self.hwnd) {
            sys::hide_window(self.hwnd);
        }

        let n = self.core.externals().len() + self.core.internal().is_some() as usize;
        if let Some(t) = &mut self.tray {
            t.update(self.core.master(), n);
        }
        if self.drag_master.is_none() && self.drag_ext.is_empty() && self.drag_range.is_empty() {
            self.core.save_if_dirty();
        }
    }

    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        if !self.visible && let Some(qs) = self.qs_attached {
            self.draw_quick_settings_card(ui);
            if self.qs_place_frames > 0 {
                self.qs_place_frames -= 1;
                sys::place_beside_quick_settings(self.hwnd, &qs, QS_W, QS_H);
                ctx.request_repaint();
            }
            return;
        }
        if !self.visible {
            if let Some(until) = self.osd_until {
                let now = Instant::now();
                if now >= until {
                    self.osd_until = None;
                    sys::hide_window(self.hwnd);
                } else {
                    self.draw_osd(ui);
                    ctx.request_repaint_after(until - now);
                }
            }
            if !self.has_mode() {
                // eframe pencereyi bu kareden sonra gösterebilir; logic() bir tur daha dönüp gizlesin.
                ctx.request_repaint();
            }
            return;
        }
        self.handle_window_state(&ctx);

        let full = ui.max_rect();
        ui.painter().rect_filled(full, 0.0, self.th.bg);
        let mut y = full.top();
        y = self.header(ui, full, y);
        y = self.hero(ui, full, y);
        y = self.monitors(ui, full, y);
        let y = self.keys_section(ui, full, y);
        self.scenes(ui, full, y);
        self.footer(ui, full);

        // Boyut değiştiyse (kart açıldı, monitör eklendi) alttan sabit kalarak büyü.
        let want = self.desired_height();
        if (want - self.placed_h).abs() > 0.5 || self.place_frames > 0 {
            sys::place_flyout(self.hwnd, W, want, self.anchor);
            self.placed_h = want;
            self.place_frames = self.place_frames.saturating_sub(1);
            ctx.request_repaint();
        }
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        self.th.bg.to_normalized_gamma_f32()
    }
}
