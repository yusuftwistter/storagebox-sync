import { invoke as tauriInvoke } from "@tauri-apps/api/core";
import { getVersion as tauriGetVersion } from "@tauri-apps/api/app";
import { listen as tauriListen } from "@tauri-apps/api/event";
import { open as tauriOpen } from "@tauri-apps/plugin-dialog";
import {
  disable as tauriDisableAutostart,
  enable as tauriEnableAutostart,
  isEnabled as tauriIsAutostartEnabled,
} from "@tauri-apps/plugin-autostart";
import { check as tauriCheckUpdate } from "@tauri-apps/plugin-updater";
import { relaunch as tauriRelaunch } from "@tauri-apps/plugin-process";

export const isTauri =
  typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;

export type UnlistenFn = () => void;

class AuthRequiredError extends Error {
  constructor() {
    super("AUTH_REQUIRED");
    this.name = "AuthRequiredError";
  }
}

export function isAuthRequiredError(err: unknown): boolean {
  return err instanceof AuthRequiredError || String(err).includes("AUTH_REQUIRED");
}

let onAuthRequiredCb: (() => void) | null = null;
export function setAuthRequiredHandler(cb: (() => void) | null) {
  onAuthRequiredCb = cb;
}

export async function apiInvoke<T>(
  cmd: string,
  args?: Record<string, unknown>,
): Promise<T> {
  if (isTauri) {
    return tauriInvoke<T>(cmd, args);
  }
  const res = await fetch(`/api/${cmd}`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    credentials: "same-origin",
    body: JSON.stringify(args ?? {}),
  });
  if (res.status === 401) {
    onAuthRequiredCb?.();
    throw new AuthRequiredError();
  }
  const text = await res.text();
  if (!res.ok) {
    let msg = text;
    try {
      const parsed = JSON.parse(text);
      if (typeof parsed === "string") msg = parsed;
      else if (parsed && typeof parsed.error === "string") msg = parsed.error;
    } catch {
      // keep raw text
    }
    throw msg || `HTTP ${res.status}`;
  }
  if (!text) return undefined as T;
  return JSON.parse(text) as T;
}

export async function apiGetVersion(): Promise<string> {
  if (isTauri) {
    return tauriGetVersion();
  }
  const info = await apiInvoke<{ version: string }>("server_info").catch(() => null);
  return info?.version ?? "";
}

export type ServerConnectionState = "connected" | "reconnecting";

type SseListener = (payload: unknown) => void;
let sseSource: EventSource | null = null;
const sseListeners = new Map<string, Set<SseListener>>();
let onServerConnCb: ((state: ServerConnectionState, reconnected: boolean) => void) | null = null;
let sseDisconnected = false;
let healthPollTimer: number | null = null;

export function setServerConnectionHandler(
  cb: ((state: ServerConnectionState, reconnected: boolean) => void) | null,
) {
  onServerConnCb = cb;
}

function stopHealthReconnectLoop() {
  if (healthPollTimer !== null) {
    window.clearInterval(healthPollTimer);
    healthPollTimer = null;
  }
}

function startHealthReconnectLoop() {
  if (isTauri || healthPollTimer !== null) return;
  healthPollTimer = window.setInterval(async () => {
    const ok = await checkServerHealthNow();
    if (ok) {
      stopHealthReconnectLoop();
      reconnectEvents();
    }
  }, 3000);
}

export async function checkServerHealthNow(): Promise<boolean> {
  if (isTauri) return true;
  try {
    const res = await fetch(`/api/health?_t=${Date.now()}`, {
      cache: "no-store",
      credentials: "same-origin",
    });
    if (!res.ok) return false;
    const data = (await res.json().catch(() => null)) as { ok?: boolean } | null;
    if (data?.ok) {
      const wasDown = sseDisconnected;
      sseDisconnected = false;
      stopHealthReconnectLoop();
      onServerConnCb?.("connected", wasDown);
      return true;
    }
  } catch {
    // still unreachable
  }
  return false;
}

function ensureSse() {
  if (sseSource || typeof EventSource === "undefined") return;
  const es = new EventSource("/api/events");
  es.onopen = () => {
    const wasDown = sseDisconnected;
    sseDisconnected = false;
    stopHealthReconnectLoop();
    onServerConnCb?.("connected", wasDown);
  };
  es.onerror = () => {
    if (sseSource !== es) return;
    sseDisconnected = true;
    onServerConnCb?.("reconnecting", false);
    if (es.readyState === EventSource.CLOSED) {
      sseSource = null;
    }
    startHealthReconnectLoop();
  };
  for (const evt of ["state", "logs_batch", "log"]) {
    es.addEventListener(evt, (e: MessageEvent) => {
      try {
        const data = JSON.parse(e.data);
        sseListeners.get(evt)?.forEach((fn) => fn(data));
      } catch {
        // ignore malformed event
      }
    });
  }
  sseSource = es;
}

export function reconnectEvents() {
  stopHealthReconnectLoop();
  if (sseSource) {
    sseSource.close();
    sseSource = null;
  }
  if (!isTauri && sseListeners.size > 0) {
    ensureSse();
  }
}

export async function apiListen<T>(
  event: string,
  handler: (payload: T) => void,
): Promise<UnlistenFn> {
  if (isTauri) {
    return tauriListen<T>(event, (e) => handler(e.payload));
  }
  let set = sseListeners.get(event);
  if (!set) {
    set = new Set();
    sseListeners.set(event, set);
  }
  const wrapped: SseListener = (p) => handler(p as T);
  set.add(wrapped);
  ensureSse();
  return () => {
    set?.delete(wrapped);
    if (set && set.size === 0) {
      sseListeners.delete(event);
    }
    if (sseListeners.size === 0 && sseSource) {
      sseSource.close();
      sseSource = null;
    }
  };
}

