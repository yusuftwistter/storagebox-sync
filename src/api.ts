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

type SseListener = (payload: unknown) => void;
let sseSource: EventSource | null = null;
const sseListeners = new Map<string, Set<SseListener>>();

function ensureSse() {
  if (sseSource || typeof EventSource === "undefined") return;
  const es = new EventSource("/api/events");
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

export async function apiCheckUpdate() {
  if (!isTauri) return null;
  return tauriCheckUpdate();
}

export async function apiRelaunch(): Promise<void> {
  if (isTauri) await tauriRelaunch();
}
