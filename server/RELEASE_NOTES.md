## Storage Box Sync Server v0.4.1

Windows Server ve Linux sunucular için **oturum açmadan 7/24 çalışan** servis + gömülü Web yönetim paneli.

### Hata Düzeltmeleri / Bug Fixes
- **Web Panelinden Tek Tıkla Güncelleme (Windows Service) Düzeltmesi:**
  - Kapanma, yeniden başlatma ve ağ hot-rebind sırasında açık olan `/api/events` (SSE) tarayıcı akışlarının `axum` kapanışını kilitlemesi giderildi (tüm SSE akışları anında kapatılır + 2 sn sert kapanma sınırı eklendi).
  - Windows Hizmeti güncellemesinde yeni `.exe` artık servis durdurulmadan önce Rust içinde atomik olarak (`.exe → .old`, `.new → .exe`) değiştirilir; ardından bağımsız süreçle servis temiz şekilde yeniden başlatılır.

### İndirme / Downloads
- **Windows Server:** `storagebox-sync-server-windows-x64.exe`
- **Linux Server:** `storagebox-sync-server-linux-x64`
