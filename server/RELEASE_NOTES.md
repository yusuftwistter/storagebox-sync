## Storage Box Sync Server v0.3.0

Windows Server ve Linux sunucular için **oturum açmadan 7/24 çalışan** servis + gömülü Web yönetim paneli.

### Yenilikler / What's New
- **Web Panelinden Tek Tıkla Otomatik Güncelleme (Self-Update):** Yeni `server-v*` sürümü çıktığında üst bildirim çubuğundan veya Ayarlar'dan **Şimdi güncelle**'ye basmanız yeterli. Sunucu yeni ikiliyi indirir, `server-latest.json` içindeki **SHA-256** imzasıyla doğrular, eski dosyanın yerine yazar, servisi otomatik yeniden başlatır ve Web paneli `/api/health` üzerinden yeniden bağlanarak sayfayı yeniler. (Aktif eşitleme sürerken güncellemeyi engeller.)
- **RDP / SSH için Tam Komut Satırı (CLI) Yönetimi:**
  - `storagebox-sync-server update` — En son `server-v*` sürümünü indirir, SHA-256 doğrular, servisi durdurup ikiliyi değiştirir ve servisi tekrar başlatır.
  - `storagebox-sync-server update --check` — Yalnızca güncelleme kontrolü yapar, indirmez.
  - `storagebox-sync-server update --force` — Aynı sürümde bile yeniden kurulum yapar.
  - `storagebox-sync-server status` — Sürüm, dinleme adresi, Firewall kapsamı, erişim URL'leri, servis durumu ve klasör sayısını özetler.
  - `storagebox-sync-server restart-service` — Windows Hizmeti veya Linux `systemd` servisini tek komutla yeniden başlatır.
- **SHA-256 Bütünlük Doğrulaması:** `server-latest.json` artık Windows ve Linux ikililerinin `checksums` (SHA-256) özetlerini içerir.

### İndirme / Downloads
- **Windows Server:** `storagebox-sync-server-windows-x64.exe`
- **Linux Server:** `storagebox-sync-server-linux-x64`
