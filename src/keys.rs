//! Parlaklık tuşları.
//!
//! Dahili panel kapalıyken Windows Hızlı Ayarlar sürgüsünü kilitler ve klavyelerdeki
//! parlaklık tuşları boşa düşer. Bu modül tuşları kendisi yakalar:
//!
//! * HID tüketici sayfası (0x0C): standart "Ekran parlaklığı +/−" (0x6F / 0x70) her zaman
//!   çalışır; öğretilen medya tuşları da buradan gelir.
//! * Üreticiye özel HID koleksiyonları (sayfa ≥ 0xFF00): bazı klavyeler özel tuşları
//!   kendi yazılımına buradan bildirir.
//! * Klasik tuşlar `RegisterHotKey` ile alınır (başka uygulamaya gitmez).
//!
//! Gizlilik: klavye (sayfa 1, kullanım 6) Raw Input kaydı **yalnızca öğretme modunda**
//! açılır. Bir ses/medya tuşu parlaklığa atanmışsa ayrı bir iş parçacığında düşük seviyeli
//! kanca kurulur: her tuşun sanal kodunu görür ama yalnız 7 medya tuşunda karar verir,
//! hiçbir tuş vuruşunu saklamaz ya da yazmaz.
//!
//! Hiçbir şey ulaşmıyorsa tuş klavyenin kendi içinde işleniyordur (çoğu klavye ışığı
//! tuşu böyledir); öğretme modu bunu açıkça bildirir.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::c_void;
use std::mem::{offset_of, size_of};
use std::sync::atomic::{AtomicIsize, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::Win32::Devices::HumanInterfaceDevice::{
    HIDP_STATUS_SUCCESS, HidP_GetUsages, HidP_Input, HidP_MaxUsageListLength, PHIDP_PREPARSED_DATA,
};
use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, HOT_KEY_MODIFIERS, MOD_ALT, MOD_CONTROL, MOD_SHIFT, MOD_WIN, RegisterHotKey,
    UnregisterHotKey,
};
use windows::Win32::UI::Input::{
    GetRawInputData, GetRawInputDeviceInfoW, GetRawInputDeviceList, HRAWINPUT, RAWHID, RAWINPUT,
    RAWINPUTDEVICE, RAWINPUTDEVICELIST, RAWINPUTHEADER, RAWKEYBOARD, RID_DEVICE_INFO, RID_INPUT,
    RIDEV_DEVNOTIFY, RIDEV_INPUTSINK, RIDEV_REMOVE, RIDI_DEVICEINFO, RIDI_DEVICENAME,
    RIDI_PREPARSEDDATA, RIM_TYPEHID, RIM_TYPEKEYBOARD, RegisterRawInputDevices,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, HWND_MESSAGE, KillTimer, MSG,
    PostMessageW, RegisterClassW, SetTimer, WINDOW_EX_STYLE, WINDOW_STYLE, WM_APP, WM_HOTKEY,
    WM_INPUT, WM_INPUT_DEVICE_CHANGE, WM_TIMER, WNDCLASSW,
};
use windows::core::w;

use crate::config::{KeyAction, KeyBinding, Trigger};
use crate::engine::Core;

const WM_RELOAD: u32 = WM_APP + 1;
const WM_LEARN: u32 = WM_APP + 2;
const TIMER_LEARN: usize = 1;
const TIMER_RESCAN: usize = 2;
const LEARN_TIMEOUT: Duration = Duration::from_secs(8);
/// Fn bırakma bildirimi kaçarsa bu süre sonunda Fn "basılı değil" sayılır.
const FN_STALE: Duration = Duration::from_secs(30);

const USAGE_BRIGHTNESS_UP: u16 = 0x006F;
const USAGE_BRIGHTNESS_DOWN: u16 = 0x0070;

const VK_SHIFT: i32 = 0x10;
const VK_CONTROL: i32 = 0x11;
const VK_MENU: i32 = 0x12;
const VK_ESCAPE: u16 = 0x1B;
const VK_LWIN: i32 = 0x5B;
const VK_RWIN: i32 = 0x5C;
const RI_KEY_BREAK: u16 = 1;

pub enum KeyEvent {
    /// Bir parlaklık tuşu çalıştı (gösterge için).
    Fired,
    /// Öğretme sonucu: kaydedildi (etiket) ya da kaldırıldı (None).
    Learned(KeyAction, Option<String>),
    /// Süre doldu: Windows'a hiçbir şey ulaşmadı.
    LearnTimeout(KeyAction),
    /// Kısayol başka bir uygulamada kayıtlı.
    Conflict(KeyAction, String),
    /// Tek başına yazı tuşu seçildi; değiştiriciyle birlikte basılmalı (öğretme sürüyor).
    NeedModifier(KeyAction),
}

/// Arayüz ile tuş iş parçacığı arasındaki paylaşılan durum.
pub struct Keys {
    learning: Mutex<Option<(KeyAction, Instant)>>,
    hwnd: AtomicIsize,
}

