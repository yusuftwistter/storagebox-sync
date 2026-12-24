import type { LanguageSetting, PairState, ResolvedLang } from "./types";

export function resolveLang(setting: LanguageSetting | string | undefined): ResolvedLang {
  if (setting === "en") return "en";
  if (setting === "tr") return "tr";
  if (typeof navigator !== "undefined" && navigator.language?.toLowerCase().startsWith("en")) {
    return "en";
  }
  return "tr";
}

export function formatBytes(bytes: number, lang: ResolvedLang): string {
  if (!Number.isFinite(bytes) || bytes <= 0) return "0 B";
  const units = ["B", "KB", "MB", "GB", "TB"];
  let value = bytes;
  let idx = 0;
  while (value >= 1024 && idx < units.length - 1) {
    value /= 1024;
    idx++;
  }
  const decimals = idx >= 3 ? 2 : idx >= 2 ? 1 : 0;
  const formatted = value.toLocaleString(lang === "tr" ? "tr-TR" : "en-US", {
    minimumFractionDigits: decimals,
    maximumFractionDigits: decimals,
  });
  return `${formatted} ${units[idx]}`;
}

export function formatSpeed(bytesPerSec: number, lang: ResolvedLang): string {
  if (!Number.isFinite(bytesPerSec) || bytesPerSec <= 0) return "";
  const unit = lang === "tr" ? "sn" : "s";
  return `${formatBytes(bytesPerSec, lang)}/${unit}`;
}

export function formatEta(seconds: number | null, lang: ResolvedLang): string {
  if (seconds === null || !Number.isFinite(seconds) || seconds < 0) return "";
  const s = Math.round(seconds);
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const rem = s % 60;
  if (lang === "en") {
    if (h > 0) return `~${h}h ${m}m left`;
    if (m > 0) return `~${m}m ${rem}s left`;
    return `~${rem}s left`;
  }
  if (h > 0) return `~${h} sa ${m} dk kaldı`;
  if (m > 0) return `~${m} dk ${rem} sn kaldı`;
  return `~${rem} sn kaldı`;
}

export function formatFinishClock(seconds: number | null): string {
  if (seconds === null || !Number.isFinite(seconds) || seconds <= 0) return "";
  const target = new Date(Date.now() + seconds * 1000);
  const hh = String(target.getHours()).padStart(2, "0");
  const mm = String(target.getMinutes()).padStart(2, "0");
  return `~${hh}:${mm}`;
}

export function formatCount(n: number, lang: ResolvedLang): string {
  return n.toLocaleString(lang === "tr" ? "tr-TR" : "en-US");
}

