use std::collections::{HashMap, VecDeque};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use serde::Serialize;
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::sync::{Notify, broadcast};

use crate::config::{self, Config, SyncPair};

const MAX_LOG_LINES: usize = 1000;
const MAX_PENDING_EMIT: usize = 400;
const MAX_OUTPUT_BYTES: usize = 256 * 1024;
const MAX_ACTIVE_FILES: usize = 6;
const MAX_DISK_LOG_BYTES: u64 = 10 * 1024 * 1024;
const CHECK_FILE: &str = "RCLONE_TEST";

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

#[derive(Clone)]
pub enum ServerEvent {
    State(Snapshot),
    LogsBatch(Vec<LogLine>),
    CloseStreams,
}

pub struct Engine {
    pub config_dir: PathBuf,
    pub config: Mutex<Config>,
    statuses: Mutex<HashMap<String, PairStatus>>,
    logs: Mutex<VecDeque<LogLine>>,
    pending_emit: Mutex<VecDeque<LogLine>>,
    log_file_lock: Mutex<()>,
    reconnect: Mutex<ReconnectState>,
    running: AtomicBool,
    pub paused: AtomicBool,
    cancelled: AtomicBool,
    manual_reconnect: AtomicBool,
    cancel_notify: Arc<Notify>,
    pub reconnect_notify: Arc<Notify>,
    pub events: broadcast::Sender<ServerEvent>,
    pub active_listen: Mutex<(String, u16)>,
    pub rebind_notify: Arc<Notify>,
    pub shutdown_notify: Arc<Notify>,
    pub started_at: Instant,
    pub running_as_service: bool,
}

impl Engine {
    pub fn new(config_dir: PathBuf, config: Config, running_as_service: bool) -> Self {
        let (tx, _) = broadcast::channel(256);
        let active_listen = (config.bind_address.clone(), config.port);
        Self {
            config_dir,
            config: Mutex::new(config),
            statuses: Mutex::new(HashMap::new()),
            logs: Mutex::new(VecDeque::new()),
            pending_emit: Mutex::new(VecDeque::new()),
            log_file_lock: Mutex::new(()),
            reconnect: Mutex::new(ReconnectState::default()),
            running: AtomicBool::new(false),
            paused: AtomicBool::new(false),
            cancelled: AtomicBool::new(false),
            manual_reconnect: AtomicBool::new(false),
            cancel_notify: Arc::new(Notify::new()),
            reconnect_notify: Arc::new(Notify::new()),
            events: tx,
            active_listen: Mutex::new(active_listen),
            rebind_notify: Arc::new(Notify::new()),
            shutdown_notify: Arc::new(Notify::new()),
            started_at: Instant::now(),
            running_as_service,
        }
    }

    pub fn active_address(&self) -> (String, u16) {
        self.active_listen.lock().unwrap().clone()
    }

    pub fn set_active_address(&self, bind: String, port: u16) {
        *self.active_listen.lock().unwrap() = (bind, port);
    }

    pub fn trigger_rebind(&self) {
        let _ = self.events.send(ServerEvent::CloseStreams);
        self.rebind_notify.notify_waiters();
    }

    pub fn trigger_shutdown(&self) {
        let _ = self.events.send(ServerEvent::CloseStreams);
        self.shutdown_notify.notify_waiters();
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

    pub fn emit_state(&self) {
        let _ = self.events.send(ServerEvent::State(self.snapshot()));
    }

    pub fn log(&self, pair: Option<&str>, text: impl Into<String>) {
        let line = LogLine {
            time: now(),
            pair: pair.map(str::to_string),
            text: text.into(),
        };
        self.write_disk_log(&line);
        {
            let mut logs = self.logs.lock().unwrap();
            logs.push_back(line.clone());
            while logs.len() > MAX_LOG_LINES {
                logs.pop_front();
            }
        }
        {
            let mut pending = self.pending_emit.lock().unwrap();
            pending.push_back(line);
            while pending.len() > MAX_PENDING_EMIT {
                pending.pop_front();
            }
        }
    }

    fn write_disk_log(&self, line: &LogLine) {
        let _guard = self.log_file_lock.lock().unwrap();
        let _ = std::fs::create_dir_all(&self.config_dir);
        let path = config::log_file_path(&self.config_dir);
        if let Ok(meta) = std::fs::metadata(&path)
            && meta.len() >= MAX_DISK_LOG_BYTES
        {
            let rotated = self.config_dir.join("storagebox-sync-server.log.1");
            let _ = std::fs::remove_file(&rotated);
            let _ = std::fs::rename(&path, &rotated);
        }
        if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&path) {
            if let Some(tag) = &line.pair {
                let _ = writeln!(f, "{} [{}] {}", line.time, tag, line.text);
            } else {
                let _ = writeln!(f, "{} {}", line.time, line.text);
            }
        }
    }
}

