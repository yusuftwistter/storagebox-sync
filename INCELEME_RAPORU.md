# Storage Box Sync — İnceleme, Bug ve Güvenlik Raporu

**Tarih:** 20 Aralık 2026  
**İncelenen Sürüm:** `v0.1.2` (`HEAD: 4064f59`)  
**Kapsam:** Kaynak kod analizi (`src-tauri/`, `src/`, `.github/workflows/`) ve kurulu çalışma ortamı kontrolü (dosyalarda değişiklik yapılmadı).

---

## 1. İnceleme Yöntemi ve Dinamik Test Özeti

Tüm testler kullanıcının gerçek yapılandırmasına (`~/.config/rclone/rclone.conf`, `~/.config/com.yusuf.storageboxsync/config.json`) ve proje dosyalarına **dokunmadan**, `/tmp` altında yalıtılmış geçici dizinler ve ayrı `--config` / `--workdir` parametreleriyle gerçekleştirildi ve ardından temizlendi.

### Çalıştırılan Doğrulama ve Dinamik Test Sonuçları

| # | Test Senaryosu | Sonuç | Gözlenen Davranış |
|---|---|---|---|
| 1 | `cargo test`, `tsc --noEmit`, `npm audit --omit=dev` | **Geçti** | 12/12 Rust birim testi geçti, 0 TS hatası, 0 bağımlılık zafiyeti. |
| 2 | `cargo clippy --all-targets` | **Uyarı (5)** | 5 küçük stil uyarısı (`collapsible_if`, `items_after_test_module`). |
| 3 | İlk eşitlemede (`--resync`) uzakta daha yeni dosya olması | **BUG DOĞRULANDI** | Uzaktaki daha yeni `rapor.txt` (`2026-12-20`) yereldeki eski sürümle (`2026-01-01`) sessizce ezildi (`Copied (replaced existing)`), yedek kopya bırakılmadı. |
| 4 | Uzak klasör yokken "Önizle" (`--resync --dry-run`) | **BUG DOĞRULANDI** | `exit code 7` (`directory not found` + `Must run --resync to recover`) ile başarısız oldu. |
| 5 | Tam `init_pair` → normal `bisync`, `/.ssh/**`, `--max-delete`, `RCLONE_TEST` | **Sorunsuz Çalışıyor** | Normal eşitleme `exit 0`; `/.ssh/authorized_keys` korundu ve yerele kopyalanmadı; >%25 silmede `too many deletes`, `RCLONE_TEST` silinince `Access test failed` tetiklendi. |
| 6 | `rclone obscure -` + `rclone reveal` + `config create` | **RİSK DOĞRULANDI** | Gizlenen şifre `rclone reveal` ile anında düz metne döndü; `pass=<obscured>` komut satırı argümanı olarak geçiyor. (`rclone.conf` izinleri ise `0600` ile güvenli.) |
| 7 | `remote` alanından `:local:` backend ve `--flag:` enjeksiyonu | **RİSK DOĞRULANDI** | `:local:<dizin>` `validate_pair` kuralını geçip dosya kopyaladı (`exit 0`); `--filter=+ a:b` ise `rclone` tarafından bayrak olarak yorumlandı. |
| 8 | Geçersiz UTF-8 bayt içeren dosya adıyla `rclone bisync -v` | **BUG DOĞRULANDI** | `rclone`, `INFO` çıktısına ham `0xff 0xfe` baytları yazdı (`UnicodeDecodeError`). Bu durum `sync.rs`'deki `BufReader::lines()` döngüsünü erken sonlandırır. |
| 9 | `rclone config update` ile satır sonu (`\n`) INI enjeksiyonu | **GÜVENLİ (Elendi)** | `rclone` satır sonu içeren değeri `exit code 2` ile reddetti; INI enjeksiyonu oluşmadı. |
| 10 | Çözüm doğrulaması: `--resync --resync-mode newer` | **Çözüm Çalışıyor** | Uzaktaki daha yeni `rapor.txt` korundu ve yerele doğru biçimde çekildi. |
| 11 | Sistem ortamı (`pgrep`, `rclone`, `inotify`, izinler) | **Kontrol Edildi** | AppImage (`--hidden`) çalışıyor, `rclone v1.76.1` hazır, `inotify` limiti `524288`; Storage Box remote/klasör henüz yapılandırılmamış. |

> **Not:** `known_hosts` sessiz düşürme akışı, `watcher` eşzamanlılık/olay kaybı, `NeedsInit`/`Blocked` durum tutarsızlığı, `~` yol genişletmesi ve `config.json` atomik yazım bulguları canlı Storage Box / sahte SSH sunucusu kurulmadan doğrudan kaynak kod üzerinden doğrulanmıştır.