impl Keys {
    pub fn learning(&self) -> Option<KeyAction> {
        self.learning.lock().unwrap().map(|(a, _)| a)
    }

    pub fn start_learn(&self, a: KeyAction) {
        *self.learning.lock().unwrap() = Some((a, Instant::now()));
        self.post(WM_LEARN);
    }

    pub fn cancel_learn(&self) {
        *self.learning.lock().unwrap() = None;
        self.post(WM_RELOAD);
    }

    fn post(&self, msg: u32) {
        let h = self.hwnd.load(Ordering::Acquire);
        if h != 0 {
            unsafe {
                let _ = PostMessageW(Some(HWND(h as *mut c_void)), msg, WPARAM(0), LPARAM(0));
            }
        }
    }
}

pub(crate) struct Device {
    pub(crate) id: String,
    vid: u32,
    pub(crate) page: u16,
    pub(crate) usage: u16,
    /// HIDP_PREPARSED_DATA; hizalı olsun diye u64 dilimi.
    preparsed: Vec<u64>,
}

struct Ctx {
    core: Arc<Core>,
    keys: Arc<Keys>,
    tx: Sender<KeyEvent>,
    wake: Box<dyn Fn() + Send>,
    hwnd: HWND,
    devices: HashMap<isize, Device>,
    last_report: HashMap<(isize, u8), Vec<u8>>,
    /// Son 1 sn'deki rapor değişimleri: sürekli veri akıtan cihazları ayıklamak için.
    changes: HashMap<(isize, u8), VecDeque<Instant>>,
    pressed: HashMap<(isize, u8), HashSet<u16>>,
    /// Ayarlardaki atamaların kopyası (her raporda ayar kilidine gitmemek için).
    bound: Vec<(KeyAction, Trigger)>,
    hotkeys_on: bool,
    keyboard_on: bool,
    /// Kaydı yapılmış HID sayfaları. Var olanı yeniden kaydetmek DEVNOTIFY ile her cihaz için
    /// yeni bir "takıldı" bildirimi üretir; döngüye girmemek için yalnız yenileri kaydedilir.
    registered: HashSet<(u16, u16)>,
    /// Öğretme sırasında yakalanan üreticiye özel rapor: klavye/tüketici olayı gelmezse kullanılır.
    pending_hid: Option<(Trigger, String, Instant)>,
    /// Klavyenin bildirdiği Fn durumu: hangi klavye (VID&PID) ve en son ne zaman bildirdi.
    fn_state: Option<(String, Instant)>,
}

thread_local! {
    static CTX: RefCell<Option<Ctx>> = const { RefCell::new(None) };
}

/// Tuş dinleyicisini başlatır.
pub fn start(core: Arc<Core>, tx: Sender<KeyEvent>, wake: impl Fn() + Send + 'static) -> Arc<Keys> {
    let keys = Arc::new(Keys { learning: Mutex::new(None), hwnd: AtomicIsize::new(0) });
    let shared = keys.clone();
    let _ = std::thread::Builder::new().name("lumen-keys".into()).spawn(move || unsafe {
        let class = w!("LumenKeys");
        let wc = WNDCLASSW { lpfnWndProc: Some(wndproc), lpszClassName: class, ..Default::default() };
        RegisterClassW(&wc);
        let Ok(hwnd) = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            w!("LumenKeys"),
            WINDOW_STYLE(0),
            0,
            0,
            0,
            0,
            Some(HWND_MESSAGE),
            None,
            None,
            None,
        ) else {
            return;
        };

        CTX.with(|c| {
            *c.borrow_mut() = Some(Ctx {
                core,
                keys: shared.clone(),
                tx,
                wake: Box::new(wake),
                hwnd,
                devices: HashMap::new(),
                last_report: HashMap::new(),
                changes: HashMap::new(),
                pressed: HashMap::new(),
                bound: Vec::new(),
                hotkeys_on: false,
                keyboard_on: false,
                registered: HashSet::new(),
                pending_hid: None,
                fn_state: None,
            })
        });
        with_ctx(|c| {
            c.register_hid();
            c.reload();
        });
        shared.hwnd.store(hwnd.0 as isize, Ordering::Release);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            DispatchMessageW(&msg);
        }
    });
    keys
}

