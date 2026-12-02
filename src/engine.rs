//! Lumen çekirdeği.
//!
//! * Her ekranın kendi işçi iş parçacığı vardır. Arayüz değer "postalar", işçi en son
//!   değeri uygular: sürgü saniyede 60 kez oynasa bile DDC/CI hattına yalnızca
//!   yetişebildiği kadar komut gider (son değer kazanır).
//! * WMI izleyicisi Hızlı Ayarlar / Fn tuşu değişikliklerini yakalar ve "bağlı"
//!   harici monitörlere, her birinin kendi aralığına eşleyerek yayar.
//! * Topoloji izleyicisi monitör takılıp çıkarıldığında listeyi yeniden kurar.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::thread;
use std::time::{Duration, Instant};

use crate::config::{Config, KeyAction, KeyBinding, MonitorCfg};
use crate::ddc::PhysicalMonitor;
use crate::monitors::{self, Kind, MonitorInfo};
use crate::wmi_brightness::{self, InternalPanel};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Probing,
    Ready,
    Unsupported,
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

pub struct Slot {
    pub info: MonitorInfo,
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
    fn new(info: MonitorInfo) -> Self {
        Self {
            info,
            view: Mutex::new(View { value: None, status: Status::Probing }),
            mail: Mutex::new(Mail::default()),
            cv: Condvar::new(),
            closed: AtomicBool::new(false),
        }
    }

    pub fn value(&self) -> Option<f32> {
        self.view.lock().unwrap().value
    }

    pub fn status(&self) -> Status {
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
        // mail → view sırasıyla iç içe: arada gelen bir post() iyimser değeri ezilmesin.
        // post() bu iki kilidi hiç iç içe almadığı için sıra ters dönmez.
        let mail = self.mail.lock().unwrap();
        if mail.target.is_none() {
            self.view.lock().unwrap().value = Some(v);
        }
        drop(mail);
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
        let mut m = self.mail.lock().unwrap();
        let ready = |m: &Mail| m.quit || m.refresh || m.target.is_some();
        match timeout {
            Some(t) => {
                let (g, res) = self.cv.wait_timeout_while(m, t, |m| !ready(m)).unwrap();
                m = g;
                if res.timed_out() && !ready(&m) {
                    return Job::Timeout;
                }
            }
            None => m = self.cv.wait_while(m, |m| !ready(m)).unwrap(),
        }
        if m.quit {
            return Job::Quit;
        }
        let job = Job::Work { target: m.target.take(), refresh: m.refresh };
        m.refresh = false;
        job
    }
}

/// Bir ekranı okuyup yazabilen arka uç (işçi iş parçacığının içinde yaratılır).
trait Backend {
    fn read(&mut self) -> Option<f32>;
    fn write(&mut self, v: u8) -> bool;
    fn min_write_gap(&self) -> Duration;
}

struct DdcBackend {
    mon: PhysicalMonitor,
    max: u32,
}

impl Backend for DdcBackend {
    fn read(&mut self) -> Option<f32> {
        let (cur, max) = self.mon.read()?;
        self.max = max;
        Some(cur as f32 * 100.0 / max as f32)
    }
    fn write(&mut self, v: u8) -> bool {
        let raw = (v as u32 * self.max + 50) / 100;
        self.mon.write(raw)
    }
    fn min_write_gap(&self) -> Duration {
        Duration::from_millis(45)
    }
}

struct WmiBackend(InternalPanel);

impl Backend for WmiBackend {
    fn read(&mut self) -> Option<f32> {
        self.0.read().map(f32::from)
    }
    fn write(&mut self, v: u8) -> bool {
        self.0.write(v)
    }
    fn min_write_gap(&self) -> Duration {
        Duration::ZERO
    }
}

pub struct Core {
    /// Windows parlaklığı (Hızlı Ayarlar sürgüsü). Dahili panel kapak kapalıyken bile
    /// WMI'de yaşar; bu yüzden ekran topolojisinden bağımsız, tek ve kalıcı bir yuvadır.
    internal_slot: Arc<Slot>,
    /// Harici monitörler (topoloji değiştikçe yeniden kurulur).
    slots: RwLock<Vec<Arc<Slot>>>,
    config: Mutex<Config>,
    config_dirty: AtomicBool,
    master: Mutex<f32>,
    last_system_event: Mutex<Option<Instant>>,
    last_internal_post: Mutex<Option<Instant>>,
    last_internal_target: Mutex<Option<u8>>,
    events_working: AtomicBool,
    generation: AtomicU64,
    /// Topoloji iş parçacığı ile "yeniden tara" düğmesi aynı anda kurmasın.
    rebuild_lock: Mutex<()>,
    fade_token: AtomicU64,
    /// "Jeton kontrolü + set_master" ile cancel_fade'i tek kritik bölgede tutar.
    fade_lock: Mutex<()>,
    repaint: Box<dyn Fn() + Send + Sync>,
}

