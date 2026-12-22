//! Windows 11 "Pencere öğeleri" panosundaki Lumen.
//!
//! Pano, paketteki `Lumen.exe --widget`'ı başlatır ve `IWidgetProvider` üzerinden konuşur.
//! Bu süreç ekranlara dokunmaz: durumu ve istekleri `link` ile çalışan Lumen'e sorar.

#[allow(clippy::all)]
mod bindings;
mod card;
mod draw;
pub mod setup;

use std::collections::HashMap;
use std::ffi::c_void;
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

use windows::Win32::Foundation::{CLASS_E_NOAGGREGATION, E_POINTER};
use windows::Win32::System::Com::{
    CLSCTX_LOCAL_SERVER, CoRegisterClassObject, CoRevokeClassObject, IClassFactory, IClassFactory_Impl,
    REGCLS_MULTIPLEUSE,
};
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};
use windows::core::{BOOL, GUID, HSTRING, IUnknown, Interface, Ref, Result, implement};

use crate::link::{self, Ask, State};
use bindings::Microsoft::Windows::Widgets::Providers::{
    IWidgetProvider, IWidgetProvider_Impl, WidgetActionInvokedArgs, WidgetContext, WidgetContextChangedArgs,
    WidgetManager, WidgetUpdateRequestOptions,
};
use bindings::Microsoft::Windows::Widgets::WidgetSize;
use card::Size;

/// `AppxManifest.xml`'deki sınıf kimliğiyle aynı olmalı (testle denetlenir).
const CLASS: GUID = GUID::from_u128(0x3b8f2f0e_6a0d_4c57_9d63_1f0c7c5e9a24);
/// Pano açıkken yenileme aralığı.
const REFRESH: Duration = Duration::from_secs(1);
/// Panoda hiç Lumen yokken bu kadar beklenir, sonra çıkılır (gerekince Windows yeniden başlatır).
const LINGER: Duration = Duration::from_secs(60);

struct Item {
    size: Size,
    /// Pano açık ve öğe görünüyor.
    active: bool,
    sent: Option<(Option<State>, Size)>,
}

static ITEMS: Mutex<Option<HashMap<String, Item>>> = Mutex::new(None);
static CHANGED: Condvar = Condvar::new();
/// Gönderimler sıraya girer: geride kalan bir tur yeni kartın üstüne eskisini yazmasın.
/// `ITEMS`ten önce alınır, tersi yapılmaz.
static SENDING: Mutex<()> = Mutex::new(());

/// Öğeyi (yoksa ekleyerek) günceller. `active: None` eski değeri korur.
fn remember(c: &WidgetContext, active: Option<bool>) -> Result<String> {
    let id = c.Id()?.to_string();
    let size = if c.Size()? == WidgetSize::Small { Size::Small } else { Size::Medium };
    let mut items = ITEMS.lock().unwrap();
    let item = items.get_or_insert_default().entry(id.clone()).or_insert(Item { size, active: false, sent: None });
    item.size = size;
    item.active = active.unwrap_or(item.active);
    CHANGED.notify_all();
    Ok(id)
}

/// `only` verilirse o öğenin kartını her durumda, verilmezse görünen öğelerin yalnız değişen
/// kartlarını gönderir.
fn send(what: &Ask, only: Option<&str>) {
    let _turn = SENDING.lock().unwrap();
    let state = link::ask(what); // kilitsiz: yanıt 1 sn sürebilir
    let mut due = Vec::new();
    for (id, item) in ITEMS.lock().unwrap().iter_mut().flatten() {
        // Pano istediyse aynı kart da gider: yeniden başlamış, elindekini yitirmiş olabilir.
        let now = (state.clone(), item.size);
        if only.map_or(item.active && item.sent.as_ref() != Some(&now), |o| o == id) {
            item.sent = Some(now);
            due.push((id.clone(), item.size));
        }
    }
    for (id, size) in due {
        if push(&id, &card::card(state.as_ref(), size)).is_err()
            && let Some(item) = ITEMS.lock().unwrap().as_mut().and_then(|i| i.get_mut(&id))
        {
            item.sent = None; // gitmedi: sonraki turda yeniden denensin
        }
    }
}

fn push(id: &str, card: &str) -> Result<()> {
    let u = WidgetUpdateRequestOptions::CreateInstance(&HSTRING::from(id))?;
    u.SetTemplate(&HSTRING::from(card))?;
    u.SetData(&HSTRING::from("{}"))?;
    WidgetManager::GetDefault()?.UpdateWidget(&u)
}

