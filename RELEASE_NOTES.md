## Storage Box Sync v0.1.0

Hetzner Storage Box ve diğer SFTP sunucuları için Linux ve Windows'ta çalışan, iki yönlü klasör eşitleme uygulaması.

### Neler var

- **İki yönlü eşitleme:** Yerel klasör ile uzak klasör arasında ekleme, düzenleme ve silmeleri karşılıklı eşitler. Aynı dosya iki tarafta da değişirse iki sürümü de saklar, veri kaybı olmaz.
- **Doğrudan SFTP bağlantısı:** Samba/CIFS mount'larında görülen "Host is down" ve bağlantı kopması sorunları olmadan şifreli SSH üzerinden bağlanır.
- **SSH anahtarı veya şifre:** Önerilen yöntem SSH anahtarıdır. Şifre seçeneği de vardır; şifre uygulamanın ayar dosyasına yazılmaz.
- **Veri kaybına karşı korumalar:**
  - Bağlantı koparsa ya da klasör boş görünürse eşitleme durur, yerel dosyalar silinmez (`RCLONE_TEST` kontrolü).
  - Belirlenen orandan fazla dosya silinecekse işlem durur ve senden onay ister.
  - `.ssh` klasörü hiçbir zaman eşitlenmez.
  - İç içe ya da çakışan klasörlerin eklenmesi engellenir.
- **İlk eşitleme önizlemesi:** İlk eşitlemeden önce hangi dosyaların taşınacağını gösterir, sen onaylayınca başlar.
- **Sistem tepsisi:** Pencere kapansa da arka planda çalışmaya devam eder. Bilgisayar açılınca otomatik başlatılabilir.
- **Otomatik güncelleme:** Açılışta ve 6 saatte bir yeni sürümü kontrol eder, varsa pencerede "Şimdi güncelle" çubuğu gösterir.

### Kurulum

Aşağıdaki dosyalardan işletim sistemine uygun olanı indir:

- **Windows:** `Storage.Box.Sync_0.1.0_x64-setup.exe` (önerilen) veya `.msi`
- **Linux (Debian/Ubuntu):** `.deb`
- **Linux (Fedora/openSUSE):** `.rpm`
- **Linux (diğer):** `.AppImage` (kurulum gerektirmez, çalıştırılabilir dosya)

### Gereksinimler

Uygulama eşitleme motoru olarak [rclone](https://rclone.org/) kullanır:

- **Windows:** `winget install Rclone.Rclone`
- **Arch / CachyOS:** `sudo pacman -S rclone`
- **Debian / Ubuntu:** `sudo apt install rclone`

rclone PATH üzerinde değilse **Ayarlar** sekmesinden tam yolunu belirtebilirsin.

### Hızlı başlangıç

1. **Bağlantı** sekmesinde sunucu, port (23), kullanıcı adını gir ve SSH anahtarının yolunu seç.
2. Açık anahtarı (`.pub`) Hetzner panelinde **SSH keys** bölümüne ekle.
3. **Kaydet ve test et** butonuna bas.
4. **Klasörler** sekmesinden yerel klasörü ve uzak konumu ekle.
5. **Önizle**, sonra **İlk eşitlemeyi başlat**.

Ayrıntılı bilgi için [README](https://github.com/yusuftwistter/storagebox-sync#readme) sayfasına bakabilirsin.
