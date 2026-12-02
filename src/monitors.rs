//! Aktif ekranların keşfi.
//!
//! `QueryDisplayConfig` her aktif yol için kaynak (GDI adı, ör. `\\.\DISPLAY1`) ve
//! hedef (dostça ad, cihaz yolu, bağlantı teknolojisi) bilgisini verir. GDI adını
//! `EnumDisplayMonitors` ile HMONITOR'a eşleyip DDC/CI için fiziksel monitöre ulaşırız.

use std::collections::HashMap;
use std::mem::size_of;

use windows::Win32::Devices::Display::*;
use windows::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO, MONITORINFOEXW,
};
use windows::core::BOOL;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Dizüstü paneli: WMI üzerinden kontrol edilir, Hızlı Ayarlar sürgüsü bunu yönetir.
    Internal,
    /// Harici monitör: DDC/CI (VCP 0x10) ile kontrol edilir.
    External,
}

#[derive(Clone, Debug)]
pub struct MonitorInfo {
    /// Ayarlarda kullanılan kalıcı anahtar (ör. `AOC2702#5&1a2b3c4d&0&UID256`).
    pub key: String,
    pub name: String,
    pub kind: Kind,
    pub hmonitor: isize,
    /// Aynı HMONITOR altında (klon modu) kaçıncı fiziksel monitör.
    pub phys_index: usize,
    /// WMI InstanceName öneki (ör. `DISPLAY\BOE0B9F\5&1a2b3c4d&0&UID257`).
    pub instance_prefix: String,
    /// Masaüstündeki sol kenar: kartları fiziksel diziliş sırasıyla göstermek için.
    pub left: i32,
}

fn wide_to_string(w: &[u16]) -> String {
    let len = w.iter().position(|&c| c == 0).unwrap_or(w.len());
    String::from_utf16_lossy(&w[..len]).trim().to_string()
}

struct GdiMonitor {
    device: String,
    hmonitor: isize,
    left: i32,
}

unsafe extern "system" fn enum_cb(h: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
    unsafe {
        let list = &mut *(data.0 as *mut Vec<GdiMonitor>);
        let mut mi = MONITORINFOEXW::default();
        mi.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        if GetMonitorInfoW(h, &mut mi as *mut MONITORINFOEXW as *mut MONITORINFO).as_bool() {
            list.push(GdiMonitor {
                device: wide_to_string(&mi.szDevice),
                hmonitor: h.0 as isize,
                left: mi.monitorInfo.rcMonitor.left,
            });
        }
    }
    BOOL(1)
}

fn gdi_monitors() -> Vec<GdiMonitor> {
    let mut list: Vec<GdiMonitor> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(enum_cb),
            LPARAM(&mut list as *mut Vec<GdiMonitor> as isize),
        );
    }
    list
}

fn active_paths() -> Vec<DISPLAYCONFIG_PATH_INFO> {
    unsafe {
        for _ in 0..4 {
            let mut np = 0u32;
            let mut nm = 0u32;
            if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut np, &mut nm) != ERROR_SUCCESS {
                return Vec::new();
            }
            let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); np as usize];
            let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); nm as usize];
            let r = QueryDisplayConfig(
                QDC_ONLY_ACTIVE_PATHS,
                &mut np,
                paths.as_mut_ptr(),
                &mut nm,
                modes.as_mut_ptr(),
                None,
            );
            if r == ERROR_SUCCESS {
                paths.truncate(np as usize);
                return paths;
            }
            if r != ERROR_INSUFFICIENT_BUFFER {
                return Vec::new();
            }
        }
    }
    Vec::new()
}

fn source_name(p: &DISPLAYCONFIG_PATH_INFO) -> Option<String> {
    let mut s = DISPLAYCONFIG_SOURCE_DEVICE_NAME::default();
    s.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME;
    s.header.size = size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32;
    s.header.adapterId = p.sourceInfo.adapterId;
    s.header.id = p.sourceInfo.id;
    let r = unsafe { DisplayConfigGetDeviceInfo(&mut s.header) };
    (r == 0).then(|| wide_to_string(&s.viewGdiDeviceName))
}

fn target_name(p: &DISPLAYCONFIG_PATH_INFO) -> Option<DISPLAYCONFIG_TARGET_DEVICE_NAME> {
    let mut t = DISPLAYCONFIG_TARGET_DEVICE_NAME::default();
    t.header.r#type = DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME;
    t.header.size = size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32;
    t.header.adapterId = p.targetInfo.adapterId;
    t.header.id = p.targetInfo.id;
    let r = unsafe { DisplayConfigGetDeviceInfo(&mut t.header) };
    (r == 0).then_some(t)
}

