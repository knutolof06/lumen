//! Win32 yardımcıları: tek örnek, otomatik başlatma, vurgu rengi, pencere yerleşimi.

use std::ffi::c_void;
use std::mem::size_of;

use windows::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, ERROR_SUCCESS, GetLastError, HANDLE, HWND, POINT, RECT,
};
use windows::Win32::Graphics::Dwm::{
    DWMWA_BORDER_COLOR, DWMWA_CLOAK, DWMWA_CLOAKED, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
    DWMWCP_ROUND, DwmGetWindowAttribute, DwmSetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTOPRIMARY, MONITORINFO, MonitorFromPoint,
};
use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
use windows::Win32::System::Registry::{
    HKEY_CURRENT_USER, REG_SZ, RRF_RT_REG_BINARY, RRF_RT_REG_DWORD, RRF_RT_REG_SZ,
    RegDeleteKeyValueW, RegGetValueW, RegSetKeyValueW,
};
use windows::Win32::System::Threading::{
    CreateEventW, CreateMutexW, EVENT_MODIFY_STATE, INFINITE, OpenEventW, SetEvent,
    WaitForSingleObject,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, GetDpiForWindow, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::{
    ASFW_ANY, AllowSetForegroundWindow, GWL_EXSTYLE, GetCursorPos, GetWindowLongPtrW, SetWindowLongPtrW,
    WS_EX_NOACTIVATE, HWND_TOPMOST, SW_HIDE, SW_SHOW, SW_SHOWNOACTIVATE,
    SWP_NOACTIVATE, SWP_NOOWNERZORDER, SetForegroundWindow,
    FindWindowW, GetWindowRect, IsWindowVisible, SetWindowPos, ShowWindow,
};
use windows::core::{BOOL, PCWSTR, w};

const MUTEX_NAME: PCWSTR = w!("Local\\Lumen.Brightness.Instance");
const SHOW_EVENT: PCWSTR = w!("Local\\Lumen.Brightness.Show");
const RUN_KEY: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
const RUN_VALUE: PCWSTR = w!("Lumen");

// ------------------------------------------------------------------ tek örnek

pub struct InstanceGuard(#[allow(dead_code)] isize);

/// İlk örnekse kilidi döndürür; zaten çalışan bir Lumen varsa `None`.
pub fn acquire_single_instance() -> Option<InstanceGuard> {
    unsafe {
        let h = CreateMutexW(None, true, MUTEX_NAME).ok()?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            let _ = CloseHandle(h);
            return None;
        }
        Some(InstanceGuard(h.0 as isize))
    }
}

/// Çalışan örneğe "pencereni göster" sinyali gönderir.
pub fn signal_existing_instance() {
    unsafe {
        // Kullanıcı az önce bizi başlattı, ön plan hakkı bizde: çalışan örneğe devret ki
        // penceresi odak alabilsin (yoksa "başka yere tıklayınca kapan" çalışmaz).
        let _ = AllowSetForegroundWindow(ASFW_ANY);
        // İlk örnek daha yeni açılıyorsa olayı henüz kurmamış olabilir: kısa süre bekle.
        for _ in 0..30 {
            if let Ok(h) = OpenEventW(EVENT_MODIFY_STATE, false, SHOW_EVENT) {
                let _ = SetEvent(h);
                let _ = CloseHandle(h);
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }
}

/// İkinci kez başlatılınca tetiklenecek dinleyiciyi kurar.
pub fn listen_for_show(on_show: impl Fn() + Send + 'static) {
    let raw = unsafe { CreateEventW(None, false, false, SHOW_EVENT) };
    let Ok(h) = raw else { return };
    let h = h.0 as isize;
    std::thread::spawn(move || {
        let h = HANDLE(h as *mut c_void);
        loop {
            unsafe { WaitForSingleObject(h, INFINITE) };
            on_show();
        }
    });
}

// ------------------------------------------------------------------ kayıt defteri

fn reg_sz(subkey: PCWSTR, value: PCWSTR) -> Option<String> {
    unsafe {
        let mut buf = vec![0u16; 1024];
        let mut size = (buf.len() * 2) as u32;
        let r = RegGetValueW(
            HKEY_CURRENT_USER,
            subkey,
            value,
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as *mut c_void),
            Some(&mut size),
        );
        if r != ERROR_SUCCESS {
            return None;
        }
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        Some(String::from_utf16_lossy(&buf[..len]))
    }
}

fn autostart_command() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    Some(format!("\"{}\" --tray", exe.display()))
}

pub fn autostart_enabled() -> bool {
    match (reg_sz(RUN_KEY, RUN_VALUE), autostart_command()) {
        (Some(cur), Some(want)) => cur.eq_ignore_ascii_case(&want),
        _ => false,
    }
}

pub fn set_autostart(enable: bool) -> bool {
    unsafe {
        if enable {
            let Some(cmd) = autostart_command() else { return false };
            let wide: Vec<u16> = cmd.encode_utf16().chain(std::iter::once(0)).collect();
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                RUN_KEY,
                RUN_VALUE,
                REG_SZ.0,
                Some(wide.as_ptr() as *const c_void),
                (wide.len() * 2) as u32,
            ) == ERROR_SUCCESS
        } else {
            let r = RegDeleteKeyValueW(HKEY_CURRENT_USER, RUN_KEY, RUN_VALUE);
            r == ERROR_SUCCESS || !autostart_enabled()
        }
    }
}