---

## 2. Kurulum ve Çalışma Durumu Özeti

* **Uygulama Çalışıyor:** `/home/yusuf/Applications/StorageBoxSync.AppImage` arka planda `--hidden` bayrağıyla aktif çalışıyor ve `~/.config/autostart/Storage Box Sync.desktop` üzerinden oturum açılışında başlayacak şekilde ayarlı.
* **Bağımlılık Hazır:** `rclone v1.76.1` sistem `PATH`'inde kurulu.
* **Henüz Aktif Eşitleme Yapmıyor:** `~/.config/com.yusuf.storageboxsync/config.json` içinde `pairs: []`, `remote.host: ""`, `remote.user: ""` bulunuyor; `rclone listremotes` yalnızca `gdrive:` gösteriyor. Yani uygulama ayakta ama Storage Box bağlantısı henüz yapılandırılmamış.
* **Olumlu Mimari Noktalar:**
  * `rclone` çağrıları shell üzerinden değil doğrudan `Command::new` ile yapılıyor (klasik shell injection yok).
  * `RCLONE_TEST` (`--check-access`), `--max-delete` silme koruması, `/.ssh/**` hariç tutma, tek örnek kilidi (`single-instance`) ve `minisign` imzalı otomatik güncelleme mevcut.
  * Tauri capability izinleri (`src-tauri/capabilities/default.json`) sadece `main` penceresiyle ve gerekli eklentilerle sınırlı.

---

## 3. Güvenlik Zafiyetleri ve Riskler

### [Yüksek] 1. SSH Sunucu Anahtarı Doğrulamasının (Host Key Verification) Sessizce Kapatılması (MITM Riski)
* **Konum:** `src-tauri/src/lib.rs:315-320`, `src-tauri/src/lib.rs:356-378`
* **Sorun:**
  * `setup_remote`, ilk `test_remote` bağlantısını kasıtlı olarak `known_hosts_file=` (doğrulama kapalı) ile yapar. Şifreyle kurulumda, bu aşamada araya giren (MITM) bir saldırgan düz metin Storage Box şifresini yakalayabilir.
  * Ardından `~/.ssh/known_hosts` eklenip ikinci kez test edilir; ikinci test **herhangi bir nedenle** başarısız olursa (ör. **sunucu anahtarı uyuşmazlığı / gerçek bir MITM saldırısı** veya geçici ağ hatası), hata döndürmek yerine `known_hosts_file=` yapılarak doğrulama **sessizce kapatılır** ve kullanıcıya bağlantı başarılı denir.
  * Kullanıcı daha önce terminalden `ssh` ile bağlanıp sunucu anahtarını `known_hosts`'a eklemediyse, tüm eşitlemeler kalıcı olarak sunucu anahtarı doğrulanmadan çalışır.
* **Öneri:** İlk bağlantıdan önce `known_hosts` doğrulamasını zorunlu kılmak veya ilk güven (TOFU) için kullanıcıya sunucu parmak izini (fingerprint) gösterip onay aldıktan sonra `known_hosts`'a kaydetmek; anahtar uyuşmazlığında asla doğrulamayı kapatmamak.

### [Orta] 2. Gizlenmiş (`obscured`) Şifrenin Komut Satırı Argümanında Görünmesi
* **Konum:** `src-tauri/src/lib.rs:323-345`, `src-tauri/src/sync.rs:294-318`
* **Sorun:**
  * `sync::obscure` düz metin şifreyi `stdin` üzerinden vererek argümanlardan gizler; ancak dönen `pass=<obscured>` değeri hemen ardından `rclone config create` / `rclone config update` komutuna **komut satırı argümanı** olarak geçirilir.
  * `rclone obscure` gerçek şifreleme değildir (herkese açık sabit AES anahtarı kullanır; `rclone reveal` ile anında geri çevrilir). Komut çalışırken Linux'ta `/proc/<pid>/cmdline` okunarak düz metin şifre elde edilebilir.
* **Öneri:** `rclone` yapılandırma güncellemesinde şifreyi komut satırı argümanı yerine ortam değişkeni veya `rclone` güvenli girdi yöntemiyle iletmek.