fn with_ctx<R>(f: impl FnOnce(&mut Ctx) -> R) -> Option<R> {
    CTX.with(|c| c.borrow_mut().as_mut().map(f))
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_INPUT => {
            if let Some((buf, len)) = unsafe { read_raw(lp) } {
                with_ctx(|c| c.on_input(&buf, len));
            }
        }
        WM_INPUT_DEVICE_CHANGE => {
            // Cihaz takıldı/çıkarıldı. Kayıt anında her takılı cihaz için de gelir; tek tek
            // işlemek yerine 1 sn sessizlik bekle (zamanlayıcı her bildirimde baştan başlar).
            with_ctx(|c| unsafe {
                SetTimer(Some(c.hwnd), TIMER_RESCAN, 1000, None);
            });
        }
        WM_TIMER if wp.0 == TIMER_RESCAN => {
            with_ctx(|c| {
                unsafe {
                    let _ = KillTimer(Some(c.hwnd), TIMER_RESCAN);
                }
                // Tanıtıcılar yeniden kullanılabilir: önbellekleri boşalt, yeni sayfaları kaydet.
                c.devices.clear();
                c.last_report.clear();
                c.changes.clear();
                c.pressed.clear();
                c.register_hid();
            });
        }
        WM_HOTKEY => {
            let action = if wp.0 == 1 { KeyAction::Up } else { KeyAction::Down };
            with_ctx(|c| c.fire(action));
            return LRESULT(0);
        }
        WM_TIMER if wp.0 == TIMER_LEARN => {
            with_ctx(|c| c.on_learn_tick());
        }
        WM_LEARN => {
            with_ctx(|c| {
                c.unregister_hotkeys();
                c.pending_hid = None;
                c.set_keyboard_capture(true);
                unsafe { SetTimer(Some(c.hwnd), TIMER_LEARN, 100, None) };
            });
        }
        WM_RELOAD => {
            with_ctx(|c| c.end_learn());
        }
        _ => {}
    }
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

// ------------------------------------------------------------------ kayıt

pub(crate) fn register(page: u16, usage: u16, flags: windows::Win32::UI::Input::RAWINPUTDEVICE_FLAGS, target: HWND) -> bool {
    let dev = RAWINPUTDEVICE { usUsagePage: page, usUsage: usage, dwFlags: flags, hwndTarget: target };
    unsafe { RegisterRawInputDevices(&[dev], size_of::<RAWINPUTDEVICE>() as u32).is_ok() }
}



pub(crate) fn hid_collections() -> Vec<(u16, u16)> {
    unsafe {
        let mut n = 0u32;
        let cb = size_of::<RAWINPUTDEVICELIST>() as u32;
        GetRawInputDeviceList(None, &mut n, cb);
        if n == 0 {
            return Vec::new();
        }
        let mut list = vec![RAWINPUTDEVICELIST::default(); n as usize];
        let got = GetRawInputDeviceList(Some(list.as_mut_ptr()), &mut n, cb);
        if got == u32::MAX {
            return Vec::new();
        }
        list.truncate(got as usize);
        list.iter().filter_map(|d| device_info(d.hDevice).map(|i| (i.page, i.usage))).collect()
    }
}

pub(crate) fn device_info(h: HANDLE) -> Option<Device> {
    unsafe {
        let mut info = RID_DEVICE_INFO { cbSize: size_of::<RID_DEVICE_INFO>() as u32, ..Default::default() };
        let mut sz = info.cbSize;
        let r = GetRawInputDeviceInfoW(Some(h), RIDI_DEVICEINFO, Some(&mut info as *mut _ as *mut c_void), &mut sz);
        if r == u32::MAX || info.dwType != RIM_TYPEHID {
            return None;
        }
        let hid = info.Anonymous.hid;

        // RIDI_DEVICENAME: boyut karakter cinsindendir.
        let mut chars = 0u32;
        GetRawInputDeviceInfoW(Some(h), RIDI_DEVICENAME, None, &mut chars);
        let mut name = vec![0u16; chars as usize + 1];
        GetRawInputDeviceInfoW(Some(h), RIDI_DEVICENAME, Some(name.as_mut_ptr() as *mut c_void), &mut chars);
        let len = name.iter().position(|&c| c == 0).unwrap_or(name.len());
        let name = String::from_utf16_lossy(&name[..len]);
        // \\?\HID#VID_0B05&PID_1ACE&MI_03&Col01#9&...#{guid} → VID_0B05&PID_1ACE&MI_03&COL01
        let id = name.split('#').nth(1).unwrap_or(&name).to_ascii_uppercase();

        // RIDI_PREPARSEDDATA: boyut bayt cinsindendir.
        let mut psize = 0u32;
        GetRawInputDeviceInfoW(Some(h), RIDI_PREPARSEDDATA, None, &mut psize);
        let mut preparsed = vec![0u64; (psize as usize).div_ceil(8)];
        if psize > 0 {
            let r = GetRawInputDeviceInfoW(Some(h), RIDI_PREPARSEDDATA, Some(preparsed.as_mut_ptr() as *mut c_void), &mut psize);
            if r == u32::MAX {
                preparsed.clear();
            }
        }
        Some(Device { id, vid: hid.dwVendorId, page: hid.usUsagePage, usage: hid.usUsage, preparsed })
    }
}

