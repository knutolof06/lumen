//! `--tus-kaydi`: klavyenin Windows'a gönderdiği her şeyi adım adım kaydeder.
//!
//! Fn tuşunun kendisi çoğu klavyede Windows'a ulaşmaz. Bu araç, Fn basılıyken klavyenin
//! farklı bir şey (başka bir HID kullanımı, üreticiye özel rapor, farklı tarama kodu)
//! gönderip göndermediğini ortaya çıkarır.

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::Write;
use std::mem::offset_of;
use std::time::Instant;

use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AllocConsole, AttachConsole};
use windows::Win32::UI::Input::{RAWHID, RAWINPUT, RIDEV_INPUTSINK, RIM_TYPEHID, RIM_TYPEKEYBOARD};
use windows::Win32::UI::WindowsAndMessaging::{
    CallNextHookEx, CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, HWND_MESSAGE,
    KBDLLHOOKSTRUCT, MSG, PostQuitMessage, RegisterClassW, SetTimer, SetWindowsHookExW,
    UnhookWindowsHookEx, WH_KEYBOARD_LL, WINDOW_EX_STYLE, WINDOW_STYLE, WM_INPUT, WM_TIMER,
    WNDCLASSW,
};
use windows::core::w;

use crate::keys;

const PHASES: [(&str, u32); 4] = [
    ("Hazırlanın: birazdan adımlar başlayacak. Bu pencereye dokunmanız gerekmiyor.", 4),
    ("ADIM 1/3: Fn'ye BASMADAN tekerleği birkaç kez yukarı ve aşağı çevirin.", 7),
    ("ADIM 2/3: Yalnızca Fn tuşuna 3 kez basıp bırakın (tekerleğe dokunmayın).", 6),
    ("ADIM 3/3: Fn'yi BASILI TUTUP tekerleği birkaç kez yukarı ve aşağı çevirin.", 7),
];

struct Rec {
    start: Instant,
    phase: usize,
    left: u32,
    out: std::fs::File,
    devices: HashMap<isize, keys::Device>,
    last: HashMap<(isize, u8), Vec<u8>>,
    counts: HashMap<(usize, String), u32>,
    /// Kanca içinde konsola/dosyaya yazılmaz (konsol bloklanırsa bütün sistemde yazma
    /// gecikir); satırlar burada birikir, saniyede bir boşaltılır.
    pending: Vec<String>,
}

thread_local! {
    static REC: RefCell<Option<Rec>> = const { RefCell::new(None) };
}

fn emit(line: &str) {
    REC.with(|r| {
        let Ok(mut g) = r.try_borrow_mut() else { return };
        if let Some(r) = g.as_mut() {
            let t = r.start.elapsed().as_secs_f32();
            let s = format!("[adım {}] {t:6.2}s  {line}", r.phase);
            r.pending.push(s);
            // Özet için olay türünü say.
            let kind = line.split("  ").take(3).collect::<Vec<_>>().join("  ");
            *r.counts.entry((r.phase, kind)).or_default() += 1;
        }
    });
}

/// Yazı tuşları (harf, rakam, noktalama, boşluk) gizlenir: kayıt sırasında başka bir
/// pencereye yazılan metin dosyadan geri kurulamasın. Fn/F/medya/değiştiriciler açık kalır.
fn key_desc(vk: u32, scan: u32) -> String {
    let text_key = matches!(vk, 0x20 | 0x30..=0x5A | 0x60..=0x6F | 0xBA..=0xC0 | 0xDB..=0xDF | 0xE2);
    if text_key {
        "vk=<yazı tuşu, gizlendi>".to_string()
    } else {
        format!("vk={vk:#04X} tarama={scan:#04X}")
    }
}

fn flush() {
    REC.with(|r| {
        let Ok(mut g) = r.try_borrow_mut() else { return };
        if let Some(r) = g.as_mut() {
            if r.pending.is_empty() {
                return;
            }
            print!("\r");
            for s in r.pending.drain(..) {
                println!("{s}");
                let _ = writeln!(r.out, "{s}");
            }
        }
    });
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02X}")).collect::<Vec<_>>().join(" ")
}

unsafe extern "system" fn hook(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if code >= 0 {
        let k = unsafe { &*(lp.0 as *const KBDLLHOOKSTRUCT) };
        let up = k.flags.0 & 0x80 != 0;
        emit(&format!(
            "KANCA  {} {}  bayrak={:#04X}",
            key_desc(k.vkCode, k.scanCode),
            if up { "bırak" } else { "bas" },
            k.flags.0
        ));
    }
    unsafe { CallNextHookEx(None, code, wp, lp) }
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_INPUT => {
            if let Some((buf, len)) = unsafe { keys::read_raw(lp) } {
                on_input(&buf, len);
            }
        }
        WM_TIMER => tick(),
        _ => {}
    }
    unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
}