#[implement(IWidgetProvider)]
struct Provider;

impl IWidgetProvider_Impl for Provider_Impl {
    fn CreateWidget(&self, c: Ref<WidgetContext>) -> Result<()> {
        send(&Ask::State, Some(&remember(c.ok()?, None)?));
        Ok(())
    }

    fn DeleteWidget(&self, id: &HSTRING, _: &HSTRING) -> Result<()> {
        if let Some(items) = ITEMS.lock().unwrap().as_mut() {
            items.remove(&id.to_string());
        }
        CHANGED.notify_all();
        Ok(())
    }

    fn OnActionInvoked(&self, a: Ref<WidgetActionInvokedArgs>) -> Result<()> {
        let a = a.ok()?;
        let id = remember(&a.WidgetContext()?, None)?;
        let verb = a.Verb()?.to_string();
        if verb == card::OPEN {
            setup::open_lumen();
        }
        send(&card::level_of(&verb).map_or(Ask::State, Ask::SetLevel), Some(&id));
        Ok(())
    }

    fn OnWidgetContextChanged(&self, a: Ref<WidgetContextChangedArgs>) -> Result<()> {
        send(&Ask::State, Some(&remember(&a.ok()?.WidgetContext()?, None)?));
        Ok(())
    }

    fn Activate(&self, c: Ref<WidgetContext>) -> Result<()> {
        send(&Ask::State, Some(&remember(c.ok()?, Some(true))?));
        Ok(())
    }

    fn Deactivate(&self, id: &HSTRING) -> Result<()> {
        if let Some(item) = ITEMS.lock().unwrap().as_mut().and_then(|i| i.get_mut(&id.to_string())) {
            item.active = false;
        }
        Ok(())
    }
}

#[implement(IClassFactory)]
struct Factory;

impl IClassFactory_Impl for Factory_Impl {
    fn CreateInstance(&self, outer: Ref<IUnknown>, iid: *const GUID, object: *mut *mut c_void) -> Result<()> {
        if iid.is_null() || object.is_null() {
            return Err(E_POINTER.into());
        }
        if !outer.is_null() {
            return Err(CLASS_E_NOAGGREGATION.into());
        }
        let p: IWidgetProvider = Provider.into();
        unsafe { p.query(iid, object).ok() }
    }

    fn LockServer(&self, _: BOOL) -> Result<()> {
        Ok(())
    }
}

/// `--widget`: panonun başlattığı COM sunucusu.
pub fn run() -> Result<()> {
    let mut registration = Some(unsafe {
        RoInitialize(RO_INIT_MULTITHREADED)?;
        let f: IClassFactory = Factory.into();
        CoRegisterClassObject(&CLASS, &f, CLSCTX_LOCAL_SERVER, REGCLS_MULTIPLEUSE)?
    });
    // Önceki çalıştırmadan panoda kalan öğeler.
    if let Ok(infos) = WidgetManager::GetDefault().and_then(|m| m.GetWidgetInfos()) {
        for i in infos.iter().flatten() {
            let _ = i.WidgetContext().and_then(|c| remember(&c, None));
        }
    }

    let mut empty_since: Option<Instant> = None;
    loop {
        let items = ITEMS.lock().unwrap();
        let (any, active) =
            items.as_ref().map_or((false, false), |i| (!i.is_empty(), i.values().any(|i| i.active)));
        if any {
            empty_since = None;
        } else if empty_since.get_or_insert_with(Instant::now).elapsed() >= LINGER {
            // Önce kapıyı kapat, sonra bir kez daha bak: arada gelen öğe sahipsiz kalmasın.
            drop(items);
            match registration.take() {
                Some(r) => unsafe { CoRevokeClassObject(r)? },
                None => return Ok(()),
            }
            continue;
        }
        // Görünen öğe yokken uyunur; `CHANGED` uyandırır.
        let nap = if active { REFRESH } else if any { Duration::from_secs(3600) } else { LINGER };
        drop(CHANGED.wait_timeout(items, nap).unwrap());
        if active {
            send(&Ask::State, None);
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn sinif_kimligi_bildirimle_ayni() {
        let id = format!("{:?}", super::CLASS).to_lowercase();
        assert_eq!(include_str!("AppxManifest.xml").to_lowercase().matches(&id).count(), 2);
    }
}
