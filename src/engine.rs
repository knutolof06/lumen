//! Lumen çekirdeği: tek bir parlaklık değeri, bütün ekranlar.
//!
//! * Her ekranın kendi işçi iş parçacığı vardır. Arayüz değer "postalar", işçi en son
//!   değeri uygular: sürgü saniyede 60 kez oynasa bile DDC/CI hattına yalnızca
//!   yetişebildiği kadar komut gider (son değer kazanır).
//! * WMI izleyicisi Windows parlaklığındaki değişiklikleri yakalayıp ekranlara yayar.
//! * Topoloji izleyicisi monitör takılıp çıkarıldığında listeyi yeniden kurar.
//! * Tek ekran ayrıca ayarlanabilir; ortak değer yeniden değişince hepsi yine eşitlenir.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::thread;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::config::Config;
use crate::ddc::PhysicalMonitor;
use crate::monitors::{self, Kind, MonitorInfo};
use crate::wmi_brightness::{self, InternalPanel};

/// Lumen'in kendi yazdığı değerin WMI'den geri dönebileceği süre.
const ECHO: Duration = Duration::from_millis(900);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Status {
    Probing,
    Ready,
    Unsupported,
}

/// Arayüzün (ve widget'ın) çizdiği ekran.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Screen {
    pub name: String,
    pub rect: [i32; 4],
    pub value: f32,
    pub status: Status,
}

impl Screen {
    /// "ASUS XG27UCDMG" → "XG27UCDMG": küçük çizimlere model adı sığsın.
    pub fn short_name(&self) -> &str {
        self.name.rsplit(' ').next().filter(|m| m.len() > 3).unwrap_or(&self.name)
    }
}

struct View {
    value: Option<f32>,
    status: Status,
}

#[derive(Default)]
struct Mail {
    target: Option<u8>,
    refresh: bool,
    quit: bool,
}

struct Slot {
    info: MonitorInfo,
    view: Mutex<View>,
    mail: Mutex<Mail>,
    cv: Condvar,
    /// İşçi iş parçacığı çıktı ve donanım tanıtıcısını bıraktı.
    closed: AtomicBool,
}

enum Job {
    Timeout,
    Quit,
    Work { target: Option<u8>, refresh: bool },
}

impl Slot {
    fn new(info: MonitorInfo) -> Arc<Self> {
        Arc::new(Self {
            info,
            view: Mutex::new(View { value: None, status: Status::Probing }),
            mail: Mutex::default(),
            cv: Condvar::new(),
            closed: AtomicBool::new(false),
        })
    }

    fn value(&self) -> Option<f32> {
        self.view.lock().unwrap().value
    }

    fn status(&self) -> Status {
        self.view.lock().unwrap().status
    }

    fn set_status(&self, s: Status) {
        self.view.lock().unwrap().status = s;
    }

    fn has_pending(&self) -> bool {
        self.mail.lock().unwrap().target.is_some()
    }

    /// Okunan gerçek değeri yazar; kuyrukta bekleyen hedef varsa iyimser değeri korur.
    fn set_observed(&self, v: f32) {
        // mail → view iç içe: arada gelen bir post() ezilmesin. post() iki kilidi hiç
        // iç içe almadığı için sıra ters dönmez.
        let mail = self.mail.lock().unwrap();
        if mail.target.is_none() {
            self.view.lock().unwrap().value = Some(v);
        }
    }

    fn post(&self, v: f32) {
        let v = v.round().clamp(0.0, 100.0) as u8;
        {
            let mut view = self.view.lock().unwrap();
            if view.status == Status::Unsupported {
                return;
            }
            view.value = Some(v as f32);
        }
        self.mail.lock().unwrap().target = Some(v);
        self.cv.notify_one();
    }

    fn request_refresh(&self) {
        self.mail.lock().unwrap().refresh = true;
        self.cv.notify_one();
    }

    fn quit(&self) {
        self.mail.lock().unwrap().quit = true;
        self.cv.notify_one();
    }

