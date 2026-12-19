## Storage Box Sync v0.1.0

İlk sürüm. Linux ve Windows için iki yönlü SFTP klasör eşitleme (`rclone bisync`).

### Öne çıkanlar
- SSH anahtarı (önerilen) veya şifre ile doğrudan SFTP bağlantısı
- Veri koruma önlemleri (`RCLONE_TEST` kontrolü, toplu silme onayı, `.ssh` hariç tutma)
- İlk eşitleme önizlemesi (`--dry-run`)
- Sistem tepsisi ve otomatik güncelleme

### İndirme
- **Windows:** `Storage.Box.Sync_0.1.0_x64-setup.exe` veya `.msi`
- **Linux:** `.AppImage`, `.deb` veya `.rpm`

> **Not:** Sistemde [`rclone`](https://rclone.org/) kurulu olmalıdır. Kurulum ve kullanım detayları için [README](https://github.com/yusuftwistter/storagebox-sync#readme) sayfasına bakabilirsin.
