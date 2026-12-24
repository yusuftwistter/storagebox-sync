import { useEffect, useMemo, useRef, useState } from "react";
import {
  apiCheckServerUpdate,
  apiCheckUpdate,
  apiDisableAutostart,
  apiEnableAutostart,
  apiGetVersion,
  apiInvoke,
  apiIsAutostartEnabled,
  apiListen,
  apiRelaunch,
  apiRunServerSelfUpdate,
  checkServerHealthNow,
  isAuthRequiredError,
  isTauri,
  pickNativePath,
  reconnectEvents,
  setAuthRequiredHandler,
  setServerConnectionHandler,
  waitForServerBackOnline,
  type ServerConnectionState,
  type ServerUpdateInfo,
} from "./api";
import type {
  BrowseResult,
  Config,
  LanguageSetting,
  LogLine,
  PairStatus,
  RemoteConfig,
  ResolvedLang,
  SaveNetworkResponse,
  ServerInfo,
  Snapshot,
  SyncPair,
  SyncProgress,
} from "./types";
import {
  STRINGS,
  formatBytes,
  formatCount,
  formatEta,
  formatFinishClock,
  formatSpeed,
  resolveLang,
  type Strings,
} from "./i18n";
import "./App.css";

type Tab = "pairs" | "remote" | "settings" | "logs";
type Call = <T>(cmd: string, args?: Record<string, unknown>) => Promise<T | undefined>;
type BrowseRequest = {
  directory: boolean;
  initialPath?: string;
  onSelect: (path: string) => void;
};
type ConfirmFn = (
  message: string,
  opts?: { title?: string; confirmLabel?: string; danger?: boolean },
) => Promise<boolean>;
type ConfirmDialogState = {
  title?: string;
  message: string;
  confirmLabel?: string;
  danger?: boolean;
  resolve: (ok: boolean) => void;
};

const MAX_LOGS = 1000;