    fn wait(&self, timeout: Option<Duration>) -> Job {
        let idle = |m: &mut Mail| !(m.quit || m.refresh || m.target.is_some());
        let guard = self.mail.lock().unwrap();
        let mut m = match timeout {
            Some(t) => {
                let (g, res) = self.cv.wait_timeout_while(guard, t, idle).unwrap();
                if res.timed_out() {
                    return Job::Timeout;
                }
                g
            }
            None => self.cv.wait_while(guard, idle).unwrap(),
        };
        if m.quit {
            return Job::Quit;
        }
        Job::Work { target: m.target.take(), refresh: std::mem::take(&mut m.refresh) }
    }
}

/// Bir ekranı okuyup yazan arka uç (işçi iş parçacığının içinde yaratılır).
enum Backend {
    Wmi(InternalPanel),
    Ddc(Box<Ddc>),
}

/// Bir monitörün DDC/CI bağlantısı.
///
/// Monitör kapanıp açılınca (uyku, güç düğmesi, ekranı DDC ile kapatan uygulamalar) Windows
/// eski tanıtıcıyı geçersiz bırakabilir, üstelik ekran dizilişi değişmediği için bundan haber
/// de gelmez. Bu yüzden tanıtıcı uzun süre saklanmaz: kısa bir aradan sonra yeniden açılır.
struct Ddc {
    hmonitor: isize,
    phys_index: usize,
    mon: PhysicalMonitor,
    max: u32,
    used: Instant,
}

impl Ddc {
    const KEEP: Duration = Duration::from_secs(1);

    fn open(info: &MonitorInfo) -> Option<Self> {
        let mon = PhysicalMonitor::open(info.hmonitor, info.phys_index)?;
        Some(Self { hmonitor: info.hmonitor, phys_index: info.phys_index, mon, max: 100, used: Instant::now() })
    }

    fn fresh(&mut self) -> &PhysicalMonitor {
        if self.used.elapsed() > Self::KEEP
            && let Some(mon) = PhysicalMonitor::open(self.hmonitor, self.phys_index)
        {
            self.mon = mon;
        }
        self.used = Instant::now();
        &self.mon
    }

    fn raw(&self, v: u8) -> u32 {
        (v as u32 * self.max + 50) / 100
    }
}

impl Backend {
    fn open(info: &MonitorInfo) -> Option<Self> {
        match info.kind {
            Kind::Internal => InternalPanel::open(&info.instance_prefix).map(Self::Wmi),
            Kind::External => Ddc::open(info).map(|d| Self::Ddc(Box::new(d))),
        }
    }

    fn read(&mut self) -> Option<f32> {
        match self {
            Self::Wmi(p) => p.read().map(f32::from),
            Self::Ddc(d) => {
                let (cur, max) = d.fresh().read()?;
                d.max = max;
                Some(cur as f32 * 100.0 / max as f32)
            }
        }
    }

    fn write(&mut self, v: u8) -> bool {
        match self {
            Self::Wmi(p) => p.write(v),
            Self::Ddc(d) => {
                let raw = d.raw(v);
                d.fresh().write(raw)
            }
        }
    }

    /// Ekran gerçekten `v` değerinde mi? Yanıt vermiyorsa `None`.
    fn holds(&mut self, v: u8) -> Option<bool> {
        let now = self.read()?;
        Some(match self {
            Self::Wmi(_) => (now - v as f32).abs() < 1.0,
            Self::Ddc(d) => (now - d.raw(v) as f32 * 100.0 / d.max as f32).abs() < 0.01,
        })
    }

    /// DDC/CI hattı arka arkaya komutlarda yanıt vermeyebilir; iki yazma arası asgari ara.
    fn min_write_gap(&self) -> Duration {
        match self {
            Self::Wmi(_) => Duration::ZERO,
            Self::Ddc(_) => Duration::from_millis(45),
        }
    }
}

/// Yazılan ama ekrandan henüz doğrulanmamış değer. DDC/CI yazması "başarılı" dönse bile
/// ekrana ulaşmamış olabilir; tek kanıt geri okumaktır.
struct Unproven {
    target: u8,
    /// Ekran yanıt verdi ama değeri almadı.
    refused: u32,
    /// Ekran hiç yanıt vermedi (kapalı, uyanıyor).
    silent: u32,
}