/// WM_INPUT verisini hizalı ve en az bir RAWINPUT boyutunda arabelleğe kopyalar.
/// Dönüş: (arabellek, geçerli bayt sayısı).
pub(crate) unsafe fn read_raw(lp: LPARAM) -> Option<(Vec<u64>, usize)> {
    unsafe {
        let h = HRAWINPUT(lp.0 as *mut c_void);
        let hs = size_of::<RAWINPUTHEADER>() as u32;
        let mut size = 0u32;
        GetRawInputData(h, RID_INPUT, None, &mut size, hs);
        if size == 0 {
            return None;
        }
        let cap = (size as usize).max(size_of::<RAWINPUT>());
        let mut buf = vec![0u64; cap.div_ceil(8)];
        let got = GetRawInputData(h, RID_INPUT, Some(buf.as_mut_ptr() as *mut c_void), &mut size, hs);
        (got != u32::MAX && got as usize >= size_of::<RAWINPUTHEADER>()).then_some((buf, got as usize))
    }
}

// ------------------------------------------------------------------ olaylar

impl Ctx {
    fn learning(&self) -> Option<KeyAction> {
        self.keys.learning()
    }

    fn on_input(&mut self, buf: &[u64], len: usize) {
        let base = buf.as_ptr() as *const u8;
        let raw = unsafe { &*(buf.as_ptr() as *const RAWINPUT) };
        if raw.header.dwType == RIM_TYPEKEYBOARD.0 {
            let kb = unsafe { raw.data.keyboard };
            self.on_keyboard(&kb);
        } else if raw.header.dwType == RIM_TYPEHID.0 {
            let hid = unsafe { &raw.data.hid };
            let (size, count) = (hid.dwSizeHid as usize, hid.dwCount as usize);
            if size == 0 {
                return;
            }
            // bRawData değişken uzunlukludur: işaretçiyi arabellek tabanından türet ve
            // GetRawInputData'nın gerçekten yazdığı bayt sayısıyla sınırla.
            let off = offset_of!(RAWINPUT, data) + offset_of!(RAWHID, bRawData);
            let Some(avail) = len.checked_sub(off) else { return };
            let total = (size * count).min(avail);
            let data = unsafe { std::slice::from_raw_parts(base.add(off), total) };
            let dev = raw.header.hDevice.0 as isize;
            let handle = raw.header.hDevice;
            for chunk in data.chunks_exact(size) {
                self.on_hid(dev, handle, chunk);
            }
        }
    }

    fn on_keyboard(&mut self, kb: &RAWKEYBOARD) {
        let Some(action) = self.learning() else { return };
        if kb.Flags & RI_KEY_BREAK != 0 {
            return;
        }
        let vk = kb.VKey;
        if matches!(vk, 0x10..=0x12 | 0x5B | 0x5C | 0xA0..=0xA5) || vk == 0 || vk == 0xFF {
            return; // değiştiricinin kendisi ya da VK'sı olmayan tuş
        }
        // Değiştiricileri olayın anındaki gerçek tuş durumundan oku (sol/sağ ayrımı dahil).
        let down = |k: i32| unsafe { GetAsyncKeyState(k) as u16 & 0x8000 != 0 };
        let (ctrl, alt, shift, win) = (down(VK_CONTROL), down(VK_MENU), down(VK_SHIFT), down(VK_LWIN) || down(VK_RWIN));
        let any = ctrl || alt || shift || win;

        if vk == VK_ESCAPE && !any {
            self.commit(action, None);
            return;
        }
        // Tek başına yazı tuşu (A, Boşluk, Enter…) RegisterHotKey ile her yerde yutulurdu.
        if !(ctrl || alt || win) && !standalone_ok(vk) {
            *self.keys.learning.lock().unwrap() = Some((action, Instant::now()));
            let _ = self.tx.send(KeyEvent::NeedModifier(action));
            (self.wake)();
            return;
        }
        let t = Trigger::Key { vk, ctrl, alt, shift, win };
        let label = key_label(&t);
        self.commit(action, Some(KeyBinding { trigger: t, label }));
    }

    fn device(&mut self, dev: isize, h: HANDLE) -> Option<&Device> {
        if !self.devices.contains_key(&dev) {
            // Başarısız sorgu önbelleğe alınmaz: sonraki raporda yeniden denenir.
            let info = device_info(h)?;
            self.devices.insert(dev, info);
        }
        self.devices.get(&dev)
    }

