# Lumen

**[⬇ Lumen.exe'yi indir](https://github.com/knutolof06/lumen/releases/latest)** · Windows 10/11 · kurulum gerektirmez

Bütün ekranlarınızın parlaklığını **tek hareketle** ayarlayan küçük bir tepsi uygulaması. Rust ile yazıldı.

![Lumen paneli: üstte ortak sürgü, altta masadaki ekranlar](gorsel/panel.png)

## Kullanım

- **Fn + ses tekerleği** (ASUS klavyeler) ya da klavyenin parlaklık tuşları: bütün ekranlar %10 adımlarla değişir, ekranda kısa bir gösterge belirir. Düz tekerlek sesi ayarlamaya devam eder.
- **Hızlı Ayarlar (Win+A):** Lumen paneli, Hızlı Ayarlar'ın hemen soluna yerleşir. Sürgüsü, dizüstü ekranı kapalıyken Windows'un kilitlediği gri parlaklık sürgüsüyle aynı hizadadır.
- **Tepsi ikonuna sol tık:** aynı paneli açar. Esc ya da başka yere tıklamak kapatır.
- **Windows 11 widget'ı (Win+W):** masadaki ekranlar ve on basamaklı bir ışık çubuğu. Bir basamağa tıklamak bütün ekranları o parlaklığa getirir (Windows widget'larda sürüklemeye izin vermez).
- **Tepsi ikonuna sağ tık:** Windows ile başlat, widget'ı ekle / kaldır ve Çıkış.

Panelde ekranlar masanızdaki gerçek dizilişleriyle durur ve gerçek parlaklıkları kadar ışık yayar:

- **Üstteki sürgü** (ya da panelin boş yerinde tekerlek) hepsini birlikte ayarlar. Altındaki noktalar %25, %50 ve %75 duraklarıdır.
- **Bir ekranı yukarı/aşağı sürüklemek** (ya da üzerinde tekerlek) yalnız onu ayarlar. Ortak parlaklık yeniden değişince hepsi yine eşitlenir.

Ayarlanacak başka bir şey yoktur.

### Widget'ı eklemek

<img src="gorsel/widget.png" width="294" alt="Lumen widget'ı: masadaki ekranlar ve on basamaklı ışık çubuğu">

1. Tepsi ikonuna sağ tıklayıp **Windows widget'ı ekle / kaldır** deyin.
2. **Win+W** ile panoyu açın, **+** düğmesine basıp **Lumen**'i ekleyin.

Windows, widget'ı yalnız paketlenmiş bir programdan kabul eder. Lumen'in paketi imzasız olduğu için **Geliştirici Modu** açık olmalıdır (Ayarlar > Sistem > Geliştiriciler için). Lumen bu ayara kendisi dokunmaz. Widget'ın dosyaları `%LOCALAPPDATA%\Lumen\widget` klasöründedir; Lumen güncellenince widget da kendiliğinden yenilenir.

### Komut satırı

```powershell
.\Lumen.exe          # paneli açarak başlar
.\Lumen.exe --tray   # yalnızca tepside başlar
.\Lumen.exe --probe  # ekranları ve DDC/CI / WMI desteğini konsola yazar
.\Lumen.exe --widget-ekle     # widget'ı kurar
.\Lumen.exe --widget-kaldir   # widget'ı kaldırır
```

### Gizlilik

Lumen klavyeyi dinlemez; yalnız medya/parlaklık tuşlarının sinyalini ve ASUS klavyenin Fn bildirimini alır. Fn basılıyken sesin de değişmesini önlemek için kısa süreli bir klavye kancası kurulur: Fn bırakılınca kalkar, yalnız iki ses tuşunda işlem yapar, hiçbir şey saklamaz.

## Nasıl çalışır

| Ekran | Yol |
|---|---|
| Windows parlaklığı (Hızlı Ayarlar) | WMI `root\WMI`: `WmiMonitorBrightness`, `WmiSetBrightness`, `WmiMonitorBrightnessEvent` |
| Harici monitörler | DDC/CI, MCCS VCP `0x10` (`dxva2.dll`) |
| Ekran keşfi | `QueryDisplayConfig` ile `EnumDisplayMonitors` |

Her monitörün kendi işçi iş parçacığı vardır. Arayüz bir değer gönderdiğinde işçi her zaman **en son değeri** uygular. Böylece sürgü hızla oynatılsa bile yavaş DDC/CI hattında kuyruk birikmez.

## Derleme

```powershell
cargo build --release
```

Gereksinim: Rust (stable), Windows 10/11. `x86_64-pc-windows-gnu` hedefiyle derlenip test edildi.

**GNU (MinGW) araç zinciri kullanıyorsanız:** Proje klasörünün yolunda Türkçe karakter (ör. `ı`, `ş`) varsa MinGW `ld.exe` nesne dosyalarını bulamaz. Böyle bir durumda derleme çıktısını ASCII bir klasöre yönlendirin. Örneğin `.cargo/config.toml` dosyasına şunu yazın:

```toml
[build]
target-dir = "C:/lumen-build"
```

## Sorun giderme

- **Widget "Lumen kapalı" diyor:** Widget ekranlara kendisi dokunmaz, çalışan Lumen'e sorar. Üzerindeki düğmeyle Lumen'i açın.
- **Ekranda "DDC/CI kapalı" yazıyor:** Monitörün kendi menüsünden (OSD) DDC/CI seçeneğini açın, sonra paneli kapatıp yeniden açın. Bazı monitörler HDR modunda, bazı dock ve KVM cihazları da her zaman DDC/CI'ı engeller.
- **Klon (yansıtma) modu:** Aynı görüntüyü paylaşan monitörler panelde tek ekran görünür ve birlikte ayarlanır.
- **Yönetici olarak çalışan bir pencere öndeyken** Windows, Lumen'in kancasını çağırmayabilir; Fn + tekerlek o sırada sesi de değiştirebilir.