impl Core {
    pub fn start(config: Config, repaint: impl Fn() + Send + Sync + 'static) -> Arc<Self> {
        let master = config.virtual_master;
        let all = monitors::enumerate();
        let prefix = all
            .iter()
            .find(|m| m.kind == Kind::Internal)
            .map(|m| m.instance_prefix.clone())
            .unwrap_or_default();
        let internal_slot = Arc::new(Slot::new(MonitorInfo {
            key: "internal".into(),
            name: "Windows parlaklığı".into(),
            kind: Kind::Internal,
            hmonitor: 0,
            phys_index: 0,
            instance_prefix: prefix,
            left: 0,
        }));
        let core = Arc::new(Self {
            internal_slot,
            slots: RwLock::new(Vec::new()),
            config: Mutex::new(config),
            config_dirty: AtomicBool::new(false),
            master: Mutex::new(master),
            last_system_event: Mutex::new(None),
            last_internal_post: Mutex::new(None),
            last_internal_target: Mutex::new(None),
            events_working: AtomicBool::new(false),
            generation: AtomicU64::new(0),
            rebuild_lock: Mutex::new(()),
            fade_token: AtomicU64::new(0),
            fade_lock: Mutex::new(()),
            repaint: Box::new(repaint),
        });

        core.spawn_worker(core.internal_slot.clone(), None);
        core.rebuild(all);

        // Hızlı Ayarlar / Fn tuşu izleyicisi. Olay sınıfı olmayan cihazlarda (masaüstü)
        // hemen hata verir; WMI'yi boş yere dövmemek için bekleme süresi katlanarak uzar.
        let c = core.clone();
        thread::Builder::new()
            .name("lumen-wmi-watch".into())
            .spawn(move || {
                let mut backoff = Duration::from_secs(3);
                loop {
                    let started = Instant::now();
                    let _ = wmi_brightness::watch(|ev| c.on_system_brightness(&ev.InstanceName, ev.Brightness));
                    if started.elapsed() > Duration::from_secs(60) {
                        backoff = Duration::from_secs(3); // uzun süre çalıştı: geçici kopma
                    }
                    thread::sleep(backoff);
                    backoff = (backoff * 2).min(Duration::from_secs(300));
                }
            })
            .ok();

        // Monitör tak/çıkar izleyicisi
        let c = core.clone();
        thread::Builder::new()
            .name("lumen-topology".into())
            .spawn(move || loop {
                thread::sleep(Duration::from_secs(2));
                let list: Vec<MonitorInfo> =
                    monitors::enumerate().into_iter().filter(|m| m.kind == Kind::External).collect();
                let now = monitors::signature(&list);
                let cur = {
                    let slots = c.slots.read().unwrap();
                    let infos: Vec<MonitorInfo> = slots.iter().map(|s| s.info.clone()).collect();
                    monitors::signature(&infos)
                };
                if now != cur {
                    c.rebuild(list);
                }
            })
            .ok();

        core
    }

    fn repaint(&self) {
        (self.repaint)();
    }

    fn rebuild(self: &Arc<Self>, infos: Vec<MonitorInfo>) {
        let _serial = self.rebuild_lock.lock().unwrap();
        let fresh: Vec<Arc<Slot>> = infos
            .into_iter()
            .filter(|i| i.kind == Kind::External)
            .map(|i| Arc::new(Slot::new(i)))
            .collect();
        {
            let mut cfg = self.config.lock().unwrap();
            for s in fresh.iter().filter(|s| s.info.kind == Kind::External) {
                cfg.monitor_mut(&s.info.key);
            }
        }
        self.config_dirty.store(true, Ordering::Relaxed);

        let old = std::mem::replace(&mut *self.slots.write().unwrap(), fresh.clone());
        for s in &old {
            s.quit();
        }
        for s in fresh {
            // Aynı monitörün eski işçisi I2C hattını bırakmadan yenisi başlamasın.
            let pred = old.iter().find(|o| o.info.key == s.info.key).cloned();
            self.spawn_worker(s, pred);
        }

        // Yeni takılan bağlı monitörler hemen ana parlaklığa gelsin.
        match self.internal_slot.status() {
            Status::Ready => self.propagate(self.master()),
            Status::Unsupported => {
                let m = self.config.lock().unwrap().virtual_master;
                *self.master.lock().unwrap() = m;
                self.propagate(m);
            }
            Status::Probing => {} // ilk okuma bitince on_internal_observed yayar
        }
        self.generation.fetch_add(1, Ordering::Relaxed);
        self.repaint();
    }