    fn on_hid(&mut self, dev: isize, h: HANDLE, report: &[u8]) {
        let Some(info) = self.device(dev, h) else { return };
        let (page, vid) = (info.page, info.vid);
        let consumer = if page == 0x0C { consumer_usages(info, report) } else { None };
        let rid = report.first().copied().unwrap_or(0);

        // ASUS klavyeler Fn durumunu Armoury Crate için üreticiye özel kanaldan bildirir:
        // `04 71 .. 01` Fn basılı, `04 71 .. 00` bırakıldı (tekerlek her adımda yeniden bildirir).
        // Fn'nin kendisi Windows'a başka hiçbir yoldan ulaşmaz.
        let vidpid = vid_pid(&info.id);
        if vid == 0x0B05 && page == 0xFFC0 && report.len() >= 4 && report[0] == 0x04 && report[1] == 0x71 {
            let held = report[3] != 0;
            self.fn_state = held.then(|| (vidpid, Instant::now()));
            hook::set_fn(held);
            return;
        }

        // Tüketici sayfası: basılı kullanım kümesindeki yeni girişleri bul.
        if page == 0x0C {
            if let Some(now) = consumer {
                let prev = self.pressed.entry((dev, rid)).or_default();
                let fresh: Vec<u16> = now.iter().filter(|u| !prev.contains(u)).copied().collect();
                *prev = now;
                for u in fresh {
                    self.on_consumer(u, &vidpid);
                }
                return;
            }
        }

        // Üreticiye özel raporlar: yalnız öğretirken ya da böyle bir atama varken ilgilen.
        let has_hid_binding = self.bound.iter().any(|(_, t)| matches!(t, Trigger::Hid { .. }));
        if self.learning().is_none() && !has_hid_binding {
            return;
        }
        let key = (dev, rid);
        let prev = self.last_report.get(&key);
        if prev.is_some_and(|p| p.as_slice() == report) {
            return;
        }
        // Bırakma raporu: rapor kimliği aynı kalıp veri sıfırlandıysa. Kimlik kullanmayan
        // cihazlarda ilk bayt veridir; o değiştiyse bunu basış say.
        let same_first = prev.is_none_or(|p| p.first() == report.first());
        let release = report.iter().all(|&b| b == 0) || (same_first && report.iter().skip(1).all(|&b| b == 0));
        self.last_report.insert(key, report.to_vec());

        let now = Instant::now();
        let hist = self.changes.entry(key).or_default();
        hist.push_back(now);
        while hist.front().is_some_and(|t| now.duration_since(*t) > Duration::from_secs(1)) {
            hist.pop_front();
        }
        let noisy = hist.len() > 4; // tuş basışı en fazla basış+bırakma üretir
        if release || noisy {
            return;
        }

        let device = self.devices.get(&dev).map(|d| d.id.clone()).unwrap_or_default();
        let usage = self.devices.get(&dev).map(|d| d.usage).unwrap_or(0);
        let trigger = Trigger::Hid { device, page, usage, report: report.to_vec() };
        if self.learning().is_some() {
            if self.pending_hid.is_none() {
                let label = format!("{} özel tuşu", vendor_name(vid));
                self.pending_hid = Some((trigger, label, now));
            }
            return;
        }
        let hits: Vec<KeyAction> = self.bound.iter().filter(|(_, t)| *t == trigger).map(|(a, _)| *a).collect();
        for a in hits {
            self.fire(a);
        }
    }

    /// Bu klavyenin Fn tuşu şu an basılı mı? Fn'yi bildiren klavye ile ses sinyalini
    /// gönderen klavye aynı olmalı (başka bir ASUS cihazı durumu bozamasın).
    fn fn_held(&self, vidpid: &str) -> bool {
        // Bırakma raporu kaçarsa Fn sonsuza dek "basılı" kalmasın.
        self.fn_state.as_ref().is_some_and(|(d, t)| d == vidpid && t.elapsed() < FN_STALE)
    }

    /// Bu tüketici kullanımı şu an bir atamayı tetikliyor mu? (Fn koşulu dahil)
    fn consumer_hits(&self, usage: u16, vidpid: &str) -> Vec<KeyAction> {
        let fn_now = self.fn_held(vidpid);
        self.bound
            .iter()
            .filter(|(_, t)| matches!(t, Trigger::Consumer { usage: u, fn_held: f } if *u == usage && (!*f || fn_now)))
            .map(|(a, _)| *a)
            .collect()
    }

    fn on_consumer(&mut self, usage: u16, vidpid: &str) {
        if let Some(action) = self.learning() {
            // Fn basılıyken öğretilen tuş yalnız Fn ile çalışsın: düz hali (ör. ses) serbest kalır.
            let t = Trigger::Consumer { usage, fn_held: self.fn_held(vidpid) };
            let label = key_label(&t);
            self.commit(action, Some(KeyBinding { trigger: t, label }));
            return;
        }
        let hits = self.consumer_hits(usage, vidpid);
        if hits.is_empty() {
            match usage {
                USAGE_BRIGHTNESS_UP => self.fire(KeyAction::Up),
                USAGE_BRIGHTNESS_DOWN => self.fire(KeyAction::Down),
                _ => {}
            }
        }
        for a in hits {
            self.fire(a);
        }
    }

    fn on_learn_tick(&mut self) {
        let Some((action, started)) = *self.keys.learning.lock().unwrap() else {
            self.end_learn();
            return;
        };
        // Üreticiye özel rapor geldiyse kısa süre klavye/tüketici olayı bekle; gelmezse onu al.
        if let Some((_, _, t)) = &self.pending_hid {
            if t.elapsed() > Duration::from_millis(300) {
                let (trigger, label, _) = self.pending_hid.take().unwrap();
                self.commit(action, Some(KeyBinding { trigger, label }));
                return;
            }
        }
        if started.elapsed() > LEARN_TIMEOUT {
            *self.keys.learning.lock().unwrap() = None;
            self.end_learn();
            let _ = self.tx.send(KeyEvent::LearnTimeout(action));
            (self.wake)();
        }
    }

