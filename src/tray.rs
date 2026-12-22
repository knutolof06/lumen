//! Sistem tepsisi: sol tık paneli açar/kapatır, sağ tık menüsünde birkaç seçenek vardır.
//! İkon canlıdır: parlaklık arttıkça güneşin daha çok ışını yanar.

use std::sync::mpsc::Sender;

use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use crate::theme;

pub enum TrayMsg {
    Toggle((i32, i32)),
    Autostart,
    Widget,
    Quit,
}

pub struct Tray {
    icon: TrayIcon,
    autostart: CheckMenuItem,
    shown_rays: Option<u8>,
    shown_tip: Option<u8>,
}

fn make_icon(level: f32) -> Option<Icon> {
    Icon::from_rgba(theme::sun_rgba(32, level, [255, 255, 255]), 32, 32).ok()
}

impl Tray {
    pub fn new(tx: Sender<TrayMsg>, wake: impl Fn() + Send + Sync + Clone + 'static, autostart_on: bool) -> Option<Self> {
        let autostart = CheckMenuItem::with_id("autostart", "Windows ile başlat", true, autostart_on, None);
        let widget = MenuItem::with_id("widget", "Windows widget'ı ekle / kaldır…", true, None);
        let quit = MenuItem::with_id("quit", "Çıkış", true, None);

        let menu = Menu::new();
        let _ = menu.append_items(&[
            &autostart,
            &widget,
            &PredefinedMenuItem::separator(),
            &quit,
        ]);

        let icon = TrayIconBuilder::new()
            .with_icon(make_icon(100.0)?)
            .with_tooltip("Lumen")
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .build()
            .ok()?;

        let (t1, w1) = (tx.clone(), wake.clone());
        TrayIconEvent::set_event_handler(Some(move |e: TrayIconEvent| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                position,
                ..
            } = e
            {
                let _ = t1.send(TrayMsg::Toggle((position.x as i32, position.y as i32)));
                w1();
            }
        }));

        let (t2, w2) = (tx, wake);
        MenuEvent::set_event_handler(Some(std::sync::Arc::new(move |e: MenuEvent| {
            let id = e.id().0.as_str();
            let msg = match id {
                "autostart" => Some(TrayMsg::Autostart),
                "widget" => Some(TrayMsg::Widget),
                "quit" => Some(TrayMsg::Quit),
                _ => None,
            };
            if let Some(m) = msg {
                let _ = t2.send(m);
                w2();
            }
        })));

        Some(Self { icon, autostart, shown_rays: None, shown_tip: None })
    }

    /// İkonu ve ipucunu yalnızca görünür bir değişiklik olduğunda günceller.
    pub fn update(&mut self, level: f32) {
        let rays = ((level / 100.0) * 8.0).ceil().clamp(1.0, 8.0) as u8;
        if self.shown_rays != Some(rays) {
            self.shown_rays = Some(rays);
            let _ = self.icon.set_icon(make_icon(level));
        }
        let pct = level.round() as u8;
        if self.shown_tip != Some(pct) {
            self.shown_tip = Some(pct);
            let tip = format!("Lumen  ·  %{pct}");
            let _ = self.icon.set_tooltip(Some(tip));
        }
    }

    pub fn set_autostart_checked(&self, on: bool) {
        self.autostart.set_checked(on);
    }
}
