# Lumen

**[⬇ Lumen.exe'yi indir](https://github.com/knutolof06/lumen/releases/latest)** · Windows 10/11 · kurulum gerektirmez

Windows'un Hızlı Ayarlar parlaklık sürgüsünü **bütün ekranlarınıza** yayan, Rust ile yazılmış parlaklık kontrolcüsü.

Windows 11'deki parlaklık sürgüsü normalde yalnızca dizüstünün kendi panelini yönetir. Lumen bu sürgüyü (ve klavyedeki Fn parlaklık tuşlarını) dinler, değeri DDC/CI üzerinden harici monitörlere aktarır. Böylece Hızlı Ayarlar'daki tek sürgü bütün ekranları birlikte ayarlar. Dizüstünün kapağı kapalıyken de çalışır.

## Özellikler

- **Tek sürgü, tüm ekranlar:** Hızlı Ayarlar veya Fn tuşlarıyla yapılan değişiklik, bağlı her monitöre anında yansır.
- **Monitör başına senkron aralığı:** Örneğin bir monitör "%20–%85" aralığına bağlanabilir. Sürgü %0'dayken o monitör %20'de, sürgü %100'deyken %85'te durur. Böylece parlaklıkları birbirinden farklı panelleri eşitlemek mümkün olur.
- **Bağlı / Serbest:** Monitörlerden biri senkronun dışında bırakılabilir. Bağlı bir monitörün sürgüsü elle oynatılırsa o monitör kendiliğinden serbest moda geçer.
- **Hızlı Ayarlar kartı:** Dizüstü ekranı kapalıyken Windows, Hızlı Ayarlar'daki parlaklık sürgüsünü kilitler. Bu sürgü bir kabuk katmanında çizildiği için hiçbir uygulama üzerine çıkamaz. Lumen bu yüzden Hızlı Ayarlar her açıldığında, kartın hemen soluna aynı görünümde çalışan bir "Ekran parlaklığı" kartı yerleştirir. Bu kartın sürgüsü, Windows'un gri sürgüsüyle aynı hizadadır ve altında monitörlerin değerleri görünür. Kart odak almaz, bu yüzden Hızlı Ayarlar'ı kapatmaz; panel kapanınca o da kaybolur. Lumen'in sürgüsü hareket ettikçe Windows'un gri sürgüsü de aynı değeri gösterir.
- **Parlaklık tuşları:** Dizüstünün kapağı kapalıyken Windows, Hızlı Ayarlar'daki parlaklık sürgüsünü kilitler (gri görünür) ve klavyedeki parlaklık tuşları işe yaramaz. Lumen bu tuşları kendisi yakalar; tuşa basıldığında Windows parlaklığını ve bağlı monitörleri birlikte değiştirir, ekranın alt ortasında Windows'unkine benzer bir gösterge çıkarır.
  - Standart ekran parlaklığı tuşları (HID 0x6F/0x70) hiçbir ayar gerekmeden çalışır.
  - Başka bir tuş kullanmak için flyout'taki **Azalt** ya da **Artır** kutusuna tıklayıp tuşa basmanız yeterli. Fn kombinasyonları, medya tuşları, üreticiye özel tuşlar ve Ctrl+Alt+… gibi kısayollar öğretilebilir. **Esc** atamayı kaldırır.
  - **Fn ile birlikte öğretme:** Tuş Fn basılıyken öğretilirse yalnız Fn ile çalışır, tuşun kendi işlevi bozulmaz. Örneğin ASUS klavyenin ses tekerleğinde **Fn + tekerlek** yalnız parlaklığı değiştirir (ses değişmez), düz tekerlek ise sesi değiştirmeye devam eder. Bu, klavyenin Fn durumunu Windows'a bildirmesine bağlıdır: ASUS klavyeler bunu Armoury Crate kanalından yapar.
  - Ses veya medya tuşu parlaklığa atanırsa, Windows'un aynı anda sesi de değiştirmesini engellemek için düşük seviyeli bir klavye kancası kurulur. Kanca yalnız 7 medya tuşuna bakar ve hiçbir tuş vuruşunu saklamaz.
  - "Tuş ulaşmadı" uyarısı, o tuşun klavyenin kendi içinde işlendiği ve Windows'a hiç gelmediği anlamına gelir. Bu durumda başka bir tuş ya da kısayol seçin.
- **Sahneler:** Gece %10, Film %40, Okuma %70 ve Gündüz %100. Geçiş yumuşak bir animasyonla olur. Sahnelere tepsi menüsünden de ulaşılır.
- **Hızlı Ayarlar görünümü:** Flyout sağ altta açılır, başka bir yere tıklanınca kapanır. Windows vurgu rengini, Segoe UI yazı tipini ve Fluent ikonlarını kullanır. Raptiye simgesiyle açık bırakılabilir.
- **Canlı tepsi ikonu:** Parlaklık arttıkça güneşin yanan ışın sayısı artar.
- **Fare tekerleği:** Herhangi bir kartın üzerinde tekerlek çevrilirse parlaklık %2 adımlarla değişir.
- **Tak-çıkar desteği:** Monitör takılınca veya çıkarılınca liste kendiliğinden güncellenir. Ayarlar monitör bazında saklanır.
- **Windows ile başlat:** Açık olduğunda uygulama yalnızca tepside başlar.

## Kullanım

```powershell
.\Lumen.exe            # flyout açık başlar
.\Lumen.exe --tray     # yalnızca tepside başlar
.\Lumen.exe --probe    # ekranları ve DDC/CI / WMI desteğini konsola yazar
.\Lumen.exe --tus-kaydi  # klavyenin Windows'a ne gönderdiğini adım adım kaydeder (tus-kaydi.txt)
```

`--tus-kaydi` bir tanılama aracıdır: yaklaşık 24 saniye boyunca bütün tuş vuruşlarını ve HID raporlarını exe'nin yanındaki `tus-kaydi.txt` dosyasına düz metin olarak yazar. Çalışırken parola gibi bir şey yazmayın; işiniz bitince dosyayı silebilirsiniz.

- Tepsi ikonuna **sol tık** flyout'u açar ya da kapatır. **Sağ tık** menüsünde sahneler, "Windows ile başlat" ve Çıkış bulunur.
- Uygulama ikinci kez başlatılırsa yeni bir kopya açılmaz; çalışan kopyanın penceresi öne gelir.
- Ayarlar `%APPDATA%\Lumen\config.json` dosyasında tutulur.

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

- **"DDC/CI yanıt vermiyor":** Monitörün kendi menüsünde (OSD) DDC/CI seçeneğini açın, ardından flyout'taki yenile simgesine basın. Bazı monitörler HDR modunda ya da bazı dock ve KVM cihazlarının arkasında DDC/CI'ı kapatır.
- **Klon (yansıtma) modu:** Aynı görüntüyü yansıtan iki monitörde sıralama Windows'a bağlıdır; ayarlar iki monitör arasında yer değiştirebilir.
- **"Ana sürgü" yazıyor:** Bu cihazda Windows parlaklığına (WMI) erişilemiyor; örneğin bir masaüstü bilgisayardasınız. Bu durumda Lumen kendi ana sürgüsünü kullanır.