impl Unproven {
    const MAX_REFUSED: u32 = 3;

    fn new(target: u8) -> Self {
        Self { target, refused: 0, silent: 0 }
    }

    /// İlk bakış sürgü durduktan hemen sonra; kapalı ekran giderek seyrek yoklanır.
    fn delay(&self) -> Duration {
        match self.silent {
            0 => Duration::from_millis(600),
            n => backoff(n),
        }
    }
}

/// 2, 4, 8, 16, sonra hep 30 saniye.
fn backoff(n: u32) -> Duration {
    Duration::from_secs((1u64 << n.min(5)).min(30))
}

/// Yeni bağlanan ekran yanıt vermezse kaç kez daha denenir (~2 dk). DDC/CI'si olmayan bir
/// ekran sonsuza dek yoklanmasın; panel her açıldığında zaten yeniden denenir.
const MAX_CONNECT: u32 = 7;

/// Masaüstündeki ekranların son görülen hali.
#[derive(Default)]
struct Desk {
    signature: String,
    /// Dizüstü paneli masaüstünde açıksa yeri.
    panel: Option<[i32; 4]>,
    slots: Vec<Arc<Slot>>,
}

pub struct Core {
    /// Windows parlaklığı. Dahili panel kapalıyken bile WMI'de yaşar; bu yüzden ekran
    /// topolojisinden bağımsız, tek ve kalıcı bir yuvadır.
    windows: Arc<Slot>,
    desk: RwLock<Desk>,
    level: Mutex<f32>,
    dirty: AtomicBool,
    /// Lumen'in WMI'ye en son yazdığı değer ve anı (yankıyı ayıklamak için).
    last_post: Mutex<Option<(Instant, u8)>>,
    events_working: AtomicBool,
    rebuild_lock: Mutex<()>,
    repaint: Box<dyn Fn() + Send + Sync>,
}

impl Core {
    pub fn start(repaint: impl Fn() + Send + Sync + 'static) -> Arc<Self> {
        let all = monitors::enumerate();
        let instance_prefix =
            all.iter().find(|m| m.kind == Kind::Internal).map(|m| m.instance_prefix.clone()).unwrap_or_default();
        let core = Arc::new(Self {
            windows: Slot::new(MonitorInfo {
                key: "windows".into(),
                name: String::new(),
                kind: Kind::Internal,
                hmonitor: 0,
                phys_index: 0,
                instance_prefix,
                rect: [0; 4],
            }),
            desk: RwLock::default(),
            level: Mutex::new(Config::load().level.clamp(0.0, 100.0)),
            dirty: AtomicBool::new(false),
            last_post: Mutex::new(None),
            events_working: AtomicBool::new(false),
            rebuild_lock: Mutex::new(()),
            repaint: Box::new(repaint),
        });

        core.spawn_worker(core.windows.clone(), None);
        core.rebuild(all);

        // Windows parlaklığı izleyicisi. Olay sınıfı olmayan cihazlarda (masaüstü) hemen hata
        // verir; WMI'yi boş yere dövmemek için bekleme süresi katlanarak uzar.
        let c = core.clone();
        let _ = thread::Builder::new().name("lumen-wmi-watch".into()).spawn(move || {
            let mut backoff = Duration::from_secs(3);
            loop {
                let started = Instant::now();
                let _ = wmi_brightness::watch(|ev| c.on_windows_event(&ev.InstanceName, ev.Brightness));
                if started.elapsed() > Duration::from_secs(60) {
                    backoff = Duration::from_secs(3); // uzun süre çalıştı: geçici kopma
                }
                thread::sleep(backoff);
                backoff = (backoff * 2).min(Duration::from_secs(300));
            }
        });

        // Monitör tak/çıkar ve diziliş izleyicisi
        let c = core.clone();
        let _ = thread::Builder::new().name("lumen-topology".into()).spawn(move || loop {
            thread::sleep(Duration::from_secs(2));
            let list = monitors::enumerate();
            if monitors::signature(&list) != c.desk.read().unwrap().signature {
                c.rebuild(list);
            }
        });

        core
    }