fn is_internal(tech: DISPLAYCONFIG_VIDEO_OUTPUT_TECHNOLOGY) -> bool {
    tech == DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL
        || tech == DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED
        || tech == DISPLAYCONFIG_OUTPUT_TECHNOLOGY_UDI_EMBEDDED
        || tech == DISPLAYCONFIG_OUTPUT_TECHNOLOGY_LVDS
}

/// PNP üretici kodunu (EDID) okunur marka adına çevirir.
fn brand(pnp: &str) -> Option<&'static str> {
    Some(match pnp {
        "AUS" => "ASUS",
        "AOC" => "AOC",
        "DEL" => "Dell",
        "SAM" | "SEC" => "Samsung",
        "GSM" | "LGD" => "LG",
        "LEN" => "Lenovo",
        "HWP" | "HPN" => "HP",
        "ACR" => "Acer",
        "BNQ" => "BenQ",
        "MSI" => "MSI",
        "PHL" => "Philips",
        "VSC" => "ViewSonic",
        "GBT" => "Gigabyte",
        "IVM" => "iiyama",
        "HKC" => "HKC",
        "XMI" => "Xiaomi",
        "HUW" => "Huawei",
        "EIZ" | "ENC" => "EIZO",
        "NEC" => "NEC",
        "SNY" => "Sony",
        "MEI" => "Panasonic",
        "AAA" => "Asus",
        _ => return None,
    })
}

/// Tüm aktif ekranları masaüstü dizilişine göre (soldan sağa, dahili ilk) döndürür.
pub fn enumerate() -> Vec<MonitorInfo> {
    let gdi = gdi_monitors();
    let mut per_source: HashMap<String, usize> = HashMap::new();
    let mut out = Vec::new();

    for p in active_paths() {
        let Some(src) = source_name(&p) else { continue };
        let Some(gm) = gdi.iter().find(|g| g.device.eq_ignore_ascii_case(&src)) else { continue };
        let Some(t) = target_name(&p) else { continue };

        let device_path = wide_to_string(&t.monitorDevicePath);
        // \\?\DISPLAY#AOC2702#5&1a2b3c4d&0&UID256#{e6f07b5f-...}
        let parts: Vec<&str> = device_path.trim_start_matches(r"\\?\").split('#').collect();
        let (model, inst) = if parts.len() >= 3 {
            (parts[1].to_string(), parts[2].to_string())
        } else {
            (format!("MON{}", out.len()), src.clone())
        };

        let kind = if is_internal(t.outputTechnology) { Kind::Internal } else { Kind::External };
        let friendly = wide_to_string(&t.monitorFriendlyDeviceName);
        let maker = model.get(..3).and_then(brand);

        let name = match kind {
            Kind::Internal => "Dahili ekran".to_string(),
            Kind::External => match (friendly.is_empty(), maker) {
                (true, Some(b)) => format!("{b} {model}"),
                (true, None) => format!("Monitör {model}"),
                (false, Some(b)) if !friendly.to_lowercase().starts_with(&b.to_lowercase()) => {
                    format!("{b} {friendly}")
                }
                _ => friendly,
            },
        };

        let idx = per_source.entry(src.clone()).or_insert(0);
        let phys_index = *idx;
        *idx += 1;

        out.push(MonitorInfo {
            key: format!("{model}#{inst}"),
            name,
            kind,
            hmonitor: gm.hmonitor,
            phys_index,
            instance_prefix: format!(r"DISPLAY\{model}\{inst}"),
            left: gm.left,
        });
    }

    out.sort_by_key(|m| (m.kind != Kind::Internal, m.left));
    out
}

/// Dahili panelin durumu (aktif masaüstünde olmasa da): `Some(true)` = bağlı ama kullanılmıyor
/// (ekran ayarlarında kapatılmış), `Some(false)` = hedef yok (çoğunlukla kapak kapalı).
pub fn internal_panel_available() -> Option<bool> {
    unsafe {
        let mut np = 0u32;
        let mut nm = 0u32;
        if GetDisplayConfigBufferSizes(QDC_ALL_PATHS, &mut np, &mut nm) != ERROR_SUCCESS {
            return None;
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); np as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); nm as usize];
        if QueryDisplayConfig(QDC_ALL_PATHS, &mut np, paths.as_mut_ptr(), &mut nm, modes.as_mut_ptr(), None)
            != ERROR_SUCCESS
        {
            return None;
        }
        let mut seen = false;
        for p in &paths[..np as usize] {
            if is_internal(p.targetInfo.outputTechnology) {
                seen = true;
                if p.targetInfo.targetAvailable.as_bool() {
                    return Some(true);
                }
            }
        }
        seen.then_some(false)
    }
}

/// Topolojinin değişip değişmediğini anlamak için kısa bir imza.
pub fn signature(list: &[MonitorInfo]) -> String {
    list.iter()
        .map(|m| format!("{}@{}:{}", m.key, m.hmonitor, m.phys_index))
        .collect::<Vec<_>>()
        .join("|")
}
