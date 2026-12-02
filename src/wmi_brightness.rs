//! Dahili panel parlaklığı (ROOT\WMI).
//!
//! Hızlı Ayarlar sürgüsü ve klavyedeki Fn parlaklık tuşları bu değeri değiştirir;
//! her değişiklikte WMI `WmiMonitorBrightnessEvent` yayınlar. Lumen bu olayı dinleyip
//! harici monitörlere yansıtır — "tek sürgü, tüm ekranlar" fikrinin kalbi burası.

use serde::Deserialize;
use wmi::{Variant, WMIConnection};

const NAMESPACE: &str = "ROOT\\WMI";

#[derive(Deserialize, Debug)]
#[allow(non_snake_case)]
struct WmiMonitorBrightness {
    InstanceName: String,
    CurrentBrightness: u8,
}

#[derive(Deserialize, Debug)]
#[allow(non_snake_case)]
struct WmiMonitorBrightnessMethods {
    __Path: String,
    InstanceName: String,
}

#[derive(Deserialize, Debug)]
#[allow(non_snake_case)]
pub struct WmiMonitorBrightnessEvent {
    pub InstanceName: String,
    pub Brightness: u8,
}

fn matches(instance: &str, prefix: &str) -> bool {
    instance.to_ascii_lowercase().starts_with(&prefix.to_ascii_lowercase())
}

/// Bir iş parçacığına bağlı WMI oturumu (WMIConnection `Send` değildir).
pub struct InternalPanel {
    con: WMIConnection,
    method_path: String,
    instance: String,
}

impl InternalPanel {
    pub fn open(prefix: &str) -> Option<Self> {
        let con = WMIConnection::with_namespace_path(NAMESPACE).ok()?;
        let methods: Vec<WmiMonitorBrightnessMethods> =
            con.raw_query("SELECT * FROM WmiMonitorBrightnessMethods").ok()?;
        let m = methods
            .iter()
            .find(|m| matches(&m.InstanceName, prefix))
            .or_else(|| (methods.len() == 1).then(|| &methods[0]))?;
        Some(Self { method_path: m.__Path.clone(), instance: m.InstanceName.clone(), con })
    }

    pub fn instance(&self) -> &str {
        &self.instance
    }

    pub fn read(&self) -> Option<u8> {
        let rows: Vec<WmiMonitorBrightness> = self
            .con
            .raw_query("SELECT InstanceName, CurrentBrightness FROM WmiMonitorBrightness")
            .ok()?;
        rows.iter()
            .find(|r| r.InstanceName.eq_ignore_ascii_case(&self.instance))
            .map(|r| r.CurrentBrightness.min(100))
    }

    pub fn write(&self, value: u8) -> bool {
        let run = || -> wmi::WMIResult<()> {
            let in_params = self
                .con
                .get_object("WmiMonitorBrightnessMethods")?
                .get_method("WmiSetBrightness")?
                .ok_or(wmi::WMIError::ResultEmpty)?
                .spawn_instance()?;
            // WMI uint32 parametreleri VT_I4, uint8 parametreleri VT_UI1 bekler.
            in_params.put_property("Timeout", Variant::I4(0))?;
            in_params.put_property("Brightness", Variant::UI1(value.min(100)))?;
            self.con.exec_method(&self.method_path, "WmiSetBrightness", Some(&in_params))?;
            Ok(())
        };
        run().is_ok()
    }
}

/// Parlaklık olaylarını bloklayarak dinler; bağlantı koparsa `Err` döner.
pub fn watch(mut on_event: impl FnMut(WmiMonitorBrightnessEvent)) -> wmi::WMIResult<()> {
    let con = WMIConnection::with_namespace_path(NAMESPACE)?;
    let iter = con.raw_notification::<WmiMonitorBrightnessEvent>(
        "SELECT * FROM WmiMonitorBrightnessEvent",
    )?;
    for ev in iter {
        on_event(ev?);
    }
    Ok(())
}