    fn repaint(&self) {
        (self.repaint)();
    }

    fn rebuild(self: &Arc<Self>, infos: Vec<MonitorInfo>) {
        let _serial = self.rebuild_lock.lock().unwrap();
        let signature = monitors::signature(&infos);
        let panel = infos.iter().find(|i| i.kind == Kind::Internal).map(|i| i.rect);
        let slots: Vec<Arc<Slot>> = infos.into_iter().filter(|i| i.kind == Kind::External).map(Slot::new).collect();

        let old = std::mem::replace(&mut *self.desk.write().unwrap(), Desk { signature, panel, slots: slots.clone() });
        for s in &old.slots {
            s.quit();
        }
        for s in slots {
            // Aynı monitörün eski işçisi I2C hattını bırakmadan yenisi başlamasın.
            let before = old.slots.iter().find(|o| o.info.key == s.info.key).cloned();
            self.spawn_worker(s, before);
        }
        self.repaint();
    }

    fn spawn_worker(self: &Arc<Self>, slot: Arc<Slot>, before: Option<Arc<Slot>>) {
        let core = self.clone();
        let _ = thread::Builder::new().name(format!("lumen-{}", slot.info.key)).spawn(move || {
            if let Some(b) = before {
                let t0 = Instant::now();
                while !b.closed.load(Ordering::Acquire) && t0.elapsed() < Duration::from_secs(2) {
                    thread::sleep(Duration::from_millis(20));
                }
            }
            core.worker(&slot);
            slot.closed.store(true, Ordering::Release);
        });
    }

    fn worker(&self, slot: &Slot) {
        let is_windows = slot.info.kind == Kind::Internal;
        let mut backend = Backend::open(&slot.info);
        // İlk temas başarısızsa (monitör uyanıyor, hat meşgul) bir kez daha dene.
        if backend.as_mut().and_then(Backend::read).is_none() {
            drop(backend.take());
            thread::sleep(Duration::from_secs(1));
            backend = Backend::open(&slot.info);
        }
        self.probe(slot, &mut backend, true);

        let mut last_write: Option<Instant> = None;
        let mut recheck = false; // yalnız Windows
        let mut unproven: Option<Unproven> = None; // yalnız harici ekranlar
        let mut connects = 0;
        loop {
            // Windows parlaklığını yoklamak iki durumda gerekir: WMI olayları hiç gelmiyorsa ve
            // Lumen yazdıktan sonra bir kez (yankı süresinde gelen gerçek bir değişiklik kaçmasın).
            let poll = if is_windows {
                let needed = recheck || !self.events_working.load(Ordering::Relaxed);
                (slot.status() == Status::Ready && needed).then_some(Duration::from_millis(1500))
            } else if slot.status() == Status::Unsupported {
                (connects < MAX_CONNECT).then(|| backoff(connects + 1))
            } else {
                unproven.as_ref().map(Unproven::delay)
            };
            match slot.wait(poll) {
                Job::Quit => return,
                Job::Timeout if is_windows => {
                    recheck = false;
                    if let Some(v) = backend.as_mut().and_then(Backend::read)
                        && (v - slot.value().unwrap_or(-1.0)).abs() >= 1.0
                        && !slot.has_pending()
                    {
                        slot.set_observed(v);
                        self.follow(v);
                    }
                }
                Job::Timeout if slot.status() == Status::Unsupported => {
                    connects += 1;
                    drop(backend.take());
                    backend = Backend::open(&slot.info);
                    self.probe(slot, &mut backend, false);
                }
                Job::Timeout => {
                    if let (Some(mut u), Some(b)) = (unproven.take(), backend.as_mut()) {
                        match b.holds(u.target) {
                            Some(true) => slot.set_observed(u.target as f32),
                            Some(false) if u.refused == Unproven::MAX_REFUSED => {
                                // Ekran bu değeri almıyor (kendi kipi kilitliyor olabilir):
                                // istenen değil, gerçekte olan gösterilsin.
                                self.probe(slot, &mut backend, false);
                            }
                            answer => {
                                match answer {
                                    Some(_) => (u.refused, u.silent) = (u.refused + 1, 0),
                                    None => u.silent += 1,
                                }
                                b.write(u.target);
                                last_write = Some(Instant::now());
                                unproven = Some(u);
                            }
                        }
                        self.repaint();
                    }
                }
                Job::Work { target, refresh } => {
                    let mut failed = false;
                    if let (Some(t), Some(b)) = (target, backend.as_mut()) {
                        if let Some(since) = last_write.map(|t| t.elapsed()) {
                            thread::sleep(b.min_write_gap().saturating_sub(since));
                        }
                        // Bekleme sırasında daha yeni bir değer geldiyse onu yaz.
                        let t = slot.mail.lock().unwrap().target.take().unwrap_or(t);
                        let ok = b.write(t);
                        last_write = Some(Instant::now());
                        if is_windows {
                            failed = !ok;
                            recheck = ok;
                        } else {
                            unproven = Some(Unproven::new(t));
                        }
                    }
                    if refresh || failed {
                        if slot.status() == Status::Unsupported {
                            // DDC/CI sonradan açılmış olabilir: yeniden bağlan.
                            drop(backend.take());
                            backend = Backend::open(&slot.info);
                        }
                        // Yazılamadıysa bu ekranın gerçek değeri gösterilsin, ama diğerleri
                        // onun eski değerine çekilmesin.
                        self.probe(slot, &mut backend, !failed);
                    }
                    self.repaint();
                }
            }
        }
    }