export async function pickNativePath(directory: boolean): Promise<string | null> {
  if (!isTauri) return null;
  const res = await tauriOpen({ directory, multiple: false });
  return typeof res === "string" ? res : null;
}

export async function apiIsAutostartEnabled(): Promise<boolean> {
  if (!isTauri) return false;
  return tauriIsAutostartEnabled();
}

export async function apiEnableAutostart(): Promise<void> {
  if (isTauri) await tauriEnableAutostart();
}

export async function apiDisableAutostart(): Promise<void> {
  if (isTauri) await tauriDisableAutostart();
}

export interface ServerUpdateInfo {
  version: string;
  tag: string;
  releaseUrl: string;
  downloadUrl: string;
  sha256?: string | null;
  selfUpdateSupported?: boolean;
}

interface BackendUpdateInfo {
  currentVersion: string;
  latestVersion: string;
  updateAvailable: boolean;
  tag: string;
  releaseUrl: string;
  downloadUrl: string;
  sha256?: string | null;
}

export interface ServerSelfUpdateResponse {
  ok: boolean;
  updated: boolean;
  version: string;
  message: string;
}

function compareSemver(a: string, b: string): number {
  const pa = a.replace(/^v/, "").split(".").map((n) => parseInt(n, 10) || 0);
  const pb = b.replace(/^v/, "").split(".").map((n) => parseInt(n, 10) || 0);
  for (let i = 0; i < Math.max(pa.length, pb.length); i++) {
    const diff = (pa[i] ?? 0) - (pb[i] ?? 0);
    if (diff !== 0) return diff;
  }
  return 0;
}

/** Checks the dedicated `server-v*` release channel via the server backend (independent of Desktop `v*` releases). */
export async function apiCheckServerUpdate(
  currentVersion: string,
  platform: string,
): Promise<ServerUpdateInfo | null> {
  if (isTauri) return null;
  try {
    const info = await apiInvoke<BackendUpdateInfo>("check_server_update");
    if (!info.updateAvailable) return null;
    return {
      version: info.latestVersion,
      tag: info.tag,
      releaseUrl: info.releaseUrl,
      downloadUrl: info.downloadUrl,
      sha256: info.sha256 ?? null,
      selfUpdateSupported: true,
    };
  } catch (err) {
    if (isAuthRequiredError(err)) throw err;
    // Fallback to direct GitHub query if talking to an older server without /api/check_server_update
    const msg = String(err);
    if (!msg.includes("404")) throw err;
    const res = await fetch(
      "https://api.github.com/repos/yusuftwistter/storagebox-sync/releases?per_page=20",
      { headers: { Accept: "application/vnd.github+json" } },
    );
    if (!res.ok) throw new Error(`HTTP ${res.status}`);
    const releases = (await res.json()) as Array<{
      tag_name: string;
      draft: boolean;
      html_url: string;
      assets?: Array<{ name: string; browser_download_url: string }>;
    }>;
    const latest = releases.find(
      (r) => !r.draft && typeof r.tag_name === "string" && r.tag_name.startsWith("server-v"),
    );
    if (!latest) return null;
    const latestVer = latest.tag_name.slice("server-v".length);
    if (currentVersion && compareSemver(latestVer, currentVersion) <= 0) {
      return null;
    }
    const wantName =
      platform === "windows"
        ? "storagebox-sync-server-windows-x64.exe"
        : "storagebox-sync-server-linux-x64";
    const asset = latest.assets?.find((a) => a.name === wantName);
    return {
      version: latestVer,
      tag: latest.tag_name,
      releaseUrl: latest.html_url,
      downloadUrl: asset?.browser_download_url ?? latest.html_url,
      selfUpdateSupported: false,
    };
  }
}

export async function apiRunServerSelfUpdate(): Promise<ServerSelfUpdateResponse> {
  return apiInvoke<ServerSelfUpdateResponse>("server_self_update");
}

/** Polls `/api/health` after a self-update until the restarted server responds. */
export async function waitForServerBackOnline(
  expectedVersion?: string,
  timeoutMs = 60_000,
): Promise<boolean> {
  const start = Date.now();
  await new Promise((r) => setTimeout(r, 1500));
  let sawDowntime = false;
  while (Date.now() - start < timeoutMs) {
    try {
      const res = await fetch(`/api/health?_t=${Date.now()}`, {
        cache: "no-store",
        credentials: "same-origin",
      });
      if (res.ok) {
        const data = (await res.json().catch(() => null)) as {
          ok?: boolean;
          version?: string;
          uptimeSeconds?: number;
        } | null;
        if (data?.ok) {
          const versionMatches = expectedVersion && data.version === expectedVersion;
          const freshRestart =
            sawDowntime ||
            (typeof data.uptimeSeconds === "number" && data.uptimeSeconds < 12);
          if (versionMatches || freshRestart) {
            return true;
          }
        }
      } else {
        sawDowntime = true;
      }
    } catch {
      sawDowntime = true;
    }
    await new Promise((r) => setTimeout(r, 1500));
  }
  return false;
}

export async function apiCheckUpdate() {
  if (!isTauri) return null;
  return tauriCheckUpdate();
}

export async function apiRelaunch(): Promise<void> {
  if (isTauri) await tauriRelaunch();
}
