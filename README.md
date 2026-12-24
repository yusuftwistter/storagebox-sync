<p align="center">
  <img src="app-icon.svg" width="96" height="96" alt="Storage Box Sync Logo" />
</p>

<h1 align="center">Storage Box Sync</h1>

<p align="center">
  Hetzner Storage Box (ve diğer SFTP sunucuları) için <b>Linux</b> ve <b>Windows</b> üzerinde çalışan, sistem tepsisi destekli iki yönlü klasör eşitleme uygulaması ve <b>Windows Server / Linux sunucu</b> için oturumsuz servis + Web Panel sürümü.
</p>

<p align="center">
  <a href="https://github.com/yusuftwistter/storagebox-sync/releases/latest">
    <img src="https://img.shields.io/github/v/release/yusuftwistter/storagebox-sync?label=Masa%C3%BCst%C3%BC%20%28Desktop%29&color=d50c2d&style=for-the-badge" alt="Masaüstü Sürümü İndir" />
  </a>
  &nbsp;
  <a href="https://github.com/yusuftwistter/storagebox-sync/releases?q=server-v">
    <img src="https://img.shields.io/github/v/release/yusuftwistter/storagebox-sync?filter=server-v*&label=Sunucu%20%28Server%29&color=2f81f7&style=for-the-badge" alt="Sunucu Sürümü İndir" />
  </a>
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

[Releases](https://github.com/yusuftwistter/storagebox-sync/releases) sayfasından ihtiyacına uygun paketi indir:

### Masaüstü (`Storage Box Sync v*`)
- **Linux:** `.AppImage`, `.deb` veya `.rpm`
- **Windows:** `.exe` (NSIS) veya `.msi`
- Güncelleme kanalı: `v*` (`latest.json`)

### Sunucu Sürümü (`Storage Box Sync Server server-v*`)
Oturum açmadan (Session 0 / `systemd`) 7/24 çalışan, WebView2 gerektirmeyen, gömülü Web yönetim panelli tek dosya sunucu sürümü (masaüstü sürümünden bağımsız sürüm ve güncelleme kanalı `server-v*` / `server-latest.json`):

- **Windows Server:** `storagebox-sync-server-windows-x64.exe`
- **Linux Server:** `storagebox-sync-server-linux-x64`

**Örnek Windows Server kurulumları (Yönetici PowerShell):**

```powershell
# 1) Sadece sunucu içinden / Reverse Proxy ile (varsayılan, en güvenli: 127.0.0.1:8765)
.\storagebox-sync-server-windows-x64.exe install-service

# 2) NetBird / Tailscale VPN üzerinden erişim (sadece VPN alt ağına Firewall kuralıyla)
.\storagebox-sync-server-windows-x64.exe install-service --bind 0.0.0.0 --port 8765 --firewall-cidr 100.64.0.0/10

# 3) Yerel ağ (LAN) üzerinden erişim
.\storagebox-sync-server-windows-x64.exe install-service --bind 0.0.0.0 --port 8765 --firewall-cidr LocalSubnet

# Web paneli için yönetici şifresi belirleme (arayüzden de yapılabilir)
.\storagebox-sync-server-windows-x64.exe set-password "guclu-bir-sifre"

# Servisi güncelleme, durum kontrolü ve yeniden başlatma (RDP / PowerShell)
& "C:\Program Files\StorageBoxSyncServer\storagebox-sync-server.exe" status
& "C:\Program Files\StorageBoxSyncServer\storagebox-sync-server.exe" update --check
& "C:\Program Files\StorageBoxSyncServer\storagebox-sync-server.exe" update
& "C:\Program Files\StorageBoxSyncServer\storagebox-sync-server.exe" restart-service

# Servisi kaldırma
.\storagebox-sync-server-windows-x64.exe uninstall-service
```

**Örnek Linux Server kurulumu (`systemd`):**

```bash
chmod +x storagebox-sync-server-linux-x64
sudo mv storagebox-sync-server-linux-x64 /usr/local/bin/storagebox-sync-server
sudo storagebox-sync-server install-service --bind 127.0.0.1 --port 8765
# VPN / LAN için: --bind 0.0.0.0 --port 8765

# SSH üzerinden güncelleme ve servis yönetimi
storagebox-sync-server status
sudo storagebox-sync-server update --check
sudo storagebox-sync-server update
sudo storagebox-sync-server restart-service
```

> **Ağ esnekliği:** Dinleme adresi (`127.0.0.1`, `0.0.0.0` veya özel IP), port ve panel şifresi kurulum sonrasında Web Panel → **Ayarlar** sekmesinden de değiştirilebilir. Ayarlar Windows'ta `C:\ProgramData\StorageBoxSyncServer`, Linux'ta `/etc/storagebox-sync-server` klasöründe tutulur.

---

## Kullanım

1. **Bağlantı** sekmesine git, Storage Box bilgilerini gir (`uXXXXXX.your-storagebox.de`, port `23`, kullanıcı adı) ve **SSH anahtarı** veya **Şifre** seçip **Kaydet ve test et**'e bas.
2. **Klasörler** sekmesinden eşitlenecek yerel klasörü ve uzak konumu (ör. `storagebox:Belgeler`) ekle.
3. Yeni eklenen kartta önce **Önizle**, ardından **İlk eşitlemeyi başlat**'a bas.
4. Bundan sonra seçtiğin aralıkta (varsayılan 15 dk) otomatik olarak eşitlenir.

---

<details>
<summary><b>Geliştiriciler için: kaynaktan derleme</b></summary>

**Ortak gereksinimler:** Node.js 22+, Rust (stable), `rclone`.

**Linux paketleri:**

| Dağıtım | Komut |
|---|---|
| Arch / CachyOS | `sudo pacman -S --needed webkit2gtk-4.1 libappindicator-gtk3 librsvg base-devel` |
| Debian / Ubuntu | `sudo apt install libwebkit2gtk-4.1-dev libappindicator3-dev librsvg2-dev patchelf` |

**Windows:** Visual Studio Build Tools (C++ masaüstü geliştirme iş yükü) ve WebView2 (Windows 11'de hazır gelir).

```bash
git clone https://github.com/yusuftwistter/storagebox-sync.git
cd storagebox-sync
npm install

npm run tauri dev    # geliştirme modu
npm run tauri build  # kurulum paketi
```

> **Not:** `tauri build` güncelleme paketlerini imzalamak için `TAURI_SIGNING_PRIVATE_KEY` ortam değişkenini ister. Yalnızca geliştirme modu için gerekmez.

</details>