function overall(
  snapshot: Snapshot | null,
  t: Strings,
): { label: string; tone: string } {
  if (!snapshot) return { label: t.overall.loading, tone: "muted" };
  if (snapshot.running) return { label: t.overall.syncing, tone: "busy" };
  if (snapshot.paused) return { label: t.overall.paused, tone: "muted" };
  const states = Object.values(snapshot.pairs).map((s) => s.state);
  if (states.includes("offline")) return { label: t.overall.offline, tone: "warn" };
  if (states.includes("error")) return { label: t.overall.error, tone: "bad" };
  if (states.includes("blocked")) return { label: t.overall.blocked, tone: "warn" };
  if (states.includes("needs_init")) return { label: t.overall.needsInit, tone: "warn" };
  if (states.length === 0) return { label: t.overall.noFolders, tone: "muted" };
  return { label: t.overall.upToDate, tone: "good" };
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
  const [availableUpdate, setAvailableUpdate] = useState<Awaited<
    ReturnType<typeof apiCheckUpdate>
  > | null>(null);
  const [serverUpdate, setServerUpdate] = useState<ServerUpdateInfo | null>(null);
  const [serverUpdatePhase, setServerUpdatePhase] = useState<
    "idle" | "downloading" | "restarting"
  >("idle");
  const [installingUpdate, setInstallingUpdate] = useState(false);
  const [appVersion, setAppVersion] = useState("");
  const [serverInfo, setServerInfo] = useState<ServerInfo | null>(null);
  const [serverConn, setServerConn] = useState<ServerConnectionState>("connected");
  const [authNeeded, setAuthNeeded] = useState(false);
  const [browseReq, setBrowseReq] = useState<BrowseRequest | null>(null);
  const [confirmDialog, setConfirmDialog] = useState<ConfirmDialogState | null>(null);
  const pendingLogs = useRef<LogLine[]>([]);

  const lang: ResolvedLang = resolveLang(config?.language);
  const t = STRINGS[lang];

  const askConfirm: ConfirmFn = (message, opts) =>
    new Promise((resolve) => {
      setConfirmDialog({
        title: opts?.title,
        message,
        confirmLabel: opts?.confirmLabel,
        danger: opts?.danger,
        resolve,
      });
    });

  async function pickPath(
    directory: boolean,
    onSelect: (path: string) => void,
    initialPath?: string,
  ) {
    if (isTauri) {
      const picked = await pickNativePath(directory);
      if (picked) onSelect(picked);
    } else {
      setBrowseReq({ directory, initialPath, onSelect });
    }
  }

  async function loadInitialData() {
    if (!isTauri) {
      const info = await apiInvoke<ServerInfo>("server_info").catch(() => null);
      if (info) {
        setServerInfo(info);
        setAppVersion(info.version);
        if (info.authEnabled && !info.authenticated) {
          setAuthNeeded(true);
          return;
        }
      }
      setAuthNeeded(false);
      reconnectEvents();
    } else {
      apiGetVersion().then(setAppVersion).catch(() => {});
    }

    apiInvoke<Config>("get_config")
      .then(setConfig)
      .catch((e) => {
        if (!isAuthRequiredError(e)) setError(errorText(e));
      });
    apiInvoke<Snapshot>("get_state").then(setSnapshot).catch(() => {});
    apiInvoke<LogLine[]>("get_logs").then(setLogs).catch(() => {});
  }

  useEffect(() => {
    setAuthRequiredHandler(() => setAuthNeeded(true));
    if (!isTauri) {
      setServerConnectionHandler((connState, reconnected) => {
        setServerConn(connState);
        if (reconnected) {
          loadInitialData();
        }
      });
    }
    return () => {
      setAuthRequiredHandler(null);
      setServerConnectionHandler(null);
    };
  }, []);

  useEffect(() => {
    if (isTauri) {
      const runCheck = () => {
        apiCheckUpdate()
          .then((u) => {
            if (u) setAvailableUpdate(u);
          })
          .catch(() => {});
      };
      const initial = window.setTimeout(runCheck, 5000);
      const periodic = window.setInterval(runCheck, 6 * 60 * 60 * 1000);
      return () => {
        window.clearTimeout(initial);
        window.clearInterval(periodic);
      };
    }
    if (!serverInfo || (serverInfo.authEnabled && !serverInfo.authenticated)) return;
    const runServerCheck = () => {
      apiCheckServerUpdate(serverInfo.version, serverInfo.platform)
        .then((u) => {
          if (u) setServerUpdate(u);
        })
        .catch(() => {});
    };
    const initial = window.setTimeout(runServerCheck, 4000);
    const periodic = window.setInterval(runServerCheck, 6 * 60 * 60 * 1000);
    return () => {
      window.clearTimeout(initial);
      window.clearInterval(periodic);
    };
  }, [serverInfo]);

  async function installServerUpdate(target?: ServerUpdateInfo | null) {
    const info = target ?? serverUpdate;
    if (!info) return;
    if (snapshot?.running) {
      setError(t.updateBanner.busyError);
      return;
    }
    if (!(await askConfirm(t.server.confirmServerUpdate(info.version), {
      confirmLabel: t.server.installServerUpdateNow,
    }))) {
      return;
    }
    setError(null);
    setServerUpdatePhase("downloading");
    try {
      const resp = await apiRunServerSelfUpdate();
      if (!resp.updated) {
        setServerUpdate(null);
        setServerUpdatePhase("idle");
        return;
      }
      setServerUpdatePhase("restarting");
      const back = await waitForServerBackOnline(resp.version);
      if (back) {
        window.location.reload();
      } else {
        setError(t.server.restartTimeout);
        setServerUpdatePhase("idle");
      }
    } catch (err) {
      if (!isAuthRequiredError(err)) {
        setError(`${t.updateBanner.installFailed} ${errorText(err)}`);
      }
      setServerUpdatePhase("idle");
    }
  }

  async function installBannerUpdate() {
    if (!availableUpdate) return;
    if (snapshot?.running) {
      setError(t.updateBanner.busyError);
      return;
    }
    const confirmed = await askConfirm(
      t.settings.newVersionConfirm(availableUpdate.version),
      { confirmLabel: t.updateBanner.updateNow },
    );
    if (!confirmed) return;
    setInstallingUpdate(true);
    try {
      await availableUpdate.downloadAndInstall();
      await apiRelaunch();
    } catch (err) {
      setError(`${t.updateBanner.installFailed} ${errorText(err)}`);
      setInstallingUpdate(false);
    }
  }

  useEffect(() => {
    loadInitialData();
    const unlistenState = apiListen<Snapshot>("state", setSnapshot);
    const unlistenBatch = apiListen<LogLine[]>("logs_batch", (batch) => {
      if (batch.length > 0) {
        pendingLogs.current.push(...batch);
      }
    });
    const unlistenLog = apiListen<LogLine>("log", (line) => {
      pendingLogs.current.push(line);
    });
    const flush = window.setInterval(() => {
      if (pendingLogs.current.length === 0) return;
      const batch = pendingLogs.current;
      pendingLogs.current = [];
      setLogs((prev) => [...prev, ...batch].slice(-MAX_LOGS));
    }, 250);
    return () => {
      window.clearInterval(flush);
      unlistenState.then((f) => f());
      unlistenBatch.then((f) => f());
      unlistenLog.then((f) => f());
    };
  }, []);

  const status = overall(snapshot, t);

  const call: Call = async <T,>(cmd: string, args?: Record<string, unknown>) => {
    setError(null);
    try {
      return await apiInvoke<T>(cmd, args);
    } catch (err) {
      if (!isAuthRequiredError(err)) {
        setError(errorText(err));
      }
      return undefined;
    }
  };

  const applyConfig = async (pending: Promise<Config | undefined>) => {
    const next = await pending;
    if (next) setConfig(next);
    return next;
  };

  async function switchLanguage(nextLang: ResolvedLang) {
    await applyConfig(call<Config>("save_language", { language: nextLang }));
  }

  async function stopSync() {
    if (await askConfirm(t.topbar.stopConfirm, { confirmLabel: t.topbar.stop, danger: true })) {
      await call("cancel_sync");
    }
  }

  async function handleLogout() {
    await apiInvoke("auth_logout").catch(() => {});
    setAuthNeeded(true);
    setConfig(null);
    setSnapshot(null);
    setLogs([]);
  }

  if (!isTauri && authNeeded) {
    return (
      <LoginView
        t={t}
        version={appVersion}
        onSuccess={() => {
          setAuthNeeded(false);
          loadInitialData();
        }}
      />
    );
  }

  return (
    <div className="app">
      <header className="topbar">
        <div className="brand">
          <img className="logo" src="/logo.svg" alt="" />
          <div>
            <h1>
              Storage Box Sync
              {!isTauri && <span className="server-pill">{t.server.badge}</span>}
            </h1>
            <span className="subtitle">
              <span className={`dot ${status.tone}`} />
              {status.label}
              {appVersion && <span> · v{appVersion}</span>}
            </span>
          </div>
        </div>
        <div className="actions">
          <div className="segmented lang-switch" role="group" aria-label="Language">
            <button
              className={lang === "tr" ? "active" : ""}
              onClick={() => switchLanguage("tr")}
              title="Türkçe"
            >
              TR
            </button>
            <button
              className={lang === "en" ? "active" : ""}
              onClick={() => switchLanguage("en")}
              title="English"
            >
              EN
            </button>
          </div>
          <button
            className="ghost"
            disabled={!snapshot}
            onClick={() => call("set_paused", { paused: !snapshot?.paused })}
          >
            {snapshot?.paused ? t.topbar.resume : t.topbar.pause}
          </button>
          {snapshot?.running ? (
            <button className="danger" onClick={stopSync}>
              {t.topbar.stop}
            </button>
          ) : (
            <button
              className="primary"
              disabled={!snapshot}
              onClick={() => call("sync_now", { id: null })}
            >
              {t.topbar.syncNow}
            </button>
          )}
          {!isTauri && serverInfo?.authEnabled && (
            <button className="ghost" onClick={handleLogout}>
              {t.server.logout}
            </button>
          )}
        </div>
      </header>

      <nav className="tabs">
        {(
          [
            ["pairs", t.tabs.pairs],
            ["remote", t.tabs.remote],
            ["settings", t.tabs.settings],
            ["logs", t.tabs.logs],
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

      {!isTauri && serverConn === "reconnecting" && serverUpdatePhase !== "restarting" && (
        <div className="banner warn-banner">
          <span>{t.server.serverDisconnected}</span>
          <div className="actions">
            <button
              className="primary"
              onClick={async () => {
                const ok = await checkServerHealthNow();
                if (ok) {
                  reconnectEvents();
                  loadInitialData();
                }
              }}
            >
              {t.server.reconnectServerNow}
            </button>
          </div>
        </div>
      )}

      {!isTauri && serverInfo && !serverInfo.authEnabled && !serverInfo.isLocalClient && (
        <div className="banner warn-banner">
          <span>{t.server.noPasswordWarn}</span>
        </div>
      )}

      {snapshot?.offline && !snapshot.running && !snapshot.paused && (
        <div className="banner warn-banner">
          <span>
            {snapshot.reconnecting
              ? t.offlineBanner.reconnecting(
                  snapshot.reconnectAttempts,
                  snapshot.nextReconnectSeconds,
                )
              : t.offlineBanner.manualOnly}
          </span>
          <div className="actions">
            <button className="primary" onClick={() => call("reconnect_now")}>
              {t.offlineBanner.reconnectNow}
            </button>
          </div>
        </div>
      )}

      {serverUpdate && (
        <div className="banner update">
          <span>
            {serverUpdatePhase === "restarting" ? (
              t.server.restartingServer
            ) : (
              <>
                {t.server.serverUpdateReady} <b>Storage Box Sync Server v{serverUpdate.version}</b>
              </>
            )}
          </span>
          <div className="actions">
            {serverUpdate.selfUpdateSupported !== false ? (
              <button
                className="primary"
                disabled={serverUpdatePhase !== "idle"}
                onClick={() => installServerUpdate(serverUpdate)}
              >
                {serverUpdatePhase === "downloading"
                  ? t.server.installingServerUpdate
                  : serverUpdatePhase === "restarting"
                    ? t.server.restartingServer
                    : t.server.installServerUpdateNow}
              </button>
            ) : (
              <a
                className="btn-link primary"
                href={serverUpdate.downloadUrl}
                target="_blank"
                rel="noreferrer"
              >
                {t.server.downloadUpdate}
              </a>
            )}
            <a
              className="btn-link"
              href={serverUpdate.releaseUrl}
              target="_blank"
              rel="noreferrer"
            >
              {t.server.releaseNotes}
            </a>
            <button
              className="ghost"
              disabled={serverUpdatePhase !== "idle"}
              onClick={() => setServerUpdate(null)}
            >
              {t.updateBanner.later}
            </button>
          </div>
        </div>
      )}

      {availableUpdate && (
        <div className="banner update">
          <span>
            {t.updateBanner.ready} <b>v{availableUpdate.version}</b>
          </span>
          <div className="actions">
            <button
              className="primary"
              disabled={installingUpdate}
              onClick={installBannerUpdate}
            >
              {installingUpdate ? t.updateBanner.downloading : t.updateBanner.updateNow}
            </button>
            <button
              className="ghost"
              disabled={installingUpdate}
              onClick={() => setAvailableUpdate(null)}
            >
              {t.updateBanner.later}
            </button>
          </div>
        </div>
      )}

      {error && (
        <div className="banner bad" onClick={() => setError(null)} title={t.dismissError}>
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
            lang={lang}
            t={t}
            onStopSync={stopSync}
            pickPath={pickPath}
            askConfirm={askConfirm}
          />
        )}
        {config && tab === "remote" && (
          <RemoteTab config={config} onConfig={setConfig} t={t} pickPath={pickPath} />
        )}
        {config && tab === "settings" && (
          <SettingsTab
            config={config}
            call={call}
            applyConfig={applyConfig}
            t={t}
            pickPath={pickPath}
            askConfirm={askConfirm}
            serverInfo={serverInfo}
            availableUpdate={availableUpdate}
            installingUpdate={installingUpdate}
            onDesktopUpdateFound={setAvailableUpdate}
            onInstallDesktopUpdate={installBannerUpdate}
            serverUpdate={serverUpdate}
            serverUpdatePhase={serverUpdatePhase}
            onServerUpdateFound={setServerUpdate}
            onInstallServerUpdate={installServerUpdate}
            onRefreshServerInfo={async () => {
              const info = await apiInvoke<ServerInfo>("server_info").catch(() => null);
              if (info) setServerInfo(info);
            }}
          />
        )}
        {tab === "logs" && (
          <LogsTab
            logs={logs}
            t={t}
            onClear={async () => {
              await call("clear_logs");
              pendingLogs.current = [];
              setLogs([]);
            }}
          />
        )}
      </main>

      {browseReq && (
        <ServerBrowseModal
          request={browseReq}
          t={t}
          onClose={() => setBrowseReq(null)}
        />
      )}

      {confirmDialog && (
        <div
          className="modal-backdrop"
          onClick={() => {
            confirmDialog.resolve(false);
            setConfirmDialog(null);
          }}
        >
          <div className="modal" onClick={(e) => e.stopPropagation()}>
            <h3>{confirmDialog.title ?? t.modal.confirmTitle}</h3>
            <p className="hint" style={{ marginTop: 10, color: "var(--text)", fontSize: 13 }}>
              {confirmDialog.message}
            </p>
            <div className="card-actions">
              <button
                type="button"
                onClick={() => {
                  confirmDialog.resolve(false);
                  setConfirmDialog(null);
                }}
              >
                {t.modal.cancel}
              </button>
              <button
                type="button"
                className={confirmDialog.danger ? "danger" : "primary"}
                onClick={() => {
                  confirmDialog.resolve(true);
                  setConfirmDialog(null);
                }}
              >
                {confirmDialog.confirmLabel ?? t.modal.confirm}
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}

function LoginView({
  t,
  version,
  onSuccess,
}: {
  t: Strings;
  version: string;
  onSuccess: () => void;
}) {
  const [password, setPassword] = useState("");
  const [busy, setBusy] = useState(false);
  const [err, setErr] = useState<string | null>(null);

  async function submit(e: React.FormEvent) {
    e.preventDefault();
    setBusy(true);
    setErr(null);
    try {
      await apiInvoke("auth_login", { password });
      onSuccess();
    } catch {
      setErr(t.server.wrongPassword);
    } finally {
      setBusy(false);
    }
  }

  return (
    <div className="login-page">
      <form className="card login-card" onSubmit={submit}>
        <div className="brand" style={{ marginBottom: 14 }}>
          <img className="logo" src="/logo.svg" alt="" />
          <div>
            <h1>
              Storage Box Sync <span className="server-pill">{t.server.badge}</span>
            </h1>
            {version && <span className="subtitle">v{version}</span>}
          </div>
        </div>
        <h3>{t.server.loginTitle}</h3>
        <p className="hint">{t.server.loginHint}</p>
        <div className="stack" style={{ marginTop: 14 }}>
          <label style={{ display: "flex", flexDirection: "column", gap: 6, fontSize: 12, color: "var(--muted)" }}>
            {t.server.passwordLabel}
            <input
              type="password"
              autoFocus
              value={password}
              onChange={(e) => setPassword(e.target.value)}
              placeholder={t.server.passwordPlaceholder}
            />
          </label>
          {err && <div className="hint" style={{ color: "var(--bad)" }}>{err}</div>}
          <button className="primary" type="submit" disabled={busy || !password}>
            {busy ? t.server.loggingIn : t.server.loginBtn}
          </button>
        </div>
      </form>
    </div>
  );
}

function ServerBrowseModal({
  request,
  t,
  onClose,
}: {
  request: BrowseRequest;
  t: Strings;
  onClose: () => void;
}) {
  const [data, setData] = useState<BrowseResult | null>(null);
  const [loading, setLoading] = useState(true);
  const [err, setErr] = useState<string | null>(null);

  async function load(path?: string) {
    setLoading(true);
    setErr(null);
    try {
      const res = await apiInvoke<BrowseResult>("browse_fs", {
        path: path ?? "",
        dirsOnly: request.directory,
      });
      setData(res);
    } catch (e) {
      setErr(errorText(e));
    } finally {
      setLoading(false);
    }
  }

  useEffect(() => {
    load(request.initialPath);
  }, []);

  return (
    <div className="modal-backdrop" onClick={onClose}>
      <div className="modal" onClick={(e) => e.stopPropagation()}>
        <h3>{request.directory ? t.server.browseTitleDir : t.server.browseTitleFile}</h3>
        <div className="row" style={{ marginTop: 10 }}>
          <button
            type="button"
            disabled={!data || data.parent === null}
            onClick={() => data && load(data.parent ?? "")}
          >
            ↑ {t.server.browseUp}
          </button>
          <input readOnly value={data?.current || "/"} />
        </div>
        {err && <div className="hint" style={{ color: "var(--bad)" }}>{err}</div>}
        <div className="browse-list">
          {loading ? (
            <div className="hint">{t.server.browseLoading}</div>
          ) : data && data.entries.length === 0 ? (
            <div className="hint">{t.server.browseEmpty}</div>
          ) : (
            data?.entries.map((entry) => (
              <button
                key={entry.path}
                type="button"
                className="browse-item"
                onClick={() => {
                  if (entry.isDir) {
                    load(entry.path);
                  } else if (!request.directory) {
                    request.onSelect(entry.path);
                    onClose();
                  }
                }}
              >
                <span>{entry.isDir ? "📁" : "📄"}</span>
                <span>{entry.name}</span>
              </button>
            ))
          )}
        </div>
        <div className="card-actions">
          <button type="button" onClick={onClose}>
            {t.pairs.close}
          </button>
          {request.directory && data?.current && (
            <button
              type="button"
              className="primary"
              onClick={() => {
                request.onSelect(data.current);
                onClose();
              }}
            >
              {t.server.browseSelectCurrent}
            </button>
          )}
        </div>
      </div>
    </div>
  );
}

function ProgressPanel({
  progress,
  lang,
  t,
}: {
  progress: SyncProgress | null;
  lang: ResolvedLang;
  t: Strings;
}) {
  const [showFiles, setShowFiles] = useState(false);

  const phaseLabel = (progress && t.phaseLabels[progress.phase]) || t.phaseLabels.listing;
  const pct = progress?.percentage ?? null;
  const speed = progress ? formatSpeed(progress.speed, lang) : "";
  const eta = progress ? formatEta(progress.etaSeconds, lang) : "";
  const finishClock = progress ? formatFinishClock(progress.etaSeconds) : "";

  const statsParts: string[] = [];
  if (progress) {
    if (progress.totalBytes > 0) {
      statsParts.push(
        `${formatBytes(progress.bytes, lang)} / ${formatBytes(progress.totalBytes, lang)}`,
      );
    }
    if (progress.totalTransfers > 0) {
      statsParts.push(
        `${formatCount(progress.transfers, lang)} / ${formatCount(progress.totalTransfers, lang)} ${t.pairs.filesLabel}`,
      );
    } else if (progress.listed > 0) {
      statsParts.push(`${formatCount(progress.listed, lang)} ${t.pairs.listedLabel}`);
    }
    if (speed) statsParts.push(speed);
    if (eta) {
      statsParts.push(finishClock ? `${eta} (${t.pairs.etaFinish} ${finishClock})` : eta);
    }
    if (progress.errors > 0) {
      statsParts.push(`${formatCount(progress.errors, lang)} ${t.pairs.errorsLabel}`);
    }
  }

  return (
    <div className="progress-box">
      <div className="progress-head">
        <span className="progress-phase">{phaseLabel}</span>
        <span className="progress-pct">
          {pct !== null ? (lang === "tr" ? `%${pct}` : `${pct}%`) : "…"}
        </span>
      </div>
      <div className="progress-track">
        <div
          className={pct === null ? "progress-fill indeterminate" : "progress-fill"}
          style={pct !== null ? { width: `${Math.min(100, Math.max(0, pct))}%` } : undefined}
        />
      </div>
      {statsParts.length > 0 && (
        <div className="progress-stats">{statsParts.join(" · ")}</div>
      )}
      {progress && progress.activeFiles.length > 0 && (
        <div className="active-files-wrap">
          <button
            type="button"
            className="link-btn"
            onClick={() => setShowFiles((v) => !v)}
          >
            {t.pairs.activeFiles} ({progress.activeFiles.length}) {showFiles ? "▴" : "▾"}
          </button>
          {showFiles && (
            <div className="active-files">
              {progress.activeFiles.map((f) => (
                <div key={f.name} className="active-file-row">
                  <span className="active-file-name" title={f.name}>
                    {basename(f.name)}
                  </span>
                  <span className="active-file-meta">
                    {lang === "tr" ? `%${f.percentage}` : `${f.percentage}%`}
                    {f.size > 0 ? ` · ${formatBytes(f.size, lang)}` : ""}
                  </span>
                </div>
              ))}
            </div>
          )}
        </div>
      )}
    </div>
  );
}

function PairsTab({
  config,
  snapshot,
  call,
  applyConfig,
  lang,
  t,
  onStopSync,
  pickPath,
  askConfirm,
}: {
  config: Config;
  snapshot: Snapshot | null;
  call: Call;
  applyConfig: (p: Promise<Config | undefined>) => Promise<Config | undefined>;
  lang: ResolvedLang;
  t: Strings;
  onStopSync: () => void;
  pickPath: (directory: boolean, onSelect: (path: string) => void, initialPath?: string) => void;
  askConfirm: ConfirmFn;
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

  function pickLocal() {
    pickPath(
      true,
      (dir) => {
        setLocal(dir);
        if (!remote) setRemote(`${config.remote.name}:${basename(dir)}`);
        if (!name) setName(basename(dir));
      },
      local || undefined,
    );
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
      const output = await apiInvoke<string>("init_pair", { id: pair.id, dryRun });
      if (dryRun) setPreview({ pair, output, ok: true });
      else setPreview(null);
    } catch (err) {
      if (!isAuthRequiredError(err)) {
        setPreview({ pair, output: errorText(err), ok: false });
      }
    } finally {
      await applyConfig(call<Config>("get_config"));
      setBusy(null);
    }
  }

  return (
    <div className="stack">
      {config.pairs.length === 0 && (
        <div className="empty">
          {t.pairs.emptyPrefix}
          <b>{t.pairs.emptyTabName}</b>
          {t.pairs.emptySuffix}
        </div>
      )}

      {config.pairs.map((pair) => {
        const st: PairStatus = snapshot?.pairs[pair.id] ?? {
          state: pair.initialized ? "idle" : "needs_init",
          lastSync: null,
          message: null,
          progress: null,
        };
        const isThisSyncing = st.state === "syncing";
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
                {busy === pair.id && !isThisSyncing
                  ? t.pairs.working
                  : t.stateLabels[st.state]}
              </span>
            </div>
            {isThisSyncing && <ProgressPanel progress={st.progress} lang={lang} t={t} />}
            <div className="meta">
              {st.lastSync ? `${t.pairs.lastSync} ${st.lastSync}` : t.pairs.neverSynced}
              {st.message && <span className="message"> · {st.message}</span>}
            </div>
            <div className="card-actions">
              {isThisSyncing ? (
                <button className="danger" onClick={onStopSync}>
                  {t.pairs.stopSync}
                </button>
              ) : needsInit ? (
                <>
                  <button disabled={disabled} onClick={() => runInit(pair, true)}>
                    {t.pairs.preview}
                  </button>
                  <button
                    className="primary"
                    disabled={disabled}
                    onClick={() => runInit(pair, false)}
                  >
                    {t.pairs.startInit}
                  </button>
                </>
              ) : st.state === "blocked" ? (
                <>
                  <button
                    className="primary"
                    disabled={disabled}
                    onClick={async () => {
                      if (
                        await askConfirm(t.pairs.confirmDeletesPrompt(pair.name), {
                          confirmLabel: t.pairs.confirmDeletes,
                          danger: true,
                        })
                      ) {
                        call("confirm_deletes", { id: pair.id });
                      }
                    }}
                  >
                    {t.pairs.confirmDeletes}
                  </button>
                  <button
                    disabled={disabled}
                    onClick={() => call("sync_now", { id: pair.id })}
                  >
                    {t.pairs.retry}
                  </button>
                </>
              ) : st.state === "offline" ? (
                <button
                  className="primary"
                  disabled={disabled}
                  onClick={() => call("reconnect_now")}
                >
                  {t.offlineBanner.reconnectNow}
                </button>
              ) : (
                <button
                  className="primary"
                  disabled={disabled}
                  onClick={() => call("sync_now", { id: pair.id })}
                >
                  {t.pairs.syncNow}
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
                {t.pairs.autoSync}
              </label>
              <button
                className="danger ghost"
                disabled={disabled}
                onClick={async () => {
                  if (
                    await askConfirm(t.pairs.removeConfirm(pair.name), {
                      confirmLabel: t.pairs.remove,
                      danger: true,
                    })
                  ) {
                    applyConfig(call<Config>("remove_pair", { id: pair.id }));
                  }
                }}
              >
                {t.pairs.remove}
              </button>
            </div>
          </div>
        );
      })}

      <div className="card add">
        <h3>{t.pairs.addTitle}</h3>
        <div className="grid">
          <label>
            {t.pairs.localFolder}
            <div className="row">
              <input
                value={local}
                onChange={(e) => setLocal(e.target.value)}
                placeholder={t.pairs.localPlaceholder}
              />
              <button onClick={pickLocal}>{t.pairs.choose}</button>
            </div>
          </label>
          <label>
            {t.pairs.remotePath}
            <input
              value={remote}
              onChange={(e) => setRemote(e.target.value)}
              placeholder={`${config.remote.name}:${t.pairs.displayPlaceholder}`}
            />
          </label>
          <label>
            {t.pairs.displayName}
            <input
              value={name}
              onChange={(e) => setName(e.target.value)}
              placeholder={t.pairs.displayPlaceholder}
            />
          </label>
        </div>
        <div className="card-actions">
          <button
            className="primary"
            disabled={!local.trim() || !remote.trim()}
            onClick={addPair}
          >
            {t.pairs.add}
          </button>
        </div>
      </div>

      {preview && (
        <div className="modal-backdrop" onClick={() => busy === null && setPreview(null)}>
          <div className="modal" onClick={(e) => e.stopPropagation()}>
            <h3>
              {preview.ok ? t.pairs.previewTitle : t.pairs.errorTitle}: {preview.pair.name}
            </h3>
            <p className="hint">{preview.ok ? t.pairs.previewHint : t.pairs.errorHint}</p>
            <pre className="output">{preview.output || t.pairs.noChanges}</pre>
            <div className="card-actions">
              <button disabled={busy !== null} onClick={() => setPreview(null)}>
                {t.pairs.close}
              </button>
              {preview.ok && (
                <button
                  className="primary"
                  disabled={busy !== null}
                  onClick={() => runInit(preview.pair, false)}
                >
                  {busy ? t.topbar.syncing : t.pairs.startInit}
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
  t,
  pickPath,
}: {
  config: Config;
  onConfig: (c: Config) => void;
  t: Strings;
  pickPath: (directory: boolean, onSelect: (path: string) => void, initialPath?: string) => void;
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

  function pickKey() {
    pickPath(false, (file) => set({ keyFile: file }), remote.keyFile || undefined);
  }

  async function save() {
    setBusy(true);
    setResult(null);
    try {
      const text = await apiInvoke<string>("setup_remote", {
        remote,
        password: remote.auth === "password" && password ? password : null,
      });
      setResult({ ok: true, text });
      setPassword("");
    } catch (err) {
      if (!isAuthRequiredError(err)) {
        setResult({ ok: false, text: errorText(err) });
      }
    } finally {
      apiInvoke<Config>("get_config").then(onConfig).catch(() => {});
      setBusy(false);
    }
  }

  return (
    <div className="stack">
      <div className="card">
        <h3>{t.remote.title}</h3>
        <p className="hint">{t.remote.hint}</p>
        <div className="grid">
          <label>
            {t.remote.name}
            <input
              value={remote.name}
              disabled={nameLocked}
              title={nameLocked ? t.remote.nameLocked : ""}
              onChange={(e) => set({ name: e.target.value })}
            />
          </label>
          <label>
            {t.remote.host}
            <input
              value={remote.host}
              onChange={(e) => set({ host: e.target.value })}
              placeholder="u123456.your-storagebox.de"
            />
          </label>
          <label>
            {t.remote.port}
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
            {t.remote.user}
            <input
              value={remote.user}
              onChange={(e) => set({ user: e.target.value })}
              placeholder="u123456"
            />
          </label>

          <div className="wide">
            {t.remote.authMethod}
            <div className="segmented">
              <button
                className={remote.auth === "key" ? "active" : ""}
                onClick={() => set({ auth: "key" })}
              >
                {t.remote.sshKeyRecommended}
              </button>
              <button
                className={remote.auth === "password" ? "active" : ""}
                onClick={() => set({ auth: "password" })}
              >
                {t.remote.password}
              </button>
            </div>
          </div>

          {remote.auth === "key" ? (
            <label className="wide">
              {t.remote.privateKeyFile}
              <div className="row">
                <input
                  value={remote.keyFile}
                  onChange={(e) => set({ keyFile: e.target.value })}
                  placeholder="~/.ssh/id_ed25519"
                />
                <button onClick={pickKey}>{t.remote.choose}</button>
              </div>
            </label>
          ) : (
            <label className="wide">
              {t.remote.storageBoxPassword}
              <input
                type="password"
                autoComplete="off"
                value={password}
                onChange={(e) => setPassword(e.target.value)}
                placeholder={
                  config.remote.auth === "password"
                    ? t.remote.keepPasswordPlaceholder
                    : t.remote.enterPasswordPlaceholder
                }
              />
            </label>
          )}
        </div>
        <p className="hint">{remote.auth === "key" ? t.remote.keyHint : t.remote.passwordHint}</p>
        <div className="card-actions">
          <button className="primary" disabled={busy} onClick={save}>
            {busy ? t.remote.testing : t.remote.saveAndTest}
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
  t,
  pickPath,
  askConfirm,
  serverInfo,
  availableUpdate,
  installingUpdate,
  onDesktopUpdateFound,
  onInstallDesktopUpdate,
  serverUpdate,
  serverUpdatePhase,
  onServerUpdateFound,
  onInstallServerUpdate,
  onRefreshServerInfo,
}: {
  config: Config;
  call: Call;
  applyConfig: (p: Promise<Config | undefined>) => Promise<Config | undefined>;
  t: Strings;
  pickPath: (directory: boolean, onSelect: (path: string) => void, initialPath?: string) => void;
  askConfirm: ConfirmFn;
  serverInfo: ServerInfo | null;
  availableUpdate: Awaited<ReturnType<typeof apiCheckUpdate>> | null;
  installingUpdate: boolean;
  onDesktopUpdateFound: (u: Awaited<ReturnType<typeof apiCheckUpdate>> | null) => void;
  onInstallDesktopUpdate: () => Promise<void>;
  serverUpdate: ServerUpdateInfo | null;
  serverUpdatePhase: "idle" | "downloading" | "restarting";
  onServerUpdateFound: (info: ServerUpdateInfo | null) => void;
  onInstallServerUpdate: (info?: ServerUpdateInfo | null) => Promise<void>;
  onRefreshServerInfo: () => Promise<void>;
}) {
  const [interval, setIntervalMinutes] = useState(config.intervalMinutes);
  const [maxDelete, setMaxDelete] = useState(config.maxDelete);
  const [transfers, setTransfers] = useState(config.transfers || 8);
  const [extraExcludesText, setExtraExcludesText] = useState(
    (config.extraExcludes ?? []).join("\n"),
  );
  const [watchChanges, setWatchChanges] = useState(config.watchChanges);
  const [autoReconnect, setAutoReconnect] = useState(config.autoReconnect ?? true);
  const [reconnectIntervalSeconds, setReconnectIntervalSeconds] = useState(
    config.reconnectIntervalSeconds || 30,
  );
  const [rclonePath, setRclonePath] = useState(config.rclonePath);
  const [language, setLanguage] = useState<LanguageSetting>(config.language || "auto");
  const [version, setVersion] = useState<string>(t.settings.checking);
  const [autostart, setAutostart] = useState(false);
  const [saved, setSaved] = useState(false);
  const [updateMsg, setUpdateMsg] = useState<string | null>(null);
  const [updating, setUpdating] = useState(false);
  const [detectingRclone, setDetectingRclone] = useState(false);
  const [detectMsg, setDetectMsg] = useState<string | null>(null);

  // Server-mode network, service & auth state
  const initBind = config.bindAddress || serverInfo?.bindAddress || "127.0.0.1";
  const [bindMode, setBindMode] = useState<"local" | "all" | "custom">(
    initBind === "127.0.0.1" ? "local" : initBind === "0.0.0.0" ? "all" : "custom",
  );
  const [customBind, setCustomBind] = useState(
    initBind !== "127.0.0.1" && initBind !== "0.0.0.0" ? initBind : "",
  );
  const [port, setPort] = useState(config.port || serverInfo?.port || 8765);
  const [firewallScope, setFirewallScope] = useState(
    config.firewallScope || serverInfo?.firewallScope || "local_vpn",
  );
  const [netMsg, setNetMsg] = useState<{ ok: boolean; text: string } | null>(null);
  const [savingNet, setSavingNet] = useState(false);
  const [copiedUrl, setCopiedUrl] = useState<string | null>(null);
  const [svcBusy, setSvcBusy] = useState(false);
  const [svcMsg, setSvcMsg] = useState<{ ok: boolean; text: string } | null>(null);
  const [newPass, setNewPass] = useState("");
  const [passMsg, setPassMsg] = useState<string | null>(null);

  useEffect(() => {
    setLanguage(config.language || "auto");
  }, [config.language]);

  async function autoDetectRclone() {
    setDetectingRclone(true);
    setDetectMsg(null);
    try {
      const found = await apiInvoke<string>("detect_rclone");
      setRclonePath(found);
      setDetectMsg(t.settings.detectedPath(found));
    } catch (err) {
      setDetectMsg(errorText(err));
    } finally {
      setDetectingRclone(false);
    }
  }

  function browseRclone() {
    pickPath(
      false,
      (file) => {
        setRclonePath(file);
        setDetectMsg(null);
      },
      rclonePath || undefined,
    );
  }

  async function checkUpdates() {
    setUpdating(true);
    setUpdateMsg(t.settings.checkingUpdates);
    try {
      if (!isTauri) {
        const cur = serverInfo?.version ?? "";
        const plat = serverInfo?.platform ?? "linux";
        const found = await apiCheckServerUpdate(cur, plat);
        if (!found) {
          onServerUpdateFound(null);
          setUpdateMsg(t.settings.upToDate(cur));
        } else {
          onServerUpdateFound(found);
          setUpdateMsg(`${t.server.serverUpdateReady} v${found.version} (${found.tag})`);
        }
        return;
      }
      const update = await apiCheckUpdate();
      if (!update) {
        onDesktopUpdateFound(null);
        const current = await apiGetVersion().catch(() => "");
        setUpdateMsg(t.settings.upToDate(current));
        return;
      }
      onDesktopUpdateFound(update);
      setUpdateMsg(t.settings.versionReady(update.version));
    } catch (err) {
      setUpdateMsg(t.settings.checkFailed(errorText(err)));
    } finally {
      setUpdating(false);
    }
  }

  const checkVersion = () =>
    apiInvoke<string>("rclone_version")
      .then(setVersion)
      .catch((err) => setVersion(`${t.settings.notFound} ${errorText(err)}`));

  useEffect(() => {
    checkVersion();
    if (isTauri) {
      apiIsAutostartEnabled().then(setAutostart).catch(() => {});
    }
  }, []);

  async function save() {
    const extraExcludes = extraExcludesText
      .split(/\r?\n/)
      .map((s) => s.trim())
      .filter((s) => s.length > 0 && !s.startsWith("-"));
    const next = await applyConfig(
      call<Config>("save_settings", {
        intervalMinutes: interval,
        maxDelete,
        watchChanges,
        rclonePath,
        transfers,
        extraExcludes,
        language,
        autoReconnect,
        reconnectIntervalSeconds,
      }),
    );
    if (!next) return;
    setSaved(true);
    setTimeout(() => setSaved(false), 2000);
    checkVersion();
  }

  async function saveNetwork() {
    setNetMsg(null);
    setSavingNet(true);
    const bindAddress =
      bindMode === "local" ? "127.0.0.1" : bindMode === "all" ? "0.0.0.0" : customBind.trim();
    const prevPort = serverInfo?.activePort ?? port;
    try {
      const resp = await call<SaveNetworkResponse>("save_network", {
        bindAddress,
        port,
        firewallScope,
      });
      if (resp) {
        await applyConfig(Promise.resolve(resp.config));
        const parts = [t.server.networkAppliedNow];
        if (resp.firewallMessage) parts.push(resp.firewallMessage);
        setNetMsg({ ok: resp.firewallOk, text: parts.join(" ") });
        if (resp.rebound && port !== prevPort) {
          window.setTimeout(() => {
            window.location.href = `${window.location.protocol}//${window.location.hostname}:${port}/`;
          }, 900);
        } else {
          window.setTimeout(async () => {
            reconnectEvents();
            await onRefreshServerInfo();
          }, 700);
        }
      }
    } finally {
      setSavingNet(false);
    }
  }

  async function installService() {
    setSvcBusy(true);
    setSvcMsg(null);
    try {
      const resp = await apiInvoke<{ ok: boolean; message: string; handoff?: boolean }>(
        "service_install",
      );
      setSvcMsg({
        ok: true,
        text: resp.handoff ? t.server.serviceHandoffNote : resp.message,
      });
      if (resp.handoff) {
        window.setTimeout(() => {
          reconnectEvents();
          onRefreshServerInfo();
        }, 3500);
      } else {
        await onRefreshServerInfo();
      }
    } catch (err) {
      setSvcMsg({ ok: false, text: errorText(err) });
    } finally {
      setSvcBusy(false);
    }
  }

  async function uninstallService() {
    if (
      !(await askConfirm(t.server.uninstallServiceConfirm, {
        confirmLabel: t.server.uninstallServiceBtn,
        danger: true,
      }))
    ) {
      return;
    }
    setSvcBusy(true);
    setSvcMsg(null);
    try {
      const resp = await apiInvoke<{ ok: boolean; message: string }>("service_uninstall");
      setSvcMsg({ ok: true, text: resp.message });
      await onRefreshServerInfo();
    } catch (err) {
      setSvcMsg({ ok: false, text: errorText(err) });
    } finally {
      setSvcBusy(false);
    }
  }

  function copyAccessUrl(url: string) {
    navigator.clipboard?.writeText(url).catch(() => {});
    setCopiedUrl(url);
    window.setTimeout(() => setCopiedUrl(null), 1500);
  }

  async function savePassword() {
    setPassMsg(null);
    const ok = await call("set_web_password", { password: newPass });
    if (ok !== undefined) {
      setNewPass("");
      setPassMsg(t.server.passwordUpdated);
      await onRefreshServerInfo();
    }
  }

  async function clearPassword() {
    if (
      !(await askConfirm(t.server.clearPasswordConfirm, {
        confirmLabel: t.server.clearPasswordBtn,
        danger: true,
      }))
    ) {
      return;
    }
    setPassMsg(null);
    const ok = await call("set_web_password", { password: "" });
    if (ok !== undefined) {
      setPassMsg(t.server.passwordCleared);
      await onRefreshServerInfo();
    }
  }

  async function toggleAutostart(on: boolean) {
    try {
      if (on) await apiEnableAutostart();
      else await apiDisableAutostart();
    } finally {
      setAutostart(await apiIsAutostartEnabled().catch(() => false));
    }
  }

  const intervals = [5, 10, 15, 30, 60, 120];
  if (!intervals.includes(interval)) intervals.push(interval);

  const transferOptions = [2, 4, 8, 12, 16, 24, 32];
  if (!transferOptions.includes(transfers)) transferOptions.push(transfers);

  const reconnectOptions = [15, 30, 60, 120, 300];
  if (!reconnectOptions.includes(reconnectIntervalSeconds)) {
    reconnectOptions.push(reconnectIntervalSeconds);
  }

  return (
    <div className="stack">
      <div className="card">
        <h3>{t.settings.syncSection}</h3>
        <div className="grid">
          <label>
            {t.settings.interval}
            <select
              value={interval}
              onChange={(e) => setIntervalMinutes(Number(e.target.value))}
            >
              {intervals
                .sort((a, b) => a - b)
                .map((m) => (
                  <option key={m} value={m}>
                    {m} {t.settings.minutesUnit}
                  </option>
                ))}
            </select>
          </label>
          <label>
            {t.settings.maxDelete}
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
          <label>
            {t.settings.transfers}
            <select
              value={transfers}
              onChange={(e) => setTransfers(Number(e.target.value))}
            >
              {transferOptions
                .sort((a, b) => a - b)
                .map((n) => (
                  <option key={n} value={n}>
                    {n}
                  </option>
                ))}
            </select>
          </label>
          <label>
            {t.settings.language}
            <select
              value={language}
              onChange={(e) => setLanguage(e.target.value as LanguageSetting)}
            >
              <option value="auto">{t.settings.langAuto}</option>
              <option value="tr">Türkçe</option>
              <option value="en">English</option>
            </select>
          </label>
          <label className="wide">
            {t.settings.rclonePath}
            <div className="row">
              <input
                value={rclonePath}
                onChange={(e) => setRclonePath(e.target.value)}
                placeholder="C:\Program Files\rclone\rclone.exe"
              />
              <button type="button" disabled={detectingRclone} onClick={autoDetectRclone}>
                {detectingRclone ? t.settings.detecting : t.settings.autoDetect}
              </button>
              <button type="button" onClick={browseRclone}>
                {t.settings.browse}
              </button>
            </div>
            {detectMsg && <span className="hint">{detectMsg}</span>}
          </label>
          <label className="wide">
            {t.settings.extraExcludes}
            <textarea
              rows={3}
              value={extraExcludesText}
              onChange={(e) => setExtraExcludesText(e.target.value)}
              placeholder={t.settings.extraExcludesPlaceholder}
            />
          </label>
        </div>
        <label className="toggle" style={{ marginTop: 12 }}>
          <input
            type="checkbox"
            checked={watchChanges}
            onChange={(e) => setWatchChanges(e.target.checked)}
          />
          {t.settings.watchChanges}
        </label>
        <div className="row" style={{ marginTop: 10, alignItems: "center", flexWrap: "wrap", gap: 14 }}>
          <label className="toggle">
            <input
              type="checkbox"
              checked={autoReconnect}
              onChange={(e) => setAutoReconnect(e.target.checked)}
            />
            {t.settings.autoReconnect}
          </label>
          {autoReconnect && (
            <label style={{ display: "flex", alignItems: "center", gap: 8, fontSize: 12, color: "var(--muted)" }}>
              {t.settings.reconnectInterval}
              <select
                value={reconnectIntervalSeconds}
                onChange={(e) => setReconnectIntervalSeconds(Number(e.target.value))}
                style={{ width: "auto" }}
              >
                {reconnectOptions
                  .sort((a, b) => a - b)
                  .map((s) => (
                    <option key={s} value={s}>
                      {s >= 60 && s % 60 === 0
                        ? `${s / 60} ${t.settings.minutesUnit}`
                        : `${s} ${t.settings.secondsUnit}`}
                    </option>
                  ))}
              </select>
            </label>
          )}
        </div>
        <p className="hint">
          {t.settings.transfersHint} {t.settings.syncHintPrefix} {version}
        </p>
        <div className="card-actions">
          <button className="primary" onClick={save}>
            {saved ? t.settings.saved : t.settings.save}
          </button>
        </div>
      </div>

      {!isTauri ? (
        <>
          <div className="card">
            <div className="card-head">
              <h3>{t.server.networkTitle}</h3>
              {serverInfo && (
                <span className="badge ok">
                  {t.server.activeListeningLabel} {serverInfo.activeBind}:{serverInfo.activePort}
                </span>
              )}
            </div>
            <p className="hint">{t.server.networkHint}</p>
            <div className="grid">
              <label>
                {t.server.bindMode}
                <select
                  value={bindMode}
                  onChange={(e) =>
                    setBindMode(e.target.value as "local" | "all" | "custom")
                  }
                >
                  <option value="local">{t.server.bindLocal}</option>
                  <option value="all">{t.server.bindAll}</option>
                  <option value="custom">{t.server.bindCustom}</option>
                </select>
              </label>
              <label>
                {t.server.portLabel}
                <input
                  type="number"
                  min={1}
                  max={65535}
                  value={port}
                  onChange={(e) => {
                    const p = Number(e.target.value);
                    setPort(p >= 1 && p <= 65535 ? p : 8765);
                  }}
                />
              </label>
              {bindMode === "custom" && (
                <label className="wide">
                  {t.server.bindIpLabel}
                  <input
                    value={customBind}
                    onChange={(e) => setCustomBind(e.target.value)}
                    placeholder="100.94.49.214"
                  />
                </label>
              )}
              {serverInfo?.platform === "windows" && bindMode !== "local" && (
                <label className="wide">
                  {t.server.firewallScopeLabel}
                  <select
                    value={firewallScope}
                    onChange={(e) => setFirewallScope(e.target.value)}
                  >
                    <option value="local_vpn">{t.server.fwLocalVpn}</option>
                    <option value="local">{t.server.fwLocal}</option>
                    <option value="vpn">{t.server.fwVpn}</option>
                    <option value="any">{t.server.fwAny}</option>
                    <option value="none">{t.server.fwNone}</option>
                  </select>
                </label>
              )}
            </div>
            {serverInfo && serverInfo.accessUrls && serverInfo.accessUrls.length > 0 && (
              <div className="access-urls">
                <div className="hint" style={{ marginBottom: 6 }}>
                  {t.server.accessUrlsLabel}
                </div>
                {serverInfo.accessUrls.map((u) => (
                  <div key={u.url} className="access-url-row">
                    <span className="access-url-label">{u.label}</span>
                    <a href={u.url} target="_blank" rel="noreferrer" className="access-url-link">
                      {u.url}
                    </a>
                    <button
                      type="button"
                      className="ghost small-btn"
                      onClick={() => copyAccessUrl(u.url)}
                    >
                      {copiedUrl === u.url ? t.server.copied : t.server.copyUrl}
                    </button>
                  </div>
                ))}
              </div>
            )}
            <div className="card-actions">
              <button className="primary" disabled={savingNet} onClick={saveNetwork}>
                {t.server.saveNetwork}
              </button>
              {netMsg && (
                <span className="hint" style={{ color: netMsg.ok ? "var(--good)" : "var(--warn)" }}>
                  {netMsg.text}
                </span>
              )}
            </div>
          </div>

          <div className="card">
            <div className="card-head">
              <h3>{t.server.serviceTitle}</h3>
              {serverInfo && (
                <span
                  className={`badge ${
                    serverInfo.runningAsService || serverInfo.serviceRunning
                      ? "ok"
                      : "needs_init"
                  }`}
                >
                  {serverInfo.runningAsService || serverInfo.serviceRunning
                    ? t.server.serviceActiveBadge
                    : serverInfo.serviceInstalled
                      ? t.server.serviceInstalledStoppedBadge
                      : t.server.serviceForegroundBadge}
                </span>
              )}
            </div>
            <p className="hint">{t.server.serviceHint}</p>
            {serverInfo && (
              <p className="hint">
                {t.server.configDirLabel} <code>{serverInfo.configDir}</code> ·{" "}
                {t.server.uptimeLabel} {Math.floor(serverInfo.uptimeSeconds / 60)} dk
              </p>
            )}
            <div className="card-actions">
              {(!serverInfo?.serviceInstalled || !serverInfo.runningAsService) && (
                <button className="primary" disabled={svcBusy} onClick={installService}>
                  {svcBusy ? t.server.installingService : t.server.installServiceBtn}
                </button>
              )}
              {serverInfo?.serviceInstalled && (
                <button className="danger ghost" disabled={svcBusy} onClick={uninstallService}>
                  {t.server.uninstallServiceBtn}
                </button>
              )}
              {svcMsg && (
                <span className="hint" style={{ color: svcMsg.ok ? "var(--good)" : "var(--bad)" }}>
                  {svcMsg.text}
                </span>
              )}
            </div>
          </div>

          <div className="card">
            <h3>{t.server.authTitle}</h3>
            <p className="hint">
              {serverInfo?.authEnabled
                ? t.server.authEnabledHint
                : t.server.authDisabledHint}
            </p>
            <div className="grid">
              <label className="wide">
                {t.server.newPasswordLabel}
                <input
                  type="password"
                  autoComplete="new-password"
                  value={newPass}
                  onChange={(e) => setNewPass(e.target.value)}
                  placeholder={t.server.newPasswordPlaceholder}
                />
              </label>
            </div>
            <div className="card-actions">
              <button
                className="primary"
                disabled={newPass.length < 4}
                onClick={savePassword}
              >
                {t.server.setPasswordBtn}
              </button>
              {serverInfo?.authEnabled && (
                <button className="danger ghost" onClick={clearPassword}>
                  {t.server.clearPasswordBtn}
                </button>
              )}
              {passMsg && <span className="hint">{passMsg}</span>}
            </div>
          </div>

          <div className="card">
            <h3>{t.settings.systemSection}</h3>
            <p className="hint">{t.server.updateChannelNote}</p>
            <p className="hint">
              {t.server.cliUpdateHint}{" "}
              <code>storagebox-sync-server update</code> ·{" "}
              <code>storagebox-sync-server status</code> ·{" "}
              <code>storagebox-sync-server restart-service</code>
            </p>
            <div className="card-actions">
              <button
                disabled={updating || serverUpdatePhase !== "idle"}
                onClick={checkUpdates}
              >
                {updating ? t.settings.checkingUpdates : t.server.checkServerUpdates}
              </button>
              {serverUpdate && serverUpdate.selfUpdateSupported !== false && (
                <button
                  className="primary"
                  disabled={serverUpdatePhase !== "idle"}
                  onClick={() => onInstallServerUpdate(serverUpdate)}
                >
                  {serverUpdatePhase === "downloading"
                    ? t.server.installingServerUpdate
                    : serverUpdatePhase === "restarting"
                      ? t.server.restartingServer
                      : `${t.server.installServerUpdateNow} (v${serverUpdate.version})`}
                </button>
              )}
              {updateMsg && <span className="hint">{updateMsg}</span>}
            </div>
          </div>
        </>
      ) : (
        <div className="card">
          <h3>{t.settings.systemSection}</h3>
          <label className="toggle">
            <input
              type="checkbox"
              checked={autostart}
              onChange={(e) => toggleAutostart(e.target.checked)}
            />
            {t.settings.autostart}
          </label>
          <p className="hint">{t.settings.trayHint}</p>
          <div className="card-actions">
            <button disabled={updating || installingUpdate} onClick={checkUpdates}>
              {updating ? t.settings.checkingUpdates : t.settings.checkUpdates}
            </button>
            {availableUpdate && (
              <button
                className="primary"
                disabled={installingUpdate}
                onClick={onInstallDesktopUpdate}
              >
                {installingUpdate
                  ? t.updateBanner.downloading
                  : `${t.updateBanner.updateNow} (v${availableUpdate.version})`}
              </button>
            )}
            {updateMsg && <span className="hint">{updateMsg}</span>}
          </div>
        </div>
      )}
    </div>
  );
}

function LogsTab({
  logs,
  t,
  onClear,
}: {
  logs: LogLine[];
  t: Strings;
  onClear: () => void;
}) {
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
          placeholder={t.logs.searchPlaceholder}
        />
        {!isTauri && (
          <a className="btn-link" href="/api/download_log" download="storagebox-sync-server.log">
            {t.server.downloadLog}
          </a>
        )}
        <button onClick={onClear}>{t.logs.clear}</button>
      </div>
      <div className="logs">
        {visible.length === 0 && <div className="hint">{t.logs.empty}</div>}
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
