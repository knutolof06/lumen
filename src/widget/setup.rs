//! Widget'ı Windows'a tanıtma ve kaldırma.
//!
//! Windows widget'ı yalnız paket kimliği olan bir programdan kabul eder. Lumen kendini
//! `%LOCALAPPDATA%\Lumen\widget` klasörüne kopyalar ve orayı paket olarak kaydeder. Paket
//! imzasızdır; bu yüzden Windows'ta Geliştirici Modu açık olmalıdır (Lumen bu ayara dokunmaz).

use std::fs;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use windows::ApplicationModel::Package;
use windows::Foundation::Uri;
use windows::Management::Deployment::{DeploymentOptions, PackageManager};
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};
use windows::core::{HRESULT, HSTRING, Result};

use super::draw::png;
use crate::{sys, theme};

const NAME: &str = "Lumen.Widget";
const PUBLISHER: &str = "CN=Lumen";
/// Asıl Lumen.exe'nin yolunu tutan dosya: widget "Lumen'i aç" deyince buradan okur.
const LUMEN_PATH: &str = "lumen.txt";
pub const HOW_TO_PIN: &str = "Lumen widget'ı hazır.\n\nWin+W ile panoyu açın, + düğmesine basıp Lumen'i ekleyin.";
const ERROR_NEEDS_DEVELOPER_MODE: HRESULT = HRESULT(0x80073CFF_u32 as i32);

/// Kurma, kaldırma ve yenileme aynı dosyalara dokunur: aynı anda yalnız biri çalışır.
static JOB: Mutex<()> = Mutex::new(());

fn dir() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("Lumen").join("widget"))
}

fn packages(manager: &PackageManager) -> Result<Vec<Package>> {
    // Boş kullanıcı kimliği: geçerli kullanıcı.
    let found =
        manager.FindPackagesByUserSecurityIdNamePublisher(&HSTRING::new(), &NAME.into(), &PUBLISHER.into())?;
    Ok(found.into_iter().collect())
}

fn manager() -> Result<PackageManager> {
    unsafe {
        let _ = RoInitialize(RO_INIT_MULTITHREADED); // iş parçacığı zaten hazırsa sorun değil
    }
    PackageManager::new()
}

pub fn installed() -> bool {
    manager().and_then(|m| packages(&m)).is_ok_and(|p| !p.is_empty())
}

pub fn install() -> std::result::Result<(), String> {
    let dir = dir().ok_or("LOCALAPPDATA bulunamadı")?;
    if std::env::current_exe().is_ok_and(|e| e.starts_with(&dir)) {
        return Err("Bu, widget'ın kendi kopyası; asıl Lumen.exe'yi çalıştırın.".into());
    }
    write_files(&dir).map_err(|e| format!("Widget dosyaları yazılamadı: {e}"))?;
    let register = || -> Result<()> {
        let m = manager()?;
        let uri = Uri::CreateUri(&HSTRING::from(dir.join("AppxManifest.xml").as_path()))?;
        let options = DeploymentOptions(DeploymentOptions::DevelopmentMode.0 | DeploymentOptions::ForceApplicationShutdown.0);
        m.RegisterPackageAsync(&uri, None, options)?.join()?.ExtendedErrorCode()?.ok()?;
        // Windows aynı sürümün başka klasördeki kaydını hata vermeden yok sayar: o zaman
        // eskisini kaldırıp yeniden kaydet.
        let here = |p: &Package| p.InstalledPath().is_ok_and(|p| Path::new(&p.to_string()) == dir);
        if packages(&m)?.iter().any(here) {
            return Ok(());
        }
        unregister(&m)?;
        m.RegisterPackageAsync(&uri, None, options)?.join()?.ExtendedErrorCode()?.ok()
    };
    register().map_err(|e| {
        if e.code() == ERROR_NEEDS_DEVELOPER_MODE {
            "Windows, imzasız widget'ları yalnız Geliştirici Modu açıkken kabul eder.\n\n\
             Ayarlar > Sistem > Geliştiriciler için bölümünden açıp yeniden deneyebilirsiniz."
                .into()
        } else {
            format!("Windows widget'ı kaydetmedi: {}", e.message())
        }
    })
}

