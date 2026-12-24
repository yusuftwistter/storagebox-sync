## Storage Box Sync v0.2.3

### Düzeltmeler / Fixes
- **Güncelleme Kontrolü Artık Otomatik Kurmaz:** **Ayarlar → Güncellemeleri kontrol et** yalnızca yeni sürümü kontrol edip bildirir; siz açıkça **Şimdi güncelle** butonuna basıp uygulama içi onay penceresinden onaylamadan indirme veya kurulum başlamaz.
- **Uygulama İçi Onay Penceresi:** Tauri WebView2 / Linux WebKitGTK ortamlarında güvenilmez davranabilen `window.confirm()` çağrılarının tamamı (güncelleme, silme onayı, eşitleme durdurma, klasör kaldırma) uygulama içi modern onay penceresiyle değiştirildi.

### İndirme / Downloads
- **Windows:** `Storage.Box.Sync_0.2.3_x64-setup.exe` veya `.msi`
- **Linux:** `.AppImage`, `.deb` veya `.rpm`

> **Not:** Sunucu (Windows Server / Linux `systemd` + Web Panel) sürümü için ayrı **`Storage Box Sync Server`** (`server-v*`) yayınlarına bakın.
