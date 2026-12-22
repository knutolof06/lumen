//! Parlaklık tuşları. Ayar gerektirmez:
//!
//! * Standart "ekran parlaklığı +/−" tuşları (HID tüketici sayfası 0x6F / 0x70).
//! * ASUS klavyelerde **Fn + ses tekerleği**. Tekerlek Fn'li de Fn'siz de aynı "Ses +/−"
//!   sinyalini gönderir; klavye Fn durumunu ayrı bir üretici kanalından (sayfa 0xFFC0) bildirir.
//!
//! Gizlilik: Lumen klavyeyi dinlemez. Windows'un aynı anda sesi de değiştirmesini önleyen kanca
//! yalnız Fn basılıyken kuruludur (bırakma bildirimi kaçarsa en geç 30 sn'de kalkar), yalnız iki
//! ses tuşunda işlem yapar ve hiçbir şey saklamaz.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::ffi::c_void;
use std::mem::{offset_of, size_of};
use std::time::{Duration, Instant};

use windows::Win32::Devices::HumanInterfaceDevice::{
    HIDP_STATUS_SUCCESS, HidP_GetUsages, HidP_Input, HidP_MaxUsageListLength, PHIDP_PREPARSED_DATA,
};
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::{
    GetRawInputData, GetRawInputDeviceInfoW, HRAWINPUT, RAWHID, RAWINPUT, RAWINPUTDEVICE, RAWINPUTHEADER,
    RID_DEVICE_INFO, RID_INPUT, RIDEV_DEVNOTIFY, RIDEV_INPUTSINK, RIDI_DEVICEINFO, RIDI_DEVICENAME,
    RIDI_PREPARSEDDATA, RIM_TYPEHID, RegisterRawInputDevices,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GIDC_REMOVAL, GetMessageW, HWND_MESSAGE, MSG, RegisterClassW,
    WINDOW_EX_STYLE, WINDOW_STYLE, WM_INPUT, WM_INPUT_DEVICE_CHANGE, WNDCLASSW,
};
use windows::core::w;

const PAGE_CONSUMER: u16 = 0x0C;
const PAGE_ASUS: u16 = 0xFFC0;
const VID_ASUS: u32 = 0x0B05;
/// Fn bırakma bildirimi kaçarsa bu süre sonunda Fn "basılı değil" sayılır.
const FN_STALE: Duration = Duration::from_secs(30);

struct Device {
    /// Aynı klavyenin farklı kanallarını eşleştirmek için: `VID_0B05&PID_1ACE`.
    keyboard: String,
    vid: u32,
    page: u16,
    /// HIDP_PREPARSED_DATA; hizalı olsun diye u64 dilimi.
    preparsed: Vec<u64>,
}

struct Ctx {
    /// Parlaklığı artır (`true`) / azalt (`false`).
    on_key: Box<dyn Fn(bool)>,
    devices: HashMap<isize, Device>,
    /// Cihaz + rapor kimliği başına o an basılı tüketici tuşları.
    pressed: HashMap<(isize, u8), HashSet<u16>>,
    /// Fn'si basılı klavye ve bunu en son bildirdiği an.
    fn_held: Option<(String, Instant)>,
}

thread_local! {
    static CTX: RefCell<Option<Ctx>> = const { RefCell::new(None) };
}

