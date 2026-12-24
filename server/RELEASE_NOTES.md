## Storage Box Sync Server v0.4.0

Windows Server ve Linux sunucular için **oturum açmadan 7/24 çalışan** servis + gömülü Web yönetim paneli.

### Yenilikler / What's New
- **Çevrimdışı Otomatik Yeniden Bağlanma (Auto-Reconnect):** Storage Box (SFTP) bağlantısı koptuğunda artık 15 dakika beklemek yerine seçtiğiniz aralıkta (`15 sn` / `30 sn` / `1 dk` / `2 dk` / `5 dk`) hafif TCP bağlantı yoklaması yapar; sunucu geri geldiği **anda** bekleyen eşitlemeleri otomatik başlatır.
- **Ayarlar'da Yeniden Bağlanma Kontrolü:** Ayarlar → Eşitleme bölümünde **"Sunucu çevrimdışı olunca otomatik yeniden bağlan"** aç/kapa seçeneği ve kontrol aralığı eklendi.
- **Canlı Çevrimdışı Bildirim Çubuğu ve Hızlı Yeniden Bağlan:** Storage Box çevrimdışıyken kalan deneme geri sayımı ve **Şimdi yeniden bağlan** butonu gösterilir.
- **Web Paneli ↔ Sunucu Kopma Algılama & Otomatik Kurtarma:** Servis yeniden başladığında veya ağ/NetBird anlık koptuğunda Web paneli canlı **"Sunucu bağlantısı kesildi — otomatik yeniden bağlanılıyor…"** uyarısı gösterir; `/api/health` geri geldiğinde SSE bağlantısını ve tüm durum/log verilerini otomatik yeniler.
- **Daha Dayanıklı Ağ Algılama ve `rclone` Retry:** `connection reset`, `broken pipe`, `unexpected EOF`, `no route to host`, `connection timed out` gibi SFTP kopmaları doğru şekilde `Çevrimdışı` olarak sınıflandırılır; `rclone` aktarımlarında `--retries 3 --retries-sleep 5s --low-level-retries 5` ile anlık ağ dalgalanmaları tolere edilir; çevrimdışı iken dosya izleyicisi gereksiz eşitleme spam'i yapmaz.

### Güncelleme / Update
`v0.3.0` kurulu sunucularda Web panelindeki **Şimdi güncelle** butonundan veya komut satırından tek komutla güncelleyebilirsiniz:
- **Windows:** `& "C:\Program Files\StorageBoxSyncServer\storagebox-sync-server.exe" update`
- **Linux:** `sudo storagebox-sync-server update`

### İndirme / Downloads
- **Windows Server:** `storagebox-sync-server-windows-x64.exe`
- **Linux Server:** `storagebox-sync-server-linux-x64`
