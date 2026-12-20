## Storage Box Sync v0.1.3

### Düzeltmeler
- İlk eşitlemede aynı adlı dosyalardan daha yeni olan korunur; eski sürüm yenisinin üzerine yazılmaz.
- Uzak klasör yokken **Önizle** artık hata vermez.
- Sunucu anahtarı doğrulaması başarısız olursa bağlantı durur; doğrulama sessizce kapatılmaz.
- Şifre, rclone komut satırında görünmez.
- Dosya izleyici, eşitleme sırasında diğer klasörlerdeki değişiklikleri kaybetmez.
- Bozuk ayar dosyası yedeklenir; ayarlar sessizce silinmez.

### İndirme
- **Windows:** `Storage.Box.Sync_0.1.3_x64-setup.exe` veya `.msi`
- **Linux:** `.AppImage`, `.deb` veya `.rpm`

> **Not:** Önceki sürüm kuruluysa uygulama içinden tek tıkla güncelleyebilirsin. Detaylar için [README](https://github.com/yusuftwistter/storagebox-sync#readme).