    fn commit(&mut self, action: KeyAction, binding: Option<KeyBinding>) {
        *self.keys.learning.lock().unwrap() = None;
        let label = binding.as_ref().map(|b| b.label.clone());
        self.core.set_binding(action, binding);
        // Önce "kaydedildi", sonra kısayol kaydı: olası "meşgul" uyarısı onu ezsin, tersi değil.
        let _ = self.tx.send(KeyEvent::Learned(action, label));
        self.end_learn();
        (self.wake)();
    }

    /// Öğretmeyi kapat: zamanlayıcı ve klavye dinlemesi durur, kısayollar yeniden kurulur.
    fn end_learn(&mut self) {
        self.pending_hid = None;
        unsafe {
            let _ = KillTimer(Some(self.hwnd), TIMER_LEARN);
        }
        self.set_keyboard_capture(false);
        self.reload();
    }

    /// Tüketici kontrolü + takılı cihazlardaki üreticiye özel sayfalar (klavye hariç).
    /// Yalnız henüz kaydedilmemiş sayfalar kaydedilir (bkz. registered alanı).
    fn register_hid(&mut self) {
        let mut pages: HashSet<(u16, u16)> = [(0x0C, 0x01)].into_iter().collect();
        for (page, usage) in hid_collections() {
            if page >= 0xFF00 {
                pages.insert((page, usage));
            }
        }
        // Tek tek kaydet: biri reddedilirse diğerleri yine çalışsın.
        for p in pages {
            if !self.registered.contains(&p) && register(p.0, p.1, RIDEV_INPUTSINK | RIDEV_DEVNOTIFY, self.hwnd) {
                self.registered.insert(p);
            }
        }
    }

    fn set_keyboard_capture(&mut self, on: bool) {
        if on == self.keyboard_on {
            return;
        }
        let ok = if on {
            register(0x01, 0x06, RIDEV_INPUTSINK, self.hwnd)
        } else {
            register(0x01, 0x06, RIDEV_REMOVE, HWND::default())
        };
        if ok {
            self.keyboard_on = on;
        }
    }

    fn fire(&mut self, action: KeyAction) {
        if self.learning().is_some() {
            return;
        }
        self.core.nudge(action);
        let _ = self.tx.send(KeyEvent::Fired);
        (self.wake)();
    }

    fn unregister_hotkeys(&mut self) {
        if self.hotkeys_on {
            unsafe {
                let _ = UnregisterHotKey(Some(self.hwnd), 1);
                let _ = UnregisterHotKey(Some(self.hwnd), 2);
            }
            self.hotkeys_on = false;
        }
    }

    /// Atamaları ayarlardan yeniden oku ve klasik tuşları kısayol olarak kaydet.
    fn reload(&mut self) {
        self.unregister_hotkeys();
        self.bound.clear();
        for (id, a) in [(1, KeyAction::Up), (2, KeyAction::Down)] {
            let Some(b) = self.core.binding(a) else { continue };
            self.bound.push((a, b.trigger.clone()));
            let Trigger::Key { vk, ctrl, alt, shift, win } = b.trigger else { continue };
            let mut m = HOT_KEY_MODIFIERS(0);
            if ctrl {
                m |= MOD_CONTROL;
            }
            if alt {
                m |= MOD_ALT;
            }
            if shift {
                m |= MOD_SHIFT;
            }
            if win {
                m |= MOD_WIN;
            }
            if unsafe { RegisterHotKey(Some(self.hwnd), id, m, vk as u32) }.is_ok() {
                self.hotkeys_on = true;
            } else {
                let _ = self.tx.send(KeyEvent::Conflict(a, b.label.clone()));
                (self.wake)();
            }
        }
        // Kanca kuralları: hangi medya tuşu (Fn'li/Fn'siz) parlaklığa atanmış.
        let mut rules = 0u32;
        for (_, t) in &self.bound {
            if let Trigger::Consumer { usage, fn_held } = t {
                if let Some(i) = hook::media_index_of_usage(*usage) {
                    rules |= if *fn_held { 1 << (8 + i) } else { 1 << i };
                }
            }
        }
        hook::set_rules(rules);
    }
}

/// "VID_0B05&PID_1ACE&MI_03&COL01" → "VID_0B05&PID_1ACE" (aynı fiziksel klavye).
fn vid_pid(id: &str) -> String {
    id.split('&').take(2).collect::<Vec<_>>().join("&")
}