    fn spawn_worker(self: &Arc<Self>, slot: Arc<Slot>, predecessor: Option<Arc<Slot>>) {
        let core = self.clone();
        let name = format!("lumen-{}", slot.info.key);
        let _ = thread::Builder::new().name(name).spawn(move || {
            if let Some(p) = predecessor {
                let t0 = Instant::now();
                while !p.closed.load(Ordering::Acquire) && t0.elapsed() < Duration::from_secs(2) {
                    thread::sleep(Duration::from_millis(20));
                }
            }
            let open = || -> Option<Box<dyn Backend>> {
                match slot.info.kind {
                    Kind::Internal => InternalPanel::open(&slot.info.instance_prefix)
                        .map(|p| Box::new(WmiBackend(p)) as Box<dyn Backend>),
                    Kind::External => PhysicalMonitor::open(slot.info.hmonitor, slot.info.phys_index)
                        .map(|mon| Box::new(DdcBackend { mon, max: 100 }) as Box<dyn Backend>),
                }
            };
            let mut backend = open();
            // İlk temas başarısızsa (monitör uyanıyor, hat meşgul) bir kez daha dene.
            if backend.as_mut().and_then(|b| b.read()).is_none() {
                drop(backend.take());
                thread::sleep(Duration::from_secs(1));
                backend = open();
            }
            core.worker_loop(slot.clone(), backend);
            slot.closed.store(true, Ordering::Release);
        });
    }

    fn worker_loop(&self, slot: Arc<Slot>, mut backend: Option<Box<dyn Backend>>) {
        let internal = slot.info.kind == Kind::Internal;
        let mut ready = false;

        let probe = |backend: &mut Option<Box<dyn Backend>>, ready: &mut bool| {
            let v = backend.as_mut().and_then(|b| b.read());
            match v {
                Some(v) => {
                    let first = !*ready;
                    *ready = true;
                    slot.set_observed(v);
                    if internal {
                        // Önce master, sonra Ready: araya giren bir rebuild varsayılan
                        // (sanal) değeri monitörlere yaymasın.
                        self.on_internal_observed(v, first);
                        slot.set_status(Status::Ready);
                    } else {
                        slot.set_status(Status::Ready);
                        // Yeni (veya Desteklenmiyor'dan dönen) bağlı monitörü ana değere getir.
                        // Dahili panel hâlâ okunuyorsa onun ilk okuması zaten yayacak.
                        if first && self.internal_slot.status() != Status::Probing {
                            let c = self.monitor_cfg(&slot.info.key);
                            if c.linked {
                                slot.post(c.map(self.master()));
                            }
                        }
                    }
                }
                None if !*ready => {
                    slot.set_status(Status::Unsupported);
                    slot.mail.lock().unwrap().target = None;
                    if internal {
                        // Dahili panel kontrol edilemiyorsa sanal ana sürgüye dön.
                        let m = self.config.lock().unwrap().virtual_master;
                        *self.master.lock().unwrap() = m;
                        self.propagate(m);
                    }
                }
                None => {}
            }
            self.repaint();
        };

        probe(&mut backend, &mut ready);
        let mut last_write = Instant::now() - Duration::from_secs(1);

        loop {
            // WMI olayları gelmiyorsa dahili paneli yoklayarak yine de senkron kal.
            let poll = (internal && ready && !self.events_working.load(Ordering::Relaxed))
                .then(|| Duration::from_millis(1500));
            match slot.wait(poll) {
                Job::Quit => break,
                Job::Timeout => {
                    if let Some(v) = backend.as_mut().and_then(|b| b.read()) {
                        let known = slot.value().unwrap_or(-1.0);
                        if (v - known).abs() >= 1.0 && !slot.has_pending() {
                            slot.set_observed(v);
                            self.on_system_value(v as u8, true);
                        }
                    }
                }
                Job::Work { target, refresh } => {
                    if let (Some(t), true, Some(b)) = (target, ready, backend.as_mut()) {
                        let gap = b.min_write_gap();
                        let since = last_write.elapsed();
                        if since < gap {
                            thread::sleep(gap - since);
                        }
                        // Bekleme sırasında daha yeni bir değer geldiyse onu yaz.
                        let t = slot.mail.lock().unwrap().target.take().unwrap_or(t);
                        if !b.write(t) {
                            // Yazılamadı: arayüz iyimser değerde kalmasın, gerçeğini oku.
                            slot.mail.lock().unwrap().refresh = true;
                        }
                        last_write = Instant::now();
                    }
                    if refresh {
                        probe(&mut backend, &mut ready);
                    }
                    self.repaint();
                }
            }
        }
    }