export interface Strings {
  stateLabels: Record<PairState, string>;
  phaseLabels: Record<string, string>;
  overall: {
    loading: string;
    syncing: string;
    paused: string;
    offline: string;
    error: string;
    blocked: string;
    needsInit: string;
    noFolders: string;
    upToDate: string;
  };
  topbar: {
    pause: string;
    resume: string;
    syncNow: string;
    syncing: string;
    stop: string;
    stopConfirm: string;
  };
  tabs: {
    pairs: string;
    remote: string;
    settings: string;
    logs: string;
  };
  updateBanner: {
    ready: string;
    downloading: string;
    updateNow: string;
    later: string;
    busyError: string;
    installFailed: string;
  };
  offlineBanner: {
    reconnecting: (attempts: number, secs: number | null) => string;
    manualOnly: string;
    reconnectNow: string;
  };
  modal: {
    confirmTitle: string;
    cancel: string;
    confirm: string;
  };
  dismissError: string;
  pairs: {
    emptyPrefix: string;
    emptyTabName: string;
    emptySuffix: string;
    working: string;
    lastSync: string;
    neverSynced: string;
    preview: string;
    startInit: string;
    confirmDeletes: string;
    confirmDeletesPrompt: (name: string) => string;
    retry: string;
    syncNow: string;
    stopSync: string;
    autoSync: string;
    remove: string;
    removeConfirm: (name: string) => string;
    addTitle: string;
    localFolder: string;
    localPlaceholder: string;
    choose: string;
    remotePath: string;
    displayName: string;
    displayPlaceholder: string;
    add: string;
    previewTitle: string;
    errorTitle: string;
    previewHint: string;
    errorHint: string;
    noChanges: string;
    close: string;
    filesLabel: string;
    listedLabel: string;
    errorsLabel: string;
    activeFiles: string;
    etaFinish: string;
  };
  remote: {
    title: string;
    hint: string;
    name: string;
    nameLocked: string;
    host: string;
    port: string;
    user: string;
    authMethod: string;
    sshKeyRecommended: string;
    password: string;
    privateKeyFile: string;
    choose: string;
    storageBoxPassword: string;
    keepPasswordPlaceholder: string;
    enterPasswordPlaceholder: string;
    keyHint: string;
    passwordHint: string;
    testing: string;
    saveAndTest: string;
  };
  settings: {
    syncSection: string;
    interval: string;
    minutesUnit: string;
    maxDelete: string;
    transfers: string;
    transfersHint: string;
    rclonePath: string;
    autoDetect: string;
    detecting: string;
    browse: string;
    detectedPath: (path: string) => string;
    extraExcludes: string;
    extraExcludesPlaceholder: string;
    watchChanges: string;
    autoReconnect: string;
    reconnectInterval: string;
    secondsUnit: string;
    syncHintPrefix: string;
    saved: string;
    save: string;
    checking: string;
    notFound: string;
    systemSection: string;
    language: string;
    langAuto: string;
    autostart: string;
    trayHint: string;
    checkingUpdates: string;
    checkUpdates: string;
    upToDate: (ver: string) => string;
    newVersionConfirm: (ver: string) => string;
    syncRunningUpdateWait: string;
    downloadingVersion: (ver: string) => string;
    versionReady: (ver: string) => string;
    checkFailed: (err: string) => string;
  };
  logs: {
    searchPlaceholder: string;
    clear: string;
    empty: string;
  };
  server: {
    badge: string;
    logout: string;
    loginTitle: string;
    loginHint: string;
    passwordLabel: string;
    passwordPlaceholder: string;
    loginBtn: string;
    loggingIn: string;
    wrongPassword: string;
    noPasswordWarn: string;
    networkTitle: string;
    networkHint: string;
    bindMode: string;
    bindLocal: string;
    bindAll: string;
    bindCustom: string;
    bindIpLabel: string;
    portLabel: string;
    saveNetwork: string;
    networkSavedRestart: string;
    networkAppliedNow: string;
    firewallScopeLabel: string;
    fwLocalVpn: string;
    fwLocal: string;
    fwVpn: string;
    fwAny: string;
    fwNone: string;
    activeListeningLabel: string;
    accessUrlsLabel: string;
    copyUrl: string;
    copied: string;
    serviceTitle: string;
    serviceActiveBadge: string;
    serviceForegroundBadge: string;
    serviceInstalledStoppedBadge: string;
    serviceHint: string;
    installServiceBtn: string;
    installingService: string;
    uninstallServiceBtn: string;
    uninstallServiceConfirm: string;
    serviceHandoffNote: string;
    uptimeLabel: string;
    downloadLog: string;
    authTitle: string;
    authEnabledHint: string;
    authDisabledHint: string;
    newPasswordLabel: string;
    newPasswordPlaceholder: string;
    setPasswordBtn: string;
    clearPasswordBtn: string;
    clearPasswordConfirm: string;
    passwordUpdated: string;
    passwordCleared: string;
    configDirLabel: string;
    browseTitleDir: string;
    browseTitleFile: string;
    browseUp: string;
    browseSelectCurrent: string;
    browseEmpty: string;
    browseLoading: string;
    updateChannelNote: string;
    downloadUpdate: string;
    serverUpdateReady: string;
    checkServerUpdates: string;
    installServerUpdateNow: string;
    installingServerUpdate: string;
    restartingServer: string;
    restartTimeout: string;
    releaseNotes: string;
    confirmServerUpdate: (ver: string) => string;
    cliUpdateHint: string;
    serverDisconnected: string;
    reconnectServerNow: string;
  };
}

