import { useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { getVersion } from "@tauri-apps/api/app";
import { listen } from "@tauri-apps/api/event";
import { open } from "@tauri-apps/plugin-dialog";
import {
  disable as disableAutostart,
  enable as enableAutostart,
  isEnabled as isAutostartEnabled,
} from "@tauri-apps/plugin-autostart";
import { check } from "@tauri-apps/plugin-updater";
import { relaunch } from "@tauri-apps/plugin-process";
import type {
  Config,
  LogLine,
  PairState,
  PairStatus,
  RemoteConfig,
  Snapshot,
  SyncPair,
} from "./types";
import "./App.css";

type Tab = "pairs" | "remote" | "settings" | "logs";
type Call = <T>(cmd: string, args?: Record<string, unknown>) => Promise<T | undefined>;

const MAX_LOGS = 1000;

const STATE_LABELS: Record<PairState, string> = {
  idle: "Bekliyor",
  syncing: "Eşitleniyor",
  ok: "Güncel",
  error: "Hata",
  offline: "Çevrimdışı",
  needs_init: "İlk eşitleme gerekli",
  blocked: "Onay bekliyor",
};

function overall(snapshot: Snapshot | null): { label: string; tone: string } {
  if (!snapshot) return { label: "Yükleniyor", tone: "muted" };
  if (snapshot.running) return { label: "Eşitleniyor", tone: "busy" };
  if (snapshot.paused) return { label: "Duraklatıldı", tone: "muted" };
  const states = Object.values(snapshot.pairs).map((s) => s.state);
  if (states.includes("offline")) return { label: "Çevrimdışı", tone: "warn" };
  if (states.includes("error")) return { label: "Sorun var", tone: "bad" };
  if (states.includes("blocked")) return { label: "Onay bekliyor", tone: "warn" };
  if (states.includes("needs_init"))
    return { label: "Kurulum bekliyor", tone: "warn" };
  if (states.length === 0) return { label: "Klasör yok", tone: "muted" };
  return { label: "Güncel", tone: "good" };
}

function errorText(err: unknown): string {
  return typeof err === "string" ? err : String(err);
}

function basename(path: string): string {
  return path.replace(/[\\/]+$/, "").split(/[\\/]/).pop() ?? path;
}

export default function App() {
  const [tab, setTab] = useState<Tab>("pairs");
  const [config, setConfig] = useState<Config | null>(null);
  const [snapshot, setSnapshot] = useState<Snapshot | null>(null);
  const [logs, setLogs] = useState<LogLine[]>([]);
  const [error, setError] = useState<string | null>(null);
  const [availableUpdate, setAvailableUpdate] = useState<Awaited<ReturnType<typeof check>> | null>(null);
  const [installingUpdate, setInstallingUpdate] = useState(false);
  const [appVersion, setAppVersion] = useState("");
  const pendingLogs = useRef<LogLine[]>([]);

  useEffect(() => {
    const runCheck = () => {
      check()
        .then((u) => {
          if (u) setAvailableUpdate(u);
        })
        .catch((err) => setError(`Güncelleme denetlenemedi: ${errorText(err)}`));
    };
    const initial = window.setTimeout(runCheck, 5000);
    const periodic = window.setInterval(runCheck, 6 * 60 * 60 * 1000);
    return () => {
      window.clearTimeout(initial);
      window.clearInterval(periodic);
    };
  }, []);

  async function installBannerUpdate() {
    if (!availableUpdate) return;
    if (snapshot?.running) {
      setError("Eşitleme sürerken güncelleme kurulamaz. Bitmesini bekle.");
      return;
    }
    setInstallingUpdate(true);
    try {
      await availableUpdate.downloadAndInstall();
      await relaunch();
    } catch (err) {
      setError(`Güncelleme kurulamadı: ${errorText(err)}`);
      setInstallingUpdate(false);
    }
  }

  useEffect(() => {
    getVersion().then(setAppVersion).catch(() => {});
    invoke<Config>("get_config").then(setConfig).catch((e) => setError(errorText(e)));
    invoke<Snapshot>("get_state").then(setSnapshot).catch(() => {});
    invoke<LogLine[]>("get_logs").then(setLogs).catch(() => {});
    const unlistenState = listen<Snapshot>("state", (e) => setSnapshot(e.payload));
    const unlistenLog = listen<LogLine>("log", (e) => {
      pendingLogs.current.push(e.payload);
    });
    // rclone can emit thousands of lines per second; batch them into one render.
    const flush = window.setInterval(() => {
      if (pendingLogs.current.length === 0) return;
      const batch = pendingLogs.current;
      pendingLogs.current = [];
      setLogs((prev) => [...prev, ...batch].slice(-MAX_LOGS));
    }, 250);
    return () => {
      window.clearInterval(flush);
      unlistenState.then((f) => f());
      unlistenLog.then((f) => f());
    };
  }, []);

  const status = overall(snapshot);

  const call: Call = async <T,>(cmd: string, args?: Record<string, unknown>) => {
    setError(null);
    try {
      return await invoke<T>(cmd, args);
    } catch (err) {
      setError(errorText(err));
      return undefined;
    }
  };

  const applyConfig = async (pending: Promise<Config | undefined>) => {
    const next = await pending;
    if (next) setConfig(next);
    return next;
  };

  return (
    <div className="app">
      <header className="topbar">
        <div className="brand">
          <img className="logo" src="/logo.svg" alt="" />
          <div>
            <h1>Storage Box Sync</h1>
            <span className="subtitle">
              <span className={`dot ${status.tone}`} />
              {status.label}
              {appVersion && <span> · v{appVersion}</span>}
            </span>
          </div>
        </div>
        <div className="actions">
          <button
            className="ghost"
            disabled={!snapshot}
            onClick={() => call("set_paused", { paused: !snapshot?.paused })}
          >
            {snapshot?.paused ? "Devam et" : "Duraklat"}
          </button>
          <button
            className="primary"
            disabled={!snapshot || snapshot.running}
            onClick={() => call("sync_now", { id: null })}
          >
            {snapshot?.running ? "Eşitleniyor…" : "Şimdi eşitle"}
          </button>
        </div>
      </header>

      <nav className="tabs">
        {(
          [
            ["pairs", "Klasörler"],
            ["remote", "Bağlantı"],
            ["settings", "Ayarlar"],
            ["logs", "Kayıtlar"],
          ] as [Tab, string][]
        ).map(([id, label]) => (
          <button
            key={id}
            className={tab === id ? "tab active" : "tab"}
            onClick={() => setTab(id)}
          >
            {label}
          </button>
        ))}
      </nav>

      {availableUpdate && (
        <div className="banner update">
          <span>
            Yeni sürüm hazır: <b>v{availableUpdate.version}</b>
          </span>
          <div className="actions">
            <button
              className="primary"
              disabled={installingUpdate}
              onClick={installBannerUpdate}
            >
              {installingUpdate ? "İndiriliyor…" : "Şimdi güncelle"}
            </button>
            <button
              className="ghost"
              disabled={installingUpdate}
              onClick={() => setAvailableUpdate(null)}
            >
              Sonra
            </button>
          </div>
        </div>
      )}

      {error && (
        <div className="banner bad" onClick={() => setError(null)} title="Kapatmak için tıkla">
          <pre>{error}</pre>
        </div>
      )}

      <main className="content">
        {config && tab === "pairs" && (
          <PairsTab
            config={config}
            snapshot={snapshot}
            call={call}
            applyConfig={applyConfig}
          />
        )}
        {config && tab === "remote" && (
          <RemoteTab config={config} onConfig={setConfig} />
        )}
        {config && tab === "settings" && (
          <SettingsTab config={config} call={call} applyConfig={applyConfig} />
        )}
        {tab === "logs" && (
          <LogsTab
            logs={logs}
            onClear={async () => {
              await call("clear_logs");
              pendingLogs.current = [];
              setLogs([]);
            }}
          />
        )}
      </main>
    </div>
  );
}

function PairsTab({
  config,
  snapshot,
  call,
  applyConfig,
}: {
  config: Config;
  snapshot: Snapshot | null;
  call: Call;
  applyConfig: (p: Promise<Config | undefined>) => Promise<Config | undefined>;
}) {
  const [local, setLocal] = useState("");
  const [remote, setRemote] = useState("");
  const [name, setName] = useState("");
  const [preview, setPreview] = useState<{
    pair: SyncPair;
    output: string;
    ok: boolean;
  } | null>(null);
  const [busy, setBusy] = useState<string | null>(null);

  async function pickLocal() {
    const dir = await open({ directory: true, multiple: false });
    if (typeof dir !== "string") return;
    setLocal(dir);
    if (!remote) setRemote(`${config.remote.name}:${basename(dir)}`);
    if (!name) setName(basename(dir));
  }

  async function addPair() {
    const next = await applyConfig(call<Config>("add_pair", { name, local, remote }));
    if (next) {
      setLocal("");
      setRemote("");
      setName("");
    }
  }

  async function runInit(pair: SyncPair, dryRun: boolean) {
    setBusy(pair.id);
    try {
      const output = await invoke<string>("init_pair", { id: pair.id, dryRun });
      if (dryRun) setPreview({ pair, output, ok: true });
      else setPreview(null);
    } catch (err) {
      setPreview({ pair, output: errorText(err), ok: false });
    } finally {
      await applyConfig(call<Config>("get_config"));
      setBusy(null);
    }
  }

  return (
    <div className="stack">
      {config.pairs.length === 0 && (
        <div className="empty">
          Henüz eşitlenen klasör yok. Önce <b>Bağlantı</b> sekmesinden Storage
          Box bağlantısını kur, sonra aşağıdan bir klasör ekle.
        </div>
      )}

      {config.pairs.map((pair) => {
        const st: PairStatus = snapshot?.pairs[pair.id] ?? {
          state: pair.initialized ? "idle" : "needs_init",
          lastSync: null,
          message: null,
        };
        const disabled = !snapshot || snapshot.running || busy !== null;
        const needsInit = !pair.initialized || st.state === "needs_init";
        return (
          <div key={pair.id} className={pair.enabled ? "card" : "card off"}>
            <div className="card-head">
              <div>
                <h3>{pair.name}</h3>
                <div className="path">
                  {pair.local} <span className="arrow">⇄</span> {pair.remote}
                </div>
              </div>
              <span className={`badge ${st.state}`}>
                {busy === pair.id ? "Çalışıyor…" : STATE_LABELS[st.state]}
              </span>
            </div>
            <div className="meta">
              {st.lastSync ? `Son eşitleme: ${st.lastSync}` : "Henüz eşitlenmedi"}
              {st.message && <span className="message"> · {st.message}</span>}
            </div>
            <div className="card-actions">
              {needsInit ? (
                <>
                  <button disabled={disabled} onClick={() => runInit(pair, true)}>
                    Önizle
                  </button>
                  <button
                    className="primary"
                    disabled={disabled}
                    onClick={() => runInit(pair, false)}
                  >
                    İlk eşitlemeyi başlat
                  </button>
                </>
              ) : st.state === "blocked" ? (
                <>
                  <button
                    className="primary"
                    disabled={disabled}
                    onClick={() => {
                      if (
                        confirm(
                          `"${pair.name}" klasöründe silinen dosyalar karşı tarafta da silinecek. Silmeleri bilerek yaptıysan onayla. Emin değilsen Kayıtlar sekmesinden hangi dosyaların silineceğine bak.`,
                        )
                      )
                        call("confirm_deletes", { id: pair.id });
                    }}
                  >
                    Silmeyi onayla
                  </button>
                  <button
                    disabled={disabled}
                    onClick={() => call("sync_now", { id: pair.id })}
                  >
                    Tekrar dene
                  </button>
                </>
              ) : (
                <button
                  className="primary"
                  disabled={disabled}
                  onClick={() => call("sync_now", { id: pair.id })}
                >
                  Şimdi eşitle
                </button>
              )}
              <label className="toggle">
                <input
                  type="checkbox"
                  checked={pair.enabled}
                  onChange={(e) =>
                    applyConfig(
                      call<Config>("set_pair_enabled", {
                        id: pair.id,
                        enabled: e.target.checked,
                      }),
                    )
                  }
                />
                Otomatik eşitle
              </label>
              <button
                className="danger ghost"
                disabled={disabled}
                onClick={() => {
                  if (
                    confirm(
                      `"${pair.name}" eşitlemeden kaldırılsın mı? Hiçbir dosya silinmez.`,
                    )
                  )
                    applyConfig(call<Config>("remove_pair", { id: pair.id }));
                }}
              >
                Kaldır
              </button>
            </div>
          </div>
        );
      })}

      <div className="card add">
        <h3>Klasör ekle</h3>
        <div className="grid">
          <label>
            Yerel klasör
            <div className="row">
              <input
                value={local}
                onChange={(e) => setLocal(e.target.value)}
                placeholder="/home/kullanici/Belgeler"
              />
              <button onClick={pickLocal}>Seç</button>
            </div>
          </label>
          <label>
            Uzak konum
            <input
              value={remote}
              onChange={(e) => setRemote(e.target.value)}
              placeholder={`${config.remote.name}:Belgeler`}
            />
          </label>
          <label>
            Görünen ad
            <input
              value={name}
              onChange={(e) => setName(e.target.value)}
              placeholder="Belgeler"
            />
          </label>
        </div>
        <div className="card-actions">
          <button
            className="primary"
            disabled={!local.trim() || !remote.trim()}
            onClick={addPair}
          >
            Ekle
          </button>
        </div>
      </div>

      {preview && (
        <div className="modal-backdrop" onClick={() => busy === null && setPreview(null)}>
          <div className="modal" onClick={(e) => e.stopPropagation()}>
            <h3>
              {preview.ok ? "Önizleme" : "Hata"}: {preview.pair.name}
            </h3>
            <p className="hint">
              {preview.ok
                ? "Aşağıda ilk eşitlemede yapılacak işlemler var. Hiçbir dosya değiştirilmedi. İlk eşitleme iki taraftaki dosyaları birleştirir ve aynı adlı dosyalardan daha yeni olanı korur. Hiçbir dosya silinmez."
                : "İşlem tamamlanamadı. Ayrıntılar aşağıda."}
            </p>
            <pre className="output">{preview.output || "Değişiklik yok."}</pre>
            <div className="card-actions">
              <button disabled={busy !== null} onClick={() => setPreview(null)}>
                Kapat
              </button>
              {preview.ok && (
                <button
                  className="primary"
                  disabled={busy !== null}
                  onClick={() => runInit(preview.pair, false)}
                >
                  {busy ? "Eşitleniyor…" : "İlk eşitlemeyi başlat"}
                </button>
              )}
            </div>
          </div>
        </div>
      )}
    </div>
  );
}

function RemoteTab({
  config,
  onConfig,
}: {
  config: Config;
  onConfig: (c: Config) => void;
}) {
  const [remote, setRemote] = useState<RemoteConfig>({
    ...config.remote,
    auth: config.remote.auth === "password" ? "password" : "key",
  });
  const [password, setPassword] = useState("");
  const [result, setResult] = useState<{ ok: boolean; text: string } | null>(null);
  const [busy, setBusy] = useState(false);
  const nameLocked = config.pairs.length > 0;

  const set = (patch: Partial<RemoteConfig>) => setRemote((r) => ({ ...r, ...patch }));

  async function pickKey() {
    const file = await open({ multiple: false, directory: false });
    if (typeof file === "string") set({ keyFile: file });
  }

  async function save() {
    setBusy(true);
    setResult(null);
    try {
      const text = await invoke<string>("setup_remote", {
        remote,
        password: remote.auth === "password" && password ? password : null,
      });
      setResult({ ok: true, text });
      setPassword("");
    } catch (err) {
      setResult({ ok: false, text: errorText(err) });
    } finally {
      invoke<Config>("get_config").then(onConfig).catch(() => {});
      setBusy(false);
    }
  }

  return (
    <div className="stack">
      <div className="card">
        <h3>Storage Box bağlantısı (SFTP)</h3>
        <p className="hint">
          Bağlantı rclone ayarlarına kaydedilir ve tüm trafik SSH ile şifrelenir.
        </p>
        <div className="grid">
          <label>
            Bağlantı adı
            <input
              value={remote.name}
              disabled={nameLocked}
              title={nameLocked ? "Eşitlenen klasörler bu adı kullandığı için değiştirilemez" : ""}
              onChange={(e) => set({ name: e.target.value })}
            />
          </label>
          <label>
            Sunucu
            <input
              value={remote.host}
              onChange={(e) => set({ host: e.target.value })}
              placeholder="u123456.your-storagebox.de"
            />
          </label>
          <label>
            Port
            <input
              type="number"
              min={1}
              max={65535}
              value={remote.port}
              onChange={(e) => {
                const port = Number(e.target.value);
                set({ port: port >= 1 && port <= 65535 ? port : 23 });
              }}
            />
          </label>
          <label>
            Kullanıcı adı
            <input
              value={remote.user}
              onChange={(e) => set({ user: e.target.value })}
              placeholder="u123456"
            />
          </label>

          <div className="wide">
            Giriş yöntemi
            <div className="segmented">
              <button
                className={remote.auth === "key" ? "active" : ""}
                onClick={() => set({ auth: "key" })}
              >
                SSH anahtarı (önerilen)
              </button>
              <button
                className={remote.auth === "password" ? "active" : ""}
                onClick={() => set({ auth: "password" })}
              >
                Şifre
              </button>
            </div>
          </div>

          {remote.auth === "key" ? (
            <label className="wide">
              Özel anahtar dosyası
              <div className="row">
                <input
                  value={remote.keyFile}
                  onChange={(e) => set({ keyFile: e.target.value })}
                  placeholder="~/.ssh/id_ed25519"
                />
                <button onClick={pickKey}>Seç</button>
              </div>
            </label>
          ) : (
            <label className="wide">
              Storage Box şifresi
              <input
                type="password"
                autoComplete="off"
                value={password}
                onChange={(e) => setPassword(e.target.value)}
                placeholder={
                  config.remote.auth === "password"
                    ? "Kayıtlı şifreyi korumak için boş bırak"
                    : "Şifreni gir"
                }
              />
            </label>
          )}
        </div>
        <p className="hint">
          {remote.auth === "key"
            ? "Açık anahtarın (.pub) Hetzner panelindeki SSH keys bölümüne eklenmiş olmalı. Diskte şifre tutulmaz."
            : "Şifre bu uygulamanın ayarlarına yazılmaz; rclone ayar dosyasında gizlenmiş (obscured) biçimde saklanır. Bu gerçek bir şifreleme değildir, daha güvenli seçenek SSH anahtarıdır."}
        </p>
        <div className="card-actions">
          <button className="primary" disabled={busy} onClick={save}>
            {busy ? "Test ediliyor…" : "Kaydet ve test et"}
          </button>
        </div>
        {result && (
          <pre className={result.ok ? "output good" : "output bad"}>{result.text}</pre>
        )}
      </div>
    </div>
  );
}

function SettingsTab({
  config,
  call,
  applyConfig,
}: {
  config: Config;
  call: Call;
  applyConfig: (p: Promise<Config | undefined>) => Promise<Config | undefined>;
}) {
  const [interval, setIntervalMinutes] = useState(config.intervalMinutes);
  const [maxDelete, setMaxDelete] = useState(config.maxDelete);
  const [watchChanges, setWatchChanges] = useState(config.watchChanges);
  const [rclonePath, setRclonePath] = useState(config.rclonePath);
  const [version, setVersion] = useState<string>("Kontrol ediliyor…");
  const [autostart, setAutostart] = useState(false);
  const [saved, setSaved] = useState(false);
  const [updateMsg, setUpdateMsg] = useState<string | null>(null);
  const [updating, setUpdating] = useState(false);

  async function checkUpdates() {
    setUpdating(true);
    setUpdateMsg("Kontrol ediliyor…");
    try {
      const update = await check();
      if (!update) {
        const current = await getVersion().catch(() => "");
        setUpdateMsg(current ? `Uygulama güncel (v${current}).` : "Uygulama güncel.");
        return;
      }
      if (confirm(`Yeni sürüm bulundu (v${update.version}). İndirip kurulsun mu?`)) {
        const state = await invoke<Snapshot>("get_state");
        if (state.running) {
          setUpdateMsg("Eşitleme sürüyor, bitince tekrar dene.");
          return;
        }
        setUpdateMsg(`v${update.version} indiriliyor…`);
        await update.downloadAndInstall();
        await relaunch();
      } else {
        setUpdateMsg(`v${update.version} hazır.`);
      }
    } catch (err) {
      setUpdateMsg(`Kontrol edilemedi: ${errorText(err)}`);
    } finally {
      setUpdating(false);
    }
  }

  const checkVersion = () =>
    invoke<string>("rclone_version")
      .then(setVersion)
      .catch((err) => setVersion(`Bulunamadı: ${errorText(err)}`));

  useEffect(() => {
    checkVersion();
    isAutostartEnabled().then(setAutostart).catch(() => {});
  }, []);

  async function save() {
    const next = await applyConfig(
      call<Config>("save_settings", {
        intervalMinutes: interval,
        maxDelete,
        watchChanges,
        rclonePath,
      }),
    );
    if (!next) return;
    setSaved(true);
    setTimeout(() => setSaved(false), 2000);
    checkVersion();
  }

  async function toggleAutostart(on: boolean) {
    try {
      if (on) await enableAutostart();
      else await disableAutostart();
    } finally {
      setAutostart(await isAutostartEnabled().catch(() => false));
    }
  }

  const intervals = [5, 10, 15, 30, 60, 120];
  if (!intervals.includes(interval)) intervals.push(interval);

  return (
    <div className="stack">
      <div className="card">
        <h3>Eşitleme</h3>
        <div className="grid">
          <label>
            Otomatik eşitleme aralığı
            <select
              value={interval}
              onChange={(e) => setIntervalMinutes(Number(e.target.value))}
            >
              {intervals
                .sort((a, b) => a - b)
                .map((m) => (
                  <option key={m} value={m}>
                    {m} dakika
                  </option>
                ))}
            </select>
          </label>
          <label>
            Onaysız silme sınırı (%)
            <input
              type="number"
              min={1}
              max={100}
              value={maxDelete}
              onChange={(e) =>
                setMaxDelete(Math.min(100, Math.max(1, Number(e.target.value) || 1)))
              }
            />
          </label>
          <label className="wide">
            rclone yolu (boş bırakılırsa PATH'teki kullanılır)
            <input
              value={rclonePath}
              onChange={(e) => setRclonePath(e.target.value)}
              placeholder="C:\Program Files\rclone\rclone.exe"
            />
          </label>
        </div>
        <label className="toggle" style={{ marginTop: 12 }}>
          <input
            type="checkbox"
            checked={watchChanges}
            onChange={(e) => setWatchChanges(e.target.checked)}
          />
          Dosya değiştiğinde otomatik eşitle (5 sn bekleme ile)
        </label>
        <p className="hint">
          Bir eşitlemede dosyaların bu oranından fazlası silinecekse işlem durur ve
          senden onay ister. rclone: {version}
        </p>
        <div className="card-actions">
          <button className="primary" onClick={save}>
            {saved ? "Kaydedildi ✓" : "Kaydet"}
          </button>
        </div>
      </div>

      <div className="card">
        <h3>Sistem</h3>
        <label className="toggle">
          <input
            type="checkbox"
            checked={autostart}
            onChange={(e) => toggleAutostart(e.target.checked)}
          />
          Bilgisayar açılınca arka planda başlat
        </label>
        <p className="hint">
          Pencereyi kapatınca uygulama sistem tepsisinde çalışmaya devam eder.
          Tamamen kapatmak için tepsi menüsünden Çıkış'ı seç.
        </p>
        <div className="card-actions">
          <button disabled={updating} onClick={checkUpdates}>
            {updating ? "Kontrol ediliyor…" : "Güncellemeleri kontrol et"}
          </button>
          {updateMsg && <span className="hint">{updateMsg}</span>}
        </div>
      </div>
    </div>
  );
}

function LogsTab({ logs, onClear }: { logs: LogLine[]; onClear: () => void }) {
  const endRef = useRef<HTMLDivElement>(null);
  const [filter, setFilter] = useState("");

  const visible = useMemo(() => {
    const q = filter.trim().toLowerCase();
    return q
      ? logs.filter((l) => `${l.pair ?? ""} ${l.text}`.toLowerCase().includes(q))
      : logs;
  }, [logs, filter]);

  useEffect(() => {
    endRef.current?.scrollIntoView({ block: "end" });
  }, [visible]);

  return (
    <div className="stack fill">
      <div className="row">
        <input
          value={filter}
          onChange={(e) => setFilter(e.target.value)}
          placeholder="Kayıtlarda ara…"
        />
        <button onClick={onClear}>Temizle</button>
      </div>
      <div className="logs">
        {visible.length === 0 && <div className="hint">Kayıt yok.</div>}
        {visible.map((l, i) => (
          <div key={`${l.time}-${i}`} className="log-line">
            <span className="time">{l.time}</span>
            {l.pair && <span className="tag">{l.pair}</span>}
            <span>{l.text}</span>
          </div>
        ))}
        <div ref={endRef} />
      </div>
    </div>
  );
}
