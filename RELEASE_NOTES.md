## Storage Box Sync v0.3.0

### Değişiklikler / Changes
- **Yeni: Sunucu Sürümü (`storagebox-sync-server` — Windows Service + Linux `systemd` + Gömülü Web Paneli):**
  - **Oturum açmadan 7/24 arka planda çalışır:** Windows Server'da gerçek Windows Hizmeti (Session 0, WebView2 gerektirmez), Linux sunucularda `systemd` servisi olarak tek komutla kurulur (`install-service`).
  - **Esnek ağ erişimi (Yerel / NetBird / Tailscale / LAN / Reverse Proxy):** Varsayılan güvenli `127.0.0.1:8765`, isteğe göre `0.0.0.0` veya özel IP (ör. NetBird IP'si) + Windows Firewall CIDR kuralı (`--firewall-cidr 100.64.0.0/10` vb.).
  - **Panel şifre koruması:** Web arayüzü veya CLI (`set-password`) üzerinden yönetici şifresi belirlenebilir.
  - **Sunucu dosya/klasör tarayıcısı:** Tarayıcı üzerinden sunucudaki diskleri, klasörleri ve SSH anahtar dosyalarını doğrudan seçebilme.
  - **Tam masaüstü özellik uyumu:** Canlı ilerleme çubuğu (`%`), hız, tahmini kalan süre (ETA), durdurma, `TR / EN` dil seçimi, `rclone` otomatik bulma, canlı dosya izleme ve otomatik log rotasyonu.
- **Masaüstü sürümü:** Aynı `v0.2.1` özellikleri (dinamik sistem tepsisi rozeti, canlı ilerleme/ETA, `TR / EN`, `rclone` otomatik bulma) ile tam uyumlu güncellendi.

### İndirme / Downloads
- **Masaüstü (Windows):** `Storage.Box.Sync_0.3.0_x64-setup.exe` veya `.msi`
- **Masaüstü (Linux):** `.AppImage`, `.deb` veya `.rpm`
- **Sunucu / Headless + Web UI (Windows Server):** `storagebox-sync-server-windows-x64.exe`
- **Sunucu / Headless + Web UI (Linux Server):** `storagebox-sync-server-linux-x64`

> **Not:** Masaüstü sürümünde önceki sürüm kuruluysa uygulama içinden tek tıkla güncelleyebilirsin.