### [Orta] 3. `remote` Alanından `rclone` Argüman / Backend Enjeksiyonu
* **Konum:** `src-tauri/src/lib.rs:46-56`, `src-tauri/src/sync.rs:400-420`
* **Sorun:**
  * `validate_pair` uzak konum için yalnızca `remote.contains(':') || Path::new(remote).is_absolute()` kontrolü yapar ve `rclone` komutlarında `--` argüman ayırıcısı yoktur.
  * `-` ile başlayıp `:` içeren bir değer veya `rclone`'un anlık backend sözdizimi (`:local:/...`, `:sftp,...:`) doğrudan `rclone` parametresi olarak geçebilir.
* **Öneri:** `remote` değerinin yapılandırılmış `config.remote.name:` önekiyle başlamasını zorunlu tutmak (veya `-` / `:` başlangıçlarını reddetmek) ve `rclone` konum argümanlarından önce `--` kullanmak.

### [Orta] 4. CSP'nin Kapalı Olması ve Serbest `rclone_path` Çalıştırma
* **Konum:** `src-tauri/tauri.conf.json:23-25`, `src-tauri/src/lib.rs:137-151`, `src-tauri/src/sync.rs:230-232`
* **Sorun:**
  * `tauri.conf.json` içinde `"csp": null` tanımlı olduğu için WebView'da Content Security Policy koruması kapalıdır.
  * React tarafında şu an doğrudan XSS vektörü (`dangerouslySetInnerHTML` vb.) yoktur; ancak savunma derinliği açısından olası bir WebView/XSS açığı, `save_settings` üzerinden keyfi bir yürütülebilir dosyanın `rclone_path` olarak ayarlanıp çalıştırılmasıyla doğrudan RCE'ye dönüşebilir.
* **Öneri:** `tauri.conf.json` içine sıkı bir CSP tanımlamak (ör. `default-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data:`) ve `rclone_path` için en azından dosya doğrulaması yapmak.

### [Düşük] 5. `config.json` Dosya İzinleri (`0644`)
* **Konum:** `src-tauri/src/config.rs:104-111`
* **Sorun:** `config.json` varsayılan umask ile `-rw-r--r--` (`0644`) oluşturuluyor. Şifre burada tutulmasa da sunucu adresi, kullanıcı adı, SSH anahtar dosya yolu ve klasör yolları çok kullanıcılı sistemlerde diğer yerel kullanıcılar tarafından okunabilir.
* **Öneri:** Unix sistemlerde yapılandırma dizinini `0700`, `config.json` dosyasını `0600` izinle kaydetmek.

### [Düşük] 6. CI/CD Workflow Action Sürüm Sabitlemesi
* **Konum:** `.github/workflows/release.yml:60-65`
* **Sorun:** `TAURI_SIGNING_PRIVATE_KEY` gizli anahtarının verildiği `tauri-apps/tauri-action@v0` adımı değişken tag kullanıyor.
* **Öneri:** Üçüncü parti GitHub Actions adımlarını tam commit SHA ile sabitlemek.

---

## 4. Tespit Edilen Bug'lar ve Çalışma Sorunları

### [Kritik — Veri Kaybı Riski] 1. İlk Eşitlemede (`--resync`) Uzaktaki Daha Yeni Dosyanın Üzerine Yazılması *(Dinamik Testle Doğrulandı)*
* **Konum:** `src-tauri/src/sync.rs:568-577`, `src/App.tsx:462-466`
* **Sorun:**
  * Arayüz kullanıcıya `"İlk eşitleme iki taraftaki dosyaları birleştirir, hiçbir dosyayı silmez"` bilgisini veriyor.
  * Ancak `init_pair_inner`, `rclone bisync` komutunu yalnızca `--resync` ile çalıştırıyor (`--resync-mode` belirtilmiyor).
  * `rclone bisync --help` çıktısında da belirtildiği üzere `--resync` varsayılan olarak `--resync-mode path1` anlamına gelir. İki tarafta da aynı göreli yola sahip farklı içerikli dosya varsa (ör. ikinci bir bilgisayar eklerken veya `NeedsInit` sonrası kurtarma yaparken), Storage Box'taki dosya **daha yeni olsa bile** yereldeki eski sürümle sessizce üzerine yazılır ve çakışma kopyası saklanmaz.
* **Öneri:** `--resync-mode newer` (ve tercihen `--conflict-resolve newer --conflict-loser num`) eklemek.

