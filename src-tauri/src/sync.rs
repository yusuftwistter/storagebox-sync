use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWriteExt, BufReader};
use tokio::process::Command;

use crate::config::{self, Config, SyncPair};

const MAX_LOG_LINES: usize = 1000;
const MAX_OUTPUT_BYTES: usize = 4 * 1024 * 1024;
const CHECK_FILE: &str = "RCLONE_TEST";
/// Never sync SSH credentials: deleting them locally would lock the account out of the Storage Box.
const EXCLUDES: [&str; 2] = ["--exclude", "/.ssh/**"];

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
pub struct PairStatus {
    pub state: PairState,
    pub last_sync: Option<String>,
    pub message: Option<String>,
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
    pub pairs: HashMap<String, PairStatus>,
}

pub struct Engine {
    pub config: Mutex<Config>,
    statuses: Mutex<HashMap<String, PairStatus>>,
    logs: Mutex<VecDeque<LogLine>>,
    running: AtomicBool,
    pub paused: AtomicBool,
}

impl Engine {
    pub fn new(config: Config) -> Self {
        Self {
            config: Mutex::new(config),
            statuses: Mutex::new(HashMap::new()),
            logs: Mutex::new(VecDeque::new()),
            running: AtomicBool::new(false),
            paused: AtomicBool::new(false),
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
    }

    pub fn is_running(&self) -> bool {
        self.running.load(Ordering::SeqCst)
    }

    pub fn snapshot(&self) -> Snapshot {
        let config = self.config();
        let statuses = self.statuses.lock().unwrap();
        let pairs = config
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
                });
                (pair.id.clone(), status)
            })
            .collect();
        Snapshot {
            paused: self.paused.load(Ordering::SeqCst),
            running: self.is_running(),
            pairs,
        }
    }

    fn state_of(&self, id: &str) -> Option<PairState> {
        self.statuses.lock().unwrap().get(id).map(|s| s.state)
    }

    fn set_status(&self, id: &str, state: PairState, message: Option<String>, synced: bool) {
        let mut statuses = self.statuses.lock().unwrap();
        let previous = statuses.get(id).and_then(|s| s.last_sync.clone());
        statuses.insert(
            id.to_string(),
            PairStatus {
                state,
                last_sync: if synced { Some(now()) } else { previous },
                message,
            },
        );
    }

    pub fn forget(&self, id: &str) {
        self.statuses.lock().unwrap().remove(id);
    }
}

fn engine(app: &AppHandle) -> Arc<Engine> {
    app.state::<Arc<Engine>>().inner().clone()
}

fn now() -> String {
    chrono::Local::now().format("%Y-%m-%d %H:%M:%S").to_string()
}

pub fn emit_state(app: &AppHandle) {
    let snapshot = engine(app).snapshot();
    if let Some(tray) = app.tray_by_id("main") {
        let _ = tray.set_tooltip(Some(tray_text(&snapshot)));
    }
    let _ = app.emit("state", snapshot);
}

fn tray_text(snapshot: &Snapshot) -> String {
    let states: Vec<PairState> = snapshot.pairs.values().map(|s| s.state).collect();
    let summary = if snapshot.running {
        "Eşitleniyor"
    } else if snapshot.paused {
        "Duraklatıldı"
    } else if states.contains(&PairState::Offline) {
        "Çevrimdışı"
    } else if states.contains(&PairState::Error) {
        "Sorun var"
    } else if states.contains(&PairState::Blocked) {
        "Onay bekliyor"
    } else if states.contains(&PairState::NeedsInit) {
        "Kurulum bekliyor"
    } else {
        "Güncel"
    };
    format!("Storage Box Sync: {summary}")
}

pub fn log(app: &AppHandle, pair: Option<&str>, text: impl Into<String>) {
    let line = LogLine {
        time: now(),
        pair: pair.map(str::to_string),
        text: text.into(),
    };
    {
        let engine = engine(app);
        let mut logs = engine.logs.lock().unwrap();
        logs.push_back(line.clone());
        while logs.len() > MAX_LOG_LINES {
            logs.pop_front();
        }
    }
    let _ = app.emit("log", line);
}

pub struct RcloneOutput {
    pub success: bool,
    pub output: String,
}

struct Sink {
    text: String,
    truncated: bool,
}