/// Dinleyiciyi başlatır. `on_key` dinleyicinin kendi iş parçacığında çağrılır.
pub fn start(on_key: impl Fn(bool) + Send + 'static) {
    let _ = std::thread::Builder::new().name("lumen-keys".into()).spawn(move || unsafe {
        CTX.set(Some(Ctx {
            on_key: Box::new(on_key),
            devices: HashMap::new(),
            pressed: HashMap::new(),
            fn_held: None,
        }));
        let class = w!("LumenKeys");
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(wndproc), lpszClassName: class, ..Default::default() });
        let Ok(hwnd) = CreateWindowExW(
            WINDOW_EX_STYLE(0), class, class, WINDOW_STYLE(0), 0, 0, 0, 0, Some(HWND_MESSAGE), None, None, None,
        ) else {
            return;
        };
        // Tek tek kaydet: biri reddedilirse diğeri yine çalışsın. Cihaz sonradan takılsa da geçerlidir.
        for page in [PAGE_CONSUMER, PAGE_ASUS] {
            let dev = RAWINPUTDEVICE {
                usUsagePage: page,
                usUsage: 1,
                dwFlags: RIDEV_INPUTSINK | RIDEV_DEVNOTIFY,
                hwndTarget: hwnd,
            };
            let _ = RegisterRawInputDevices(&[dev], size_of::<RAWINPUTDEVICE>() as u32);
        }
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            DispatchMessageW(&msg);
        }
    });
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    CTX.with_borrow_mut(|c| {
        let Some(c) = c else { return };
        match msg {
            WM_INPUT => {
                if let Some((buf, len)) = read_raw(lp) {
                    c.on_input(&buf, len);
                }
            }
            // Cihaz takıldı/çıkarıldı: tanıtıcılar yeniden kullanılabilir, önbelleği boşalt.
            WM_INPUT_DEVICE_CHANGE => {
                c.devices.clear();
                c.pressed.clear();
                if wp.0 == GIDC_REMOVAL as usize {
                    c.fn_held = None; // Fn basılıyken çıkarılan klavye "bırakıldı" diyemez
                    hook::set_fn(false);
                }
            }
            _ => {}
        }
    });
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

fn device_info(h: HANDLE) -> Option<Device> {
    unsafe {
        let mut info = RID_DEVICE_INFO { cbSize: size_of::<RID_DEVICE_INFO>() as u32, ..Default::default() };
        let mut size = info.cbSize;
        let r = GetRawInputDeviceInfoW(Some(h), RIDI_DEVICEINFO, Some(&mut info as *mut _ as *mut c_void), &mut size);
        if r == u32::MAX || info.dwType != RIM_TYPEHID {
            return None;
        }
        let hid = info.Anonymous.hid;

        // RIDI_DEVICENAME: boyut karakter cinsindendir.
        let mut chars = 0u32;
        GetRawInputDeviceInfoW(Some(h), RIDI_DEVICENAME, None, &mut chars);
        let mut name = vec![0u16; chars as usize + 1];
        GetRawInputDeviceInfoW(Some(h), RIDI_DEVICENAME, Some(name.as_mut_ptr() as *mut c_void), &mut chars);
        let name = String::from_utf16_lossy(&name);

        // RIDI_PREPARSEDDATA: boyut bayt cinsindendir.
        let mut size = 0u32;
        GetRawInputDeviceInfoW(Some(h), RIDI_PREPARSEDDATA, None, &mut size);
        let mut preparsed = vec![0u64; (size as usize).div_ceil(8)];
        let r = GetRawInputDeviceInfoW(Some(h), RIDI_PREPARSEDDATA, Some(preparsed.as_mut_ptr() as *mut c_void), &mut size);
        if r == u32::MAX {
            return None; // önbelleğe alma: sonraki raporda yeniden denensin
        }
        Some(Device { keyboard: keyboard_id(&name), vid: hid.dwVendorId, page: hid.usUsagePage, preparsed })
    }
}

/// `\\?\HID#VID_0B05&PID_1ACE&MI_03&Col01#9&...` → `VID_0B05&PID_1ACE`
fn keyboard_id(name: &str) -> String {
    let id = name.split('#').nth(1).unwrap_or(name).to_ascii_uppercase();
    id.split('&').take(2).collect::<Vec<_>>().join("&")
}

/// ASUS'un Fn bildirimi: `04 71 xx 01` basılı, `04 71 xx 00` bırakıldı.
fn fn_report(report: &[u8]) -> Option<bool> {
    match report {
        [0x04, 0x71, _, state, ..] => Some(*state != 0),
        _ => None,
    }
}