/// Ses/medya tuşlarını yutan düşük seviyeli klavye kancası.
///
/// Kanca sistemdeki her tuş için çağrılır ve geç dönerse bütün sistemde yazma gecikir
/// (Windows zaman aşımında kancayı sessizce kaldırır). Bu yüzden başka hiçbir iş yapmayan
/// kendi iş parçacığında çalışır ve tuş iş parçacığıyla yalnız atomik değişkenlerle konuşur.
mod hook {
    use std::sync::OnceLock;
    use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
    use std::time::Instant;

    use windows::Win32::Foundation::{LPARAM, LRESULT, WPARAM};
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::WindowsAndMessaging::{
        CallNextHookEx, DispatchMessageW, GetMessageW, HHOOK, KBDLLHOOKSTRUCT, MSG, PM_NOREMOVE,
        PeekMessageW, PostThreadMessageW, SetWindowsHookExW, UnhookWindowsHookEx, WH_KEYBOARD_LL, WM_APP,
    };

    /// (tüketici kullanımı, Windows'un ondan ürettiği sanal tuş)
    const MEDIA: [(u16, u32); 7] = [
        (0x00E9, 0xAF), // Ses +
        (0x00EA, 0xAE), // Ses −
        (0x00E2, 0xAD), // Sessiz
        (0x00CD, 0xB3), // Oynat/Duraklat
        (0x00B5, 0xB0), // Sonraki
        (0x00B6, 0xB1), // Önceki
        (0x00B7, 0xB2), // Durdur
    ];
    const WM_CONFIG: u32 = WM_APP + 10;
    const FN_STALE_MS: u64 = 30_000;

    /// bit i: MEDIA[i] Fn'siz atanmış; bit 8+i: Fn'li atanmış.
    static RULES: AtomicU32 = AtomicU32::new(0);
    /// Fn'nin en son basılı bildirildiği an (ms, 0 = basılı değil).
    static FN_AT: AtomicU64 = AtomicU64::new(0);
    /// Basışı yutulan tuşlar: bırakışları da yutulsun (Fn arada değişse bile).
    static SWALLOWED: AtomicU32 = AtomicU32::new(0);
    static THREAD: AtomicU32 = AtomicU32::new(0);
    static EPOCH: OnceLock<Instant> = OnceLock::new();
    static STARTED: OnceLock<()> = OnceLock::new();

    fn now_ms() -> u64 {
        EPOCH.get_or_init(Instant::now).elapsed().as_millis() as u64 + 1
    }

    pub fn media_index_of_usage(usage: u16) -> Option<usize> {
        MEDIA.iter().position(|(u, _)| *u == usage)
    }

    fn media_index_of_vk(vk: u32) -> Option<usize> {
        MEDIA.iter().position(|(_, v)| *v == vk)
    }

    pub fn set_fn(held: bool) {
        FN_AT.store(if held { now_ms() } else { 0 }, Ordering::Release);
    }

    fn fn_held() -> bool {
        let t = FN_AT.load(Ordering::Acquire);
        t != 0 && now_ms().saturating_sub(t) < FN_STALE_MS
    }

    /// Kuralları günceller; gerekirse kanca iş parçacığını başlatır ve kancayı kurar/kaldırır.
    pub fn set_rules(rules: u32) {
        RULES.store(rules, Ordering::Release);
        if rules == 0 && STARTED.get().is_none() {
            return; // hiç gerekmedi: iş parçacığı bile açılmaz
        }
        STARTED.get_or_init(|| {
            let _ = std::thread::Builder::new().name("lumen-hook".into()).spawn(run);
        });
        let tid = THREAD.load(Ordering::Acquire);
        if tid != 0 {
            unsafe {
                let _ = PostThreadMessageW(tid, WM_CONFIG, WPARAM(0), LPARAM(0));
            }
        }
    }

    fn run() {
        unsafe {
            let mut msg = MSG::default();
            // Mesaj kuyruğunu oluştur; ardından kimliği yayınla (öncesindeki post'lar kaybolmasın
            // diye ilk değerlendirme aşağıda zaten yapılıyor).
            let _ = PeekMessageW(&mut msg, None, 0, 0, PM_NOREMOVE);
            THREAD.store(GetCurrentThreadId(), Ordering::Release);
            let mut hook: Option<HHOOK> = None;
            let sync = |hook: &mut Option<HHOOK>| {
                let need = RULES.load(Ordering::Acquire) != 0;
                match (need, *hook) {
                    (true, None) => *hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(proc_), None, 0).ok(),
                    (false, Some(h)) => {
                        let _ = UnhookWindowsHookEx(h);
                        *hook = None;
                        SWALLOWED.store(0, Ordering::Release);
                    }
                    _ => {}
                }
            };
            sync(&mut hook);
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                if msg.message == WM_CONFIG {
                    sync(&mut hook);
                }
                DispatchMessageW(&msg);
            }
        }
    }

    /// Yalnız 7 medya tuşunda karar verir; diğer her tuş incelenmeden geçer.
    unsafe extern "system" fn proc_(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        if code >= 0 {
            let k = unsafe { &*(lp.0 as *const KBDLLHOOKSTRUCT) };
            if let Some(i) = media_index_of_vk(k.vkCode) {
                let bit = 1u32 << i;
                let up = k.flags.0 & 0x80 != 0;
                if up {
                    if SWALLOWED.fetch_and(!bit, Ordering::AcqRel) & bit != 0 {
                        return LRESULT(1);
                    }
                } else {
                    let rules = RULES.load(Ordering::Acquire);
                    if rules & bit != 0 || (rules & (bit << 8) != 0 && fn_held()) {
                        SWALLOWED.fetch_or(bit, Ordering::AcqRel);
                        return LRESULT(1);
                    }
                }
            }
        }
        unsafe { CallNextHookEx(None, code, wp, lp) }
    }
}