/// Windows vurgu rengi (koyu tema için "Light 2" tonu). Hızlı Ayarlar da bunu kullanır.
pub fn accent_color() -> [u8; 3] {
    unsafe {
        let mut pal = [0u8; 32];
        let mut size = pal.len() as u32;
        let r = RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Accent"),
            w!("AccentPalette"),
            RRF_RT_REG_BINARY,
            None,
            Some(pal.as_mut_ptr() as *mut c_void),
            Some(&mut size),
        );
        if r == ERROR_SUCCESS && size >= 8 {
            return [pal[4], pal[5], pal[6]];
        }
        let mut dw = 0u32;
        let mut size = 4u32;
        let r = RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Software\\Microsoft\\Windows\\DWM"),
            w!("AccentColor"),
            RRF_RT_REG_DWORD,
            None,
            Some(&mut dw as *mut u32 as *mut c_void),
            Some(&mut size),
        );
        if r == ERROR_SUCCESS {
            return [(dw & 0xFF) as u8, ((dw >> 8) & 0xFF) as u8, ((dw >> 16) & 0xFF) as u8];
        }
    }
    [0x60, 0xCD, 0xFF]
}

// ------------------------------------------------------------------ pencere

fn hwnd(h: isize) -> HWND {
    HWND(h as *mut c_void)
}

pub fn cursor_pos() -> (i32, i32) {
    let mut p = POINT::default();
    unsafe {
        let _ = GetCursorPos(&mut p);
    }
    (p.x, p.y)
}

/// Flyout'u, `anchor` noktasının bulunduğu ekranın çalışma alanının sağ alt köşesine
/// (Hızlı Ayarlar'ın açıldığı yere) yerleştirir. Ölçüler mantıksal pikseldir.
pub fn place_flyout(h: isize, w_logical: f32, h_logical: f32, anchor: (i32, i32)) {
    unsafe {
        let mon = MonitorFromPoint(POINT { x: anchor.0, y: anchor.1 }, MONITOR_DEFAULTTOPRIMARY);
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(mon, &mut mi).as_bool() {
            return;
        }
        let (mut dx, mut dy) = (96u32, 96u32);
        let _ = GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        let s = dx as f32 / 96.0;
        let w = (w_logical * s).round() as i32;
        let hh = (h_logical * s).round() as i32;
        let margin = (12.0 * s).round() as i32;
        let work = mi.rcWork;
        let x = work.right - w - margin;
        let y = (work.bottom - hh - margin).max(work.top + margin);
        let _ = SetWindowPos(hwnd(h), Some(HWND_TOPMOST), x, y, w, hh, SWP_NOOWNERZORDER);
    }
}

/// Parlaklık göstergesi: imlecin bulunduğu ekranın alt ortası, görev çubuğunun üstü.
pub fn place_osd(h: isize, w_logical: f32, h_logical: f32) {
    unsafe {
        let (cx, cy) = cursor_pos();
        let mon = MonitorFromPoint(POINT { x: cx, y: cy }, MONITOR_DEFAULTTOPRIMARY);
        let mut mi = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        if !GetMonitorInfoW(mon, &mut mi).as_bool() {
            return;
        }
        let (mut dx, mut dy) = (96u32, 96u32);
        let _ = GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
        let s = dx as f32 / 96.0;
        let w = (w_logical * s).round() as i32;
        let hh = (h_logical * s).round() as i32;
        let work = mi.rcWork;
        let x = work.left + (work.right - work.left - w) / 2;
        let y = work.bottom - hh - (48.0 * s).round() as i32;
        let _ = SetWindowPos(hwnd(h), Some(HWND_TOPMOST), x, y, w, hh, SWP_NOACTIVATE | SWP_NOOWNERZORDER);
    }
}

/// Windows Hızlı Ayarlar paneli açıksa pencere dikdörtgeni ve ekran ölçeği.
///
/// Panel (`ShellHost` → `ControlCenterWindow`) normal pencerelerin üstündeki bir kabuk
/// katmanında çizilir; üstüne pencere koymak mümkün değil. Ama açık/kapalı durumu ve
/// konumu okunabilir: kart, pencerenin sol/alt kenarından 12,5 mantıksal piksel içeridedir.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct QuickSettings {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
    pub scale: f32,
}

