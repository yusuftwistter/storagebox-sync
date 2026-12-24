use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use serde::Serialize;
use tauri::window::{ProgressBarState, ProgressBarStatus};
use tauri::{AppHandle, Emitter, Manager};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::sync::Notify;

use crate::config::{self, Config, SyncPair};
use crate::tray_icon::{self, TrayBadge};

const MAX_LOG_LINES: usize = 1000;
const MAX_PENDING_EMIT: usize = 400;
const MAX_OUTPUT_BYTES: usize = 256 * 1024;
const MAX_ACTIVE_FILES: usize = 6;
const CHECK_FILE: &str = "RCLONE_TEST";

/// Default excludes:
/// - `/.ssh/**`: never sync SSH credentials (deleting them locally would lock out the Storage Box).
/// - Cross-platform metadata/temp files that cause noise between Windows and Linux/KDE.
const DEFAULT_EXCLUDES: [&str; 6] = [
    "/.ssh/**",
    ".sync_*.db*",
    "Thumbs.db",
    "~$*",
    ".directory",
    ".Trash-*/**",
];

#[derive(Clone, Copy, Serialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum PairState {
    Idle,
    Syncing,
    Ok,
    Error,
    Offline,
    NeedsInit,
    Blocked,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActiveTransfer {
    pub name: String,
    pub size: u64,
    pub bytes: u64,
    pub percentage: u8,
    pub speed: f64,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SyncProgress {
    pub phase: String,
    pub bytes: u64,
    pub total_bytes: u64,
    pub percentage: Option<u8>,
    pub transfers: u64,
    pub total_transfers: u64,
    pub checks: u64,
    pub total_checks: u64,
    pub listed: u64,
    pub speed: f64,
    pub eta_seconds: Option<u64>,
    pub errors: u64,
    pub elapsed_seconds: f64,
    pub active_files: Vec<ActiveTransfer>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PairStatus {
    pub state: PairState,
    pub last_sync: Option<String>,
    pub message: Option<String>,
    pub progress: Option<SyncProgress>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LogLine {
    pub time: String,
    pub pair: Option<String>,
    pub text: String,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Snapshot {
    pub paused: bool,
    pub running: bool,
    pub offline: bool,
    pub reconnecting: bool,
    pub reconnect_attempts: u32,
    pub next_reconnect_seconds: Option<u64>,
    pub pairs: HashMap<String, PairStatus>,
}

#[derive(Default)]
struct ReconnectState {
    attempts: u32,
    next_at: Option<Instant>,
}

pub struct Engine {
    pub config: Mutex<Config>,
    statuses: Mutex<HashMap<String, PairStatus>>,
    logs: Mutex<VecDeque<LogLine>>,
    pending_emit: Mutex<VecDeque<LogLine>>,
    last_tray_badge: Mutex<Option<TrayBadge>>,
    reconnect: Mutex<ReconnectState>,
    running: AtomicBool,
    pub paused: AtomicBool,
    cancelled: AtomicBool,
    manual_reconnect: AtomicBool,
    cancel_notify: Arc<Notify>,
    pub reconnect_notify: Arc<Notify>,
}

impl Engine {
    pub fn new(config: Config) -> Self {
        Self {
            config: Mutex::new(config),
            statuses: Mutex::new(HashMap::new()),
            logs: Mutex::new(VecDeque::new()),
            pending_emit: Mutex::new(VecDeque::new()),
            last_tray_badge: Mutex::new(None),
            reconnect: Mutex::new(ReconnectState::default()),
            running: AtomicBool::new(false),
            paused: AtomicBool::new(false),
            cancelled: AtomicBool::new(false),
            manual_reconnect: AtomicBool::new(false),
            cancel_notify: Arc::new(Notify::new()),
            reconnect_notify: Arc::new(Notify::new()),
        }
    }

    pub fn config(&self) -> Config {
        self.config.lock().unwrap().clone()
    }

    pub fn logs(&self) -> Vec<LogLine> {
        self.logs.lock().unwrap().iter().cloned().collect()
    }

    pub fn clear_logs(&self) {
        self.logs.lock().unwrap().clear();
        self.pending_emit.lock().unwrap().clear();
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    pub fn request_cancel(&self) -> bool {
        if !self.is_running() {
            return false;
        }
        self.cancelled.store(true, Ordering::SeqCst);
        self.cancel_notify.notify_waiters();
        true
    }

    pub fn snapshot(&self) -> Snapshot {
        let config = self.config();
        let statuses = self.statuses.lock().unwrap();
        let pairs: HashMap<String, PairStatus> = config
            .pairs
            .iter()
            .map(|pair| {
                let status = statuses.get(&pair.id).cloned().unwrap_or(PairStatus {
                    state: if pair.initialized {
                        PairState::Idle
                    } else {
                        PairState::NeedsInit
                    },
                    last_sync: None,
                    message: None,
                    progress: None,
                });
                (pair.id.clone(), status)
            })
            .collect();
        let paused = self.paused.load(Ordering::SeqCst);
        let running = self.is_running();
        let offline = pairs.values().any(|s| s.state == PairState::Offline);
        let reconnecting = offline && config.auto_reconnect && !paused && !running;
        let rs = self.reconnect.lock().unwrap();
        let reconnect_attempts = if offline { rs.attempts } else { 0 };
        let next_reconnect_seconds = if reconnecting {
            rs.next_at
                .map(|t| t.saturating_duration_since(Instant::now()).as_secs())
        } else {
            None
        };
        Snapshot {
            paused,
            running,
            offline,
            reconnecting,
            reconnect_attempts,
            next_reconnect_seconds,
            pairs,
        }
    }

    pub fn has_offline_pairs(&self) -> bool {
        let config = self.config();
        let statuses = self.statuses.lock().unwrap();
        config.pairs.iter().any(|p| {
            statuses
                .get(&p.id)
                .is_some_and(|s| s.state == PairState::Offline)
        })
    }

    pub fn has_offline_initialized_pairs(&self) -> bool {
        let config = self.config();
        let statuses = self.statuses.lock().unwrap();
        config.pairs.iter().any(|p| {
            p.initialized
                && p.enabled
                && statuses
                    .get(&p.id)
                    .is_some_and(|s| s.state == PairState::Offline)
        })
    }

    pub fn clear_uninitialized_offline(&self, en: bool) -> bool {
        let config = self.config();
        let mut statuses = self.statuses.lock().unwrap();
        let mut changed = false;
        for p in &config.pairs {
            if !p.initialized
                && let Some(st) = statuses.get_mut(&p.id)
                && st.state == PairState::Offline
            {
                st.state = PairState::NeedsInit;
                st.message = Some(
                    tr_en(
                        en,
                        "Bağlantı geri geldi — ilk eşitlemeyi tekrar başlatabilirsin",
                        "Connection restored — you can start initial sync again",
                    )
                    .to_string(),
                );
                changed = true;
            }
        }
        changed
    }

    pub fn trigger_reconnect_now(&self) {
        {
            let mut rs = self.reconnect.lock().unwrap();
            rs.next_at = Some(Instant::now());
        }
        self.manual_reconnect.store(true, Ordering::SeqCst);
        self.reconnect_notify.notify_waiters();
    }

    fn reset_reconnect(&self) {
        let mut rs = self.reconnect.lock().unwrap();
        rs.attempts = 0;
        rs.next_at = None;
    }

    fn state_of(&self, id: &str) -> Option<PairState> {
        self.statuses.lock().unwrap().get(id).map(|s| s.state)
    }

    fn set_status(&self, id: &str, state: PairState, message: Option<String>, synced: bool) {
        let mut statuses = self.statuses.lock().unwrap();
        let previous = statuses.get(id).and_then(|s| s.last_sync.clone());
        let prev_progress = if state == PairState::Syncing {
            statuses.get(id).and_then(|s| s.progress.clone())
        } else {
            None
        };
        statuses.insert(
            id.to_string(),
            PairStatus {
                state,
                last_sync: if synced { Some(now()) } else { previous },
                message,
                progress: prev_progress,
            },
        );
    }

    fn set_progress(&self, id: &str, progress: SyncProgress) {
        let mut statuses = self.statuses.lock().unwrap();
        if let Some(st) = statuses.get_mut(id)
            && st.state == PairState::Syncing
        {
            st.progress = Some(progress);
        }
    }

    pub fn forget(&self, id: &str) {
        self.statuses.lock().unwrap().remove(id);
    }
}

fn engine(app: &AppHandle) -> Arc<Engine> {
    app.state::<Arc<Engine>>().inner().clone()
}

fn is_en(app: &AppHandle) -> bool {
    engine(app).config().is_en()
}

fn tr_en<'a>(en: bool, tr_text: &'a str, en_text: &'a str) -> &'a str {
    if en { en_text } else { tr_text }
}

fn now() -> String {
    chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
}

fn format_speed(bytes_per_sec: f64, en: bool) -> String {
    if bytes_per_sec <= 0.0 {
        return String::new();
    }
    let unit = if en { "s" } else { "sn" };
    if bytes_per_sec >= 1024.0 * 1024.0 {
        format!("{:.1} MB/{unit}", bytes_per_sec / (1024.0 * 1024.0))
    } else if bytes_per_sec >= 1024.0 {
        format!("{:.0} KB/{unit}", bytes_per_sec / 1024.0)
    } else {
        format!("{:.0} B/{unit}", bytes_per_sec)
    }
}

fn format_eta(secs: u64, en: bool) -> String {
    let h = secs / 3600;
    let m = (secs % 3600) / 60;
    let s = secs % 60;
    if en {
        if h > 0 {
            format!("~{h}h {m}m")
        } else if m > 0 {
            format!("~{m}m {s}s")
        } else {
            format!("~{s}s")
        }
    } else if h > 0 {
        format!("~{h} sa {m} dk")
    } else if m > 0 {
        format!("~{m} dk {s} sn")
    } else {
        format!("~{s} sn")
    }
}

fn compute_tray_badge(snapshot: &Snapshot) -> TrayBadge {
    if snapshot.running {
        return TrayBadge::Syncing;
    }
    if snapshot.paused {
        return TrayBadge::Paused;
    }
    if snapshot.pairs.is_empty() {
        return TrayBadge::None;
    }
    let states: Vec<PairState> = snapshot.pairs.values().map(|s| s.state).collect();
    if states.contains(&PairState::Error) {
        TrayBadge::Error
    } else if states.contains(&PairState::Offline)
        || states.contains(&PairState::Blocked)
        || states.contains(&PairState::NeedsInit)
    {
        TrayBadge::Warn
    } else {
        TrayBadge::Ok
    }
}

pub fn emit_state(app: &AppHandle) {
    let eng = engine(app);
    let snapshot = eng.snapshot();
    let en = eng.config().is_en();

    if let Some(tray) = app.tray_by_id("main") {
        let _ = tray.set_tooltip(Some(tray_text(&snapshot, en)));
        let badge = compute_tray_badge(&snapshot);
        let changed = {
            let mut prev = eng.last_tray_badge.lock().unwrap();
            if *prev != Some(badge) {
                *prev = Some(badge);
                true
            } else {
                false
            }
        };
        if changed && let Some(base_icon) = app.default_window_icon() {
            let badged = tray_icon::render_badged_icon(base_icon, badge);
            let _ = tray.set_icon(Some(badged));
        }
    }

    if let Some(window) = app.get_webview_window("main") {
        let active_sync = snapshot
            .pairs
            .values()
            .find(|s| s.state == PairState::Syncing);
        let pb = match active_sync {
            Some(st) => match st.progress.as_ref().and_then(|p| p.percentage) {
                Some(pct) => ProgressBarState {
                    status: Some(ProgressBarStatus::Normal),
                    progress: Some(u64::from(pct)),
                },
                None => ProgressBarState {
                    status: Some(ProgressBarStatus::Indeterminate),
                    progress: None,
                },
            },
            None => ProgressBarState {
                status: Some(ProgressBarStatus::None),
                progress: None,
            },
        };
        let _ = window.set_progress_bar(pb);
    }

    let _ = app.emit("state", snapshot);
}

fn tray_text(snapshot: &Snapshot, en: bool) -> String {
    if snapshot.running {
        if let Some(prog) = snapshot
            .pairs
            .values()
            .find(|s| s.state == PairState::Syncing)
            .and_then(|s| s.progress.as_ref())
        {
            let mut parts: Vec<String> = Vec::new();
            if let Some(pct) = prog.percentage {
                parts.push(if en {
                    format!("{pct}%")
                } else {
                    format!("%{pct}")
                });
            } else {
                parts.push(tr_en(en, "Listeleniyor", "Listing").to_string());
            }
            let spd = format_speed(prog.speed, en);
            if !spd.is_empty() {
                parts.push(spd);
            }
            if let Some(eta) = prog.eta_seconds {
                parts.push(format_eta(eta, en));
            }
            return format!("Storage Box Sync: {}", parts.join(" · "));
        }
        return format!(
            "Storage Box Sync: {}",
            tr_en(en, "Eşitleniyor", "Syncing")
        );
    }

    let states: Vec<PairState> = snapshot.pairs.values().map(|s| s.state).collect();
    let summary = if snapshot.paused {
        tr_en(en, "Duraklatıldı", "Paused")
    } else if states.contains(&PairState::Offline) {
        if snapshot.reconnecting {
            tr_en(
                en,
                "Çevrimdışı (yeniden bağlanılıyor…)",
                "Offline (reconnecting…)",
            )
        } else {
            tr_en(en, "Çevrimdışı", "Offline")
        }
    } else if states.contains(&PairState::Error) {
        tr_en(en, "Sorun var", "Error")
    } else if states.contains(&PairState::Blocked) {
        tr_en(en, "Onay bekliyor", "Needs approval")
    } else if states.contains(&PairState::NeedsInit) {
        tr_en(en, "Kurulum bekliyor", "Setup required")
    } else {
        tr_en(en, "Güncel", "Up to date")
    };
    format!("Storage Box Sync: {summary}")
}

/// Records a log line and queues it for batched IPC delivery to prevent WebView2 IPC flooding.
pub fn log(app: &AppHandle, pair: Option<&str>, text: impl Into<String>) {
    let line = LogLine {
        time: now(),
        pair: pair.map(str::to_string),
        text: text.into(),
    };
    let engine = engine(app);
    {
        let mut logs = engine.logs.lock().unwrap();
        logs.push_back(line.clone());
        while logs.len() > MAX_LOG_LINES {
            logs.pop_front();
        }
    }
    {
        let mut pending = engine.pending_emit.lock().unwrap();
        pending.push_back(line);
        while pending.len() > MAX_PENDING_EMIT {
            pending.pop_front();
        }
    }
}

/// Flushes queued log lines to the frontend in a single IPC event every 300 ms.
pub fn start_log_flusher(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_millis(300));
        loop {
            interval.tick().await;
            let batch: Vec<LogLine> = {
                let eng = engine(&app);
                let mut pending = eng.pending_emit.lock().unwrap();
                if pending.is_empty() {
                    continue;
                }
                pending.drain(..).collect()
            };
            let _ = app.emit("logs_batch", batch);
        }
    });
}

pub fn cancel_current(app: &AppHandle) -> bool {
    let eng = engine(app);
    if eng.request_cancel() {
        let en = eng.config().is_en();
        log(
            app,
            None,
            tr_en(
                en,
                "Eşitleme durduruluyor…",
                "Stopping sync…",
            ),
        );
        true
    } else {
        false
    }
}

pub struct RcloneOutput {
    pub success: bool,
    pub cancelled: bool,
    pub output: String,
}

struct Sink {
    text: String,
    truncated: bool,
}

#[derive(Clone, Copy)]
struct OutputOptions {
    show_in_log: bool,
    parse_json: bool,
    include_info_logs: bool,
}

fn parse_progress_from_json(val: &serde_json::Value) -> Option<SyncProgress> {
    let stats = val.get("stats")?.as_object()?;
    let bytes = stats.get("bytes").and_then(|v| v.as_u64()).unwrap_or(0);
    let total_bytes = stats
        .get("totalBytes")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let transfers = stats
        .get("transfers")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let total_transfers = stats
        .get("totalTransfers")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let checks = stats.get("checks").and_then(|v| v.as_u64()).unwrap_or(0);
    let total_checks = stats
        .get("totalChecks")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let listed = stats.get("listed").and_then(|v| v.as_u64()).unwrap_or(0);
    let speed = stats.get("speed").and_then(|v| v.as_f64()).unwrap_or(0.0);
    let eta_seconds = stats.get("eta").and_then(|v| {
        v.as_u64()
            .or_else(|| v.as_f64().filter(|f| *f >= 0.0).map(|f| f as u64))
    });
    let errors = stats.get("errors").and_then(|v| v.as_u64()).unwrap_or(0);
    let elapsed_seconds = stats
        .get("elapsedTime")
        .and_then(|v| v.as_f64())
        .unwrap_or(0.0);

    let mut active_files = Vec::new();
    if let Some(arr) = stats.get("transferring").and_then(|v| v.as_array()) {
        for item in arr.iter().take(MAX_ACTIVE_FILES) {
            let name = item
                .get("name")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            if name.is_empty() {
                continue;
            }
            let size = item.get("size").and_then(|v| v.as_u64()).unwrap_or(0);
            let done = item.get("bytes").and_then(|v| v.as_u64()).unwrap_or(0);
            let pct = item
                .get("percentage")
                .and_then(|v| v.as_u64())
                .map(|p| p.min(100) as u8)
                .unwrap_or_else(|| {
                    if size > 0 {
                        ((done.min(size) * 100) / size) as u8
                    } else {
                        0
                    }
                });
            let fspeed = item.get("speed").and_then(|v| v.as_f64()).unwrap_or(0.0);
            active_files.push(ActiveTransfer {
                name,
                size,
                bytes: done,
                percentage: pct,
                speed: fspeed,
            });
        }
    }

    let phase = if total_bytes > 0 || total_transfers > 0 || !active_files.is_empty() {
        if total_transfers > 0 && transfers >= total_transfers && active_files.is_empty() {
            "finalizing"
        } else {
            "transferring"
        }
    } else {
        "listing"
    };

    let percentage = if total_bytes > 0 {
        Some(((bytes.min(total_bytes) * 100) / total_bytes) as u8)
    } else if total_transfers > 0 {
        Some(((transfers.min(total_transfers) * 100) / total_transfers) as u8)
    } else {
        None
    };

    Some(SyncProgress {
        phase: phase.to_string(),
        bytes,
        total_bytes,
        percentage,
        transfers,
        total_transfers,
        checks,
        total_checks,
        listed,
        speed,
        eta_seconds,
        errors,
        elapsed_seconds,
        active_files,
    })
}

fn format_json_log_line(val: &serde_json::Value, include_info: bool) -> Option<String> {
    let level = val.get("level").and_then(|v| v.as_str()).unwrap_or("info");
    let msg = val.get("msg").and_then(|v| v.as_str()).unwrap_or("").trim();
    if msg.is_empty() {
        return None;
    }
    let is_important = matches!(level, "error" | "critical" | "warning" | "notice");
    if !is_important && !include_info {
        return None;
    }
    let tag = level.to_ascii_uppercase();
    if let Some(obj) = val.get("object").and_then(|v| v.as_str())
        && !obj.is_empty()
    {
        Some(format!("{tag}: {obj}: {msg}"))
    } else {
        Some(format!("{tag}: {msg}"))
    }
}

async fn pump<R: AsyncRead + Unpin>(
    app: AppHandle,
    reader: R,
    tag: Option<String>,
    pair_id: Option<String>,
    sink: Arc<Mutex<Sink>>,
    opts: OutputOptions,
) {
    // read_until + lossy decode: rclone can print raw non-UTF-8 bytes in file names.
    // lines() would stop the reader on the first invalid byte and rclone could die of SIGPIPE.
    let mut reader = BufReader::new(reader);
    let mut buf = Vec::new();
    let mut last_progress_emit = Instant::now() - Duration::from_secs(5);
    loop {
        buf.clear();
        match reader.read_until(b'\n', &mut buf).await {
            Ok(0) => break,
            Ok(_) => {}
            Err(_) => break,
        }
        let raw = String::from_utf8_lossy(&buf);
        let raw = raw.trim_end_matches(['\r', '\n']);
        if raw.trim().is_empty() {
            continue;
        }

        if opts.parse_json && raw.starts_with('{')
            && let Ok(val) = serde_json::from_str::<serde_json::Value>(raw)
        {
            if let Some(progress) = parse_progress_from_json(&val) {
                if let Some(id) = pair_id.as_deref() {
                    engine(&app).set_progress(id, progress);
                    if last_progress_emit.elapsed() >= Duration::from_millis(800) {
                        last_progress_emit = Instant::now();
                        emit_state(&app);
                    }
                }
                continue;
            }
            if let Some(formatted) = format_json_log_line(&val, opts.include_info_logs) {
                {
                    let mut sink = sink.lock().unwrap();
                    if sink.text.len() + formatted.len() < MAX_OUTPUT_BYTES {
                        sink.text.push_str(&formatted);
                        sink.text.push('\n');
                    } else {
                        sink.truncated = true;
                    }
                }
                if opts.show_in_log {
                    log(&app, tag.as_deref(), formatted);
                }
            }
            continue;
        }

        {
            let mut sink = sink.lock().unwrap();
            if sink.text.len() + raw.len() < MAX_OUTPUT_BYTES {
                sink.text.push_str(raw);
                sink.text.push('\n');
            } else {
                sink.truncated = true;
            }
        }
        if opts.show_in_log {
            log(&app, tag.as_deref(), raw.to_string());
        }
    }
}

fn rclone_command(app: &AppHandle) -> (String, Command) {
    let rclone = engine(app).config().rclone_binary();
    let mut cmd = Command::new(&rclone);
    cmd.kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    (rclone, cmd)
}

async fn stop_child_gracefully(child: &mut tokio::process::Child) {
    #[cfg(unix)]
    if let Some(pid) = child.id() {
        let _ = std::process::Command::new("kill")
            .args(["-INT", &pid.to_string()])
            .status();
        if tokio::time::timeout(Duration::from_secs(5), child.wait())
            .await
            .is_ok()
        {
            return;
        }
    }
    let _ = child.kill().await;
    let _ = child.wait().await;
}

async fn run(
    app: &AppHandle,
    args: &[String],
    tag: Option<&str>,
    pair_id: Option<&str>,
    opts: OutputOptions,
    cancellable: bool,
) -> Result<RcloneOutput, String> {
    let en = is_en(app);
    let (rclone, mut cmd) = rclone_command(app);
    cmd.args(args)
        .args(["--color", "NEVER"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd.spawn().map_err(|e| {
        if en {
            format!("Could not start rclone ({rclone}): {e}")
        } else {
            format!("rclone çalıştırılamadı ({rclone}): {e}")
        }
    })?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| tr_en(en, "rclone çıktısı okunamadı", "Could not read rclone stdout"))?;
    let stderr = child
        .stderr
        .take()
        .ok_or_else(|| tr_en(en, "rclone çıktısı okunamadı", "Could not read rclone stderr"))?;
    let sink = Arc::new(Mutex::new(Sink {
        text: String::new(),
        truncated: false,
    }));
    let tag_owned = tag.map(str::to_string);
    let pid_owned = pair_id.map(str::to_string);

    let out_task = tokio::spawn(pump(
        app.clone(),
        stdout,
        tag_owned.clone(),
        pid_owned.clone(),
        sink.clone(),
        opts,
    ));
    let err_task = tokio::spawn(pump(
        app.clone(),
        stderr,
        tag_owned,
        pid_owned,
        sink.clone(),
        opts,
    ));

    let eng = engine(app);
    let cancel_notify = eng.cancel_notify.clone();
    let mut cancelled = false;
    let success = if cancellable {
        if eng.cancelled.load(Ordering::SeqCst) {
            stop_child_gracefully(&mut child).await;
            cancelled = true;
            false
        } else {
            tokio::select! {
                res = child.wait() => {
                    res.map_err(|e| e.to_string())?.success()
                }
                _ = cancel_notify.notified() => {
                    stop_child_gracefully(&mut child).await;
                    cancelled = true;
                    false
                }
            }
        }
    } else {
        child.wait().await.map_err(|e| e.to_string())?.success()
    };

    let _ = out_task.await;
    let _ = err_task.await;

    let sink = sink.lock().unwrap();
    let mut output = sink.text.clone();
    if sink.truncated {
        output.push_str(tr_en(
            en,
            "… (çıktı çok uzun olduğu için kısaltıldı)\n",
            "… (output truncated because it was too long)\n",
        ));
    }
    Ok(RcloneOutput {
        success,
        cancelled,
        output,
    })
}

/// Runs rclone and streams its output into the log (plain text mode for utility commands).
pub async fn run_rclone(
    app: &AppHandle,
    args: &[String],
    tag: Option<&str>,
) -> Result<RcloneOutput, String> {
    run(
        app,
        args,
        tag,
        None,
        OutputOptions {
            show_in_log: true,
            parse_json: false,
            include_info_logs: true,
        },
        true,
    )
    .await
}

/// Runs rclone without writing its output to the log (for commands that may echo secrets).
pub async fn run_rclone_quiet(app: &AppHandle, args: &[String]) -> Result<RcloneOutput, String> {
    run(
        app,
        args,
        None,
        None,
        OutputOptions {
            show_in_log: false,
            parse_json: false,
            include_info_logs: true,
        },
        false,
    )
    .await
}

/// Obscures a password via stdin so the plain text never appears in process arguments.
pub async fn obscure(app: &AppHandle, password: &str) -> Result<String, String> {
    let en = is_en(app);
    let (rclone, mut cmd) = rclone_command(app);
    cmd.args(["obscure", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd.spawn().map_err(|e| {
        if en {
            format!("Could not start rclone ({rclone}): {e}")
        } else {
            format!("rclone çalıştırılamadı ({rclone}): {e}")
        }
    })?;
    {
        let mut stdin = child
            .stdin
            .take()
            .ok_or_else(|| tr_en(en, "rclone girdisi açılamadı", "Could not open rclone stdin"))?;
        stdin
            .write_all(password.as_bytes())
            .await
            .map_err(|e| e.to_string())?;
    }
    let out = child.wait_with_output().await.map_err(|e| e.to_string())?;
    let obscured = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if out.status.success() && !obscured.is_empty() {
        Ok(obscured)
    } else {
        Err(tr_en(en, "Şifre işlenemedi", "Could not obscure password").into())
    }
}

fn classify_lang(output: &str, en: bool) -> (PairState, String) {
    let lower = output.to_lowercase();
    let network = [
        "dial tcp",
        "no such host",
        "connection refused",
        "connection reset",
        "broken pipe",
        "unexpected eof",
        "network is unreachable",
        "network is down",
        "no route to host",
        "host is down",
        "temporary failure in name resolution",
        "i/o timeout",
        "connection timed out",
        "operation timed out",
        "deadline exceeded",
        "tls handshake timeout",
        "couldn't connect ssh",
        "ssh: handshake failed",
    ];
    // Auth failures also contain "couldn't connect SSH", so they must be matched before network errors.
    if lower.contains("unable to authenticate") || lower.contains("knownhosts") {
        (
            PairState::Error,
            tr_en(
                en,
                "Kimlik doğrulama başarısız: SSH anahtarını, şifreyi ya da sunucu anahtarını kontrol et",
                "Authentication failed: check your SSH key, password, or server host key",
            )
            .into(),
        )
    } else if network.iter().any(|p| lower.contains(p)) {
        (
            PairState::Offline,
            tr_en(
                en,
                "Sunucuya ulaşılamıyor, internet bağlantısını kontrol et",
                "Server unreachable, check your internet connection",
            )
            .into(),
        )
    } else if lower.contains("too many deletes") {
        (
            PairState::Blocked,
            tr_en(
                en,
                "Çok sayıda dosya silinecek. Silmeler bilerek yapıldıysa onayla",
                "Too many files would be deleted. Confirm if deletions were intentional",
            )
            .into(),
        )
    } else if lower.contains("directory not found") {
        (
            PairState::Error,
            tr_en(
                en,
                "Uzak klasör bulunamadı. İlk eşitlemeyi başlatınca oluşturulur",
                "Remote directory not found. It will be created on initial sync",
            )
            .into(),
        )
    } else if lower.contains("must run --resync")
        || lower.contains("cannot find prior path1 or path2 listings")
    {
        (
            PairState::NeedsInit,
            tr_en(
                en,
                "İlk eşitlemenin (resync) yeniden yapılması gerekiyor",
                "Initial sync (resync) needs to be run again",
            )
            .into(),
        )
    } else if lower.contains("access test failed") || lower.contains("check file check failed") {
        (
            PairState::Error,
            tr_en(
                en,
                "Erişim kontrolü başarısız: RCLONE_TEST dosyası bir tarafta eksik. Silindiyse ilk eşitlemeyi yeniden yap",
                "Access check failed: RCLONE_TEST is missing on one side. Run initial sync again if deleted",
            )
            .into(),
        )
    } else if lower.contains("prior lock file found") {
        (
            PairState::Error,
            tr_en(
                en,
                "Önceki eşitleme kilidi duruyor, birkaç dakika sonra otomatik olarak tekrar denenecek",
                "Previous sync lock file exists; it will retry automatically in a few minutes",
            )
            .into(),
        )
    } else {
        let last = output
            .lines()
            .rev()
            .map(str::trim)
            .find(|l| !l.is_empty() && !l.contains("Failed to bisync"))
            .unwrap_or_else(|| tr_en(en, "Bilinmeyen hata", "Unknown error"))
            .to_string();
        (PairState::Error, last)
    }
}

fn common_args(config: &Config, dry_run: bool) -> Vec<String> {
    let transfers = config.transfers.clamp(1, 32);
    let checkers = transfers.max(4);
    let mut args: Vec<String> = vec![
        "--create-empty-src-dirs".into(),
        "--max-lock".into(),
        "2m".into(),
        "--contimeout".into(),
        "15s".into(),
        "--timeout".into(),
        "1m".into(),
        "--retries".into(),
        "3".into(),
        "--retries-sleep".into(),
        "5s".into(),
        "--low-level-retries".into(),
        "5".into(),
        "--transfers".into(),
        transfers.to_string(),
        "--checkers".into(),
        checkers.to_string(),
        "--use-json-log".into(),
        "--stats".into(),
        "2s".into(),
        "--stats-log-level".into(),
        "NOTICE".into(),
    ];
    if dry_run {
        args.push("-v".into());
    }
    for pattern in DEFAULT_EXCLUDES {
        args.push("--exclude".into());
        args.push(pattern.into());
    }
    for pattern in &config.extra_excludes {
        let p = pattern.trim();
        if !p.is_empty() && !p.starts_with('-') {
            args.push("--exclude".into());
            args.push(p.to_string());
        }
    }
    args
}

fn network_args() -> Vec<String> {
    ["--contimeout", "15s", "--timeout", "1m"]
        .iter()
        .map(|s| s.to_string())
        .collect()
}

fn bisync_args(pair: &SyncPair, config: &Config, force: bool) -> Vec<String> {
    let mut args: Vec<String> = vec![
        "bisync".into(),
        pair.local.clone(),
        config::normalize_remote_path(&pair.remote),
        "--check-access".into(),
        "--max-delete".into(),
        config.max_delete.to_string(),
        "--resilient".into(),
        "--recover".into(),
        "--conflict-resolve".into(),
        "newer".into(),
        "--conflict-loser".into(),
        "num".into(),
    ];
    args.extend(common_args(config, false));
    if force {
        args.push("--force".into());
    }
    args
}

fn mark_uninitialized(app: &AppHandle, id: &str) {
    let engine = engine(app);
    let snapshot = {
        let mut config = engine.config.lock().unwrap();
        if let Some(pair) = config.pairs.iter_mut().find(|p| p.id == id) {
            pair.initialized = false;
        }
        config.clone()
    };
    let _ = config::save(app, &snapshot);
}

async fn remote_exists(app: &AppHandle, remote: &str) -> Result<bool, String> {
    let en = is_en(app);
    let mut args = vec![
        "lsf".into(),
        config::normalize_remote_path(remote),
        "--max-depth".into(),
        "1".into(),
    ];
    args.extend(network_args());
    let out = run_rclone_quiet(app, &args).await?;
    if out.success {
        return Ok(true);
    }
    let lower = out.output.to_lowercase();
    if lower.contains("directory not found") || lower.contains("not found") {
        Ok(false)
    } else {
        let (_, message) = classify_lang(&out.output, en);
        Err(message)
    }
}

fn preview_local_only(local: &str, en: bool) -> String {
    let mut lines = vec![
        tr_en(
            en,
            "Uzak klasör henüz yok. İlk eşitlemede oluşturulacak.",
            "Remote folder does not exist yet. It will be created during initial sync.",
        )
        .to_string(),
        tr_en(
            en,
            "Yereldeki dosyalar uzak klasöre kopyalanacak:",
            "Local files will be copied to the remote folder:",
        )
        .to_string(),
    ];
    match std::fs::read_dir(local) {
        Ok(entries) => {
            let mut names: Vec<String> = entries
                .flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|n| n != CHECK_FILE)
                .collect();
            names.sort();
            if names.is_empty() {
                lines.push(tr_en(en, "(yerel klasör boş)", "(local folder is empty)").into());
            } else {
                lines.extend(names.into_iter().take(200));
            }
        }
        Err(_) => lines.push(
            tr_en(en, "(yerel klasör okunamadı)", "(could not read local folder)").into(),
        ),
    }
    lines.join("\n")
}

fn remote_join(remote: &str, name: &str) -> String {
    let remote = config::normalize_remote_path(remote);
    if remote.ends_with(':') || remote.ends_with('/') {
        format!("{remote}{name}")
    } else {
        format!("{remote}/{name}")
    }
}

async fn run_pair(app: &AppHandle, pair: &SyncPair, force: bool) {
    let engine = engine(app);
    let config = engine.config();
    let en = config.is_en();
    engine.set_status(&pair.id, PairState::Syncing, None, false);
    emit_state(app);
    log(
        app,
        Some(&pair.name),
        if force {
            tr_en(
                en,
                "Silmeler onaylandı, eşitleme başladı",
                "Deletions confirmed, sync started",
            )
        } else {
            tr_en(en, "Eşitleme başladı", "Sync started")
        },
    );

    let args = bisync_args(pair, &config, force);
    match run(
        app,
        &args,
        Some(&pair.name),
        Some(&pair.id),
        OutputOptions {
            show_in_log: true,
            parse_json: true,
            include_info_logs: false,
        },
        true,
    )
    .await
    {
        Ok(out) if out.cancelled => {
            let msg = tr_en(en, "Eşitleme durduruldu", "Sync stopped by user").to_string();
            log(app, Some(&pair.name), msg.clone());
            engine.set_status(&pair.id, PairState::Idle, Some(msg), false);
        }
        Ok(out) if out.success => {
            engine.set_status(&pair.id, PairState::Ok, None, true);
            log(
                app,
                Some(&pair.name),
                tr_en(en, "Eşitleme tamamlandı", "Sync completed"),
            );
        }
        Ok(out) => {
            let (state, message) = classify_lang(&out.output, en);
            log(
                app,
                Some(&pair.name),
                if en {
                    format!("Sync failed: {message}")
                } else {
                    format!("Eşitleme başarısız: {message}")
                },
            );
            if state == PairState::NeedsInit {
                mark_uninitialized(app, &pair.id);
            }
            engine.set_status(&pair.id, state, Some(message), false);
        }
        Err(err) => {
            log(app, Some(&pair.name), err.clone());
            engine.set_status(&pair.id, PairState::Error, Some(err), false);
        }
    }
    emit_state(app);
}

/// Runs every enabled, initialized pair (or only `only`). Returns false if another run was in
/// progress. Pairs waiting for delete confirmation are skipped unless `force` targets them.
pub async fn run_all(app: AppHandle, only: Option<String>, force: bool, manual: bool) -> bool {
    let engine = engine(&app);
    if engine.running.swap(true, Ordering::SeqCst) {
        if manual {
            let en = engine.config().is_en();
            log(
                &app,
                None,
                tr_en(
                    en,
                    "Zaten bir eşitleme çalışıyor",
                    "A sync is already running",
                ),
            );
        }
        return false;
    }
    engine.cancelled.store(false, Ordering::SeqCst);
    emit_state(&app);

    let config = engine.config();
    let targets: Vec<&SyncPair> = config
        .pairs
        .iter()
        .filter(|p| p.initialized && only.as_ref().is_none_or(|id| &p.id == id))
        .filter(|p| p.enabled || only.is_some())
        .collect();
    for pair in targets {
        if engine.cancelled.load(Ordering::SeqCst) {
            break;
        }
        let state = engine.state_of(&pair.id);
        // NeedsInit pairs must go through the initial resync, never a normal bisync.
        if state == Some(PairState::NeedsInit) {
            continue;
        }
        // Automatic runs skip a pair waiting for delete confirmation.
        // A manual retry is allowed to run again.
        if state == Some(PairState::Blocked) && !force && !manual {
            continue;
        }
        run_pair(&app, pair, force).await;
    }

    engine.running.store(false, Ordering::SeqCst);
    engine.cancelled.store(false, Ordering::SeqCst);
    emit_state(&app);
    true
}

pub async fn init_pair(app: AppHandle, id: String, dry_run: bool) -> Result<String, String> {
    let engine = engine(&app);
    let en = engine.config().is_en();
    if engine.running.swap(true, Ordering::SeqCst) {
        return Err(tr_en(
            en,
            "Şu an başka bir eşitleme çalışıyor, biraz sonra tekrar dene",
            "Another sync is currently running, please try again shortly",
        )
        .into());
    }
    engine.cancelled.store(false, Ordering::SeqCst);
    emit_state(&app);
    let result = init_pair_inner(&app, &engine, &id, dry_run).await;
    if let Err(err) = &result
        && engine.state_of(&id) == Some(PairState::Syncing)
    {
        let first = err.lines().next().unwrap_or(err).to_string();
        engine.set_status(&id, PairState::Error, Some(first), false);
    }
    engine.running.store(false, Ordering::SeqCst);
    engine.cancelled.store(false, Ordering::SeqCst);
    emit_state(&app);
    result
}

async fn init_pair_inner(
    app: &AppHandle,
    engine: &Engine,
    id: &str,
    dry_run: bool,
) -> Result<String, String> {
    let config = engine.config();
    let en = config.is_en();
    let pair = config
        .pairs
        .iter()
        .find(|p| p.id == id)
        .cloned()
        .ok_or_else(|| tr_en(en, "Klasör bulunamadı", "Folder not found"))?;
    let remote = config::normalize_remote_path(&pair.remote);
    let tag = Some(pair.name.as_str());
    engine.set_status(&pair.id, PairState::Syncing, None, false);
    emit_state(app);

    if !Path::new(&pair.local).is_dir() {
        if dry_run {
            return Err(if en {
                format!("Local folder not found: {}", pair.local)
            } else {
                format!("Yerel klasör bulunamadı: {}", pair.local)
            });
        }
        std::fs::create_dir_all(&pair.local).map_err(|e| {
            if en {
                format!("Could not create local folder: {e}")
            } else {
                format!("Yerel klasör oluşturulamadı: {e}")
            }
        })?;
    }

    if dry_run && !remote_exists(app, &remote).await? {
        let listing = preview_local_only(&pair.local, en);
        engine.set_status(
            &pair.id,
            PairState::NeedsInit,
            Some(tr_en(en, "Önizleme tamamlandı", "Preview completed").into()),
            false,
        );
        return Ok(listing);
    }

    if !dry_run {
        log(
            app,
            tag,
            tr_en(en, "İlk eşitleme hazırlanıyor", "Preparing initial sync"),
        );
        let local_check = Path::new(&pair.local)
            .join(CHECK_FILE)
            .to_string_lossy()
            .into_owned();
        let steps: Vec<Vec<String>> = vec![
            vec!["mkdir".into(), remote.clone()],
            vec!["touch".into(), local_check],
            vec!["touch".into(), remote_join(&remote, CHECK_FILE)],
        ];
        for mut step in steps {
            step.extend(network_args());
            let out = run_rclone(app, &step, tag).await?;
            if out.cancelled {
                let msg = tr_en(en, "Eşitleme durduruldu", "Sync stopped by user").to_string();
                log(app, tag, msg.clone());
                engine.set_status(&pair.id, PairState::NeedsInit, Some(msg), false);
                return Ok(String::new());
            }
            if !out.success {
                let (state, message) = classify_lang(&out.output, en);
                engine.set_status(&pair.id, state, Some(message.clone()), false);
                return Err(format!("{message}\n\n{}", out.output));
            }
        }
    }

    log(
        app,
        tag,
        if dry_run {
            tr_en(
                en,
                "İlk eşitleme önizlemesi başladı",
                "Initial sync preview started",
            )
        } else {
            tr_en(en, "İlk eşitleme başladı", "Initial sync started")
        },
    );
    let mut args: Vec<String> = vec![
        "bisync".into(),
        pair.local.clone(),
        remote,
        "--resync".into(),
        "--resync-mode".into(),
        "newer".into(),
        "--conflict-resolve".into(),
        "newer".into(),
        "--conflict-loser".into(),
        "num".into(),
    ];
    args.extend(common_args(&config, dry_run));
    if dry_run {
        args.push("--dry-run".into());
    }

    let out = run(
        app,
        &args,
        tag,
        Some(&pair.id),
        OutputOptions {
            show_in_log: true,
            parse_json: true,
            include_info_logs: dry_run,
        },
        true,
    )
    .await?;
    if out.cancelled {
        let msg = tr_en(en, "Eşitleme durduruldu", "Sync stopped by user").to_string();
        log(app, tag, msg.clone());
        engine.set_status(&pair.id, PairState::NeedsInit, Some(msg), false);
        return Ok(String::new());
    }
    if !out.success {
        let (state, message) = classify_lang(&out.output, en);
        let state = if state == PairState::Error {
            PairState::NeedsInit
        } else {
            state
        };
        if state == PairState::NeedsInit {
            mark_uninitialized(app, &pair.id);
        }
        engine.set_status(&pair.id, state, Some(message.clone()), false);
        return Err(format!("{message}\n\n{}", out.output));
    }

    if dry_run {
        engine.set_status(
            &pair.id,
            PairState::NeedsInit,
            Some(tr_en(en, "Önizleme tamamlandı", "Preview completed").into()),
            false,
        );
    } else {
        let snapshot = {
            let mut config = engine.config.lock().unwrap();
            if let Some(p) = config.pairs.iter_mut().find(|p| p.id == pair.id) {
                p.initialized = true;
            }
            config.clone()
        };
        config::save(app, &snapshot)?;
        engine.set_status(&pair.id, PairState::Ok, None, true);
        log(
            app,
            tag,
            tr_en(en, "İlk eşitleme tamamlandı", "Initial sync completed"),
        );
    }
    Ok(out.output)
}

async fn probe_remote_reachable(config: &Config) -> bool {
    let host = config.remote.host.trim();
    if host.is_empty() {
        return true;
    }
    let port = if config.remote.port == 0 {
        23
    } else {
        config.remote.port
    };
    matches!(
        tokio::time::timeout(
            Duration::from_secs(5),
            tokio::net::TcpStream::connect((host, port)),
        )
        .await,
        Ok(Ok(_))
    )
}

pub fn start_scheduler(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(10)).await;
        let mut last_run: Option<Instant> = None;
        let mut last_wall = SystemTime::now();
        loop {
            let eng = engine(&app);
            let reconnect_notify = eng.reconnect_notify.clone();
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(2)) => {}
                _ = reconnect_notify.notified() => {}
            }

            // Detect OS sleep/hibernate resume via wall-clock jump (>90s in a 2s tick).
            let now_wall = SystemTime::now();
            let resumed_from_sleep = now_wall
                .duration_since(last_wall)
                .is_ok_and(|d| d > Duration::from_secs(90));
            last_wall = now_wall;

            let manual_wake = eng.manual_reconnect.swap(false, Ordering::SeqCst);
            let cfg = eng.config();
            let en = cfg.is_en();

            if eng.paused.load(Ordering::SeqCst) || eng.is_running() {
                continue;
            }

            if eng.has_offline_pairs() {
                if !cfg.auto_reconnect && !manual_wake {
                    let had_schedule = {
                        let mut rs = eng.reconnect.lock().unwrap();
                        let had = rs.next_at.is_some();
                        rs.next_at = None;
                        had
                    };
                    if had_schedule {
                        emit_state(&app);
                    }
                    // Still allow regular interval_minutes schedule to retry if due.
                    let interval = Duration::from_secs(cfg.interval_minutes.max(1) * 60);
                    let due = last_run.is_none_or(|t| t.elapsed() >= interval);
                    if due && run_all(app.clone(), None, false, false).await {
                        last_run = Some(Instant::now());
                    }
                    continue;
                }

                let recon_secs = cfg.reconnect_interval_seconds.clamp(10, 600);
                let now_inst = Instant::now();
                let should_probe = {
                    let mut rs = eng.reconnect.lock().unwrap();
                    if manual_wake || resumed_from_sleep {
                        true
                    } else if let Some(next_at) = rs.next_at {
                        // Clamp if user lowered reconnect_interval_seconds in Settings.
                        let max_at = now_inst + Duration::from_secs(recon_secs);
                        if next_at > max_at {
                            rs.next_at = Some(max_at);
                        }
                        now_inst >= rs.next_at.unwrap()
                    } else {
                        rs.next_at = Some(now_inst + Duration::from_secs(recon_secs));
                        false
                    }
                };

                if !should_probe {
                    emit_state(&app);
                    continue;
                }

                let attempt = {
                    let mut rs = eng.reconnect.lock().unwrap();
                    rs.attempts = rs.attempts.saturating_add(1);
                    rs.next_at = None;
                    rs.attempts
                };
                emit_state(&app);

                if probe_remote_reachable(&cfg).await {
                    log(
                        &app,
                        None,
                        tr_en(
                            en,
                            "Sunucu bağlantısı geri geldi — eşitleme yeniden başlatılıyor",
                            "Server connection restored — resuming sync",
                        ),
                    );
                    eng.reset_reconnect();
                    let cleared_init = eng.clear_uninitialized_offline(en);
                    if eng.has_offline_initialized_pairs() {
                        if run_all(app.clone(), None, false, manual_wake).await {
                            last_run = Some(Instant::now());
                        }
                    } else if cleared_init {
                        emit_state(&app);
                    }
                } else {
                    {
                        let mut rs = eng.reconnect.lock().unwrap();
                        rs.next_at = Some(Instant::now() + Duration::from_secs(recon_secs));
                    }
                    if manual_wake || attempt == 1 || attempt == 3 || attempt.is_multiple_of(5) {
                        log(
                            &app,
                            None,
                            if en {
                                format!(
                                    "Server still unreachable (attempt #{attempt}); retrying in {recon_secs}s"
                                )
                            } else {
                                format!(
                                    "Sunucuya hâlâ ulaşılamıyor (deneme #{attempt}); {recon_secs} sn sonra tekrar denenecek"
                                )
                            },
                        );
                    }
                    emit_state(&app);
                }
                continue;
            }

            {
                let mut rs = eng.reconnect.lock().unwrap();
                if rs.attempts > 0 || rs.next_at.is_some() {
                    rs.attempts = 0;
                    rs.next_at = None;
                }
            }

            let interval = Duration::from_secs(cfg.interval_minutes.max(1) * 60);
            let due = resumed_from_sleep || last_run.is_none_or(|t| t.elapsed() >= interval);
            if due && run_all(app.clone(), None, false, false).await {
                last_run = Some(Instant::now());
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn classify(output: &str) -> (PairState, String) {
        classify_lang(output, false)
    }

    fn state(output: &str) -> PairState {
        classify(output).0
    }

    #[test]
    fn wrong_password_is_auth_error_not_offline() {
        let out = "CRITICAL: Failed to create file system for \"storagebox:\": NewFs: couldn't connect SSH: ssh: handshake failed: ssh: unable to authenticate, attempted methods [none password], no supported methods remain";
        assert!(state(out) == PairState::Error);
        assert!(classify(out).1.contains("Kimlik doğrulama"));
    }

    #[test]
    fn unknown_host_is_offline() {
        let out = "CRITICAL: Failed to create file system for destination \":sftp,host=nonexistent.invalid\": NewFs: couldn't connect SSH: dial tcp: lookup nonexistent.invalid: no such host";
        assert!(state(out) == PairState::Offline);
    }

    #[test]
    fn connection_reset_and_broken_pipe_are_offline() {
        assert!(state("ERROR : sftp: read tcp 1.2.3.4:23: connection reset by peer") == PairState::Offline);
        assert!(state("ERROR : write tcp: broken pipe") == PairState::Offline);
        assert!(state("ERROR : ssh: unexpected EOF") == PairState::Offline);
    }

    #[test]
    fn too_many_deletes_needs_confirmation() {
        let out = "ERROR : Safety abort: too many deletes (>25%, 1 of 3) on Path1 \"/tmp/sbtest2/\". Run with --force if desired.\nNOTICE: Bisync aborted. Please try again.\nNOTICE: Failed to bisync: too many deletes";
        assert!(state(out) == PairState::Blocked);
    }

    #[test]
    fn missing_check_file_is_error() {
        let out = "ERROR : Access test failed: Path1 count 1, Path2 count 0 - RCLONE_TEST\nERROR : Bisync critical error: check file check failed\nERROR : Bisync aborted. Error is retryable without --resync due to --resilient mode.";
        assert!(state(out) == PairState::Error);
        assert!(classify(out).1.contains("RCLONE_TEST"));
    }

    #[test]
    fn lost_listings_need_resync() {
        let out = "ERROR : Bisync critical error: cannot find prior Path1 or Path2 listings, likely due to critical error on prior run\nERROR : Bisync aborted. Must run --resync to recover.";
        assert!(state(out) == PairState::NeedsInit);
    }

    #[test]
    fn missing_remote_dir_is_not_reported_as_resync() {
        let out = "ERROR : Bisync critical error: directory not found\nERROR : Bisync aborted. Must run --resync to recover.";
        assert!(state(out) == PairState::Error);
        assert!(classify(out).1.contains("Uzak klasör"));
    }

    #[test]
    fn unknown_error_uses_last_meaningful_line() {
        let out = "ERROR : something odd happened\nNOTICE: Failed to bisync: bisync aborted";
        let (s, msg) = classify(out);
        assert!(s == PairState::Error);
        assert_eq!(msg, "ERROR : something odd happened");
    }

    #[test]
    fn remote_join_handles_root_and_subdir() {
        assert_eq!(remote_join("storagebox:", "X"), "storagebox:X");
        assert_eq!(
            remote_join("storagebox:Belgeler", "X"),
            "storagebox:Belgeler/X"
        );
        assert_eq!(
            remote_join("storagebox:Belgeler/", "X"),
            "storagebox:Belgeler/X"
        );
        assert_eq!(
            remote_join(r"storagebox:Belgeler\Alt", "X"),
            "storagebox:Belgeler/Alt/X"
        );
    }

    #[test]
    fn bisync_always_excludes_ssh_dir() {
        let pair = SyncPair {
            local: "/a".into(),
            remote: "storagebox:".into(),
            ..Default::default()
        };
        let args = bisync_args(&pair, &Config::default(), false);
        let joined = args.join(" ");
        assert!(joined.contains("--exclude /.ssh/**"));
        assert!(joined.contains("--use-json-log"));
        assert!(joined.contains("--transfers 8"));
    }

    #[test]
    fn parses_rclone_json_stats() {
        let sample: serde_json::Value = serde_json::from_str(
            r#"{"level":"notice","msg":"stats","stats":{"bytes":500,"totalBytes":1000,"transfers":5,"totalTransfers":10,"checks":2,"totalChecks":2,"listed":20,"speed":250.5,"eta":2,"errors":0,"elapsedTime":1.5,"transferring":[{"name":"a/b.pmlent","size":200,"bytes":100,"percentage":50,"speed":100.0}]}}"#,
        )
        .unwrap();
        let prog = parse_progress_from_json(&sample).unwrap();
        assert_eq!(prog.phase, "transferring");
        assert_eq!(prog.percentage, Some(50));
        assert_eq!(prog.eta_seconds, Some(2));
        assert_eq!(prog.active_files.len(), 1);
        assert_eq!(prog.active_files[0].name, "a/b.pmlent");
    }
}