async fn pump<R: AsyncRead + Unpin>(
    app: AppHandle,
    reader: R,
    tag: Option<String>,
    sink: Arc<Mutex<Sink>>,
    show_in_log: bool,
) {
    // read_until + lossy decode: rclone can print raw non-UTF-8 bytes in file names.
    // lines() would stop the reader on the first invalid byte and rclone could die of SIGPIPE.
    let mut reader = BufReader::new(reader);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match reader.read_until(b'\n', &mut buf).await {
            Ok(0) => break,
            Ok(_) => {}
            Err(_) => break,
        }
        let line = String::from_utf8_lossy(&buf);
        let line = line.trim_end_matches(['\r', '\n']);
        if line.trim().is_empty() {
            continue;
        }
        {
            let mut sink = sink.lock().unwrap();
            if sink.text.len() + line.len() < MAX_OUTPUT_BYTES {
                sink.text.push_str(line);
                sink.text.push('\n');
            } else {
                sink.truncated = true;
            }
        }
        if show_in_log {
            log(&app, tag.as_deref(), line.to_string());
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

async fn run(
    app: &AppHandle,
    args: &[String],
    tag: Option<&str>,
    show_in_log: bool,
) -> Result<RcloneOutput, String> {
    let (rclone, mut cmd) = rclone_command(app);
    cmd.args(args)
        .args(["--color", "NEVER"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("rclone çalıştırılamadı ({rclone}): {e}"))?;
    let stdout = child.stdout.take().ok_or("rclone çıktısı okunamadı")?;
    let stderr = child.stderr.take().ok_or("rclone çıktısı okunamadı")?;
    let sink = Arc::new(Mutex::new(Sink {
        text: String::new(),
        truncated: false,
    }));
    let tag = tag.map(str::to_string);

    let (_, _, status) = tokio::join!(
        pump(app.clone(), stdout, tag.clone(), sink.clone(), show_in_log),
        pump(app.clone(), stderr, tag, sink.clone(), show_in_log),
        child.wait()
    );
    let status = status.map_err(|e| e.to_string())?;
    let sink = sink.lock().unwrap();
    let mut output = sink.text.clone();
    if sink.truncated {
        output.push_str("… (çıktı çok uzun olduğu için kısaltıldı, tamamı Kayıtlar sekmesinde)\n");
    }
    Ok(RcloneOutput {
        success: status.success(),
        output,
    })
}

/// Runs rclone and streams its output into the log.
pub async fn run_rclone(
    app: &AppHandle,
    args: &[String],
    tag: Option<&str>,
) -> Result<RcloneOutput, String> {
    run(app, args, tag, true).await
}

/// Runs rclone without writing its output to the log (for commands that may echo secrets).
pub async fn run_rclone_quiet(app: &AppHandle, args: &[String]) -> Result<RcloneOutput, String> {
    run(app, args, None, false).await
}

/// Obscures a password via stdin so the plain text never appears in process arguments.
pub async fn obscure(app: &AppHandle, password: &str) -> Result<String, String> {
    let (rclone, mut cmd) = rclone_command(app);
    cmd.args(["obscure", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("rclone çalıştırılamadı ({rclone}): {e}"))?;
    {
        let mut stdin = child.stdin.take().ok_or("rclone girdisi açılamadı")?;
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
        Err("Şifre işlenemedi".into())
    }
}

fn classify(output: &str) -> (PairState, String) {
    let lower = output.to_lowercase();
    let network = [
        "dial tcp",
        "no such host",
        "connection refused",
        "network is unreachable",
        "host is down",
        "temporary failure in name resolution",
        "i/o timeout",
    ];
    // Auth failures also contain "couldn't connect SSH", so they must be matched before network errors.
    if lower.contains("unable to authenticate") || lower.contains("knownhosts") {
        (
            PairState::Error,
            "Kimlik doğrulama başarısız: SSH anahtarını, şifreyi ya da sunucu anahtarını kontrol et".into(),
        )
    } else if network.iter().any(|p| lower.contains(p)) {
        (
            PairState::Offline,
            "Sunucuya ulaşılamıyor, internet bağlantısını kontrol et".into(),
        )
    } else if lower.contains("too many deletes") {
        (
            PairState::Blocked,
            "Çok sayıda dosya silinecek. Silmeler bilerek yapıldıysa onayla".into(),
        )
    } else if lower.contains("directory not found") {
        (
            PairState::Error,
            "Uzak klasör bulunamadı. İlk eşitlemeyi başlatınca oluşturulur".into(),
        )
    } else if lower.contains("must run --resync")
        || lower.contains("cannot find prior path1 or path2 listings")
    {
        (
            PairState::NeedsInit,
            "İlk eşitlemenin (resync) yeniden yapılması gerekiyor".into(),
        )
    } else if lower.contains("access test failed") || lower.contains("check file check failed") {
        (
            PairState::Error,
            "Erişim kontrolü başarısız: RCLONE_TEST dosyası bir tarafta eksik. Silindiyse ilk eşitlemeyi yeniden yap".into(),
        )
    } else if lower.contains("prior lock file found") {
        (
            PairState::Error,
            "Önceki eşitleme kilidi duruyor, birkaç dakika sonra otomatik olarak tekrar denenecek".into(),
        )
    } else {
        let last = output
            .lines()
            .rev()
            .map(str::trim)
            .find(|l| !l.is_empty() && !l.contains("NOTICE: Failed to bisync"))
            .unwrap_or("Bilinmeyen hata")
            .to_string();
        (PairState::Error, last)
    }
}

fn common_args() -> Vec<String> {
    [
        "--create-empty-src-dirs",
        "--max-lock",
        "2m",
        "--contimeout",
        "15s",
        "--timeout",
        "1m",
        "-v",
    ]
    .iter()
    .chain(EXCLUDES.iter())
    .map(|s| s.to_string())
    .collect()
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
        pair.remote.clone(),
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
    args.extend(common_args());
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
    let mut args = vec!["lsf".into(), remote.into(), "--max-depth".into(), "1".into()];
    args.extend(network_args());
    let out = run_rclone_quiet(app, &args).await?;
    if out.success {
        return Ok(true);
    }
    let lower = out.output.to_lowercase();
    if lower.contains("directory not found") || lower.contains("not found") {
        Ok(false)
    } else {
        let (_, message) = classify(&out.output);
        Err(message)
    }
}

fn preview_local_only(local: &str) -> String {
    let mut lines = vec![
        "Uzak klasör henüz yok. İlk eşitlemede oluşturulacak.".to_string(),
        "Yereldeki dosyalar uzak klasöre kopyalanacak:".to_string(),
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
                lines.push("(yerel klasör boş)".into());
            } else {
                lines.extend(names.into_iter().take(200));
            }
        }
        Err(_) => lines.push("(yerel klasör okunamadı)".into()),
    }
    lines.join("\n")
}

fn remote_join(remote: &str, name: &str) -> String {
    if remote.ends_with(':') || remote.ends_with('/') {
        format!("{remote}{name}")
    } else {
        format!("{remote}/{name}")
    }
}

async fn run_pair(app: &AppHandle, pair: &SyncPair, force: bool) {
    let engine = engine(app);
    engine.set_status(&pair.id, PairState::Syncing, None, false);
    emit_state(app);
    log(
        app,
        Some(&pair.name),
        if force {
            "Silmeler onaylandı, eşitleme başladı"
        } else {
            "Eşitleme başladı"
        },
    );

    let args = bisync_args(pair, &engine.config(), force);
    match run_rclone(app, &args, Some(&pair.name)).await {
        Ok(out) if out.success => {
            engine.set_status(&pair.id, PairState::Ok, None, true);
            log(app, Some(&pair.name), "Eşitleme tamamlandı");
        }
        Ok(out) => {
            let (state, message) = classify(&out.output);
            log(app, Some(&pair.name), format!("Eşitleme başarısız: {message}"));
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
            log(&app, None, "Zaten bir eşitleme çalışıyor");
        }
        return false;
    }
    emit_state(&app);

    let config = engine.config();
    let targets: Vec<&SyncPair> = config
        .pairs
        .iter()
        .filter(|p| p.initialized && only.as_ref().is_none_or(|id| &p.id == id))
        .filter(|p| p.enabled || only.is_some())
        .collect();
    for pair in targets {
        let state = engine.state_of(&pair.id);
        // NeedsInit pairs must go through the initial resync, never a normal bisync.
        if state == Some(PairState::NeedsInit) {
            continue;
        }
        // Automatic runs skip a pair waiting for delete confirmation.
        // A manual "Tekrar dene" is allowed to run again.
        if state == Some(PairState::Blocked) && !force && !manual {
            continue;
        }
        run_pair(&app, pair, force).await;
    }

    engine.running.store(false, Ordering::SeqCst);
    emit_state(&app);
    true
}

pub async fn init_pair(app: AppHandle, id: String, dry_run: bool) -> Result<String, String> {
    let engine = engine(&app);
    if engine.running.swap(true, Ordering::SeqCst) {
        return Err("Şu an başka bir eşitleme çalışıyor, biraz sonra tekrar dene".into());
    }
    emit_state(&app);
    let result = init_pair_inner(&app, &engine, &id, dry_run).await;
    if let Err(err) = &result
        && engine.state_of(&id) == Some(PairState::Syncing)
    {
        let first = err.lines().next().unwrap_or(err).to_string();
        engine.set_status(&id, PairState::Error, Some(first), false);
    }
    engine.running.store(false, Ordering::SeqCst);
    emit_state(&app);
    result
}

async fn init_pair_inner(
    app: &AppHandle,
    engine: &Engine,
    id: &str,
    dry_run: bool,
) -> Result<String, String> {
    let pair = engine
        .config()
        .pairs
        .into_iter()
        .find(|p| p.id == id)
        .ok_or("Klasör bulunamadı")?;
    let tag = Some(pair.name.as_str());
    engine.set_status(&pair.id, PairState::Syncing, None, false);
    emit_state(app);

    if !Path::new(&pair.local).is_dir() {
        if dry_run {
            return Err(format!("Yerel klasör bulunamadı: {}", pair.local));
        }
        std::fs::create_dir_all(&pair.local)
            .map_err(|e| format!("Yerel klasör oluşturulamadı: {e}"))?;
    }

    if dry_run && !remote_exists(app, &pair.remote).await? {
        let listing = preview_local_only(&pair.local);
        engine.set_status(
            &pair.id,
            PairState::NeedsInit,
            Some("Önizleme tamamlandı".into()),
            false,
        );
        return Ok(listing);
    }

    if !dry_run {
        log(app, tag, "İlk eşitleme hazırlanıyor");
        let local_check = Path::new(&pair.local)
            .join(CHECK_FILE)
            .to_string_lossy()
            .into_owned();
        let steps: Vec<Vec<String>> = vec![
            vec!["mkdir".into(), pair.remote.clone()],
            vec!["touch".into(), local_check],
            vec!["touch".into(), remote_join(&pair.remote, CHECK_FILE)],
        ];
        for mut step in steps {
            step.extend(network_args());
            let out = run_rclone(app, &step, tag).await?;
            if !out.success {
                let (state, message) = classify(&out.output);
                engine.set_status(&pair.id, state, Some(message.clone()), false);
                return Err(format!("{message}\n\n{}", out.output));
            }
        }
    }

    log(
        app,
        tag,
        if dry_run {
            "İlk eşitleme önizlemesi başladı"
        } else {
            "İlk eşitleme başladı"
        },
    );
    let mut args: Vec<String> = vec![
        "bisync".into(),
        pair.local.clone(),
        pair.remote.clone(),
        "--resync".into(),
        "--resync-mode".into(),
        "newer".into(),
        "--conflict-resolve".into(),
        "newer".into(),
        "--conflict-loser".into(),
        "num".into(),
    ];
    args.extend(common_args());
    if dry_run {
        args.push("--dry-run".into());
    }

    let out = run_rclone(app, &args, tag).await?;
    if !out.success {
        let (state, message) = classify(&out.output);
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
            Some("Önizleme tamamlandı".into()),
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
        log(app, tag, "İlk eşitleme tamamlandı");
    }
    Ok(out.output)
}

pub fn start_scheduler(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(10)).await;
        let mut last_run: Option<Instant> = None;
        loop {
            let engine = engine(&app);
            let interval = Duration::from_secs(engine.config().interval_minutes.max(1) * 60);
            let due = last_run.is_none_or(|t| t.elapsed() >= interval);
            if due
                && !engine.paused.load(Ordering::SeqCst)
                && run_all(app.clone(), None, false, false).await
            {
                last_run = Some(Instant::now());
            }
            tokio::time::sleep(Duration::from_secs(15)).await;
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(remote_join("storagebox:Belgeler", "X"), "storagebox:Belgeler/X");
        assert_eq!(remote_join("storagebox:Belgeler/", "X"), "storagebox:Belgeler/X");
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
        assert!(joined.contains("--check-access"));
        assert!(!joined.contains("--force"));
        assert!(bisync_args(&pair, &Config::default(), true).contains(&"--force".to_string()));
    }
}
