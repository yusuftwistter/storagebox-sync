use std::collections::HashMap;
use std::convert::Infallible;
use std::net::{IpAddr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use axum::extract::{ConnectInfo, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, Uri, header};
use axum::response::sse::{Event, KeepAlive, Sse};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use rust_embed::RustEmbed;
use serde::{Deserialize, Serialize};
use tokio::sync::broadcast;
use tokio_stream::StreamExt;
use tokio_stream::wrappers::BroadcastStream;

use crate::config::{self, Config, PublicConfig, RemoteConfig, SyncPair};
use crate::service::{self, AccessUrl};
use crate::sync::{self, Engine, LogLine, ServerEvent, Snapshot};
use crate::updater;

const SESSION_COOKIE: &str = "sbs_session";
const LOGIN_MAX_FAILS: usize = 5;
const LOGIN_WINDOW_SECS: u64 = 60;

#[derive(RustEmbed)]
#[folder = "../dist"]
struct FrontendAssets;

pub struct AppState {
    pub engine: Arc<Engine>,
    login_failures: Mutex<HashMap<IpAddr, Vec<Instant>>>,
}

impl AppState {
    pub fn new(engine: Arc<Engine>) -> Self {
        Self {
            engine,
            login_failures: Mutex::new(HashMap::new()),
        }
    }

    fn is_authenticated(&self, headers: &HeaderMap) -> bool {
        let cfg = self.engine.config();
        if cfg.password_hash.is_empty() {
            return true;
        }
        let Some(token) = extract_cookie(headers, SESSION_COOKIE) else {
            return false;
        };
        config::verify_session(&cfg.session_secret, &cfg.password_hash, &token)
    }

    fn create_session_cookie(&self) -> String {
        let cfg = self.engine.config();
        let token = config::sign_session(&cfg.session_secret, &cfg.password_hash);
        format!("{SESSION_COOKIE}={token}; HttpOnly; SameSite=Lax; Path=/; Max-Age=2592000")
    }

    fn is_rate_limited(&self, ip: IpAddr) -> bool {
        let mut map = self.login_failures.lock().unwrap();
        let cutoff = Instant::now() - Duration::from_secs(LOGIN_WINDOW_SECS);
        if let Some(list) = map.get_mut(&ip) {
            list.retain(|&t| t > cutoff);
            list.len() >= LOGIN_MAX_FAILS
        } else {
            false
        }
    }

    fn record_login_failure(&self, ip: IpAddr) {
        let mut map = self.login_failures.lock().unwrap();
        let cutoff = Instant::now() - Duration::from_secs(LOGIN_WINDOW_SECS);
        let list = map.entry(ip).or_default();
        list.retain(|&t| t > cutoff);
        list.push(Instant::now());
    }

    fn clear_login_failures(&self, ip: IpAddr) {
        self.login_failures.lock().unwrap().remove(&ip);
    }
}

fn extract_cookie(headers: &HeaderMap, name: &str) -> Option<String> {
    let raw = headers.get(header::COOKIE)?.to_str().ok()?;
    for part in raw.split(';') {
        let trimmed = part.trim();
        if let Some((k, v)) = trimmed.split_once('=')
            && k.trim() == name
        {
            return Some(v.trim().to_string());
        }
    }
    None
}

fn api_error(status: StatusCode, msg: impl Into<String>) -> Response {
    let body = serde_json::json!({ "error": msg.into() });
    (status, Json(body)).into_response()
}

fn require_auth(state: &AppState, headers: &HeaderMap) -> Result<(), Response> {
    if state.is_authenticated(headers) {
        Ok(())
    } else {
        Err(api_error(StatusCode::UNAUTHORIZED, "AUTH_REQUIRED"))
    }
}

pub fn build_router(state: Arc<AppState>) -> Router {
    Router::new()
        .route("/api/health", get(api_health))
        .route("/api/events", get(api_events))
        .route("/api/download_log", get(api_download_log))
        .route("/api/server_info", post(api_server_info))
        .route("/api/auth_login", post(api_auth_login))
        .route("/api/auth_logout", post(api_auth_logout))
        .route("/api/get_config", post(api_get_config))
        .route("/api/get_state", post(api_get_state))
        .route("/api/get_logs", post(api_get_logs))
        .route("/api/clear_logs", post(api_clear_logs))
        .route("/api/save_settings", post(api_save_settings))
        .route("/api/save_language", post(api_save_language))
        .route("/api/save_network", post(api_save_network))
        .route("/api/set_web_password", post(api_set_web_password))
        .route("/api/service_install", post(api_service_install))
        .route("/api/service_uninstall", post(api_service_uninstall))
        .route("/api/check_server_update", post(api_check_server_update))
        .route("/api/server_self_update", post(api_server_self_update))
        .route("/api/add_pair", post(api_add_pair))
        .route("/api/remove_pair", post(api_remove_pair))
        .route("/api/set_pair_enabled", post(api_set_pair_enabled))
        .route("/api/set_paused", post(api_set_paused))
        .route("/api/sync_now", post(api_sync_now))
        .route("/api/reconnect_now", post(api_reconnect_now))
        .route("/api/cancel_sync", post(api_cancel_sync))
        .route("/api/confirm_deletes", post(api_confirm_deletes))
        .route("/api/init_pair", post(api_init_pair))
        .route("/api/detect_rclone", post(api_detect_rclone))
        .route("/api/rclone_version", post(api_rclone_version))
        .route("/api/setup_remote", post(api_setup_remote))
        .route("/api/browse_fs", post(api_browse_fs))
        .fallback(serve_static)
        .with_state(state)
}

async fn serve_static(uri: Uri) -> Response {
    let raw = uri.path().trim_start_matches('/');
    let path = if raw.is_empty() { "index.html" } else { raw };
    let file = FrontendAssets::get(path).or_else(|| FrontendAssets::get("index.html"));
    match file {
        Some(content) => {
            let mime = mime_guess::from_path(path).first_or_octet_stream();
            (
                [(header::CONTENT_TYPE, mime.as_ref().to_string())],
                content.data.into_owned(),
            )
                .into_response()
        }
        None => (StatusCode::NOT_FOUND, "Frontend assets not embedded").into_response(),
    }
}

async fn api_health(State(state): State<Arc<AppState>>) -> impl IntoResponse {
    let (bind, port) = state.engine.active_address();
    Json(serde_json::json!({
        "ok": true,
        "version": env!("CARGO_PKG_VERSION"),
        "listening": format!("{bind}:{port}"),
        "uptimeSeconds": state.engine.started_at.elapsed().as_secs(),
    }))
}

async fn api_download_log(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Response, Response> {
    require_auth(&state, &headers)?;
    let path = config::log_file_path(&state.engine.config_dir);
    let data = std::fs::read(&path).unwrap_or_default();
    Ok((
        [
            (header::CONTENT_TYPE, "text/plain; charset=utf-8"),
            (
                header::CONTENT_DISPOSITION,
                "attachment; filename=\"storagebox-sync-server.log\"",
            ),
        ],
        data,
    )
        .into_response())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ServerInfo {
    version: String,
    platform: String,
    bind_address: String,
    port: u16,
    active_bind: String,
    active_port: u16,
    firewall_scope: String,
    access_urls: Vec<AccessUrl>,
    config_dir: String,
    exe_path: String,
    auth_enabled: bool,
    authenticated: bool,
    is_local_client: bool,
    needs_restart: bool,
    service_installed: bool,
    service_running: bool,
    running_as_service: bool,
    uptime_seconds: u64,
}

async fn api_server_info(
    State(state): State<Arc<AppState>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> Json<ServerInfo> {
    let cfg = state.engine.config();
    let (active_bind, active_port) = state.engine.active_address();
    let auth_enabled = !cfg.password_hash.is_empty();
    let authenticated = state.is_authenticated(&headers);
    let is_local_client = addr.ip().is_loopback()
        && !headers.contains_key("x-forwarded-for")
        && !headers.contains_key("x-real-ip");
    let needs_restart = cfg.bind_address != active_bind || cfg.port != active_port;
    let svc = service::query_service_status();
    let access_urls = service::detect_access_urls(&active_bind, active_port);
    let exe_path = std::env::current_exe()
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_default();

    Json(ServerInfo {
        version: env!("CARGO_PKG_VERSION").to_string(),
        platform: std::env::consts::OS.to_string(),
        bind_address: cfg.bind_address,
        port: cfg.port,
        active_bind,
        active_port,
        firewall_scope: cfg.firewall_scope,
        access_urls,
        config_dir: state.engine.config_dir.to_string_lossy().into_owned(),
        exe_path,
        auth_enabled,
        authenticated,
        is_local_client,
        needs_restart,
        service_installed: svc.installed,
        service_running: svc.running,
        running_as_service: state.engine.running_as_service,
        uptime_seconds: state.engine.started_at.elapsed().as_secs(),
    })
}

#[derive(Deserialize)]
struct LoginReq {
    password: String,
}

async fn api_auth_login(
    State(state): State<Arc<AppState>>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    Json(req): Json<LoginReq>,
) -> Response {
    let ip = addr.ip();
    if state.is_rate_limited(ip) {
        return api_error(
            StatusCode::TOO_MANY_REQUESTS,
            "Too many failed attempts. Try again in 1 minute.",
        );
    }
    let cfg = state.engine.config();
    if !cfg.password_hash.is_empty() && !config::verify_password(&cfg.password_hash, &req.password)
    {
        state.record_login_failure(ip);
        return api_error(StatusCode::UNAUTHORIZED, "Invalid password");
    }
    state.clear_login_failures(ip);
    let cookie = state.create_session_cookie();
    let mut headers = HeaderMap::new();
    if let Ok(val) = HeaderValue::from_str(&cookie) {
        headers.insert(header::SET_COOKIE, val);
    }
    (headers, Json(serde_json::json!({ "ok": true }))).into_response()
}

async fn api_auth_logout() -> Response {
    let cookie = format!("{SESSION_COOKIE}=; HttpOnly; SameSite=Lax; Path=/; Max-Age=0");
    let mut out_headers = HeaderMap::new();
    if let Ok(val) = HeaderValue::from_str(&cookie) {
        out_headers.insert(header::SET_COOKIE, val);
    }
    (out_headers, Json(serde_json::json!({ "ok": true }))).into_response()
}

async fn api_events(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Sse<impl tokio_stream::Stream<Item = Result<Event, Infallible>>>, Response> {
    require_auth(&state, &headers)?;
    let initial_snapshot = state.engine.snapshot();
    let rx: broadcast::Receiver<ServerEvent> = state.engine.events.subscribe();

    let initial = tokio_stream::once(Ok(Event::default()
        .event("state")
        .data(serde_json::to_string(&initial_snapshot).unwrap_or_default())));

    let updates = BroadcastStream::new(rx)
        .take_while(|item| !matches!(item, Ok(ServerEvent::CloseStreams)))
        .filter_map(|item| match item {
            Ok(ServerEvent::State(snap)) => Some(Ok(Event::default()
                .event("state")
                .data(serde_json::to_string(&snap).unwrap_or_default()))),
            Ok(ServerEvent::LogsBatch(batch)) => Some(Ok(Event::default()
                .event("logs_batch")
                .data(serde_json::to_string(&batch).unwrap_or_default()))),
            Ok(ServerEvent::CloseStreams) | Err(_) => None,
        });

    Ok(Sse::new(initial.chain(updates))
        .keep_alive(KeepAlive::new().interval(Duration::from_secs(15))))
}

fn update_config(
    engine: &Engine,
    change: impl FnOnce(&mut Config),
) -> Result<PublicConfig, String> {
    let snapshot = {
        let mut config = engine.config.lock().unwrap();
        change(&mut config);
        config.clone()
    };
    config::save(&engine.config_dir, &snapshot)?;
    engine.emit_state();
    Ok(snapshot.to_public())
}

async fn api_get_config(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<PublicConfig>, Response> {
    require_auth(&state, &headers)?;
    Ok(Json(state.engine.config().to_public()))
}

async fn api_get_state(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<Snapshot>, Response> {
    require_auth(&state, &headers)?;
    Ok(Json(state.engine.snapshot()))
}

async fn api_get_logs(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<Vec<LogLine>>, Response> {
    require_auth(&state, &headers)?;
    Ok(Json(state.engine.logs()))
}

async fn api_clear_logs(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, Response> {
    require_auth(&state, &headers)?;
    state.engine.clear_logs();
    Ok(Json(serde_json::json!({ "ok": true })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SaveSettingsReq {
    interval_minutes: u64,
    max_delete: u32,
    watch_changes: bool,
    rclone_path: String,
    transfers: Option<u32>,
    extra_excludes: Option<Vec<String>>,
    language: Option<String>,
    auto_reconnect: Option<bool>,
    reconnect_interval_seconds: Option<u64>,
}

fn validate_rclone_path(path: &str, en: bool) -> Result<(), String> {
    if path.is_empty() {
        return Ok(());
    }
    let file = Path::new(path);
    if !file.is_file() {
        return Err(if en {
            format!("rclone not found: {path}")
        } else {
            format!("rclone bulunamadı: {path}")
        });
    }
    let name = file
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    if name != "rclone" && name != "rclone.exe" {
        return Err(if en {
            "rclone path must point to rclone or rclone.exe".into()
        } else {
            "rclone yolu rclone veya rclone.exe dosyasını göstermeli".into()
        });
    }
    Ok(())
}

async fn api_save_settings(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(req): Json<SaveSettingsReq>,
) -> Result<Json<PublicConfig>, Response> {
    require_auth(&state, &headers)?;
    let en = state.engine.config().is_en();
    let rclone_path = req.rclone_path.trim().to_string();
    validate_rclone_path(&rclone_path, en)
        .map_err(|e| api_error(StatusCode::BAD_REQUEST, e))?;
    let normalized_lang = req.language.map(|l| match l.trim().to_ascii_lowercase().as_str() {
        "en" => "en".to_string(),
        "tr" => "tr".to_string(),
        _ => "auto".to_string(),
    });
    let cleaned_excludes = req.extra_excludes.map(|list| {
        list.into_iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty() && !s.starts_with('-'))
            .collect::<Vec<_>>()
    });
    let updated = update_config(&state.engine, |c| {
        c.interval_minutes = req.interval_minutes.max(1);
        c.max_delete = req.max_delete.clamp(1, 100);
        c.watch_changes = req.watch_changes;
        c.rclone_path = rclone_path;
        if let Some(t) = req.transfers {
            c.transfers = t.clamp(1, 32);
        }
        if let Some(ex) = cleaned_excludes {
            c.extra_excludes = ex;
        }
        if let Some(lang) = normalized_lang {
            c.language = lang;
        }
        if let Some(ar) = req.auto_reconnect {
            c.auto_reconnect = ar;
        }
        if let Some(secs) = req.reconnect_interval_seconds {
            c.reconnect_interval_seconds = secs.clamp(10, 600);
        }
    })
    .map_err(|e| api_error(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    state.engine.reconnect_notify.notify_waiters();
    Ok(Json(updated))
}

#[derive(Deserialize)]
struct SaveLangReq {
    language: String,
}

async fn api_save_language(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(req): Json<SaveLangReq>,
) -> Result<Json<PublicConfig>, Response> {
    require_auth(&state, &headers)?;
    let lang = match req.language.trim().to_ascii_lowercase().as_str() {
        "en" => "en".to_string(),
        "tr" => "tr".to_string(),
        _ => "auto".to_string(),
    };
    let updated = update_config(&state.engine, |c| c.language = lang)
        .map_err(|e| api_error(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(Json(updated))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SaveNetworkReq {
    bind_address: String,
    port: u16,
    firewall_scope: Option<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SaveNetworkResp {
    config: PublicConfig,
    rebound: bool,
    firewall_ok: bool,
    firewall_message: String,
    access_urls: Vec<AccessUrl>,
}

async fn api_save_network(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(req): Json<SaveNetworkReq>,
) -> Result<Json<SaveNetworkResp>, Response> {
    require_auth(&state, &headers)?;
    let en = state.engine.config().is_en();
    let bind = req.bind_address.trim().to_string();
    if bind.parse::<IpAddr>().is_err() {
        return Err(api_error(
            StatusCode::BAD_REQUEST,
            if en {
                "Invalid IP address (use e.g. 127.0.0.1, 0.0.0.0, or a specific IP)"
            } else {
                "Geçersiz IP adresi (ör. 127.0.0.1, 0.0.0.0 veya belirli bir IP gir)"
            },
        ));
    }
    if req.port == 0 {
        return Err(api_error(StatusCode::BAD_REQUEST, "Port 1..65535"));
    }

    let scope = req
        .firewall_scope
        .as_deref()
        .map(config::normalize_firewall_scope)
        .unwrap_or_else(|| state.engine.config().firewall_scope);

    let (prev_bind, prev_port) = state.engine.active_address();
    let need_rebind = prev_bind != bind || prev_port != req.port;

    let updated = update_config(&state.engine, |c| {
        c.bind_address = bind.clone();
        c.port = req.port;
        c.firewall_scope = scope.clone();
    })
    .map_err(|e| api_error(StatusCode::INTERNAL_SERVER_ERROR, e))?;

    let (firewall_ok, firewall_message) =
        match service::apply_firewall_rule(&bind, req.port, &scope, en) {
            Ok(msg) => (true, msg),
            Err(err) => (false, err),
        };
    state.engine.log(None, firewall_message.clone());

    if need_rebind {
        let eng = state.engine.clone();
        tokio::spawn(async move {
            // Give the HTTP response a brief moment to flush to the browser before rebinding.
            tokio::time::sleep(Duration::from_millis(200)).await;
            eng.trigger_rebind();
        });
    }

    let access_urls = service::detect_access_urls(&bind, req.port);
    Ok(Json(SaveNetworkResp {
        config: updated,
        rebound: need_rebind,
        firewall_ok,
        firewall_message,
        access_urls,
    }))
}

async fn api_service_install(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, Response> {
    require_auth(&state, &headers)?;
    let defer_start = !state.engine.running_as_service;
    let msg = service::install_service(&state.engine.config_dir, None, None, None, defer_start)
        .map_err(|e| api_error(StatusCode::BAD_REQUEST, e))?;
    state.engine.log(None, msg.clone());

    if defer_start {
        let eng = state.engine.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(350)).await;
            eng.trigger_shutdown();
        });
    }
    Ok(Json(serde_json::json!({
        "ok": true,
        "message": msg,
        "handoff": defer_start,
    })))
}

async fn api_service_uninstall(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, Response> {
    require_auth(&state, &headers)?;
    let en = state.engine.config().is_en();
    let msg = service::uninstall_service(en)
        .map_err(|e| api_error(StatusCode::BAD_REQUEST, e))?;
    state.engine.log(None, msg.clone());
    Ok(Json(serde_json::json!({
        "ok": true,
        "message": msg,
    })))
}

async fn api_check_server_update(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<updater::UpdateInfo>, Response> {
    require_auth(&state, &headers)?;
    let info = updater::check_latest()
        .await
        .map_err(|e| api_error(StatusCode::BAD_GATEWAY, e))?;
    Ok(Json(info))
}

async fn api_server_self_update(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, Response> {
    require_auth(&state, &headers)?;
    let en = state.engine.config().is_en();
    if state.engine.is_running() {
        return Err(api_error(
            StatusCode::CONFLICT,
            if en {
                "Cannot update while a sync is running. Stop or wait for it to finish."
            } else {
                "Eşitleme sürerken güncelleme kurulamaz. Durdurun ya da bitmesini bekleyin."
            },
        ));
    }
    let info = updater::check_latest()
        .await
        .map_err(|e| api_error(StatusCode::BAD_GATEWAY, e))?;
    if !info.update_available {
        return Ok(Json(serde_json::json!({
            "ok": true,
            "updated": false,
            "version": info.current_version,
            "message": if en { "Already up to date." } else { "Sunucu zaten güncel." },
        })));
    }
    state.engine.log(
        None,
        format!(
            "Self-updating Storage Box Sync Server v{} -> v{} ...",
            info.current_version, info.latest_version
        ),
    );
    let (msg, should_shutdown) = updater::apply_self_update_from_running(
        &info,
        &state.engine.config_dir,
        state.engine.running_as_service,
        en,
    )
    .await
    .map_err(|e| api_error(StatusCode::INTERNAL_SERVER_ERROR, e))?;

    state.engine.log(None, msg.clone());
    if should_shutdown {
        let eng = state.engine.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(350)).await;
            eng.trigger_shutdown();
        });
    }

    Ok(Json(serde_json::json!({
        "ok": true,
        "updated": true,
        "version": info.latest_version,
        "message": msg,
    })))
}

#[derive(Deserialize)]
struct SetPasswordReq {
    password: String,
}

async fn api_set_web_password(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(req): Json<SetPasswordReq>,
) -> Result<Response, Response> {
    require_auth(&state, &headers)?;
    let en = state.engine.config().is_en();
    let trimmed = req.password.trim();
    if !trimmed.is_empty() && trimmed.len() < 4 {
        return Err(api_error(
            StatusCode::BAD_REQUEST,
            if en {
                "Password must be at least 4 characters"
            } else {
                "Şifre en az 4 karakter olmalı"
            },
        ));
    }
    let hash = if trimmed.is_empty() {
        String::new()
    } else {
        config::hash_password(trimmed)
    };
    update_config(&state.engine, |c| c.password_hash = hash)
        .map_err(|e| api_error(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    let mut out_headers = HeaderMap::new();
    if !trimmed.is_empty() {
        let cookie = state.create_session_cookie();
        if let Ok(val) = HeaderValue::from_str(&cookie) {
            out_headers.insert(header::SET_COOKIE, val);
        }
    }
    Ok((out_headers, Json(serde_json::json!({ "ok": true }))).into_response())
}

fn has_dotdot(path: &str) -> bool {
    path.split(['/', '\\']).any(|part| part == "..")
}

fn same_or_nested(a: &Path, b: &Path) -> bool {
    #[cfg(windows)]
    {
        let a = a.to_string_lossy().to_lowercase();
        let b = b.to_string_lossy().to_lowercase();
        let a = Path::new(&a);
        let b = Path::new(&b);
        a.starts_with(b) || b.starts_with(a)
    }
    #[cfg(not(windows))]
    {
        a.starts_with(b) || b.starts_with(a)
    }
}

fn remotes_overlap(a: &str, b: &str) -> bool {
    let a = config::normalize_remote_path(a);
    let b = config::normalize_remote_path(b);
    let prefix = |p: &str| {
        if p.ends_with(':') {
            p.to_string()
        } else {
            format!("{p}/")
        }
    };
    a == b || a.starts_with(&prefix(&b)) || b.starts_with(&prefix(&a))
}

fn validate_pair(config: &Config, local: &str, remote: &str) -> Result<(), String> {
    let en = config.is_en();
    if has_dotdot(local) || has_dotdot(remote) {
        return Err(if en {
            "Paths cannot contain \"..\"".into()
        } else {
            "Yollarda \"..\" kullanılamaz".into()
        });
    }
    let local_path = Path::new(local);
    if !local_path.is_absolute() {
        return Err(if en {
            "Local folder must be an absolute path".into()
        } else {
            "Yerel klasör tam yol olmalı".into()
        });
    }
    let prefix = format!("{}:", config.remote.name);
    if remote.starts_with('-') || remote.starts_with(':') || !remote.starts_with(&prefix) {
        return Err(if en {
            format!("Remote path must be in \"{prefix}Folder\" format")
        } else {
            format!("Uzak konum \"{prefix}Klasör\" biçiminde olmalı")
        });
    }
    for pair in &config.pairs {
        if same_or_nested(Path::new(&pair.local), local_path) {
            return Err(if en {
                format!("Local folder overlaps with \"{}\"", pair.name)
            } else {
                format!("Bu yerel klasör \"{}\" ile aynı ya da iç içe", pair.name)
            });
        }
        if remotes_overlap(remote, &pair.remote) {
            return Err(if en {
                format!("Remote path overlaps with \"{}\"", pair.name)
            } else {
                format!("Bu uzak konum \"{}\" ile aynı ya da iç içe", pair.name)
            });
        }
    }
    Ok(())
}

#[derive(Deserialize)]
struct AddPairReq {
    name: String,
    local: String,
    remote: String,
}

async fn api_add_pair(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(req): Json<AddPairReq>,
) -> Result<Json<PublicConfig>, Response> {
    require_auth(&state, &headers)?;
    let cfg = state.engine.config();
    let en = cfg.is_en();
    let mut local = req.local.trim().trim_end_matches(['/', '\\']).to_string();
    if local.len() == 2 && local.as_bytes()[1] == b':' {
        local.push('\\');
    }
    let remote = config::normalize_remote_path(&req.remote);
    if local.is_empty() || remote.is_empty() {
        return Err(api_error(
            StatusCode::BAD_REQUEST,
            if en {
                "Local folder and remote path cannot be empty"
            } else {
                "Yerel klasör ve uzak konum boş olamaz"
            },
        ));
    }
    validate_pair(&cfg, &local, &remote).map_err(|e| api_error(StatusCode::BAD_REQUEST, e))?;
    let id = chrono::Local::now()
        .timestamp_nanos_opt()
        .unwrap_or_default()
        .to_string();
    let name = if req.name.trim().is_empty() {
        Path::new(&local)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| local.clone())
    } else {
        req.name.trim().to_string()
    };
    let updated = update_config(&state.engine, |c| {
        c.pairs.push(SyncPair {
            id,
            name,
            local,
            remote,
            ..Default::default()
        })
    })
    .map_err(|e| api_error(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(Json(updated))
}

#[derive(Deserialize)]
struct IdReq {
    id: String,
}

async fn api_remove_pair(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(req): Json<IdReq>,
) -> Result<Json<PublicConfig>, Response> {
    require_auth(&state, &headers)?;
    let en = state.engine.config().is_en();
    if state.engine.is_running() {
        return Err(api_error(
            StatusCode::CONFLICT,
            if en {
                "Cannot remove a folder while sync is running"
            } else {
                "Eşitleme sürerken klasör kaldırılamaz"
            },
        ));
    }
    state.engine.forget(&req.id);
    let updated = update_config(&state.engine, |c| c.pairs.retain(|p| p.id != req.id))
        .map_err(|e| api_error(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(Json(updated))
}

#[derive(Deserialize)]
struct SetEnabledReq {
    id: String,
    enabled: bool,
}

async fn api_set_pair_enabled(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(req): Json<SetEnabledReq>,
) -> Result<Json<PublicConfig>, Response> {
    require_auth(&state, &headers)?;
    let updated = update_config(&state.engine, |c| {
        if let Some(p) = c.pairs.iter_mut().find(|p| p.id == req.id) {
            p.enabled = req.enabled;
        }
    })
    .map_err(|e| api_error(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    Ok(Json(updated))
}

#[derive(Deserialize)]
struct SetPausedReq {
    paused: bool,
}

async fn api_set_paused(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(req): Json<SetPausedReq>,
) -> Result<Json<serde_json::Value>, Response> {
    require_auth(&state, &headers)?;
    state.engine.paused.store(req.paused, Ordering::SeqCst);
    state.engine.emit_state();
    Ok(Json(serde_json::json!({ "ok": true })))
}

#[derive(Deserialize)]
struct SyncNowReq {
    id: Option<String>,
}

async fn api_sync_now(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(req): Json<SyncNowReq>,
) -> Result<Json<serde_json::Value>, Response> {
    require_auth(&state, &headers)?;
    tokio::spawn(sync::run_all(state.engine.clone(), req.id, false, true));
    Ok(Json(serde_json::json!({ "ok": true })))
}

async fn api_reconnect_now(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<serde_json::Value>, Response> {
    require_auth(&state, &headers)?;
    if state.engine.has_offline_pairs() {
        state.engine.trigger_reconnect_now();
    } else {
        tokio::spawn(sync::run_all(state.engine.clone(), None, false, true));
    }
    Ok(Json(serde_json::json!({ "ok": true })))
}

async fn api_cancel_sync(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<bool>, Response> {
    require_auth(&state, &headers)?;
    Ok(Json(sync::cancel_current(&state.engine)))
}

async fn api_confirm_deletes(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(req): Json<IdReq>,
) -> Result<Json<serde_json::Value>, Response> {
    require_auth(&state, &headers)?;
    tokio::spawn(sync::run_all(state.engine.clone(), Some(req.id), true, true));
    Ok(Json(serde_json::json!({ "ok": true })))
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct InitPairReq {
    id: String,
    dry_run: bool,
}

async fn api_init_pair(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(req): Json<InitPairReq>,
) -> Result<Json<String>, Response> {
    require_auth(&state, &headers)?;
    let out = sync::init_pair(state.engine.clone(), req.id, req.dry_run)
        .await
        .map_err(|e| api_error(StatusCode::BAD_REQUEST, e))?;
    Ok(Json(out))
}

async fn api_detect_rclone(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<String>, Response> {
    require_auth(&state, &headers)?;
    let en = state.engine.config().is_en();
    let found = config::detect_rclone_binary().ok_or_else(|| {
        api_error(
            StatusCode::NOT_FOUND,
            if en {
                "rclone could not be found automatically."
            } else {
                "rclone otomatik olarak bulunamadı."
            },
        )
    })?;
    Ok(Json(found))
}

async fn api_rclone_version(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
) -> Result<Json<String>, Response> {
    require_auth(&state, &headers)?;
    let en = state.engine.config().is_en();
    let out = sync::run_rclone_quiet(&state.engine, &["version".into()])
        .await
        .map_err(|e| api_error(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    let ver = out
        .output
        .lines()
        .next()
        .filter(|_| out.success)
        .map(str::to_string)
        .ok_or_else(|| {
            api_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                if en {
                    "Could not read rclone version"
                } else {
                    "rclone sürümü okunamadı"
                },
            )
        })?;
    Ok(Json(ver))
}

fn write_rclone_option(path: &Path, section: &str, key: &str, value: &str) -> Result<(), String> {
    let text = std::fs::read_to_string(path).unwrap_or_default();
    let header = format!("[{section}]");
    let mut out = String::new();
    let mut in_section = false;
    let mut written = false;
    let mut seen_section = false;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            if in_section && !written {
                out.push_str(&format!("{key} = {value}\n"));
                written = true;
            }
            in_section = trimmed == header;
            seen_section |= in_section;
        } else if in_section
            && (trimmed.starts_with(&format!("{key} ")) || trimmed.starts_with(&format!("{key}=")))
        {
            if !written {
                out.push_str(&format!("{key} = {value}\n"));
                written = true;
            }
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    if !seen_section {
        if !out.is_empty() && !out.ends_with('\n') {
            out.push('\n');
        }
        out.push_str(&format!("\n{header}\ntype = sftp\n"));
    }
    if !written {
        out.push_str(&format!("{key} = {value}\n"));
    }
    let tmp = path.with_extension("conf.tmp");
    config::write_private(&tmp, out.as_bytes())?;
    std::fs::rename(&tmp, path).map_err(|e| e.to_string())?;
    config::restrict_file(path);
    Ok(())
}

fn host_known(path: &Path, host: &str, port: u16) -> bool {
    if config::known_hosts_has(path, host, port) {
        return true;
    }
    if !path.exists() {
        return false;
    }
    let query = if port == 22 {
        host.to_string()
    } else {
        format!("[{host}]:{port}")
    };
    let mut cmd = std::process::Command::new("ssh-keygen");
    cmd.args(["-F", &query, "-f"]).arg(path);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd.output().map(|o| o.status.success()).unwrap_or(false)
}

async fn ensure_host_key(config_dir: &Path, host: &str, port: u16) -> Result<String, String> {
    if host.starts_with('-') || host.is_empty() {
        return Err("Invalid host".into());
    }
    std::fs::create_dir_all(config_dir).map_err(|e| e.to_string())?;
    let path = config::known_hosts_path(config_dir);
    if host_known(&path, host, port) {
        return Ok(path.to_string_lossy().into_owned());
    }
    let mut cmd = tokio::process::Command::new("ssh-keyscan");
    cmd.args(["-p", &port.to_string(), "-T", "10", "--", host]);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000);
    let output = cmd
        .output()
        .await
        .map_err(|e| format!("ssh-keyscan failed: {e}"))?;
    let scanned = String::from_utf8_lossy(&output.stdout);
    let keys: Vec<&str> = scanned
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .collect();
    if keys.is_empty() {
        return Err("Could not fetch server host key. Check host/port/connectivity.".into());
    }
    let mut existing = std::fs::read(&path).unwrap_or_default();
    if !existing.is_empty() && !existing.ends_with(b"\n") {
        existing.push(b'\n');
    }
    for key in keys {
        existing.extend_from_slice(key.as_bytes());
        existing.push(b'\n');
    }
    config::write_private(&path, &existing)?;
    Ok(path.to_string_lossy().into_owned())
}

#[derive(Deserialize)]
struct SetupRemoteReq {
    remote: RemoteConfig,
    password: Option<String>,
}

async fn api_setup_remote(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(req): Json<SetupRemoteReq>,
) -> Result<Json<String>, Response> {
    require_auth(&state, &headers)?;
    let en = state.engine.config().is_en();
    if state.engine.is_running() {
        return Err(api_error(
            StatusCode::CONFLICT,
            if en {
                "Cannot change connection settings while sync is running"
            } else {
                "Eşitleme sürerken bağlantı ayarı değiştirilemez"
            },
        ));
    }
    let mut remote = req.remote;
    remote.name = remote.name.trim().to_string();
    remote.host = remote.host.trim().to_string();
    remote.user = remote.user.trim().to_string();
    remote.key_file = config::expand_home(remote.key_file.trim());
    let name = remote.name.clone();
    if name.is_empty() || remote.host.is_empty() || remote.user.is_empty() || remote.port == 0 {
        return Err(api_error(
            StatusCode::BAD_REQUEST,
            if en {
                "Connection name, host, port, and username are required"
            } else {
                "Bağlantı adı, sunucu, port ve kullanıcı adı zorunlu"
            },
        ));
    }
    if remote.host.starts_with('-')
        || remote.host.contains(['\n', '\r', ' ', '='])
        || remote.user.contains(['\n', '\r'])
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(api_error(
            StatusCode::BAD_REQUEST,
            if en {
                "Invalid characters in connection settings"
            } else {
                "Bağlantı ayarlarında geçersiz karakter var"
            },
        ));
    }

    let list_out = sync::run_rclone_quiet(&state.engine, &["listremotes".into(), "--long".into()])
        .await
        .map_err(|e| api_error(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    let wanted = format!("{name}:");
    let existing_type = list_out.output.lines().find_map(|line| {
        let mut parts = line.split_whitespace();
        (parts.next() == Some(wanted.as_str())).then(|| parts.next().unwrap_or("").to_string())
    });
    if let Some(ref kind) = existing_type
        && kind != "sftp"
    {
        return Err(api_error(
            StatusCode::BAD_REQUEST,
            format!("rclone already has a {kind} remote named \"{name}\""),
        ));
    }
    let exists = existing_type.is_some();

    let known_hosts = ensure_host_key(&state.engine.config_dir, &remote.host, remote.port)
        .await
        .map_err(|e| api_error(StatusCode::BAD_REQUEST, e))?;
    let conf_path = config::rclone_conf_path(&state.engine.config_dir);
    let backup = std::fs::read(&conf_path).ok();

    let password = req.password.unwrap_or_default();
    let use_password = remote.auth == "password";
    let mut options = vec![
        format!("host={}", remote.host),
        format!("port={}", remote.port),
        format!("user={}", remote.user),
        format!("known_hosts_file={known_hosts}"),
    ];
    if use_password {
        options.push("key_file=".into());
        if password.is_empty() && !exists {
            return Err(api_error(
                StatusCode::BAD_REQUEST,
                if en {
                    "Password is required"
                } else {
                    "Şifre girilmeli"
                },
            ));
        }
    } else {
        if remote.key_file.is_empty() || !Path::new(&remote.key_file).is_file() {
            return Err(api_error(
                StatusCode::BAD_REQUEST,
                if en {
                    format!("Private key file not found: {}", remote.key_file)
                } else {
                    format!("Özel anahtar dosyası bulunamadı: {}", remote.key_file)
                },
            ));
        }
        #[cfg(unix)]
        if let Ok(meta) = std::fs::metadata(&remote.key_file) {
            use std::os::unix::fs::PermissionsExt;
            if meta.permissions().mode() & 0o077 != 0 {
                config::restrict_file(Path::new(&remote.key_file));
            }
        }
        options.push(format!("key_file={}", remote.key_file));
        options.push("pass=".into());
    }

    let apply: Result<(), String> = async {
        let mut args: Vec<String> = if exists {
            vec!["config".into(), "update".into(), name.clone()]
        } else {
            vec!["config".into(), "create".into(), name.clone(), "sftp".into()]
        };
        args.extend(options.clone());
        args.extend(["--non-interactive".into(), "--no-obscure".into()]);
        let out = sync::run_rclone_quiet(&state.engine, &args).await?;
        if !out.success {
            return Err(format!("rclone config failed: {}", out.output));
        }
        if use_password && !password.is_empty() {
            let obscured = sync::obscure(&state.engine, &password).await?;
            write_rclone_option(&conf_path, &name, "pass", &obscured)?;
        }
        Ok(())
    }
    .await;

    if let Err(err) = apply {
        restore_file(&conf_path, backup.as_deref());
        return Err(api_error(StatusCode::INTERNAL_SERVER_ERROR, err));
    }

    let test_args: Vec<String> = vec![
        "lsf".into(),
        format!("{name}:"),
        "--max-depth".into(),
        "1".into(),
        "--contimeout".into(),
        "15s".into(),
    ];
    let test_out = sync::run_rclone_quiet(&state.engine, &test_args)
        .await
        .map_err(|e| api_error(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    if !test_out.success {
        restore_file(&conf_path, backup.as_deref());
        let detail = test_out
            .output
            .lines()
            .rev()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .unwrap_or("");
        return Err(api_error(
            StatusCode::BAD_REQUEST,
            if en {
                format!("Connection test failed.\n{detail}")
            } else {
                format!("Bağlantı testi başarısız.\n{detail}")
            },
        ));
    }

    update_config(&state.engine, |c| c.remote = remote.clone())
        .map_err(|e| api_error(StatusCode::INTERNAL_SERVER_ERROR, e))?;
    let listing = test_out
        .output
        .lines()
        .filter(|l| !l.contains("NOTICE:"))
        .collect::<Vec<_>>()
        .join("\n");
    state.engine.log(
        None,
        if en {
            format!("Connection \"{name}\" saved and verified")
        } else {
            format!("\"{name}\" bağlantısı kaydedildi ve test edildi")
        },
    );
    Ok(Json(if en {
        if listing.trim().is_empty() {
            "Connection successful (folder is empty).".into()
        } else {
            format!("Connection successful.\nRoot folder contents:\n{listing}")
        }
    } else if listing.trim().is_empty() {
        "Bağlantı başarılı (klasör boş).".into()
    } else {
        format!("Bağlantı başarılı.\nKök klasördekiler:\n{listing}")
    }))
}

fn restore_file(path: &Path, backup: Option<&[u8]>) {
    match backup {
        Some(bytes) => {
            let _ = config::write_private(path, bytes);
        }
        None => {
            let _ = std::fs::remove_file(path);
        }
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct BrowseReq {
    path: String,
    dirs_only: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct FsEntry {
    name: String,
    path: String,
    is_dir: bool,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct BrowseResult {
    current: String,
    parent: Option<String>,
    entries: Vec<FsEntry>,
}

async fn api_browse_fs(
    State(state): State<Arc<AppState>>,
    headers: HeaderMap,
    Json(req): Json<BrowseReq>,
) -> Result<Json<BrowseResult>, Response> {
    require_auth(&state, &headers)?;
    let raw = req.path.trim();

    #[cfg(windows)]
    if raw.is_empty() {
        let mut drives = Vec::new();
        for letter in b'A'..=b'Z' {
            let root = format!("{}:\\", letter as char);
            if Path::new(&root).is_dir() {
                drives.push(FsEntry {
                    name: root.clone(),
                    path: root,
                    is_dir: true,
                });
            }
        }
        return Ok(Json(BrowseResult {
            current: String::new(),
            parent: None,
            entries: drives,
        }));
    }

    let target: PathBuf = if raw.is_empty() {
        PathBuf::from("/")
    } else {
        let p = PathBuf::from(raw);
        if p.is_file() {
            p.parent().unwrap_or_else(|| Path::new("/")).to_path_buf()
        } else {
            p
        }
    };

    let read = std::fs::read_dir(&target)
        .map_err(|e| api_error(StatusCode::BAD_REQUEST, e.to_string()))?;

    let mut entries: Vec<FsEntry> = Vec::new();
    for entry in read.flatten() {
        let path = entry.path();
        let is_dir = path.is_dir();
        if req.dirs_only && !is_dir {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        entries.push(FsEntry {
            name,
            path: path.to_string_lossy().into_owned(),
            is_dir,
        });
    }
    entries.sort_by(|a, b| {
        b.is_dir
            .cmp(&a.is_dir)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });

    let parent = match target.parent() {
        Some(p) => Some(p.to_string_lossy().into_owned()),
        None => {
            #[cfg(windows)]
            {
                Some(String::new())
            }
            #[cfg(not(windows))]
            {
                None
            }
        }
    };

    Ok(Json(BrowseResult {
        current: target.to_string_lossy().into_owned(),
        parent,
        entries,
    }))
}