/// WM_INPUT verisini hizalı ve en az bir RAWINPUT boyutunda arabelleğe kopyalar.
/// Dönüş: (arabellek, geçerli bayt sayısı).
fn read_raw(lp: LPARAM) -> Option<(Vec<u64>, usize)> {
    unsafe {
        let h = HRAWINPUT(lp.0 as *mut c_void);
        let header = size_of::<RAWINPUTHEADER>() as u32;
        let mut size = 0u32;
        GetRawInputData(h, RID_INPUT, None, &mut size, header);
        if size == 0 {
            return None;
        }
        let mut buf = vec![0u64; (size as usize).max(size_of::<RAWINPUT>()).div_ceil(8)];
        let got = GetRawInputData(h, RID_INPUT, Some(buf.as_mut_ptr() as *mut c_void), &mut size, header);
        (got != u32::MAX && got >= header).then_some((buf, got as usize))
    }
}

fn consumer_usages(preparsed: &[u64], report: &[u8]) -> Option<HashSet<u16>> {
    if preparsed.is_empty() {
        return None;
    }
    unsafe {
        let pp = PHIDP_PREPARSED_DATA(preparsed.as_ptr() as isize);
        let mut len = HidP_MaxUsageListLength(HidP_Input, Some(PAGE_CONSUMER), pp).max(1);
        let mut usages = vec![0u16; len as usize];
        let mut rep = report.to_vec();
        let st = HidP_GetUsages(HidP_Input, PAGE_CONSUMER, None, usages.as_mut_ptr(), &mut len, pp, &mut rep);
        (st == HIDP_STATUS_SUCCESS).then(|| usages.into_iter().take(len as usize).collect())
    }
}

impl Ctx {
    fn on_input(&mut self, buf: &[u64], len: usize) {
        let raw = unsafe { &*(buf.as_ptr() as *const RAWINPUT) };
        if raw.header.dwType != RIM_TYPEHID.0 {
            return;
        }
        let (size, count) = unsafe { (raw.data.hid.dwSizeHid as usize, raw.data.hid.dwCount as usize) };
        // bRawData değişken uzunlukludur: işaretçiyi arabellek tabanından türet ve
        // GetRawInputData'nın gerçekten yazdığı bayt sayısıyla sınırla.
        let off = offset_of!(RAWINPUT, data) + offset_of!(RAWHID, bRawData);
        let Some(avail) = len.checked_sub(off) else { return };
        if size == 0 {
            return;
        }
        let total = size.saturating_mul(count).min(avail);
        let data = unsafe { std::slice::from_raw_parts((buf.as_ptr() as *const u8).add(off), total) };
        for report in data.chunks_exact(size) {
            self.on_report(raw.header.hDevice, report);
        }
    }

    fn on_report(&mut self, h: HANDLE, report: &[u8]) {
        let id = h.0 as isize;
        if !self.devices.contains_key(&id) {
            let Some(d) = device_info(h) else { return };
            self.devices.insert(id, d);
        }
        let dev = &self.devices[&id];

        if dev.page == PAGE_ASUS {
            if dev.vid == VID_ASUS && let Some(held) = fn_report(report) {
                self.fn_held = held.then(|| (dev.keyboard.clone(), Instant::now()));
                hook::set_fn(held);
            }
            return;
        }

        let Some(now) = consumer_usages(&dev.preparsed, report) else { return };
        // Fn'yi bildiren klavye ile ses sinyalini gönderen aynı olmalı.
        let fn_held = self.fn_held.as_ref().is_some_and(|(k, t)| *k == dev.keyboard && t.elapsed() < FN_STALE);
        let before = self.pressed.entry((id, report[0])).or_default();
        for usage in now.difference(before) {
            match usage {
                0x6F => (self.on_key)(true),
                0x70 => (self.on_key)(false),
                0xE9 if fn_held => (self.on_key)(true),
                0xEA if fn_held => (self.on_key)(false),
                _ => {}
            }
        }
        *before = now;
    }
}

/// Fn basılıyken iki ses tuşunu Windows'tan önce yutan düşük seviyeli klavye kancası.
///
/// Kanca kuruluyken sistemdeki her tuş için çağrılır ve geç dönerse yazma gecikir; bu yüzden
/// başka iş yapmayan kendi iş parçacığında durur ve yalnız Fn basılıyken var olur.
mod hook {
    use std::sync::Mutex;
    use std::sync::mpsc::channel;