    // ---------------------------------------------------------------- olaylar

    fn on_internal_observed(&self, v: f32, first: bool) {
        if first {
            // Açılışta: bağlı monitörleri hemen Hızlı Ayarlar değerine getir.
            *self.master.lock().unwrap() = v;
            self.propagate(v);
        } else if (v - self.master()).abs() >= 1.0 {
            self.on_system_value(v as u8, true);
        }
    }

    fn on_system_brightness(&self, instance: &str, v: u8) {
        self.events_working.store(true, Ordering::Relaxed);
        let int = &self.internal_slot;
        let prefix = int.info.instance_prefix.to_ascii_lowercase();
        if !prefix.is_empty() && !instance.to_ascii_lowercase().starts_with(&prefix) {
            return;
        }
        // Lumen'in kendi yazdığı değerlerin yankısı: sürgü sürüklenirken WMI ara değerleri
        // gecikmeli bildirir. Bunları yaymak monitörleri bir an geriye sektirir; master ve
        // monitörler zaten set_master'da güncellendi, burada yalnız son hedefi kabul et.
        let echo_window = self
            .last_internal_post
            .lock()
            .unwrap()
            .is_some_and(|t| t.elapsed() < Duration::from_millis(900));
        if echo_window {
            if *self.last_internal_target.lock().unwrap() == Some(v) {
                int.set_observed(v as f32);
            }
            return;
        }
        int.set_observed(v as f32);
        self.on_system_value(v, false);
    }

    fn on_system_value(&self, v: u8, _polled: bool) {
        let v = v.min(100) as f32;
        *self.last_system_event.lock().unwrap() = Some(Instant::now());
        *self.master.lock().unwrap() = v;
        self.propagate(v);
        self.repaint();
    }

    fn propagate(&self, master: f32) {
        let cfg = self.config.lock().unwrap();
        for s in self.slots.read().unwrap().iter() {
            if s.info.kind == Kind::External {
                let c = cfg.monitor(&s.info.key);
                if c.linked {
                    s.post(c.map(master));
                }
            }
        }
    }

    // ---------------------------------------------------------------- arayüz API

    /// Hızlı Ayarlar'ın yönettiği Windows parlaklığı (WMI erişilebilirse).
    pub fn internal(&self) -> Option<Arc<Slot>> {
        (self.internal_slot.status() != Status::Unsupported).then(|| self.internal_slot.clone())
    }

    pub fn externals(&self) -> Vec<Arc<Slot>> {
        self.slots.read().unwrap().clone()
    }

    pub fn master(&self) -> f32 {
        *self.master.lock().unwrap()
    }

    pub fn last_system_event(&self) -> Option<Instant> {
        *self.last_system_event.lock().unwrap()
    }

    /// Ana parlaklığı (Hızlı Ayarlar değerini) değiştirir; bağlı monitörler takip eder.
    pub fn set_master(&self, v: f32) {
        let v = v.clamp(0.0, 100.0);
        *self.master.lock().unwrap() = v;
        if let Some(int) = self.internal() {
            *self.last_internal_post.lock().unwrap() = Some(Instant::now());
            *self.last_internal_target.lock().unwrap() = Some(v.round() as u8);
            int.post(v);
        } else {
            self.config.lock().unwrap().virtual_master = v;
            self.config_dirty.store(true, Ordering::Relaxed);
        }
        self.propagate(v);
    }

    /// Tek bir harici monitörü elle ayarlar.
    pub fn set_monitor(&self, key: &str, v: f32) {
        if let Some(s) = self.slots.read().unwrap().iter().find(|s| s.info.key == key) {
            s.post(v);
        }
    }