/// Değiştirici olmadan kısayol yapılabilecek tuşlar: yazıyı bozmayanlar.
fn standalone_ok(vk: u16) -> bool {
    matches!(vk, 0x70..=0x87 | 0x13 | 0x91 | 0xA6..=0xB7)
}

pub(crate) fn consumer_usages(dev: &Device, report: &[u8]) -> Option<HashSet<u16>> {
    if dev.preparsed.is_empty() {
        return None;
    }
    unsafe {
        let pp = PHIDP_PREPARSED_DATA(dev.preparsed.as_ptr() as isize);
        let max = HidP_MaxUsageListLength(HidP_Input, Some(0x0C), pp).max(1);
        let mut usages = vec![0u16; max as usize];
        let mut len = max;
        let mut rep = report.to_vec();
        let st = HidP_GetUsages(HidP_Input, 0x0C, None, usages.as_mut_ptr(), &mut len, pp, &mut rep);
        (st == HIDP_STATUS_SUCCESS).then(|| usages[..(len as usize).min(usages.len())].iter().copied().collect())
    }
}

// ------------------------------------------------------------------ etiketler

fn vendor_name(vid: u32) -> &'static str {
    match vid {
        0x0B05 => "ASUS",
        0x046D => "Logitech",
        0x1532 => "Razer",
        0x03F0 => "HP",
        0x1038 => "SteelSeries",
        0x1B1C => "Corsair",
        0x045E => "Microsoft",
        0x0951 => "HyperX",
        0x3434 => "Keychron",
        _ => "Klavye",
    }
}

pub fn key_label(t: &Trigger) -> String {
    match t {
        Trigger::Key { vk, ctrl, alt, shift, win } => {
            let mut s = String::new();
            for (on, name) in [(*ctrl, "Ctrl"), (*alt, "Alt"), (*shift, "Shift"), (*win, "Win")] {
                if on {
                    s.push_str(name);
                    s.push('+');
                }
            }
            s.push_str(&vk_name(*vk));
            s
        }
        Trigger::Consumer { usage, fn_held: true } => {
            format!("Fn + {}", key_label(&Trigger::Consumer { usage: *usage, fn_held: false }))
        }
        Trigger::Consumer { usage, .. } => match *usage {
            0x006F => "Parlaklık +".into(),
            0x0070 => "Parlaklık −".into(),
            0x00E9 => "Ses +".into(),
            0x00EA => "Ses −".into(),
            0x00E2 => "Sessiz".into(),
            0x00CD => "Oynat/Duraklat".into(),
            0x00B5 => "Sonraki parça".into(),
            0x00B6 => "Önceki parça".into(),
            0x0079 => "Klavye ışığı +".into(),
            0x007A => "Klavye ışığı −".into(),
            0x0035 => "Işık modu".into(),
            u => format!("Medya tuşu 0x{u:02X}"),
        },
        Trigger::Hid { .. } => "Özel tuş".into(),
    }
}

fn vk_name(vk: u16) -> String {
    match vk {
        0x70..=0x87 => format!("F{}", vk - 0x6F),
        0x30..=0x39 | 0x41..=0x5A => (vk as u8 as char).to_string(),
        0x26 => "↑".into(),
        0x28 => "↓".into(),
        0x25 => "←".into(),
        0x27 => "→".into(),
        0x21 => "PageUp".into(),
        0x22 => "PageDown".into(),
        0x24 => "Home".into(),
        0x23 => "End".into(),
        0x2D => "Insert".into(),
        0x2E => "Delete".into(),
        0x20 => "Boşluk".into(),
        0x13 => "Pause".into(),
        0x91 => "ScrollLock".into(),
        0x2C => "PrintScreen".into(),
        0x6B => "Num +".into(),
        0x6D => "Num −".into(),
        0xBB => "+".into(),
        0xBD => "−".into(),
        0xAD => "Sessiz".into(),
        0xAE => "Ses −".into(),
        0xAF => "Ses +".into(),
        0xB0 => "Sonraki parça".into(),
        0xB1 => "Önceki parça".into(),
        0xB3 => "Oynat/Duraklat".into(),
        v => format!("Tuş 0x{v:02X}"),
    }
}