    use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, GetMessageW, KBDLLHOOKSTRUCT, KillTimer, MSG, PM_NOREMOVE, PeekMessageW, PostThreadMessageW,
        SetTimer, SetWindowsHookExW, UnhookWindowsHookEx, WH_KEYBOARD_LL, WM_APP, WM_KEYDOWN, WM_TIMER,
    };

    const WM_FN: u32 = WM_APP + 1;
    const VK_VOLUME_DOWN: u32 = 0xAE;
    const VK_VOLUME_UP: u32 = 0xAF;

    /// Kanca iş parçacığının kimliği; ilk Fn basışında başlatılır.
    static THREAD: Mutex<Option<u32>> = Mutex::new(None);

    pub fn set_fn(held: bool) {
        let mut thread = THREAD.lock().unwrap();
        if thread.is_none() && held {
            let (tx, rx) = channel();
            let _ = std::thread::Builder::new().name("lumen-hook".into()).spawn(move || unsafe {
                let mut msg = MSG::default();
                let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE); // mesaj kuyruğunu oluştur
                let _ = tx.send(GetCurrentThreadId());
                run();
            });
            *thread = rx.recv().ok();
        }
        if let Some(id) = *thread {
            unsafe {
                let _ = PostThreadMessageW(id, WM_FN, WPARAM(held as usize), LPARAM(0));
            }
        }
    }

    unsafe fn run() {
        unsafe {
            let mut msg = MSG::default();
            let mut hook = None;
            let mut timer = 0usize;
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                // Süre dolduysa Fn'nin bırakılma bildirimi kaçmıştır: kancayı bırak.
                let held = match msg.message {
                    WM_FN => msg.wParam.0 != 0,
                    WM_TIMER => false,
                    _ => continue,
                };
                if timer != 0 {
                    let _ = KillTimer(None, timer);
                    timer = 0;
                }
                if held {
                    timer = SetTimer(None, 0, super::FN_STALE.as_millis() as u32, None);
                    if hook.is_none() {
                        hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_key), None, 0).ok();
                    }
                } else if let Some(h) = hook.take() {
                    let _ = UnhookWindowsHookEx(h);
                }
            }
        }
    }

    unsafe extern "system" fn on_key(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        unsafe {
            // Yalnız basış yutulur: Fn'den önce basılmış bir ses tuşunun bırakılışı Windows'a ulaşsın.
            if code >= 0
                && wp.0 as u32 == WM_KEYDOWN
                && matches!((*(lp.0 as *const KBDLLHOOKSTRUCT)).vkCode, VK_VOLUME_DOWN | VK_VOLUME_UP)
            {
                return LRESULT(1);
            }
            CallNextHookEx(None, code, wp, lp)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // Baytlar gerçek bir ASUS klavyenin (PID 1ACE) kaydından.
    #[test]
    fn fn_bildirimi() {
        assert_eq!(fn_report(&[0x04, 0x71, 0x00, 0x01, 0, 0]), Some(true));
        assert_eq!(fn_report(&[0x04, 0x71, 0x00, 0x00, 0, 0]), Some(false));
        assert_eq!(fn_report(&[0x04, 0x72, 0x01, 0x00, 0, 0]), None); // tekerlek adımı
        assert_eq!(fn_report(&[0x04, 0x71]), None);
    }

    #[test]
    fn klavye_kimligi() {
        let ses = r"\\?\HID#VID_0B05&PID_1ACE&MI_03&Col01#9&1&0&0000#{x}";
        let fnk = r"\\?\HID#VID_0B05&PID_1ACE&MI_03&Col04#9&1&0&0003#{x}";
        assert_eq!(keyboard_id(ses), "VID_0B05&PID_1ACE");
        assert_eq!(keyboard_id(ses), keyboard_id(fnk));
    }

    /// Elle: `cargo test -- --ignored kanca`. 8 sn Fn basılıymış gibi davranır; bu sırada
    /// basılan ses tuşları Windows'a ulaşmamalı, sonrasında ulaşmalı.
    #[test]
    #[ignore]
    fn kanca() {
        hook::set_fn(true);
        std::thread::sleep(Duration::from_secs(8));
        hook::set_fn(false);
        std::thread::sleep(Duration::from_secs(4));
    }
}
