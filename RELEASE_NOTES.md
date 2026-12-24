## Storage Box Sync v0.2.2

### Yenilikler / What's New
- **Çevrimdışı Otomatik Yeniden Bağlanma (Auto-Reconnect):** Storage Box (SFTP) bağlantısı koptuğunda artık 15 dakika beklemek yerine seçtiğiniz aralıkta (`15 sn` / `30 sn` / `1 dk` / `2 dk` / `5 dk`) hafif TCP bağlantı yoklaması yapar; bağlantı geri geldiği **anda** bekleyen eşitlemeleri otomatik devam ettirir.
- **Ayarlar'da Yeniden Bağlanma Kontrolü:** Ayarlar → Eşitleme sekmesine **"Sunucu çevrimdışı olunca otomatik yeniden bağlan"** aç/kapa ve kontrol aralığı ayarı eklendi.
- **Canlı Çevrimdışı Bildirim Çubuğu ve Hızlı Yeniden Bağlan:** Storage Box çevrimdışıyken kalan deneme geri sayımı, sistem tepsisi bilgisi ve **Şimdi yeniden bağlan** butonu gösterilir.
- **Uyku / Hazırda Bekleme Dönüşü ve Ağ Dayanıklılığı:** Bilgisayar uykudan uyandığında hızlı bağlantı kontrolü yapılır; `connection reset`, `broken pipe`, `unexpected EOF`, `no route to host`, `connection timed out` gibi SFTP kopmaları doğru şekilde `Çevrimdışı` sayılır; `rclone` aktarımlarına `--retries 3 --retries-sleep 5s --low-level-retries 5` eklendi ve çevrimdışı iken dosya izleyicisi gereksiz eşitleme tetiklemez.

### İndirme / Downloads
- **Windows:** `Storage.Box.Sync_0.2.2_x64-setup.exe` veya `.msi`
- **Linux:** `.AppImage`, `.deb` veya `.rpm`

> **Not:** Sunucu (Windows Server / Linux `systemd` + Web Panel) sürümü için ayrı **`Storage Box Sync Server`** (`server-v*`) yayınlarına bakın.