### [Yüksek] 2. Dosya İzleyicide (`watcher`) Eşitleme Sırasındaki Değişikliklerin Kaybolması
* **Konum:** `src-tauri/src/watcher.rs:65-73`, `src-tauri/src/watcher.rs:131-136`
* **Sorun:**
  * Aktif bir eşitleme çalışırken `engine.is_running()` doğru olduğu için tüm klasörlerden gelen dosya olayları işlenmeden atılıyor.
  * Ayrıca `watcher` bir klasörü eşitlerken (`sync::run_all(...).await`) döngüyü blokluyor ve eşitleme bitince `while rx.try_recv().is_ok() {}` ile kuyruktaki **tüm olayları** (diğer klasörlerdeki kullanıcı değişiklikleri dahil) ayrım yapmadan siliyor.
  * Bu değişiklikler 5 sn sonra eşitlenmiyor, bir sonraki periyodik aralığı (varsayılan 15 dk) beklemek zorunda kalıyor.
* **Öneri:** Sadece o an eşitlenen klasörün eşitleme süresindeki olaylarını filtrelemek, diğer klasörlerin olaylarını kaybetmemek.

### [Yüksek] 3. `NeedsInit` ve `Blocked` Durumlarında Durum ve Zamanlayıcı Uyumsuzluğu
* **Konum:** `src-tauri/src/sync.rs:347-353`, `src-tauri/src/sync.rs:476-488`, `src-tauri/src/sync.rs:580-590`, `src-tauri/src/watcher.rs:133`
* **Sorun:**
  * Eşitleme `NeedsInit` (önceki listeler kayıp, `--resync` gerekli) hatası verdiğinde bellekte durum `NeedsInit` oluyor ama `config.json`'daki `pair.initialized` hâlâ `true` kalıyor. Bunun sonucunda:
    1. Zamanlayıcı ve izleyici o klasörü tekrar tekrar başarısız olacak şekilde çalıştırmaya devam ediyor.
    2. Kullanıcı kurtarma için "İlk eşitlemeyi başlat"a basıp hata alırsa `sync.rs:580-588` `fallback` olarak `PairState::Idle` atıyor; arayüzde kurtarma butonu kaybolup kart `"Bekliyor"` görünüyor.
    3. Uygulama yeniden başlatıldığında klasör `NeedsInit` yerine `Idle` açılıyor.
  * `Blocked` (çok fazla silme) durumundaki klasörleri zamanlayıcı `only.is_none()` kontrolüyle atlıyor; ancak `watcher` `Some(id)` gönderdiği için klasörde herhangi bir değişiklik olduğunda engelli klasörü yeniden çalıştırıp sürekli hata üretiyor.

### [Orta] 4. Yeni Uzak Klasörde "Önizle" (`--dry-run`) Hatası *(Dinamik Testle Doğrulandı)*
* **Konum:** `src-tauri/src/sync.rs:537-579`
* **Sorun:** `dry_run == true` iken `rclone mkdir <remote>` adımı atlanıyor. Uzak klasör Storage Box'ta henüz oluşturulmamışsa `rclone bisync --resync --dry-run` `exit code 7` (`directory not found`) ile başarısız oluyor. Üstelik `rclone` çıktısında `"Must run --resync to recover."` geçtiği için `classify()` kullanıcıya uzak klasörün olmadığını söylemek yerine yanıltıcı biçimde `"İlk eşitlemenin (resync) yeniden yapılması gerekiyor"` mesajını gösteriyor.

### [Orta] 5. `setup_remote` Testten Önce Mevcut Ayarları Eziyor ve Aktif Eşitlemeyi Kontrol Etmiyor
* **Konum:** `src-tauri/src/lib.rs:339-368`
* **Sorun:** `setup_remote`, `engine.is_running()` kontrolü yapmıyor ve `test_remote` çağrılmadan önce hem `rclone.conf` hem `config.json`'ı güncelliyor. Bağlantı testi başarısız olsa bile önceki çalışan ayar bozulmuş oluyor.

### [Orta] 6. SSH Anahtar Yolunda `~` Genişletilmiyor
* **Konum:** `src/App.tsx:596-600`, `src-tauri/src/lib.rs:332-334`
* **Sorun:** Arayüzdeki placeholder `~/.ssh/id_ed25519` örneğini gösteriyor; ancak Rust tarafında `Path::new(&remote.key_file).is_file()` `~` karakterini ev dizinine çevirmediği için kullanıcı elle bu şekilde yazarsa "Anahtar dosyası bulunamadı" hatası alır ("Seç" butonu tam yol döndürdüğü için onunla çalışır).

### [Orta] 7. Geçersiz UTF-8 Dosya Adlarında Çıktı Okuyucusunun Kopması (`SIGPIPE`) *(Dinamik Testle Doğrulandı)*
* **Konum:** `src-tauri/src/sync.rs:210-227`
* **Sorun:** Dinamik testte `bozuk_\xff\xfe_dosya.txt` ile `rclone bisync -v` çalıştırıldığında `rclone`'un `INFO` satırına ham geçersiz UTF-8 baytları (`0xff 0xfe`) yazdığı doğrulandı. `BufReader::new(reader).lines()` bu satırda `Err(InvalidData)` döndürüp okuma döngüsünü sonlandırır; stdout/stderr pipe'ı erken kapanınca `rclone` `SIGPIPE` ile yarım kesilebilir. (`read_until(b'\n')` + `String::from_utf8_lossy` kullanılmalı.)

