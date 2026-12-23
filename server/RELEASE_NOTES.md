## Storage Box Sync Server v0.2.0

Windows Server ve Linux sunucular için **oturum açmadan 7/24 çalışan** profesyonel servis + gömülü Web yönetim paneli.

### Yenilikler / What's New
- **Anında ağ ayarı uygulaması (Hot-Rebind):** Web panelinden erişim modunu (`127.0.0.1` / `0.0.0.0` / özel IP) veya portu değiştirdiğinizde servisi yeniden başlatmadan **anında** yeni adrese geçer (hatalı port/IP olursa otomatik eski çalışan adrese geri döner).
- **Arayüzden otomatik Windows Güvenlik Duvarı yönetimi:** `0.0.0.0` / özel IP açıldığında *Yerel ağ + VPN/NetBird (`LocalSubnet, 100.64.0.0/10`)*, *Sadece Yerel ağ*, *Sadece VPN/NetBird*, *Tümü* veya *Elle* seçeneğiyle Windows Firewall kuralı anında uygulanır; `127.0.0.1`'e dönüldüğünde kural otomatik kaldırılır.
- **Canlı Erişim Adresleri:** Ayarlar'da sunucunun yerel, LAN ve VPN/NetBird erişim URL'leri (`http://192.168.x.x:8765`, `http://100.x.x.x:8765`) otomatik algılanır ve tek tıkla kopyalanabilir.
- **Web Panelinden Tek Tıkla Arka Plan Servisi Kurulumu:** Masaüstünden çift tıklandığında tarayıcıyı otomatik açar; Ayarlar → **Servis olarak kur ve başlat** ile kendini `C:\Program Files\StorageBoxSyncServer\` konumuna kopyalayıp oturumsuz 7/24 Windows Hizmetine (Session 0) devreder.
- **Güvenlik ve Yönetim İyileştirmeleri:**
  - İmzalı kalıcı oturum çerezleri (yeniden başlatma / hot-rebind sonrası oturum düşmez, şifre değişince eski oturumlar iptal olur).
  - Giriş denemelerinde brute-force koruması (IP başına 60 sn'de 5 hatalı deneme sınırı).
  - Kayıtlar sekmesinden tam sunucu log dosyasını (`storagebox-sync-server.log`) tek tıkla indirme.

### İndirme / Downloads
- **Windows Server:** `storagebox-sync-server-windows-x64.exe`
- **Linux Server:** `storagebox-sync-server-linux-x64`