    /// Ekranı okur, durumunu günceller; ilk kez hazır olan ekranı ortak değere getirir.
    /// `lead`: okunan Windows değeri farklıysa ortak değer olsun mu?
    fn probe(&self, slot: &Slot, backend: &mut Option<Backend>, lead: bool) {
        let is_windows = slot.info.kind == Kind::Internal;
        let before = slot.status();
        let first = before != Status::Ready;
        match backend.as_mut().and_then(Backend::read) {
            Some(v) => {
                slot.set_observed(v);
                if is_windows {
                    // Önce değer, sonra Ready: araya giren bir ekran varsayılanı almasın.
                    if first || (lead && (v - self.level()).abs() >= 1.0 && !slot.has_pending()) {
                        self.follow(v);
                    }
                    slot.set_status(Status::Ready);
                } else {
                    slot.set_status(Status::Ready);
                    // Windows hâlâ okunuyorsa onun ilk okuması zaten yayacak.
                    if first && self.windows.status() != Status::Probing {
                        slot.post(self.level());
                    }
                }
            }
            None if first => {
                slot.set_status(Status::Unsupported);
                slot.mail.lock().unwrap().target = None;
                if is_windows && before == Status::Probing {
                    // Windows parlaklığı yok (masaüstü bilgisayar): kayıtlı değer geçerli.
                    self.propagate(self.level());
                }
            }
            None => {}
        }
        self.repaint();
    }

    // ------------------------------------------------------------ Windows'tan gelen

    fn on_windows_event(&self, instance: &str, v: u8) {
        self.events_working.store(true, Ordering::Relaxed);
        let prefix = self.windows.info.instance_prefix.to_ascii_lowercase();
        if !instance.to_ascii_lowercase().starts_with(&prefix) {
            return;
        }
        // Sürgü sürüklenirken WMI, Lumen'in yazdığı ara değerleri gecikmeli bildirir. Bunları
        // yaymak ekranları bir an geriye sektirir; set_level zaten herkesi güncelledi.
        let echo = self.last_post.lock().unwrap().filter(|(t, _)| t.elapsed() < ECHO).map(|(_, v)| v);
        if echo.is_none_or(|sent| sent == v) {
            self.windows.set_observed(v as f32);
        }
        if echo.is_none() {
            self.follow(v as f32);
        }
    }

    /// Windows'taki değeri ortak değer yapar ve ekranlara yayar.
    fn follow(&self, v: f32) {
        let v = v.clamp(0.0, 100.0);
        *self.level.lock().unwrap() = v;
        self.propagate(v);
        self.repaint();
    }

