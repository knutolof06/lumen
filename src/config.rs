//! Kalıcı ayar: %APPDATA%\Lumen\config.json
//!
//! Tek bilgi son parlaklıktır ve yalnız Windows parlaklığı (WMI) olmayan cihazlarda,
//! yani masaüstü bilgisayarlarda gerekir. Eski sürümlerin diğer alanları yok sayılır.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    #[serde(alias = "virtual_master")]
    pub level: f32,
}

impl Default for Config {
    fn default() -> Self {
        Self { level: 70.0 }
    }
}

impl Config {
    fn dir() -> PathBuf {
        std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir).join("Lumen")
    }

    pub fn load() -> Self {
        std::fs::read_to_string(Self::dir().join("config.json"))
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        let dir = Self::dir();
        let Ok(json) = serde_json::to_string_pretty(self) else { return };
        // Önce geçici dosyaya yaz, sonra yer değiştir: yarım kalan yazım ayarı bozmasın.
        let tmp = dir.join("config.json.tmp");
        if std::fs::create_dir_all(&dir).is_ok() && std::fs::write(&tmp, json).is_ok() {
            let _ = std::fs::rename(&tmp, dir.join("config.json"));
        }
    }
}
