export type PairState =
  | "idle"
  | "syncing"
  | "ok"
  | "error"
  | "offline"
  | "needs_init"
  | "blocked";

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
}

export interface PairStatus {
  state: PairState;
  lastSync: string | null;
  message: string | null;
}

export interface Snapshot {
  paused: boolean;
  running: boolean;
  pairs: Record<string, PairStatus>;
}

export interface LogLine {
  time: string;
  pair: string | null;
  text: string;
}