    fn propagate(&self, v: f32) {
        for s in &self.desk.read().unwrap().slots {
            if s.status() == Status::Unsupported {
                s.request_refresh(); // artık yanıt veriyorsa ortak değeri kendisi alır
            } else {
                s.post(v);
            }
        }
    }

    // ------------------------------------------------------------ arayüz API

    pub fn level(&self) -> f32 {
        *self.level.lock().unwrap()
    }

    /// Ortak parlaklığı değiştirir: Windows ve bütün ekranlar birlikte.
    pub fn set_level(&self, v: f32) {
        let v = v.round().clamp(0.0, 100.0);
        *self.level.lock().unwrap() = v;
        self.dirty.store(true, Ordering::Relaxed);
        *self.last_post.lock().unwrap() = Some((Instant::now(), v as u8));
        self.windows.post(v);
        self.propagate(v);
    }

    pub fn nudge(&self, delta: f32) {
        self.set_level(self.level() + delta);
        self.repaint();
    }

    /// Yalnız `rect` konumundaki ekranı ayarlar (klon modunda aynı yerdeki hepsini).
    pub fn set_screen(&self, rect: [i32; 4], v: f32) {
        let (is_panel, slots) = {
            let d = self.desk.read().unwrap();
            (d.panel == Some(rect), d.slots.clone())
        };
        if is_panel {
            self.set_level(v); // dizüstü paneli = Windows parlaklığı
            return;
        }
        for s in slots.iter().filter(|s| s.info.rect == rect) {
            s.post(v);
        }
    }

    /// Masaüstündeki ekranlar; aynı görüntüyü paylaşanlar (klon) tek ekran sayılır.
    pub fn screens(&self) -> Vec<Screen> {
        let d = self.desk.read().unwrap();
        let mut out: Vec<Screen> = Vec::new();
        if let Some(rect) = d.panel {
            out.push(Screen { name: "Dizüstü".into(), rect, value: self.level(), status: self.windows.status() });
        }
        for s in &d.slots {
            if out.iter().all(|o| o.rect != s.info.rect) {
                out.push(Screen {
                    name: s.info.name.clone(),
                    rect: s.info.rect,
                    value: s.value().unwrap_or(0.0),
                    status: s.status(),
                });
            }
        }
        out
    }

    /// Bütün ekranları yeniden okur (monitörün kendi menüsünden yapılan değişiklikler için).
    pub fn refresh(&self) {
        self.windows.request_refresh();
        for s in &self.desk.read().unwrap().slots {
            s.request_refresh();
        }
    }

    pub fn save_if_dirty(&self) {
        if self.dirty.swap(false, Ordering::Relaxed) {
            Config { level: self.level() }.save();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kapali_ekran_giderek_seyrek_yoklanir() {
        let mut u = Unproven::new(50);
        assert_eq!(u.delay(), Duration::from_millis(600));
        let waits: Vec<u64> = (1..=7)
            .map(|n| {
                u.silent = n;
                u.delay().as_secs()
            })
            .collect();
        assert_eq!(waits, [2, 4, 8, 16, 30, 30, 30]);
    }

    /// Gerçek ekranlara yazar, geri okur, eski değere döner. Elle:
    /// `cargo test --release gercek_ekranlar -- --ignored --nocapture`
    #[test]
    #[ignore = "bağlı ekranların parlaklığını değiştirir"]
    fn gercek_ekranlar() {
        let core = Core::start(|| {});
        thread::sleep(Duration::from_secs(4));
        let first = core.level();
        for v in [first, 35.0, 60.0, first] {
            core.set_level(v);
            thread::sleep(Duration::from_millis(2500));
            for info in monitors::enumerate().iter().filter(|i| i.kind == Kind::External) {
                let real = Backend::open(info).and_then(|mut b| b.read());
                println!("%{v}  {}  ekranda: {real:?}", info.name);
                assert_eq!(real.map(f32::round), Some(v), "{}", info.name);
            }
        }
    }
}
