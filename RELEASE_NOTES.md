## Storage Box Sync v0.2.1

### Değişiklikler / Changes
- **Sistem tepsisi (Tray) dinamik durum rozeti:** Nextcloud tarzında, tepsi simgesinin sağ alt köşesinde anlık eşitleme durumu görünür:
  - Yeşil `✓`: Tüm klasörler güncel
  - Mavi `⟳`: Eşitleniyor
  - Sarı `!`: Çevrimdışı, silme onayı veya kurulum bekliyor
  - Kırmızı `×`: Hata var
  - Gri `⏸`: Duraklatıldı
- **`rclone` otomatik bulma:**
  - Windows'ta güncelleme sonrası `PATH` dışında kalan `WinGet\Links`, `WinGet\Packages`, `Scoop`, `Chocolatey` ve `Program Files` yolları ile Linux'taki yaygın dizinler (`/usr/bin`, `/usr/local/bin`, `~/.local/bin`, `/snap/bin`) otomatik taranır.
  - Ayarlar'da `rclone yolu` yanına **Otomatik bul** ve **Seç** butonları eklendi.

### İndirme / Downloads
- **Windows:** `Storage.Box.Sync_0.2.1_x64-setup.exe` veya `.msi`
- **Linux (CachyOS / Arch / Debian / Fedora):** `.AppImage`, `.deb` veya `.rpm`

> **Not:** Önceki sürüm kuruluysa uygulama içinden tek tıkla güncelleyebilirsin.