pub fn quick_settings() -> Option<QuickSettings> {
    unsafe {
        let h = FindWindowW(w!("ControlCenterWindow"), PCWSTR::null()).ok()?;
        if !IsWindowVisible(h).as_bool() {
            return None;
        }
        // Bazı derlemelerde panel gizlenmek yerine DWM ile "cloak" edilebilir.
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut u32 as *mut c_void, 4);
        if cloaked != 0 {
            return None;
        }
        let mut r = RECT::default();
        GetWindowRect(h, &mut r).ok()?;
        if r.right <= r.left || r.bottom <= r.top {
            return None;
        }
        let dpi = GetDpiForWindow(h);
        let scale = if dpi == 0 { 1.0 } else { dpi as f32 / 96.0 };
        Some(QuickSettings { left: r.left, top: r.top, right: r.right, bottom: r.bottom, scale })
    }
}

/// Lumen kartını Hızlı Ayarlar kartının soluna, alt kenarları hizalı yerleştirir.
pub fn place_beside_quick_settings(h: isize, qs: &QuickSettings, w_logical: f32, h_logical: f32) {
    let s = qs.scale;
    let inset = (12.5 * s).round() as i32; // Hızlı Ayarlar kartının pencere içindeki payı
    let gap = (12.0 * s).round() as i32;
    let w = (w_logical * s).round() as i32;
    let hh = (h_logical * s).round() as i32;
    let right = qs.left + inset - gap;
    let bottom = qs.bottom - inset;
    unsafe {
        let _ = SetWindowPos(hwnd(h), Some(HWND_TOPMOST), right - w, bottom - hh, w, hh, SWP_NOACTIVATE | SWP_NOOWNERZORDER);
    }
}

/// Gösterge modunda pencereye tıklamak odağı çalmasın; flyout modunda normal davransın.
pub fn set_noactivate(h: isize, on: bool) {
    unsafe {
        let ex = GetWindowLongPtrW(hwnd(h), GWL_EXSTYLE);
        let flag = WS_EX_NOACTIVATE.0 as isize;
        let new = if on { ex | flag } else { ex & !flag };
        if new != ex {
            SetWindowLongPtrW(hwnd(h), GWL_EXSTYLE, new);
        }
    }
}

/// Odağı çalmadan göster (gösterge yazarken kullanıcının işini bölmesin).
pub fn show_window_noactivate(h: isize) {
    unsafe {
        set_cloak(h, false);
        let _ = ShowWindow(hwnd(h), SW_SHOWNOACTIVATE);
    }
}

pub fn show_window(h: isize) {
    unsafe {
        set_cloak(h, false);
        let _ = ShowWindow(hwnd(h), SW_SHOW);
        let _ = SetForegroundWindow(hwnd(h));
    }
}

pub fn hide_window(h: isize) {
    unsafe {
        set_cloak(h, true);
        let _ = ShowWindow(hwnd(h), SW_HIDE);
    }
}

pub fn is_window_visible(h: isize) -> bool {
    unsafe { IsWindowVisible(hwnd(h)).as_bool() }
}

/// Pencereyi DWM düzeyinde görünmez yapar ("görünür" sayılsa bile ekrana çizilmez).
///
/// eframe ilk kareyi çizdikten sonra ana pencereyi koşulsuz gösterir; `with_visible(false)`
/// bunu engellemez. Değişmez kural: Lumen pencereyi bilerek açmadıkça pencere cloak'ludur.
pub fn set_cloak(h: isize, on: bool) {
    let v = BOOL(on as i32);
    unsafe {
        let _ = DwmSetWindowAttribute(hwnd(h), DWMWA_CLOAK, &v as *const _ as *const c_void, size_of::<BOOL>() as u32);
    }
}

/// Windows 11 yuvarlak köşe, koyu çerçeve ve ince kenar rengi.
pub fn style_window(h: isize) {
    unsafe {
        let corner = DWMWCP_ROUND;
        let _ = DwmSetWindowAttribute(
            hwnd(h),
            DWMWA_WINDOW_CORNER_PREFERENCE,
            &corner as *const _ as *const c_void,
            size_of_val(&corner) as u32,
        );
        let dark = BOOL(1);
        let _ = DwmSetWindowAttribute(
            hwnd(h),
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark as *const _ as *const c_void,
            size_of::<BOOL>() as u32,
        );
        let border: u32 = 0x00_3A_3A_3A; // COLORREF 0x00BBGGRR
        let _ = DwmSetWindowAttribute(
            hwnd(h),
            DWMWA_BORDER_COLOR,
            &border as *const _ as *const c_void,
            4,
        );
    }
}

/// `--probe` için: konsoldan başlatıldıysa çıktıyı o konsola bağla.
pub fn attach_parent_console() {
    unsafe {
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

