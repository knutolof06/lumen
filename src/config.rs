//! Kalıcı ayarlar: %APPDATA%\Lumen\config.json

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::PathBuf;

/// Tek bir harici monitörün senkron ayarı.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct MonitorCfg {
    /// Hızlı Ayarlar sürgüsünü (ana parlaklığı) takip etsin mi?
    pub linked: bool,
    /// Ana parlaklık %0 iken bu monitörün alacağı değer.
    pub lo: f32,
    /// Ana parlaklık %100 iken bu monitörün alacağı değer.
    pub hi: f32,
}

impl Default for MonitorCfg {
    fn default() -> Self {
        Self { linked: true, lo: 0.0, hi: 100.0 }
    }
}

impl MonitorCfg {
    /// Ana parlaklığı bu monitörün aralığına eşler.
    pub fn map(&self, master: f32) -> f32 {
        (self.lo + (self.hi - self.lo) * master / 100.0).clamp(0.0, 100.0)
    }

    pub fn is_full_range(&self) -> bool {
        self.lo <= 0.5 && self.hi >= 99.5
    }
}

/// Parlaklık tuşu yönü.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum KeyAction {
    Up,
    Down,
}

/// Bir tuşun Windows'a nasıl ulaştığı.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum Trigger {
    /// Klasik tuş (+ değiştiriciler). RegisterHotKey ile yakalanır, başka uygulamaya gitmez.
    Key { vk: u16, ctrl: bool, alt: bool, shift: bool, win: bool },
    /// HID tüketici sayfası (0x0C) kullanımı: medya/parlaklık tuşları.
    /// `fn_held`: yalnız klavyenin Fn tuşu basılıyken geçerli (ör. Fn + ses tekerleği).
    Consumer {
        usage: u16,
        #[serde(default)]
        fn_held: bool,
    },
    /// Üreticiye özel HID raporu (ör. klavye ışığı tuşu yazılıma rapor gönderiyorsa).
    Hid { device: String, page: u16, usage: u16, report: Vec<u8> },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct KeyBinding {
    pub trigger: Trigger,
    pub label: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub monitors: BTreeMap<String, MonitorCfg>,
    /// Flyout odağı kaybedince açık kalsın mı?
    pub pinned: bool,
    /// Dahili ekran yokken kullanılan sanal ana parlaklık.
    pub virtual_master: f32,
    pub key_up: Option<KeyBinding>,
    pub key_down: Option<KeyBinding>,
    /// Bir tuş basışında değişecek yüzde.
    pub key_step: f32,
    /// Tuşla değiştirince ekranda gösterge çıksın mı?
    pub osd: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            monitors: BTreeMap::new(),
            pinned: false,
            virtual_master: 70.0,
            key_up: None,
            key_down: None,
            key_step: 10.0,
            osd: true,
        }
    }
}

impl Config {
    pub fn dir() -> PathBuf {
        let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
        base.join("Lumen")
    }

    fn path() -> PathBuf {
        Self::dir().join("config.json")
    }

    pub fn load() -> Self {
        std::fs::read_to_string(Self::path())
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        let dir = Self::dir();
        if std::fs::create_dir_all(&dir).is_err() {
            return;
        }
        if let Ok(json) = serde_json::to_string_pretty(self) {
            // Önce geçici dosyaya yaz, sonra yer değiştir: yarım kalan yazım ayarları bozmasın.
            let tmp = dir.join("config.json.tmp");
            if std::fs::write(&tmp, json).is_ok() {
                let _ = std::fs::rename(&tmp, Self::path());
            }
        }
    }

    pub fn monitor(&self, key: &str) -> MonitorCfg {
        self.monitors.get(key).cloned().unwrap_or_default()
    }

    pub fn monitor_mut(&mut self, key: &str) -> &mut MonitorCfg {
        self.monitors.entry(key.to_string()).or_default()
    }

    pub fn binding(&self, a: KeyAction) -> Option<&KeyBinding> {
        match a {
            KeyAction::Up => self.key_up.as_ref(),
            KeyAction::Down => self.key_down.as_ref(),
        }
    }

    pub fn binding_mut(&mut self, a: KeyAction) -> &mut Option<KeyBinding> {
        match a {
            KeyAction::Up => &mut self.key_up,
            KeyAction::Down => &mut self.key_down,
        }
    }
}