### [Orta] 8. `inotify` Limiti Aşılırsa Sessiz Sonsuz Yeniden Deneme
* **Konum:** `src-tauri/src/watcher.rs:110-116`
* **Sorun:** `watcher.watch(...).is_ok()` hatayı gizliyor. Çok fazla alt klasör içeren dizinlerde Linux `inotify` limiti dolarsa kullanıcıya bilgi verilmeden her 1 saniyede bir tekrar izleme denenir.

### [Orta] 9. `config.json` Atomik Yazılmıyor ve Bozulmada Sessizce Sıfırlanıyor
* **Konum:** `src-tauri/src/config.rs:97-111`
* **Sorun:** Doğrudan `std::fs::write` kullanıldığı için yazım anında çökme veya elektrik kesintisinde dosya bozulabilir; `config::load` ise JSON ayrıştırma hatasını sessizce yutup tüm ayarları ve klasör listesini boş varsayılana sıfırlar. (Geçici dosyaya yazıp atomik `rename` yapılmalı.)

### [Orta] 10. Çıkış ve Güncellemede Aktif Eşitlemenin Yarım Kesilmesi
* **Konum:** `src-tauri/src/lib.rs:424`, `src/App.tsx:86-96`, `src/App.tsx:667-671`
* **Sorun:** Tepsi menüsünden "Çıkış" (`app.exit(0)`) veya güncelleme sonrası `relaunch()`, aktif eşitleme sürüyor mu diye kontrol etmiyor ve çalışan `rclone` alt sürecini düzgün sonlandırmıyor (`.lck` dosyası bırakabilir; `--max-lock 2m` sayesinde 2 dk sonra toparlanır).

### [Düşük] 11. Küçük Doğrulama, Arayüz ve Kod Kalitesi Bulguları
* **Yol normalizasyonu (`validate_pair`):** `src-tauri/src/lib.rs:33-73` `..` içeren yolları ve `storagebox:Belgeler` vs `storagebox:/Belgeler` farkını normalize etmiyor; Windows'ta `C:\` kökü `trim_end_matches` sonrası `C:` olup geçersiz sayılıyor ve büyük/küçük harf duyarsızlığı dikkate alınmıyor.
* **Port doğrulaması:** `src/App.tsx:556-564` port alanına `65535` üstü girildiğinde ham serde hatası dönüyor; `0` portu backend'de reddedilmiyor.
* **Duraklatılmışken manuel eşitleme göstergesi:** `src/App.tsx:40-41` ve `src-tauri/src/sync.rs:158-161` `paused` kontrolünü `running`'den önce yaptığı için, duraklatılmışken manuel "Şimdi eşitle" basıldığında başlık ve tepsi `"Eşitleniyor"` yerine `"Duraklatıldı"` göstermeye devam ediyor.
* **`--hidden` başlangıçta pencere parlaması:** `src-tauri/tauri.conf.json:13-21` üzerinde `"visible": false` olmadığı için otomatik başlangıçta pencere kısa bir an görünüp gizlenebilir.
* **Clippy uyarıları:** `cargo clippy` 5 adet küçük stil uyarısı bildiriyor (`src/sync.rs:502`, `src/sync.rs:610`, `src/watcher.rs:46`, `src/watcher.rs:111`, `src/lib.rs:461`).

---

## 5. Önerilen Düzeltme Önceliği

1. `setup_remote` içindeki `known_hosts` sessiz kapatma davranışını kaldırmak ve `pass` değerini komut satırı argümanı dışında iletmek.
2. `init_pair` içindeki `--resync` komutunu `--resync-mode newer` ile veri kaybına karşı güvenli hale getirmek.
3. `watcher` olay kaybını, `NeedsInit`/`Blocked` durum tutarsızlığını ve yeni uzak klasörde "Önizle" (`--dry-run`) hatasını düzeltmek.
4. `tauri.conf.json`'a sıkı bir CSP eklemek ve `validate_pair` + `rclone` argüman ayrımını (`--`) sertleştirmek.
5. Atomik `config.json` yazımı (`0600` izinli), UTF-8-güvenli çıktı okuma ve `~` yol genişletmesi eklemek.
