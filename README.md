<p align="center">
  <img src="app-icon.svg" width="84" height="84" alt="Storage Box Sync Logo" />
</p>

<h1 align="center">Storage Box Sync</h1>

<p align="center">
  Hetzner Storage Box (ve diğer SFTP sunucuları) için <b>Linux</b> ve <b>Windows</b> destekli, iki yönlü klasör eşitleme uygulaması.
</p>

<p align="center">
  <img src="docs/screenshot.png" width="720" alt="Storage Box Sync" />
</p>

## Özellikler

- **İki yönlü eşitleme:** `rclone bisync` ile yerel klasör ve Storage Box arasında karşılıklı eşitleme.
- **Doğrudan SFTP:** SSH anahtarı (önerilen) veya şifre ile şifreli bağlantı.
- **Güvenlik korumaları:** Bağlantı kopmasında silmeyi engelleyen `RCLONE_TEST` kontrolü, toplu silme onayı ve `.ssh` hariç tutma.
- **Sistem tepsisi:** Arka planda çalışır, açılışta otomatik başlatılabilir.
- **Otomatik güncelleme:** Yeni sürüm çıktığında uygulama içinden tek tıkla güncellenir.

## Kurulum

1. [`rclone`](https://rclone.org/) kurulu olmalı (`sudo pacman -S rclone` / `sudo apt install rclone` / `winget install Rclone.Rclone`).
2. [Releases](https://github.com/yusuftwistter/storagebox-sync/releases) sayfasından sistemine uygun dosyayı indir:
   - **Linux:** `.AppImage` / `.deb` / `.rpm`
   - **Windows:** `.exe` / `.msi`

## Kullanım

1. **Bağlantı** sekmesinden sunucu, port (`23`), kullanıcı adı ve SSH anahtarını (veya şifreni) girip **Kaydet ve test et**'e bas.
2. **Klasörler** sekmesinden yerel klasörü ve uzak konumu ekle.
3. **Önizle** ile kontrol edip **İlk eşitlemeyi başlat**'a bas.

## Kaynaktan Derleme

```bash
npm install
npm run tauri dev    # geliştirme
npm run tauri build  # paketleme
```
