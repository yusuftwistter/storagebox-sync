## Storage Box Sync Server v0.1.0

Windows Server ve Linux sunucular için **oturum açmadan 7/24 çalışan** gerçek servis + gömülü Web yönetim paneli.

### Özellikler / Features
- **Oturumsuz 7/24 çalışma:** Windows Server'da gerçek Windows Service (Session 0, WebView2 gerektirmez), Linux'ta `systemd` servisi olarak tek komutla kurulur (`install-service`).
- **Esnek ağ erişimi:** Varsayılan güvenli `127.0.0.1:8765`, isteğe göre `0.0.0.0` veya özel IP (NetBird / Tailscale / LAN / Reverse Proxy) + opsiyonel Windows Firewall CIDR kuralı (`--firewall-cidr 100.64.0.0/10` vb.).
- **Ayrı güncelleme kanalı (`server-v*`):** Masaüstü uygulamasından (`v*`) tamamen bağımsız sürüm ve güncelleme kontrol kanalı (`server-latest.json`).
- **Panel şifre koruması:** Web arayüzü veya CLI (`set-password`) üzerinden yönetici şifresi.
- **Sunucu dosya/klasör tarayıcısı:** Tarayıcı içinden sunucudaki diskleri, klasörleri ve SSH anahtarlarını seçebilme.
- **Canlı izleme:** İlerleme çubuğu (`%`), hız, tahmini kalan süre (ETA), durdurma, `TR / EN` dil seçimi, `rclone` otomatik bulma ve otomatik log dosyası rotasyonu.

### İndirme / Downloads
- **Windows Server:** `storagebox-sync-server-windows-x64.exe`
- **Linux Server:** `storagebox-sync-server-linux-x64`

### Hızlı Kurulum (Windows Server — Yönetici PowerShell)
```powershell
# Sadece yerel / Reverse Proxy (127.0.0.1:8765)
.\storagebox-sync-server-windows-x64.exe install-service

# NetBird / Tailscale VPN erişimi (sadece VPN alt ağına Firewall izniyle)
.\storagebox-sync-server-windows-x64.exe install-service --bind 0.0.0.0 --port 8765 --firewall-cidr 100.64.0.0/10

# Panel şifresi belirle
.\storagebox-sync-server-windows-x64.exe set-password "guclu-bir-sifre"
```
