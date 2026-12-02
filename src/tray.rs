//! Sistem tepsisi: sol tık flyout'u açar/kapatır, sağ tık menüsü sahneleri sunar.
//! İkon canlıdır: parlaklık arttıkça güneşin daha çok ışını yanar.

use std::sync::mpsc::Sender;

use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem, Submenu};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use crate::theme;

pub const SCENES: [(&str, &str, f32); 4] = [
    ("Gece", theme::ic::MOON, 10.0),
    ("Film", theme::ic::MOVIE, 40.0),
    ("Okuma", theme::ic::READ, 70.0),
    ("Gündüz", theme::ic::SUN, 100.0),
];

pub enum TrayMsg {
    Toggle((i32, i32)),
    Open,
    Scene(f32),
    Autostart,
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
        let open = MenuItem::with_id("open", "Lumen'i aç", true, None);
        let scenes = Submenu::new("Sahne", true);
        for (i, (name, _, value)) in SCENES.iter().enumerate() {
            let item = MenuItem::with_id(format!("scene:{i}"), format!("{name}  ·  %{value:.0}"), true, None);
            let _ = scenes.append(&item);
        }
        let autostart = CheckMenuItem::with_id("autostart", "Windows ile başlat", true, autostart_on, None);
        let quit = MenuItem::with_id("quit", "Çıkış", true, None);

        let menu = Menu::new();
        let _ = menu.append_items(&[
            &open,
            &PredefinedMenuItem::separator(),
            &scenes,
            &autostart,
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
                "open" => Some(TrayMsg::Open),
                "autostart" => Some(TrayMsg::Autostart),
                "quit" => Some(TrayMsg::Quit),
                s => s
                    .strip_prefix("scene:")
                    .and_then(|i| i.parse::<usize>().ok())
                    .and_then(|i| SCENES.get(i))
                    .map(|s| TrayMsg::Scene(s.2)),
            };
            if let Some(m) = msg {
                let _ = t2.send(m);
                w2();
            }
        })));

        Some(Self { icon, autostart, shown_rays: None, shown_tip: None })
    }

    /// İkonu ve ipucunu yalnızca görünür bir değişiklik olduğunda günceller.
    pub fn update(&mut self, level: f32, screens: usize) {
        let rays = ((level / 100.0) * 8.0).ceil().clamp(1.0, 8.0) as u8;
        if self.shown_rays != Some(rays) {
            self.shown_rays = Some(rays);
            let _ = self.icon.set_icon(make_icon(level));
        }
        let pct = level.round() as u8;
        if self.shown_tip != Some(pct) {
            self.shown_tip = Some(pct);
            let tip = format!("Lumen  ·  %{pct}  ·  {screens} ekran");
            let _ = self.icon.set_tooltip(Some(tip));
        }
    }

    pub fn set_autostart_checked(&self, on: bool) {
        self.autostart.set_checked(on);
    }
}
