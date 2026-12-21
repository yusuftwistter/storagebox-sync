## Storage Box Sync v0.2.0

### Değişiklikler / Changes
- **Canlı eşitleme çubuğu, hız ve tahmini kalan süre (ETA):** Eşitleme sırasında yüzde (`%`), aktarılan/toplam boyut, dosya sayısı, anlık hız, tahmini kalan süre, tahmini bitiş saati, aşama etiketi ve aktif aktarılan dosya listesi görünür; Windows/Linux görev çubuğu ve sistem tepsisi ipucunda da ilerleme gösterilir.
- **WebView2 `RESULT_CODE_KILLED_BAD_MESSAGE` çökme düzeltmesi:** Çok dosyalı eşitlemelerde (50.000+ dosya) `rclone` çıktısı artık `--use-json-log --stats 2s` ve Rust tarafı toplu (batched) IPC ile aktarılır; arayüz çökmeden kararlı çalışır.
- **Eşitlemeyi durdurma (Cancel):** Uzun süren eşitlemeler arayüzden güvenle durdurulabilir.
- **Türkçe / İngilizce dil seçimi (`TR / EN`):** Üst çubuktan ve Ayarlar'dan tek tıkla anlık dil değiştirme (sistem tepsisi menüsü ve durum mesajları dahil).
- **Performans ve çapraz platform (`Windows ↔ Linux / CachyOS`) iyileştirmeleri:**
  - Ayarlanabilir paralel aktarım sayısı (`--transfers`, varsayılan `8`, 1–32 arası) ve özel hariç tutma desenleri.
  - Uzak yollardaki Windows ters eğik çizgileri (`\`) otomatik `/` olarak normalize edilir.
  - Varsayılan hariç tutmalara `.directory`, `.Trash-*/**`, `Thumbs.db`, `~$*`, `.sync_*.db*` eklendi.
  - Linux'ta `inotify` izleme limiti dolarsa çözüm komutuyla net uyarı verilir ve SSH özel anahtar izinleri (`0600`) otomatik güvenceye alınır.

### İndirme / Downloads
- **Windows:** `Storage.Box.Sync_0.2.0_x64-setup.exe` veya `.msi`
- **Linux (CachyOS / Arch / Debian / Fedora):** `.AppImage`, `.deb` veya `.rpm`

> **Not:** Önceki sürüm kuruluysa uygulama içinden tek tıkla güncelleyebilirsin.