export const STRINGS: Record<ResolvedLang, Strings> = {
  tr: {
    stateLabels: {
      idle: "Bekliyor",
      syncing: "Eşitleniyor",
      ok: "Güncel",
      error: "Hata",
      offline: "Çevrimdışı",
      needs_init: "İlk eşitleme gerekli",
      blocked: "Onay bekliyor",
    },
    phaseLabels: {
      listing: "Listeleniyor",
      transferring: "Aktarılıyor",
      finalizing: "Son kontrol yapılıyor",
    },
    overall: {
      loading: "Yükleniyor",
      syncing: "Eşitleniyor",
      paused: "Duraklatıldı",
      offline: "Çevrimdışı",
      error: "Sorun var",
      blocked: "Onay bekliyor",
      needsInit: "Kurulum bekliyor",
      noFolders: "Klasör yok",
      upToDate: "Güncel",
    },
    topbar: {
      pause: "Duraklat",
      resume: "Devam et",
      syncNow: "Şimdi eşitle",
      syncing: "Eşitleniyor…",
      stop: "Durdur",
      stopConfirm: "Devam eden eşitleme durdurulsun mu?",
    },
    tabs: {
      pairs: "Klasörler",
      remote: "Bağlantı",
      settings: "Ayarlar",
      logs: "Kayıtlar",
    },
    updateBanner: {
      ready: "Yeni sürüm hazır:",
      downloading: "İndiriliyor…",
      updateNow: "Şimdi güncelle",
      later: "Sonra",
      busyError: "Eşitleme sürerken güncelleme kurulamaz. Bitmesini bekle.",
      installFailed: "Güncelleme kurulamadı:",
    },
    offlineBanner: {
      reconnecting: (attempts, secs) => {
        if (secs === null) {
          return "Storage Box çevrimdışı — bağlantı kontrol ediliyor…";
        }
        const att = attempts > 0 ? `${attempts}. deneme · ` : "";
        return `Storage Box çevrimdışı — otomatik yeniden bağlanılıyor (${att}sonraki kontrol: ${secs} sn)`;
      },
      manualOnly: "Storage Box çevrimdışı — otomatik yeniden bağlanma kapalı.",
      reconnectNow: "Şimdi yeniden bağlan",
    },
    modal: {
      confirmTitle: "Onay",
      cancel: "İptal",
      confirm: "Onayla",
    },
    dismissError: "Kapatmak için tıkla",
    pairs: {
      emptyPrefix: "Henüz eşitlenen klasör yok. Önce ",
      emptyTabName: "Bağlantı",
      emptySuffix: " sekmesinden Storage Box bağlantısını kur, sonra aşağıdan bir klasör ekle.",
      working: "Çalışıyor…",
      lastSync: "Son eşitleme:",
      neverSynced: "Henüz eşitlenmedi",
      preview: "Önizle",
      startInit: "İlk eşitlemeyi başlat",
      confirmDeletes: "Silmeyi onayla",
      confirmDeletesPrompt: (name) =>
        `"${name}" klasöründe silinen dosyalar karşı tarafta da silinecek. Silmeleri bilerek yaptıysan onayla. Emin değilsen Kayıtlar sekmesinden hangi dosyaların silineceğine bak.`,
      retry: "Tekrar dene",
      syncNow: "Şimdi eşitle",
      stopSync: "Durdur",
      autoSync: "Otomatik eşitle",
      remove: "Kaldır",
      removeConfirm: (name) => `"${name}" eşitlemeden kaldırılsın mı? Hiçbir dosya silinmez.`,
      addTitle: "Klasör ekle",
      localFolder: "Yerel klasör",
      localPlaceholder: "/home/kullanici/Belgeler",
      choose: "Seç",
      remotePath: "Uzak konum",
      displayName: "Görünen ad",
      displayPlaceholder: "Belgeler",
      add: "Ekle",
      previewTitle: "Önizleme",
      errorTitle: "Hata",
      previewHint:
        "Aşağıda ilk eşitlemede yapılacak işlemler var. Hiçbir dosya değiştirilmedi. İlk eşitleme iki taraftaki dosyaları birleştirir ve aynı adlı dosyalardan daha yeni olanı korur. Hiçbir dosya silinmez.",
      errorHint: "İşlem tamamlanamadı. Ayrıntılar aşağıda.",
      noChanges: "Değişiklik yok.",
      close: "Kapat",
      filesLabel: "dosya",
      listedLabel: "öğe listelendi",
      errorsLabel: "hata",
      activeFiles: "Aktarılan dosyalar",
      etaFinish: "bitiş",
    },
    remote: {
      title: "Storage Box bağlantısı (SFTP)",
      hint: "Bağlantı rclone ayarlarına kaydedilir ve tüm trafik SSH ile şifrelenir.",
      name: "Bağlantı adı",
      nameLocked: "Eşitlenen klasörler bu adı kullandığı için değiştirilemez",
      host: "Sunucu",
      port: "Port",
      user: "Kullanıcı adı",
      authMethod: "Giriş yöntemi",
      sshKeyRecommended: "SSH anahtarı (önerilen)",
      password: "Şifre",
      privateKeyFile: "Özel anahtar dosyası",
      choose: "Seç",
      storageBoxPassword: "Storage Box şifresi",
      keepPasswordPlaceholder: "Kayıtlı şifreyi korumak için boş bırak",
      enterPasswordPlaceholder: "Şifreni gir",
      keyHint:
        "Açık anahtarın (.pub) Hetzner panelindeki SSH keys bölümüne eklenmiş olmalı. Diskte şifre tutulmaz.",
      passwordHint:
        "Şifre bu uygulamanın ayarlarına yazılmaz; rclone ayar dosyasında gizlenmiş (obscured) biçimde saklanır. Bu gerçek bir şifreleme değildir, daha güvenli seçenek SSH anahtarıdır.",
      testing: "Test ediliyor…",
      saveAndTest: "Kaydet ve test et",
    },
    settings: {
      syncSection: "Eşitleme",
      interval: "Otomatik eşitleme aralığı",
      minutesUnit: "dakika",
      maxDelete: "Onaysız silme sınırı (%)",
      transfers: "Eşzamanlı aktarım sayısı",
      transfersHint: "Çok sayıda küçük dosya için 8 veya 16 önerilir.",
      rclonePath: "rclone yolu (boş bırakılırsa otomatik bulunur)",
      autoDetect: "Otomatik bul",
      detecting: "Aranıyor…",
      browse: "Seç",
      detectedPath: (p) => `Bulundu: ${p}`,
      extraExcludes: "Ek hariç tutulan desenler (her satıra bir desen)",
      extraExcludesPlaceholder: "node_modules/**\n.git/**\ndesktop.ini",
      watchChanges: "Dosya değiştiğinde otomatik eşitle (5 sn bekleme ile)",
      autoReconnect: "Sunucu çevrimdışı olunca otomatik yeniden bağlan",
      reconnectInterval: "Yeniden bağlanma kontrol aralığı",
      secondsUnit: "sn",
      syncHintPrefix:
        "Bir eşitlemede dosyaların bu oranından fazlası silinecekse işlem durur ve senden onay ister. Varsayılan olarak /.ssh/**, Thumbs.db, .directory ve geçici dosyalar hariç tutulur. rclone:",
      saved: "Kaydedildi ✓",
      save: "Kaydet",
      checking: "Kontrol ediliyor…",
      notFound: "Bulunamadı:",
      systemSection: "Sistem",
      language: "Dil / Language",
      langAuto: "Sistem dili (Otomatik)",
      autostart: "Bilgisayar açılınca arka planda başlat",
      trayHint:
        "Pencereyi kapatınca uygulama sistem tepsisinde çalışmaya devam eder. Tamamen kapatmak için tepsi menüsünden Çıkış'ı seç.",
      checkingUpdates: "Kontrol ediliyor…",
      checkUpdates: "Güncellemeleri kontrol et",
      upToDate: (ver) => (ver ? `Uygulama güncel (v${ver}).` : "Uygulama güncel."),
      newVersionConfirm: (ver) => `Yeni sürüm bulundu (v${ver}). İndirip kurulsun mu?`,
      syncRunningUpdateWait: "Eşitleme sürüyor, bitince tekrar dene.",
      downloadingVersion: (ver) => `v${ver} indiriliyor…`,
      versionReady: (ver) => `v${ver} hazır.`,
      checkFailed: (err) => `Kontrol edilemedi: ${err}`,
    },
    logs: {
      searchPlaceholder: "Kayıtlarda ara…",
      clear: "Temizle",
      empty: "Kayıt yok.",
    },
    server: {
      badge: "Sunucu",
      logout: "Çıkış",
      loginTitle: "Web Paneli Girişi",
      loginHint: "Devam etmek için yönetici şifresini gir.",
      passwordLabel: "Şifre",
      passwordPlaceholder: "Yönetici şifresi",
      loginBtn: "Giriş yap",
      loggingIn: "Giriş yapılıyor…",
      wrongPassword: "Şifre hatalı.",
      noPasswordWarn:
        "Bu sunucuya uzaktan bağlanıyorsun ve panel şifresi henüz ayarlanmamış. Güvenlik için Ayarlar sekmesinden bir giriş şifresi belirle.",
      networkTitle: "Ağ Erişimi (Web Paneli)",
      networkHint:
        "Yerel kullanım / Reverse Proxy için 127.0.0.1, NetBird / Tailscale / LAN erişimi için 0.0.0.0 (veya özel arayüz IP'si) seç.",
      bindMode: "Erişim modu",
      bindLocal: "Sadece bu sunucu (127.0.0.1)",
      bindAll: "Tüm arayüzler — NetBird / VPN / LAN (0.0.0.0)",
      bindCustom: "Özel IP adresi",
      bindIpLabel: "Dinleme IP adresi",
      portLabel: "Port",
      saveNetwork: "Kaydet ve hemen uygula",
      networkSavedRestart: "Kaydedildi ✓ Değişikliğin etkili olması için servisi yeniden başlat.",
      networkAppliedNow: "Ağ ayarı anında uygulandı ✓",
      firewallScopeLabel: "Windows Güvenlik Duvarı izni",
      fwLocalVpn: "Yerel ağ + VPN / NetBird (önerilen)",
      fwLocal: "Yalnızca Yerel ağ (LocalSubnet)",
      fwVpn: "Yalnızca VPN / NetBird (100.64.0.0/10)",
      fwAny: "Tüm IP adresleri (Any)",
      fwNone: "Elle yönet (Firewall kuralı ekleme)",
      activeListeningLabel: "Aktif dinleme:",
      accessUrlsLabel: "Erişim adresleri:",
      copyUrl: "Kopyala",
      copied: "Kopyalandı ✓",
      serviceTitle: "Arka Plan Servisi (Oturumsuz 7/24)",
      serviceActiveBadge: "Servis aktif (7/24)",
      serviceForegroundBadge: "Ön planda çalışıyor (Servis kurulu değil)",
      serviceInstalledStoppedBadge: "Servis kurulu (durmuş)",
      serviceHint:
        "Windows Hizmeti (Session 0) veya Linux systemd olarak kurduğunuzda sunucu yeniden başlasa ve kimse oturum açmasa bile arka planda 7/24 çalışır.",
      installServiceBtn: "Servis olarak kur ve başlat",
      installingService: "Kuruluyor…",
      uninstallServiceBtn: "Servisi kaldır",
      uninstallServiceConfirm: "Arka plan servisi kaldırılsın mı?",
      serviceHandoffNote: "Servis kuruldu, arka plan servisine geçiliyor — sayfa birkaç saniye içinde otomatik bağlanacak…",
      uptimeLabel: "Çalışma süresi:",
      downloadLog: "Log indir",
      authTitle: "Panel Güvenliği (Şifre)",
      authEnabledHint: "Web paneli şifre ile korunuyor. Yeni şifre belirleyebilir veya korumayı kaldırabilirsin.",
      authDisabledHint: "Şu an şifre koruması kapalı. NetBird veya LAN üzerinden erişiyorsan şifre belirlemen önerilir.",
      newPasswordLabel: "Yeni şifre (en az 4 karakter)",
      newPasswordPlaceholder: "Yeni yönetici şifresi",
      setPasswordBtn: "Şifreyi kaydet",
      clearPasswordBtn: "Şifreyi kaldır",
      clearPasswordConfirm: "Web paneli şifre koruması kaldırılsın mı?",
      passwordUpdated: "Şifre güncellendi ✓",
      passwordCleared: "Şifre koruması kaldırıldı.",
      configDirLabel: "Ayar klasörü:",
      browseTitleDir: "Sunucuda klasör seç",
      browseTitleFile: "Sunucuda dosya seç",
      browseUp: "Üst klasör",
      browseSelectCurrent: "Bu klasörü seç",
      browseEmpty: "Klasör boş.",
      browseLoading: "Yükleniyor…",
      updateChannelNote: "Sunucu sürümü masaüstü uygulamasından ayrı kanaldan (server-v*) güncellenir.",
      downloadUpdate: "Sürümü indir",
      serverUpdateReady: "Yeni sunucu sürümü hazır:",
      checkServerUpdates: "Sunucu güncellemelerini kontrol et",
      installServerUpdateNow: "Şimdi güncelle",
      installingServerUpdate: "İndiriliyor ve doğrulanıyor…",
      restartingServer: "Sunucu yeniden başlatılıyor, yeniden bağlanılıyor…",
      restartTimeout: "Sunucu henüz yanıt vermedi; birkaç saniye sonra sayfayı yenileyin.",
      releaseNotes: "Sürüm notları",
      confirmServerUpdate: (ver) =>
        `Storage Box Sync Server v${ver} indirilsin, SHA-256 ile doğrulansın ve servis otomatik yeniden başlatılsın mı?`,
      cliUpdateHint: "RDP / SSH komut satırından güncelleme ve kontrol:",
      serverDisconnected: "Sunucu bağlantısı kesildi — otomatik yeniden bağlanılıyor…",
      reconnectServerNow: "Şimdi bağlan",
    },
  },
  en: {
    stateLabels: {
      idle: "Idle",
      syncing: "Syncing",
      ok: "Up to date",
      error: "Error",
      offline: "Offline",
      needs_init: "Initial sync required",
      blocked: "Needs approval",
    },
    phaseLabels: {
      listing: "Listing files",
      transferring: "Transferring",
      finalizing: "Finalizing",
    },
    overall: {
      loading: "Loading",
      syncing: "Syncing",
      paused: "Paused",
      offline: "Offline",
      error: "Error",
      blocked: "Needs approval",
      needsInit: "Setup required",
      noFolders: "No folders",
      upToDate: "Up to date",
    },
    topbar: {
      pause: "Pause",
      resume: "Resume",
      syncNow: "Sync now",
      syncing: "Syncing…",
      stop: "Stop",
      stopConfirm: "Stop the running sync?",
    },
    tabs: {
      pairs: "Folders",
      remote: "Connection",
      settings: "Settings",
      logs: "Logs",
    },
    updateBanner: {
      ready: "New version available:",
      downloading: "Downloading…",
      updateNow: "Update now",
      later: "Later",
      busyError: "Cannot install update while syncing. Wait for it to finish.",
      installFailed: "Could not install update:",
    },
    offlineBanner: {
      reconnecting: (attempts, secs) => {
        if (secs === null) {
          return "Storage Box offline — checking connection…";
        }
        const att = attempts > 0 ? `attempt #${attempts} · ` : "";
        return `Storage Box offline — reconnecting automatically (${att}next check in ${secs}s)`;
      },
      manualOnly: "Storage Box offline — automatic reconnect is disabled.",
      reconnectNow: "Reconnect now",
    },
    modal: {
      confirmTitle: "Confirmation",
      cancel: "Cancel",
      confirm: "Confirm",
    },
    dismissError: "Click to dismiss",
    pairs: {
      emptyPrefix: "No synced folders yet. First set up your Storage Box in the ",
      emptyTabName: "Connection",
      emptySuffix: " tab, then add a folder below.",
      working: "Working…",
      lastSync: "Last sync:",
      neverSynced: "Not synced yet",
      preview: "Preview",
      startInit: "Start initial sync",
      confirmDeletes: "Approve deletions",
      confirmDeletesPrompt: (name) =>
        `Deleted files in "${name}" will also be deleted on the other side. Confirm only if deletions were intentional. Check the Logs tab if unsure.`,
      retry: "Retry",
      syncNow: "Sync now",
      stopSync: "Stop",
      autoSync: "Auto sync",
      remove: "Remove",
      removeConfirm: (name) => `Remove "${name}" from sync? No files will be deleted.`,
      addTitle: "Add folder",
      localFolder: "Local folder",
      localPlaceholder: "/home/user/Documents",
      choose: "Browse",
      remotePath: "Remote path",
      displayName: "Display name",
      displayPlaceholder: "Documents",
      add: "Add",
      previewTitle: "Preview",
      errorTitle: "Error",
      previewHint:
        "Below are the actions planned for the initial sync. No files have been modified. Initial sync merges both sides, keeping newer files on conflicts. No files are deleted.",
      errorHint: "Operation failed. Details below.",
      noChanges: "No changes.",
      close: "Close",
      filesLabel: "files",
      listedLabel: "items listed",
      errorsLabel: "errors",
      activeFiles: "Active transfers",
      etaFinish: "ETA",
    },
    remote: {
      title: "Storage Box connection (SFTP)",
      hint: "Saved in rclone config; all traffic is encrypted over SSH.",
      name: "Remote name",
      nameLocked: "Cannot be changed while folders use this remote",
      host: "Host",
      port: "Port",
      user: "Username",
      authMethod: "Authentication",
      sshKeyRecommended: "SSH key (recommended)",
      password: "Password",
      privateKeyFile: "Private key file",
      choose: "Browse",
      storageBoxPassword: "Storage Box password",
      keepPasswordPlaceholder: "Leave empty to keep saved password",
      enterPasswordPlaceholder: "Enter password",
      keyHint:
        "Your public key (.pub) must be added under SSH keys in the Hetzner panel. No password is stored on disk.",
      passwordHint:
        "Password is not saved in this app's config; it is stored obscured in rclone.conf. This is not strong encryption — SSH key is recommended.",
      testing: "Testing…",
      saveAndTest: "Save & test",
    },
    settings: {
      syncSection: "Sync",
      interval: "Auto-sync interval",
      minutesUnit: "minutes",
      maxDelete: "Unattended delete limit (%)",
      transfers: "Parallel transfers",
      transfersHint: "8 or 16 is recommended for folders with many small files.",
      rclonePath: "rclone binary path (auto-detected if left empty)",
      autoDetect: "Auto-detect",
      detecting: "Detecting…",
      browse: "Browse",
      detectedPath: (p) => `Found: ${p}`,
      extraExcludes: "Extra exclude patterns (one per line)",
      extraExcludesPlaceholder: "node_modules/**\n.git/**\ndesktop.ini",
      watchChanges: "Auto-sync on file changes (5s debounce)",
      autoReconnect: "Automatically reconnect when server goes offline",
      reconnectInterval: "Reconnect check interval",
      secondsUnit: "s",
      syncHintPrefix:
        "If more than this percentage of files would be deleted in one run, sync pauses for your approval. /.ssh/**, Thumbs.db, .directory and temp files are excluded by default. rclone:",
      saved: "Saved ✓",
      save: "Save",
      checking: "Checking…",
      notFound: "Not found:",
      systemSection: "System",
      language: "Language / Dil",
      langAuto: "System default (Auto)",
      autostart: "Start in background on login",
      trayHint:
        "Closing the window keeps the app running in the system tray. Choose Quit from the tray menu to exit completely.",
      checkingUpdates: "Checking…",
      checkUpdates: "Check for updates",
      upToDate: (ver) => (ver ? `App is up to date (v${ver}).` : "App is up to date."),
      newVersionConfirm: (ver) => `New version available (v${ver}). Download and install?`,
      syncRunningUpdateWait: "Sync is in progress, try again when finished.",
      downloadingVersion: (ver) => `Downloading v${ver}…`,
      versionReady: (ver) => `v${ver} ready.`,
      checkFailed: (err) => `Check failed: ${err}`,
    },
    logs: {
      searchPlaceholder: "Search logs…",
      clear: "Clear",
      empty: "No logs yet.",
    },
    server: {
      badge: "Server",
      logout: "Sign out",
      loginTitle: "Web Panel Sign In",
      loginHint: "Enter the administrator password to continue.",
      passwordLabel: "Password",
      passwordPlaceholder: "Administrator password",
      loginBtn: "Sign in",
      loggingIn: "Signing in…",
      wrongPassword: "Incorrect password.",
      noPasswordWarn:
        "You are accessing this server remotely without a panel password. Set a password in the Settings tab for security.",
      networkTitle: "Network Access (Web Panel)",
      networkHint:
        "Use 127.0.0.1 for localhost / Reverse Proxy, or 0.0.0.0 (or a specific interface IP) for NetBird / Tailscale / LAN access.",
      bindMode: "Access mode",
      bindLocal: "Localhost only (127.0.0.1)",
      bindAll: "All interfaces — NetBird / VPN / LAN (0.0.0.0)",
      bindCustom: "Custom IP address",
      bindIpLabel: "Bind IP address",
      portLabel: "Port",
      saveNetwork: "Save & apply now",
      networkSavedRestart: "Saved ✓ Restart the service for the new address/port to take effect.",
      networkAppliedNow: "Network settings applied immediately ✓",
      firewallScopeLabel: "Windows Firewall rule",
      fwLocalVpn: "LAN + VPN / NetBird (recommended)",
      fwLocal: "LAN only (LocalSubnet)",
      fwVpn: "VPN / NetBird only (100.64.0.0/10)",
      fwAny: "Any IP address (Any)",
      fwNone: "Manual (do not add firewall rule)",
      activeListeningLabel: "Active listener:",
      accessUrlsLabel: "Access URLs:",
      copyUrl: "Copy",
      copied: "Copied ✓",
      serviceTitle: "Background Service (Headless 24/7)",
      serviceActiveBadge: "Service running (24/7)",
      serviceForegroundBadge: "Running in foreground (not installed as service)",
      serviceInstalledStoppedBadge: "Service installed (stopped)",
      serviceHint:
        "Installing as a Windows Service (Session 0) or Linux systemd unit keeps sync running 24/7 across reboots without any user logged in.",
      installServiceBtn: "Install & start service",
      installingService: "Installing…",
      uninstallServiceBtn: "Uninstall service",
      uninstallServiceConfirm: "Uninstall the background service?",
      serviceHandoffNote: "Service installed, handing off to background service — reconnecting shortly…",
      uptimeLabel: "Uptime:",
      downloadLog: "Download log",
      authTitle: "Panel Security (Password)",
      authEnabledHint: "Web panel is protected by a password. You can change or remove it below.",
      authDisabledHint: "Password protection is currently off. Setting a password is recommended when exposing over NetBird or LAN.",
      newPasswordLabel: "New password (at least 4 characters)",
      newPasswordPlaceholder: "New admin password",
      setPasswordBtn: "Save password",
      clearPasswordBtn: "Remove password",
      clearPasswordConfirm: "Remove web panel password protection?",
      passwordUpdated: "Password updated ✓",
      passwordCleared: "Password protection removed.",
      configDirLabel: "Config directory:",
      browseTitleDir: "Select folder on server",
      browseTitleFile: "Select file on server",
      browseUp: "Up",
      browseSelectCurrent: "Select this folder",
      browseEmpty: "Folder is empty.",
      browseLoading: "Loading…",
      updateChannelNote: "Server edition uses its own independent release channel (server-v*).",
      downloadUpdate: "Download release",
      serverUpdateReady: "New server version available:",
      checkServerUpdates: "Check server updates",
      installServerUpdateNow: "Update now",
      installingServerUpdate: "Downloading & verifying…",
      restartingServer: "Restarting server, reconnecting…",
      restartTimeout: "Server has not responded yet; please reload the page in a few seconds.",
      releaseNotes: "Release notes",
      confirmServerUpdate: (ver) =>
        `Download Storage Box Sync Server v${ver}, verify SHA-256, and automatically restart the service?`,
      cliUpdateHint: "Update & manage from RDP / SSH command line:",
      serverDisconnected: "Lost connection to server — reconnecting automatically…",
      reconnectServerNow: "Reconnect now",
    },
  },
};