    pub fn monitor_cfg(&self, key: &str) -> MonitorCfg {
        self.config.lock().unwrap().monitor(key)
    }

    pub fn set_linked(&self, key: &str, linked: bool) {
        let cfg = {
            let mut c = self.config.lock().unwrap();
            c.monitor_mut(key).linked = linked;
            c.monitor(key)
        };
        self.config_dirty.store(true, Ordering::Relaxed);
        if linked {
            self.set_monitor(key, cfg.map(self.master()));
        }
    }

    pub fn set_range(&self, key: &str, lo: f32, hi: f32) {
        let cfg = {
            let mut c = self.config.lock().unwrap();
            let m = c.monitor_mut(key);
            m.lo = lo.clamp(0.0, 100.0);
            m.hi = hi.clamp(0.0, 100.0);
            m.clone()
        };
        self.config_dirty.store(true, Ordering::Relaxed);
        if cfg.linked {
            self.set_monitor(key, cfg.map(self.master()));
        }
    }

    /// Sahne: ana parlaklığı yumuşakça hedefe kaydırır; serbest monitörleri de hedefe getirir.
    pub fn fade_to(self: &Arc<Self>, target: f32) {
        let token = self.fade_token.fetch_add(1, Ordering::SeqCst) + 1;
        let core = self.clone();
        thread::spawn(move || {
            let from = core.master();
            const STEPS: u32 = 18;
            for i in 1..=STEPS {
                {
                    // Kontrol + yazma tek parça: kullanıcı araya girerse eski adım onun
                    // değerinin üstüne düşmez.
                    let _g = core.fade_lock.lock().unwrap();
                    if core.fade_token.load(Ordering::SeqCst) != token {
                        return;
                    }
                    let t = i as f32 / STEPS as f32;
                    let e = 1.0 - (1.0 - t).powi(3);
                    core.set_master(from + (target - from) * e);
                }
                core.repaint();
                thread::sleep(Duration::from_millis(16));
            }
            let _g = core.fade_lock.lock().unwrap();
            if core.fade_token.load(Ordering::SeqCst) != token {
                return;
            }
            let cfg = core.config.lock().unwrap().clone();
            for s in core.externals() {
                if !cfg.monitor(&s.info.key).linked {
                    s.post(target);
                }
            }
            core.repaint();
        });
    }

    /// Parlaklık tuşu: ana parlaklığı bir adım oynatır.
    pub fn nudge(&self, action: KeyAction) {
        let step = self.config.lock().unwrap().key_step.clamp(1.0, 50.0);
        let delta = if action == KeyAction::Up { step } else { -step };
        self.cancel_fade();
        self.set_master((self.master() + delta).clamp(0.0, 100.0).round());
        self.repaint();
    }

    pub fn binding(&self, a: KeyAction) -> Option<KeyBinding> {
        self.config.lock().unwrap().binding(a).cloned()
    }

    pub fn set_binding(&self, a: KeyAction, b: Option<KeyBinding>) {
        *self.config.lock().unwrap().binding_mut(a) = b;
        self.config_dirty.store(true, Ordering::Relaxed);
    }

    pub fn key_step(&self) -> f32 {
        self.config.lock().unwrap().key_step
    }

    pub fn osd_enabled(&self) -> bool {
        self.config.lock().unwrap().osd
    }

    pub fn cancel_fade(&self) {
        let _g = self.fade_lock.lock().unwrap();
        self.fade_token.fetch_add(1, Ordering::SeqCst);
    }

    /// Tüm ekranları yeniden okur (monitörün kendi menüsünden yapılan değişiklikler için).
    pub fn refresh(&self) {
        self.internal_slot.request_refresh();
        for s in self.slots.read().unwrap().iter() {
            s.request_refresh();
        }
    }

    pub fn rescan(self: &Arc<Self>) {
        self.rebuild(monitors::enumerate());
    }

    pub fn pinned(&self) -> bool {
        self.config.lock().unwrap().pinned
    }

    pub fn set_pinned(&self, p: bool) {
        self.config.lock().unwrap().pinned = p;
        self.config_dirty.store(true, Ordering::Relaxed);
    }

    pub fn save_if_dirty(&self) {
        if self.config_dirty.swap(false, Ordering::Relaxed) {
            self.config.lock().unwrap().save();
        }
    }
}
