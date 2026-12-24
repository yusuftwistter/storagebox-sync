export type PairState =
  | "idle"
  | "syncing"
  | "ok"
  | "error"
  | "offline"
  | "needs_init"
  | "blocked";

export type LanguageSetting = "auto" | "tr" | "en";
export type ResolvedLang = "tr" | "en";

export interface SyncPair {
  id: string;
  name: string;
  local: string;
  remote: string;
  enabled: boolean;
  initialized: boolean;
}

export interface RemoteConfig {
  name: string;
  host: string;
  port: number;
  user: string;
  auth: "key" | "password";
  keyFile: string;
}

export interface Config {
  pairs: SyncPair[];
  intervalMinutes: number;
  maxDelete: number;
  watchChanges: boolean;
  rclonePath: string;
  remote: RemoteConfig;
  language: LanguageSetting;
  transfers: number;
  extraExcludes: string[];
  autoReconnect: boolean;
  reconnectIntervalSeconds: number;
  bindAddress?: string;
  port?: number;
  firewallScope?: string;
  hasPassword?: boolean;
}

export interface AccessUrl {
  kind: "local" | "lan" | "vpn" | "other" | string;
  label: string;
  url: string;
}

export interface ServerInfo {
  version: string;
  platform: string;
  bindAddress: string;
  port: number;
  activeBind: string;
  activePort: number;
  firewallScope: string;
  accessUrls: AccessUrl[];
  configDir: string;
  exePath: string;
  authEnabled: boolean;
  authenticated: boolean;
  isLocalClient: boolean;
  needsRestart: boolean;
  serviceInstalled: boolean;
  serviceRunning: boolean;
  runningAsService: boolean;
  uptimeSeconds: number;
}

export interface SaveNetworkResponse {
  config: Config;
  rebound: boolean;
  firewallOk: boolean;
  firewallMessage: string;
  accessUrls: AccessUrl[];
}

export interface FsEntry {
  name: string;
  path: string;
  isDir: boolean;
}

export interface BrowseResult {
  current: string;
  parent: string | null;
  entries: FsEntry[];
}

export interface ActiveTransfer {
  name: string;
  size: number;
  bytes: number;
  percentage: number;
  speed: number;
}

export interface SyncProgress {
  phase: "listing" | "transferring" | "finalizing" | string;
  bytes: number;
  totalBytes: number;
  percentage: number | null;
  transfers: number;
  totalTransfers: number;
  checks: number;
  totalChecks: number;
  listed: number;
  speed: number;
  etaSeconds: number | null;
  errors: number;
  elapsedSeconds: number;
  activeFiles: ActiveTransfer[];
}

export interface PairStatus {
  state: PairState;
  lastSync: string | null;
  message: string | null;
  progress: SyncProgress | null;
}

export interface Snapshot {
  paused: boolean;
  running: boolean;
  offline: boolean;
  reconnecting: boolean;
  reconnectAttempts: number;
  nextReconnectSeconds: number | null;
  pairs: Record<string, PairStatus>;
}

export interface LogLine {
  time: string;
  pair: string | null;
  text: string;
}