fn unregister(m: &PackageManager) -> Result<()> {
    for p in packages(m)? {
        m.RemovePackageAsync(&p.Id()?.FullName()?)?.join()?.ExtendedErrorCode()?.ok()?;
    }
    Ok(())
}

pub fn remove() -> std::result::Result<(), String> {
    manager().and_then(|m| unregister(&m)).map_err(|e| format!("Widget kaldırılamadı: {}", e.message()))?;
    if let Some(d) = dir() {
        let _ = fs::remove_dir_all(d);
    }
    Ok(())
}

/// Tepsi menüsünden: ekler ya da (onay alarak) kaldırır, sonucu söyler.
pub fn toggle() {
    let Ok(_job) = JOB.try_lock() else { return };
    let (text, ok) = if installed() {
        if !sys::confirm("Lumen widget'ı kaldırılsın mı?") {
            return;
        }
        match remove() {
            Ok(()) => ("Lumen widget'ı kaldırıldı.".into(), true),
            Err(e) => (e, false),
        }
    } else {
        match install() {
            Ok(()) => (HOW_TO_PIN.into(), true),
            Err(e) => (e, false),
        }
    };
    sys::message(&text, ok);
}

/// Lumen güncellendiyse ya da taşındıysa kayıtlı widget'ı da yeniler; panodaki yeri korunur.
pub fn keep_current() {
    let _job = JOB.lock();
    let Some(p) = manager().and_then(|m| packages(&m)).ok().and_then(|p| p.into_iter().next()) else { return };
    let version = p.Id().and_then(|i| i.Version()).map(|v| format!("{}.{}.{}", v.Major, v.Minor, v.Build));
    let path = dir().and_then(|d| fs::read_to_string(d.join(LUMEN_PATH)).ok());
    let here = std::env::current_exe().ok().map(|e| e.display().to_string());
    if version.as_deref() != Ok(env!("CARGO_PKG_VERSION")) || path != here {
        let _ = install();
    }
}

/// Widget sürecinden: asıl Lumen'i başlatır. Gezgin açar, çünkü doğrudan başlatılan süreç
/// paketin kimliğini devralırdı.
pub fn open_lumen() {
    let path = std::env::current_exe().ok().and_then(|e| fs::read_to_string(e.with_file_name(LUMEN_PATH)).ok());
    if let Some(p) = path.map(PathBuf::from).filter(|p| p.is_file()) {
        let windows = std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into());
        let _ = std::process::Command::new(Path::new(&windows).join("explorer.exe")).raw_arg(format!("\"{}\"", p.display())).spawn();
    }
}

fn write_files(dir: &Path) -> std::io::Result<()> {
    let images = dir.join("Images");
    fs::create_dir_all(&images)?;
    fs::create_dir_all(dir.join("Public"))?;
    let here = std::env::current_exe()?;
    // Önce tam kopya, sonra yer değiştirme: kopyalama yarıda kalırsa eskisi yerinde durur.
    // Çalışan exe'nin üstüne yazılamaz ama adı değiştirilebilir.
    let [exe, new, old] = ["Lumen.exe", "yeni.exe", "eski.exe"].map(|n| dir.join(n));
    fs::copy(&here, &new)?;
    let _ = fs::remove_file(&old);
    let _ = fs::rename(&exe, &old);
    fs::rename(&new, &exe)?;
    let _ = fs::remove_file(&old);

    fs::write(dir.join(LUMEN_PATH), here.display().to_string())?;
    let version = format!("Version=\"{}.0\"", env!("CARGO_PKG_VERSION"));
    fs::write(dir.join("AppxManifest.xml"), include_str!("AppxManifest.xml").replace("Version=\"0.0.0.0\"", &version))?;
    fs::write(images.join("preview.png"), include_bytes!("preview.png"))?;
    for size in [44, 50, 150] {
        let icon = theme::sun_rgba(size, 100.0, [0xFF, 0xB8, 0x5C]);
        fs::write(images.join(format!("icon-{size}.png")), png(size, size, png::ColorType::Rgba, &icon))?;
    }
    Ok(())
}