fn tr_en<'a>(en: bool, tr_text: &'a str, en_text: &'a str) -> &'a str {
    if en { en_text } else { tr_text }
}

fn now() -> String {
    chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
}

pub fn start_log_flusher(engine: Arc<Engine>) {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_millis(300));
        loop {
            interval.tick().await;
            let batch: Vec<LogLine> = {
                let mut pending = engine.pending_emit.lock().unwrap();
                if pending.is_empty() {
                    continue;
                }
                pending.drain(..).collect()
            };
            let _ = engine.events.send(ServerEvent::LogsBatch(batch));
        }
    });
}

pub fn cancel_current(engine: &Arc<Engine>) -> bool {
    if engine.request_cancel() {
        let en = engine.config().is_en();
        engine.log(None, tr_en(en, "Eşitleme durduruluyor…", "Stopping sync…"));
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
    let total_bytes = stats.get("totalBytes").and_then(|v| v.as_u64()).unwrap_or(0);
    let transfers = stats.get("transfers").and_then(|v| v.as_u64()).unwrap_or(0);
    let total_transfers = stats
        .get("totalTransfers")
        .and_then(|v| v.as_u64())
        .unwrap_or(0);
    let checks = stats.get("checks").and_then(|v| v.as_u64()).unwrap_or(0);
    let total_checks = stats.get("totalChecks").and_then(|v| v.as_u64()).unwrap_or(0);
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
    engine: Arc<Engine>,
    reader: R,
    tag: Option<String>,
    pair_id: Option<String>,
    sink: Arc<Mutex<Sink>>,
    opts: OutputOptions,
) {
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

        if opts.parse_json
            && raw.starts_with('{')
            && let Ok(val) = serde_json::from_str::<serde_json::Value>(raw)
        {
            if let Some(progress) = parse_progress_from_json(&val) {
                if let Some(id) = pair_id.as_deref() {
                    engine.set_progress(id, progress);
                    if last_progress_emit.elapsed() >= Duration::from_millis(800) {
                        last_progress_emit = Instant::now();
                        engine.emit_state();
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
                    engine.log(tag.as_deref(), formatted);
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
            engine.log(tag.as_deref(), raw.to_string());
        }
    }
}

fn rclone_command(engine: &Engine) -> (String, Command) {
    let rclone = engine.config().rclone_binary();
    let conf = config::rclone_conf_path(&engine.config_dir);
    let cache = config::rclone_cache_dir(&engine.config_dir);
    let _ = std::fs::create_dir_all(&engine.config_dir);
    let _ = std::fs::create_dir_all(&cache);

    let mut cmd = Command::new(&rclone);
    cmd.kill_on_drop(true);
    cmd.arg("--config").arg(conf);
    cmd.arg("--cache-dir").arg(cache);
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
    engine: &Arc<Engine>,
    args: &[String],
    tag: Option<&str>,
    pair_id: Option<&str>,
    opts: OutputOptions,
    cancellable: bool,
) -> Result<RcloneOutput, String> {
    let en = engine.config().is_en();
    let (rclone, mut cmd) = rclone_command(engine);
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
        engine.clone(),
        stdout,
        tag_owned.clone(),
        pid_owned.clone(),
        sink.clone(),
        opts,
    ));
    let err_task = tokio::spawn(pump(
        engine.clone(),
        stderr,
        tag_owned,
        pid_owned,
        sink.clone(),
        opts,
    ));

    let cancel_notify = engine.cancel_notify.clone();
    let mut cancelled = false;
    let success = if cancellable {
        if engine.cancelled.load(Ordering::SeqCst) {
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

pub async fn run_rclone(
    engine: &Arc<Engine>,
    args: &[String],
    tag: Option<&str>,
) -> Result<RcloneOutput, String> {
    run(
        engine,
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

pub async fn run_rclone_quiet(
    engine: &Arc<Engine>,
    args: &[String],
) -> Result<RcloneOutput, String> {
    run(
        engine,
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

pub async fn obscure(engine: &Arc<Engine>, password: &str) -> Result<String, String> {
    let en = engine.config().is_en();
    let (rclone, mut cmd) = rclone_command(engine);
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

fn mark_uninitialized(engine: &Engine, id: &str) {
    let snapshot = {
        let mut config = engine.config.lock().unwrap();
        if let Some(pair) = config.pairs.iter_mut().find(|p| p.id == id) {
            pair.initialized = false;
        }
        config.clone()
    };
    let _ = config::save(&engine.config_dir, &snapshot);
}

async fn remote_exists(engine: &Arc<Engine>, remote: &str) -> Result<bool, String> {
    let en = engine.config().is_en();
    let mut args = vec![
        "lsf".into(),
        config::normalize_remote_path(remote),
        "--max-depth".into(),
        "1".into(),
    ];
    args.extend(network_args());
    let out = run_rclone_quiet(engine, &args).await?;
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

async fn run_pair(engine: &Arc<Engine>, pair: &SyncPair, force: bool) {
    let config = engine.config();
    let en = config.is_en();
    engine.set_status(&pair.id, PairState::Syncing, None, false);
    engine.emit_state();
    engine.log(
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
        engine,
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
            engine.log(Some(&pair.name), msg.clone());
            engine.set_status(&pair.id, PairState::Idle, Some(msg), false);
        }
        Ok(out) if out.success => {
            engine.set_status(&pair.id, PairState::Ok, None, true);
            engine.log(
                Some(&pair.name),
                tr_en(en, "Eşitleme tamamlandı", "Sync completed"),
            );
        }
        Ok(out) => {
            let (state, message) = classify_lang(&out.output, en);
            engine.log(
                Some(&pair.name),
                if en {
                    format!("Sync failed: {message}")
                } else {
                    format!("Eşitleme başarısız: {message}")
                },
            );
            if state == PairState::NeedsInit {
                mark_uninitialized(engine, &pair.id);
            }
            engine.set_status(&pair.id, state, Some(message), false);
        }
        Err(err) => {
            engine.log(Some(&pair.name), err.clone());
            engine.set_status(&pair.id, PairState::Error, Some(err), false);
        }
    }
    engine.emit_state();
}

pub async fn run_all(
    engine: Arc<Engine>,
    only: Option<String>,
    force: bool,
    manual: bool,
) -> bool {
    if engine.running.swap(true, Ordering::SeqCst) {
        if manual {
            let en = engine.config().is_en();
            engine.log(
                None,
                tr_en(en, "Zaten bir eşitleme çalışıyor", "A sync is already running"),
            );
        }
        return false;
    }
    engine.cancelled.store(false, Ordering::SeqCst);
    engine.emit_state();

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
        if state == Some(PairState::NeedsInit) {
            continue;
        }
        if state == Some(PairState::Blocked) && !force && !manual {
            continue;
        }
        run_pair(&engine, pair, force).await;
    }

    engine.running.store(false, Ordering::SeqCst);
    engine.cancelled.store(false, Ordering::SeqCst);
    engine.emit_state();
    true
}

pub async fn init_pair(engine: Arc<Engine>, id: String, dry_run: bool) -> Result<String, String> {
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
    engine.emit_state();
    let result = init_pair_inner(&engine, &id, dry_run).await;
    if let Err(err) = &result
        && engine.state_of(&id) == Some(PairState::Syncing)
    {
        let first = err.lines().next().unwrap_or(err).to_string();
        engine.set_status(&id, PairState::Error, Some(first), false);
    }
    engine.running.store(false, Ordering::SeqCst);
    engine.cancelled.store(false, Ordering::SeqCst);
    engine.emit_state();
    result
}

async fn init_pair_inner(engine: &Arc<Engine>, id: &str, dry_run: bool) -> Result<String, String> {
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
    engine.emit_state();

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

    if dry_run && !remote_exists(engine, &remote).await? {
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
        engine.log(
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
            let out = run_rclone(engine, &step, tag).await?;
            if out.cancelled {
                let msg = tr_en(en, "Eşitleme durduruldu", "Sync stopped by user").to_string();
                engine.log(tag, msg.clone());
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

    engine.log(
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
        engine,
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
        engine.log(tag, msg.clone());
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
            mark_uninitialized(engine, &pair.id);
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
        config::save(&engine.config_dir, &snapshot)?;
        engine.set_status(&pair.id, PairState::Ok, None, true);
        engine.log(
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

pub fn start_scheduler(engine: Arc<Engine>) {
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_secs(10)).await;
        let mut last_run: Option<Instant> = None;
        let mut last_wall = SystemTime::now();
        loop {
            let reconnect_notify = engine.reconnect_notify.clone();
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(2)) => {}
                _ = reconnect_notify.notified() => {}
            }

            let now_wall = SystemTime::now();
            let resumed_from_sleep = now_wall
                .duration_since(last_wall)
                .is_ok_and(|d| d > Duration::from_secs(90));
            last_wall = now_wall;

            let manual_wake = engine.manual_reconnect.swap(false, Ordering::SeqCst);
            let cfg = engine.config();
            let en = cfg.is_en();

            if engine.paused.load(Ordering::SeqCst) || engine.is_running() {
                continue;
            }

            if engine.has_offline_pairs() {
                if !cfg.auto_reconnect && !manual_wake {
                    let had_schedule = {
                        let mut rs = engine.reconnect.lock().unwrap();
                        let had = rs.next_at.is_some();
                        rs.next_at = None;
                        had
                    };
                    if had_schedule {
                        engine.emit_state();
                    }
                    let interval = Duration::from_secs(cfg.interval_minutes.max(1) * 60);
                    let due = last_run.is_none_or(|t| t.elapsed() >= interval);
                    if due && run_all(engine.clone(), None, false, false).await {
                        last_run = Some(Instant::now());
                    }
                    continue;
                }

                let recon_secs = cfg.reconnect_interval_seconds.clamp(10, 600);
                let now_inst = Instant::now();
                let should_probe = {
                    let mut rs = engine.reconnect.lock().unwrap();
                    if manual_wake || resumed_from_sleep {
                        true
                    } else if let Some(next_at) = rs.next_at {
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
                    engine.emit_state();
                    continue;
                }

                let attempt = {
                    let mut rs = engine.reconnect.lock().unwrap();
                    rs.attempts = rs.attempts.saturating_add(1);
                    rs.next_at = None;
                    rs.attempts
                };
                engine.emit_state();

                if probe_remote_reachable(&cfg).await {
                    engine.log(
                        None,
                        tr_en(
                            en,
                            "Sunucu bağlantısı geri geldi — eşitleme yeniden başlatılıyor",
                            "Server connection restored — resuming sync",
                        ),
                    );
                    engine.reset_reconnect();
                    let cleared_init = engine.clear_uninitialized_offline(en);
                    if engine.has_offline_initialized_pairs() {
                        if run_all(engine.clone(), None, false, manual_wake).await {
                            last_run = Some(Instant::now());
                        }
                    } else if cleared_init {
                        engine.emit_state();
                    }
                } else {
                    {
                        let mut rs = engine.reconnect.lock().unwrap();
                        rs.next_at = Some(Instant::now() + Duration::from_secs(recon_secs));
                    }
                    if manual_wake || attempt == 1 || attempt == 3 || attempt.is_multiple_of(5) {
                        engine.log(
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
                    engine.emit_state();
                }
                continue;
            }

            {
                let mut rs = engine.reconnect.lock().unwrap();
                if rs.attempts > 0 || rs.next_at.is_some() {
                    rs.attempts = 0;
                    rs.next_at = None;
                }
            }

            let interval = Duration::from_secs(cfg.interval_minutes.max(1) * 60);
            let due = resumed_from_sleep || last_run.is_none_or(|t| t.elapsed() >= interval);
            if due && run_all(engine.clone(), None, false, false).await {
                last_run = Some(Instant::now());
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert!(joined.contains("--retries 3"));
    }

    #[test]
    fn classifies_network_drops_as_offline_not_auth_error() {
        let (st, _) = classify_lang("ERROR : read tcp: connection reset by peer", false);
        assert!(st == PairState::Offline);
        let (st2, _) = classify_lang("ERROR : write tcp: broken pipe", false);
        assert!(st2 == PairState::Offline);
        let (st3, _) = classify_lang(
            "CRITICAL: couldn't connect SSH: ssh: handshake failed: ssh: unable to authenticate",
            false,
        );
        assert!(st3 == PairState::Error);
    }
}
