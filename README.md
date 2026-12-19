<p align="center">
  <img src="app-icon.svg" width="96" height="96" alt="Storage Box Sync Logo" />
</p>

<h1 align="center">Storage Box Sync</h1>

<p align="center">
  Hetzner Storage Box (ve diğer SFTP sunucuları) için <b>Linux</b> ve <b>Windows</b> üzerinde çalışan, sistem tepsisi destekli iki yönlü klasör eşitleme uygulaması.
</p>

<p align="center">
  <img src="docs/preview.png" width="760" alt="Storage Box Sync Ekran Görüntüsü" />
</p>

---

## Özellikler

- **İki yönlü eşitleme (`rclone bisync`):** Yerel klasör ile Storage Box arasında ekleme, düzenleme ve silme işlemlerini karşılıklı eşitler. Çakışmalarda her iki sürümü de korur, veri kaybı yaşatmaz.
- **Doğrudan SFTP bağlantısı:** Samba/CIFS mount kopma ("Host is down") sorunları olmadan doğrudan şifreli SSH/SFTP üzerinden bağlanır.
- **SSH anahtarı veya şifre:** Önerilen **SSH anahtarı** (diskte şifre tutmadan) veya isteğe bağlı **şifre** ile bağlanma desteği.
- **Veri kaybına karşı güvenlik korumaları:**
  - `--check-access` (`RCLONE_TEST`): Bağlantı koparsa veya klasör boş görünürse eşitlemeyi durdurur, yerel dosyaları silmez.
  - `--max-delete` onay akışı: Belirlenen orandan fazla dosya silinecekse işlemi duraklatır ve **Silmeyi onayla** butonuyla senden onay ister.
  - `/.ssh/**` hariç tutma: Storage Box kök dizini eşitlense bile SSH anahtarlarına dokunmaz.
  - İç içe veya çakışan klasör eklemeyi engeller.
- **İlk eşitleme önizlemesi (`--dry-run`):** İlk eşitlemeden önce hangi dosyaların kopyalanacağını önceden gösterir.
- **Sistem tepsisi ve arka plan:** Pencere kapatıldığında sistem tepsisinde çalışmaya devam eder, bilgisayar açıldığında arka planda başlatılabilir.
- **Otomatik güncelleme:** Açılışta ve düzenli aralıklarla yeni sürümü kontrol eder; yeni sürüm bulunduğunda uygulama içinde bildirim çubuğu gösterir ve tek tıkla günceller.

---

## Gereksinimler

Uygulama eşitleme motoru olarak [`rclone`](https://rclone.org/) kullanır:

- **Linux (Arch / CachyOS):** `sudo pacman -S rclone`
- **Linux (Debian / Ubuntu):** `sudo apt install rclone`
- **Windows:** `winget install Rclone.Rclone`

`rclone` PATH üzerinde değilse **Ayarlar** sekmesinden özel yol belirtebilirsin.

---

## Kurulum

[Releases](https://github.com/yusuftwistter/storagebox-sync/releases) sayfasından işletim sistemine uygun paketi indir:

- **Linux:** `.AppImage` veya `.deb`
- **Windows:** `.exe` (NSIS) veya `.msi`

---

## Kullanım

1. **Bağlantı** sekmesine git, Storage Box bilgilerini gir (`uXXXXXX.your-storagebox.de`, port `23`, kullanıcı adı) ve **SSH anahtarı** veya **Şifre** seçip **Kaydet ve test et**'e bas.
2. **Klasörler** sekmesinden eşitlenecek yerel klasörü ve uzak konumu (ör. `storagebox:Belgeler`) ekle.
3. Yeni eklenen kartta önce **Önizle**, ardından **İlk eşitlemeyi başlat**'a bas.
4. Bundan sonra seçtiğin aralıkta (varsayılan 15 dk) otomatik olarak eşitlenir.

---

## Kaynaktan Derleme

**Ortak gereksinimler:** Node.js 22+, Rust (stable), `rclone`.

**Linux paketleri:**

| Dağıtım | Komut |
|---|---|
| Arch / CachyOS | `sudo pacman -S --needed webkit2gtk-4.1 libappindicator-gtk3 librsvg base-devel` |
| Debian / Ubuntu | `sudo apt install libwebkit2gtk-4.1-dev libappindicator3-dev librsvg2-dev patchelf` |

**Windows:** Visual Studio Build Tools (C++ masaüstü geliştirme iş yükü) ve WebView2 (Windows 11'de hazır gelir).

**Not:** Güncelleme paketlerini imzalamak için `TAURI_SIGNING_PRIVATE_KEY` ortam değişkeni gerekir. Yalnızca geliştirme modu (`tauri dev`) için gerekmez.

```bash
git clone https://github.com/yusuftwistter/storagebox-sync.git
cd storagebox-sync
npm install

# Geliştirme modu
npm run tauri dev

# Kurulum paketi derleme
npm run tauri build
```

---

## Teknoloji

- [Tauri v2](https://v2.tauri.app/) (Rust arka uç)
- React + TypeScript + Vite
- [rclone bisync](https://rclone.org/bisync/)