fn on_input(buf: &[u64], len: usize) {
    let raw = unsafe { &*(buf.as_ptr() as *const RAWINPUT) };
    if raw.header.dwType == RIM_TYPEKEYBOARD.0 {
        let kb = unsafe { raw.data.keyboard };
        emit(&format!(
            "KLAVYE  {} {}  bayrak={}",
            key_desc(kb.VKey as u32, kb.MakeCode as u32),
            if kb.Flags & 1 != 0 { "bırak" } else { "bas" },
            kb.Flags
        ));
        return;
    }
    if raw.header.dwType != RIM_TYPEHID.0 {
        return;
    }
    let hid = unsafe { &raw.data.hid };
    let size = hid.dwSizeHid as usize;
    if size == 0 {
        return;
    }
    let off = offset_of!(RAWINPUT, data) + offset_of!(RAWHID, bRawData);
    let Some(avail) = len.checked_sub(off) else { return };
    let total = (size * hid.dwCount as usize).min(avail);
    let data = unsafe { std::slice::from_raw_parts((buf.as_ptr() as *const u8).add(off), total) };
    let dev = raw.header.hDevice.0 as isize;
    let handle = raw.header.hDevice;

    for report in data.chunks_exact(size) {
        let line = REC.with(|r| {
            let mut r = r.try_borrow_mut().ok()?;
            let r = r.as_mut()?;
            if !r.devices.contains_key(&dev) {
                r.devices.insert(dev, keys::device_info(handle)?);
            }
            let rid = report.first().copied().unwrap_or(0);
            if r.last.get(&(dev, rid)).is_some_and(|p| p.as_slice() == report) {
                return None; // aynı rapor tekrar: gürültü
            }
            r.last.insert((dev, rid), report.to_vec());
            let d = r.devices.get(&dev)?;
            let mut s = format!("HID  {}  {:04X}:{:04X}  {}", d.id, d.page, d.usage, hex(report));
            if d.page == 0x0C {
                if let Some(u) = keys::consumer_usages(d, report) {
                    let mut u: Vec<_> = u.into_iter().collect();
                    u.sort();
                    let names: Vec<String> = u.iter().map(|x| format!("{x:#06X}")).collect();
                    s.push_str(&format!("  kullanımlar=[{}]", names.join(",")));
                }
            }
            Some(s)
        });
        if let Some(l) = line {
            emit(&l);
        }
    }
}

fn tick() {
    flush();
    let done = REC.with(|r| {
        let Ok(mut r) = r.try_borrow_mut() else { return false };
        let Some(r) = r.as_mut() else { return true };
        if r.left > 0 {
            r.left -= 1;
            if r.left > 0 {
                print!("\r      … {} sn  ", r.left);
                let _ = std::io::stdout().flush();
            }
            return false;
        }
        r.phase += 1;
        if r.phase >= PHASES.len() {
            return true;
        }
        let (text, secs) = PHASES[r.phase];
        r.left = secs;
        println!("\n\n>>> {text}\n");
        let _ = writeln!(r.out, "\n>>> {text}\n");
        false
    });
    if done {
        unsafe { PostQuitMessage(0) };
    }
}

pub fn run() {
    unsafe {
        if AttachConsole(ATTACH_PARENT_PROCESS).is_err() {
            let _ = AllocConsole();
        }
    }
    let path = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| d.join("tus-kaydi.txt")))
        .unwrap_or_else(|| std::env::temp_dir().join("tus-kaydi.txt"));
    let Ok(out) = std::fs::File::create(&path) else {
        println!("Kayıt dosyası açılamadı: {}", path.display());
        return;
    };

    println!("\nLumen tuş kaydı — klavyenin Windows'a ne gönderdiğini ölçer.");
    println!("Not: Lumen arka planda çalışıyorsa önce tepsiden kapatın (aynı tuşları o da dinler).");
    println!("Gizlilik: kayıt boyunca başka bir yere yazı yazmayın. Harf/rakam tuşları dosyada gizlenir,");
    println!("          ama yine de bu sürede parola girmeyin.");
    let (first, secs) = PHASES[0];
    println!("\n>>> {first}\n");
    REC.with(|r| {
        *r.borrow_mut() = Some(Rec {
            start: Instant::now(),
            phase: 0,
            left: secs,
            out,
            devices: HashMap::new(),
            last: HashMap::new(),
            counts: HashMap::new(),
            pending: Vec::new(),
        })
    });

    unsafe {
        let class = w!("LumenDiag");
        let wc = WNDCLASSW { lpfnWndProc: Some(wndproc), lpszClassName: class, ..Default::default() };
        RegisterClassW(&wc);
        let Ok(hwnd) = CreateWindowExW(
            WINDOW_EX_STYLE(0),
            class,
            w!("LumenDiag"),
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
        // Fare (1,2) hariç her şey: klavye, tüketici, sistem ve üreticiye özel sayfalar.
        let mut pages: Vec<(u16, u16)> = vec![(0x01, 0x06), (0x0C, 0x01), (0x01, 0x80)];
        for p in keys::hid_collections() {
            if p != (0x01, 0x02) && !pages.contains(&p) {
                pages.push(p);
            }
        }
        for (pg, us) in &pages {
            keys::register(*pg, *us, RIDEV_INPUTSINK, hwnd);
        }
        let hk = SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook), None, 0).ok();
        if hk.is_none() {
            emit("NOT  düşük seviyeli kanca kurulamadı; KANCA satırları olmayacak");
        }
        SetTimer(Some(hwnd), 1, 1000, None);

        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            DispatchMessageW(&msg);
        }
        if let Some(h) = hk {
            let _ = UnhookWindowsHookEx(h);
        }
    }

    flush();
    // Adım başına özet
    REC.with(|r| {
        if let Some(r) = r.borrow_mut().as_mut() {
            let mut keys: Vec<_> = r.counts.iter().filter(|((p, _), _)| *p > 0).collect();
            keys.sort();
            let mut s = String::from("\n===== ÖZET (adım başına olay türleri) =====\n");
            for ((p, k), n) in keys {
                s.push_str(&format!("adım {p}: {n:3} × {k}\n"));
            }
            print!("{s}");
            let _ = write!(r.out, "{s}");
        }
    });
    println!("\nKayıt tamamlandı: {}", path.display());
    println!("İşiniz bitince bu dosyayı silebilirsiniz. Enter'a basıp pencereyi kapatın.");
    let _ = std::io::stdin().read_line(&mut String::new());
}
