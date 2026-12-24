mod config;
mod sync;
mod tray_icon;
mod watcher;

use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::Ordering;

use tauri::menu::{Menu, MenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, State, WindowEvent};

use config::{Config, RemoteConfig, SyncPair};
use sync::{Engine, LogLine, Snapshot, emit_state};

type EngineState<'a> = State<'a, Arc<Engine>>;

fn update_config(
    app: &AppHandle,
    engine: &Engine,
    change: impl FnOnce(&mut Config),
) -> Result<Config, String> {
    let snapshot = {
        let mut config = engine.config.lock().unwrap();
        change(&mut config);
        config.clone()
    };
    config::save(app, &snapshot)?;
    emit_state(app);
    Ok(snapshot)
}

fn normalize_remote(remote: &str) -> String {
    config::normalize_remote_path(remote)
}

fn remotes_overlap(a: &str, b: &str) -> bool {
    let a = normalize_remote(a);
    let b = normalize_remote(b);
    let prefix = |p: &str| {
        if p.ends_with(':') {
            p.to_string()
        } else {
            format!("{p}/")
        }
    };
    a == b || a.starts_with(&prefix(&b)) || b.starts_with(&prefix(&a))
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
            "Local folder must be an absolute path (e.g. /home/user/Documents)".into()
        } else {
            "Yerel klasör tam yol olmalı (ör. /home/kullanici/Belgeler)".into()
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
                format!(
                    "This local folder overlaps or is nested with \"{}\"",
                    pair.name
                )
            } else {
                format!(
                    "Bu yerel klasör \"{}\" eşitlemesiyle aynı ya da iç içe",
                    pair.name
                )
            });
        }
        if remotes_overlap(remote, &pair.remote) {
            return Err(if en {
                format!(
                    "This remote path overlaps or is nested with \"{}\"",
                    pair.name
                )
            } else {
                format!(
                    "Bu uzak konum \"{}\" eşitlemesiyle aynı ya da iç içe",
                    pair.name
                )
            });
        }
    }
    Ok(())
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

#[cfg(test)]
mod tests {
    use super::*;

    fn config_with(pairs: &[(&str, &str)]) -> Config {
        Config {
            pairs: pairs
                .iter()
                .map(|(local, remote)| SyncPair {
                    name: local.to_string(),
                    local: local.to_string(),
                    remote: remote.to_string(),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn remote_overlap_rules() {
        assert!(remotes_overlap("storagebox:Belgeler", "storagebox:Belgeler/"));
        assert!(remotes_overlap("storagebox:Belgeler/Alt", "storagebox:Belgeler"));
        assert!(remotes_overlap(r"storagebox:Belgeler\Alt", "storagebox:Belgeler/Alt"));
        assert!(remotes_overlap("storagebox:", "storagebox:Belgeler"));
        assert!(!remotes_overlap("storagebox:Belgeler", "storagebox:Belgeler2"));
        assert!(!remotes_overlap("storagebox:Belgeler", "gdrive:Belgeler"));
    }

    #[test]
    fn rejects_relative_and_nested_paths() {
        let cfg = config_with(&[("/home/y/Belgeler", "storagebox:Belgeler")]);
        assert!(validate_pair(&cfg, "Belgeler", "storagebox:X").is_err());
        assert!(validate_pair(&cfg, "/home/y/Resimler", "Resimler").is_err());
        assert!(validate_pair(&cfg, "/home/y/Resimler", ":local:/tmp").is_err());
        assert!(validate_pair(&cfg, "/home/y/Resimler", "-flag:x").is_err());
        assert!(validate_pair(&cfg, "/home/y/../etc", "storagebox:X").is_err());
        assert!(remotes_overlap("storagebox:/Belgeler", "storagebox:Belgeler"));
        assert!(validate_pair(&cfg, "/home/y/Belgeler/Alt", "storagebox:Alt").is_err());
        assert!(validate_pair(&cfg, "/home/y", "storagebox:Ev").is_err());
        assert!(validate_pair(&cfg, "/home/y/Resimler", "storagebox:Belgeler/R").is_err());
        assert!(validate_pair(&cfg, "/home/y/Belgeler2", "storagebox:Belgeler2").is_ok());
        assert!(validate_pair(&cfg, "/home/y/Resimler", "storagebox:Resimler").is_ok());
    }
}

#[tauri::command]
fn get_config(engine: EngineState) -> Config {
    engine.config()
}

#[tauri::command]
fn get_state(engine: EngineState) -> Snapshot {
    engine.snapshot()
}

#[tauri::command]
fn get_logs(engine: EngineState) -> Vec<LogLine> {
    engine.logs()
}

#[tauri::command]
fn clear_logs(engine: EngineState) {
    engine.clear_logs();
}

#[tauri::command]
fn save_settings(
    app: AppHandle,
    engine: EngineState,
    interval_minutes: u64,
    max_delete: u32,
    watch_changes: bool,
    rclone_path: String,
    transfers: Option<u32>,
    extra_excludes: Option<Vec<String>>,
    language: Option<String>,
    auto_reconnect: Option<bool>,
    reconnect_interval_seconds: Option<u64>,
) -> Result<Config, String> {
    let en = engine.config().is_en();
    let rclone_path = rclone_path.trim().to_string();
    validate_rclone_path(&rclone_path, en)?;
    let normalized_lang = language.map(|l| match l.trim().to_ascii_lowercase().as_str() {
        "en" => "en".to_string(),
        "tr" => "tr".to_string(),
        _ => "auto".to_string(),
    });
    let cleaned_excludes = extra_excludes.map(|list| {
        list.into_iter()
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty() && !s.starts_with('-'))
            .collect::<Vec<_>>()
    });
    let updated = update_config(&app, &engine, |c| {
        c.interval_minutes = interval_minutes.max(1);
        c.max_delete = max_delete.clamp(1, 100);
        c.watch_changes = watch_changes;
        c.rclone_path = rclone_path;
        if let Some(t) = transfers {
            c.transfers = t.clamp(1, 32);
        }
        if let Some(ex) = cleaned_excludes {
            c.extra_excludes = ex;
        }
        if let Some(lang) = normalized_lang {
            c.language = lang;
        }
        if let Some(ar) = auto_reconnect {
            c.auto_reconnect = ar;
        }
        if let Some(secs) = reconnect_interval_seconds {
            c.reconnect_interval_seconds = secs.clamp(10, 600);
        }
    })?;
    engine.reconnect_notify.notify_waiters();
    refresh_tray_menu(&app, updated.is_en());
    Ok(updated)
}

#[tauri::command]
fn save_language(
    app: AppHandle,
    engine: EngineState,
    language: String,
) -> Result<Config, String> {
    let lang = match language.trim().to_ascii_lowercase().as_str() {
        "en" => "en".to_string(),
        "tr" => "tr".to_string(),
        _ => "auto".to_string(),
    };
    let updated = update_config(&app, &engine, |c| c.language = lang)?;
    refresh_tray_menu(&app, updated.is_en());
    Ok(updated)
}

#[tauri::command]
fn add_pair(
    app: AppHandle,
    engine: EngineState,
    name: String,
    local: String,
    remote: String,
) -> Result<Config, String> {
    let en = engine.config().is_en();
    let mut local = local.trim().trim_end_matches(['/', '\\']).to_string();
    // "C:" is a drive-relative path on Windows, not the drive root.
    if local.len() == 2 && local.as_bytes()[1] == b':' {
        local.push('\\');
    }
    let remote = normalize_remote(&remote);
    if local.is_empty() || remote.is_empty() {
        return Err(if en {
            "Local folder and remote path cannot be empty".into()
        } else {
            "Yerel klasör ve uzak konum boş olamaz".into()
        });
    }
    validate_pair(&engine.config(), &local, &remote)?;

    let id = chrono::Local::now()
        .timestamp_nanos_opt()
        .unwrap_or_default()
        .to_string();
    let name = if name.trim().is_empty() {
        Path::new(&local)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| local.clone())
    } else {
        name.trim().to_string()
    };
    update_config(&app, &engine, |c| {
        c.pairs.push(SyncPair {
            id,
            name,
            local,
            remote,
            ..Default::default()
        })
    })
}

#[tauri::command]
fn remove_pair(app: AppHandle, engine: EngineState, id: String) -> Result<Config, String> {
    let en = engine.config().is_en();
    if engine.is_running() {
        return Err(if en {
            "Cannot remove a folder while sync is running".into()
        } else {
            "Eşitleme sürerken klasör kaldırılamaz".into()
        });
    }
    engine.forget(&id);
    update_config(&app, &engine, |c| c.pairs.retain(|p| p.id != id))
}

#[tauri::command]
fn set_pair_enabled(
    app: AppHandle,
    engine: EngineState,
    id: String,
    enabled: bool,
) -> Result<Config, String> {
    update_config(&app, &engine, |c| {
        if let Some(p) = c.pairs.iter_mut().find(|p| p.id == id) {
            p.enabled = enabled;
        }
    })
}

#[tauri::command]
fn set_paused(app: AppHandle, engine: EngineState, paused: bool) {
    engine.paused.store(paused, Ordering::SeqCst);
    emit_state(&app);
}

#[tauri::command]
fn sync_now(app: AppHandle, id: Option<String>) {
    tauri::async_runtime::spawn(sync::run_all(app, id, false, true));
}

#[tauri::command]
fn reconnect_now(app: AppHandle, engine: EngineState) {
    if engine.has_offline_pairs() {
        engine.trigger_reconnect_now();
    } else {
        tauri::async_runtime::spawn(sync::run_all(app, None, false, true));
    }
}

#[tauri::command]
fn cancel_sync(app: AppHandle) -> bool {
    sync::cancel_current(&app)
}

#[tauri::command]
fn confirm_deletes(app: AppHandle, id: String) {
    tauri::async_runtime::spawn(sync::run_all(app, Some(id), true, true));
}

#[tauri::command]
async fn init_pair(app: AppHandle, id: String, dry_run: bool) -> Result<String, String> {
    sync::init_pair(app, id, dry_run).await
}

#[tauri::command]
fn detect_rclone(engine: EngineState) -> Result<String, String> {
    let en = engine.config().is_en();
    config::detect_rclone_binary().ok_or_else(|| {
        if en {
            "rclone could not be found automatically. Install rclone or select it manually.".into()
        } else {
            "rclone otomatik olarak bulunamadı. Kurulumu kontrol et veya elle seç.".into()
        }
    })
}

#[tauri::command]
async fn rclone_version(app: AppHandle) -> Result<String, String> {
    let en = app.state::<Arc<Engine>>().config().is_en();
    let out = sync::run_rclone_quiet(&app, &["version".into()]).await?;
    out.output
        .lines()
        .next()
        .filter(|_| out.success)
        .map(str::to_string)
        .ok_or_else(|| {
            if en {
                "Could not read rclone version".into()
            } else {
                "rclone sürümü okunamadı".into()
            }
        })
}

/// Returns the backend type of an existing rclone remote, if there is one with this name.
async fn remote_type(app: &AppHandle, name: &str) -> Result<Option<String>, String> {
    let out = sync::run_rclone_quiet(app, &["listremotes".into(), "--long".into()]).await?;
    if !out.success {
        return Err(format!("rclone ayarları okunamadı:\n{}", out.output));
    }
    let wanted = format!("{name}:");
    Ok(out.output.lines().find_map(|line| {
        let mut parts = line.split_whitespace();
        (parts.next() == Some(wanted.as_str())).then(|| parts.next().unwrap_or("").to_string())
    }))
}

async fn set_remote_options(app: &AppHandle, name: &str, options: &[String]) -> Result<(), String> {
    let mut args: Vec<String> = vec!["config".into(), "update".into(), name.into()];
    args.extend(options.iter().cloned());
    args.extend(["--non-interactive".into(), "--no-obscure".into()]);
    let out = sync::run_rclone_quiet(app, &args).await?;
    if out.success {
        Ok(())
    } else {
        Err("rclone bağlantı ayarı güncellenemedi".into())
    }
}

async fn test_remote(app: &AppHandle, name: &str) -> Result<sync::RcloneOutput, String> {
    let args: Vec<String> = vec![
        "lsf".into(),
        format!("{name}:"),
        "--max-depth".into(),
        "1".into(),
        "--contimeout".into(),
        "15s".into(),
    ];
    sync::run_rclone_quiet(app, &args).await
}

async fn rclone_config_path(app: &AppHandle) -> Result<std::path::PathBuf, String> {
    let out = sync::run_rclone_quiet(app, &["config".into(), "file".into()]).await?;
    out.output
        .lines()
        .map(str::trim)
        .find(|l| !l.is_empty() && !l.starts_with("Configuration file"))
        .map(std::path::PathBuf::from)
        .ok_or_else(|| "rclone ayar dosyası bulunamadı".into())
}

/// Writes one option into rclone.conf directly so secrets never appear in process arguments.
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
    config::write_private(&path.with_extension("conf.tmp"), out.as_bytes())?;
    std::fs::rename(path.with_extension("conf.tmp"), path).map_err(|e| e.to_string())?;
    config::restrict_file(path);
    Ok(())
}

fn host_known(host: &str, port: u16) -> bool {
    if config::known_hosts_has(host, port) {
        return true;
    }
    let Some(path) = config::known_hosts_path() else {
        return false;
    };
    if !path.exists() {
        return false;
    }
    let query = if port == 22 {
        host.to_string()
    } else {
        format!("[{host}]:{port}")
    };
    // ssh-keygen -F also finds hashed known_hosts entries.
    let mut cmd = std::process::Command::new("ssh-keygen");
    cmd.args(["-F", &query, "-f"]).arg(&path);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd.output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

async fn ensure_host_key(host: &str, port: u16) -> Result<String, String> {
    if host.starts_with('-') || host.is_empty() {
        return Err("Sunucu adı geçersiz".into());
    }
    let path = config::known_hosts_path().ok_or("Ev klasörü bulunamadı")?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        config::restrict_dir(dir);
    }
    if host_known(host, port) {
        return Ok(path.to_string_lossy().into_owned());
    }
    let mut cmd = tokio::process::Command::new("ssh-keyscan");
    cmd.args(["-p", &port.to_string(), "-T", "10", "--", host]);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000);
    let output = cmd
        .output()
        .await
        .map_err(|e| format!("ssh-keyscan çalıştırılamadı: {e}"))?;
    let scanned = String::from_utf8_lossy(&output.stdout);
    let keys: Vec<&str> = scanned
        .lines()
        .filter(|l| !l.trim().is_empty() && !l.starts_with('#'))
        .collect();
    if keys.is_empty() {
        return Err(
            "Sunucu anahtarı alınamadı. İnternet bağlantısını ve sunucu adresini kontrol et.".into(),
        );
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

#[tauri::command]
async fn setup_remote(
    app: AppHandle,
    remote: RemoteConfig,
    password: Option<String>,
) -> Result<String, String> {
    let en = {
        let engine = app.state::<Arc<Engine>>();
        let en = engine.config().is_en();
        if engine.is_running() {
            return Err(if en {
                "Cannot change connection settings while sync is running".into()
            } else {
                "Eşitleme sürerken bağlantı ayarı değiştirilemez".into()
            });
        }
        en
    };
    let mut remote = remote;
    remote.name = remote.name.trim().to_string();
    remote.host = remote.host.trim().to_string();
    remote.user = remote.user.trim().to_string();
    remote.key_file = config::expand_home(remote.key_file.trim());
    let name = remote.name.clone();
    if name.is_empty() || remote.host.is_empty() || remote.user.is_empty() {
        return Err(if en {
            "Connection name, host, and username are required".into()
        } else {
            "Bağlantı adı, sunucu ve kullanıcı adı zorunlu".into()
        });
    }
    if remote.port == 0 {
        return Err(if en {
            "Port must be between 1 and 65535".into()
        } else {
            "Port 1 ile 65535 arasında olmalı".into()
        });
    }
    if remote.host.starts_with('-')
        || remote.host.contains(['\n', '\r', ' ', '='])
        || remote.user.contains(['\n', '\r'])
    {
        return Err(if en {
            "Host or username contains invalid characters".into()
        } else {
            "Sunucu veya kullanıcı adı geçersiz karakter içeriyor".into()
        });
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err(if en {
            "Connection name may only contain letters, digits, - and _".into()
        } else {
            "Bağlantı adında sadece harf, rakam, - ve _ kullanılabilir".into()
        });
    }
    let password = password.unwrap_or_default();
    let use_password = remote.auth == "password";
    let exists = match remote_type(&app, &name).await? {
        Some(kind) if kind != "sftp" => {
            return Err(if en {
                format!(
                    "rclone already has another {kind} remote named \"{name}\". Pick a different name."
                )
            } else {
                format!(
                    "rclone'da \"{name}\" adında {kind} türünde başka bir bağlantı var. Farklı bir ad seç."
                )
            });
        }
        found => found.is_some(),
    };

    let known_hosts = ensure_host_key(&remote.host, remote.port).await?;
    let conf_path = rclone_config_path(&app).await?;
    let backup = std::fs::read(&conf_path).ok();

    let mut options = vec![
        format!("host={}", remote.host),
        format!("port={}", remote.port),
        format!("user={}", remote.user),
        format!("known_hosts_file={known_hosts}"),
    ];
    if use_password {
        options.push("key_file=".into());
        if password.is_empty() && !exists {
            return Err(if en {
                "Password is required for password authentication".into()
            } else {
                "Şifreyle giriş için şifre girilmeli".into()
            });
        }
    } else {
        if remote.key_file.is_empty() {
            return Err(if en {
                "Select a private key file for SSH key authentication".into()
            } else {
                "SSH anahtarıyla giriş için özel anahtar dosyası seçilmeli".into()
            });
        }
        let key_path = Path::new(&remote.key_file);
        if !key_path.is_file() {
            return Err(if en {
                format!("Key file not found: {}", remote.key_file)
            } else {
                format!("Anahtar dosyası bulunamadı: {}", remote.key_file)
            });
        }
        // On Linux (e.g. CachyOS), OpenSSH/rclone rejects keys with open group/other permissions.
        #[cfg(unix)]
        if let Ok(meta) = std::fs::metadata(key_path) {
            use std::os::unix::fs::PermissionsExt;
            if meta.permissions().mode() & 0o077 != 0 {
                config::restrict_file(key_path);
            }
        }
        options.push(format!("key_file={}", remote.key_file));
        options.push("pass=".into());
    }

    let apply = async {
        if exists {
            set_remote_options(&app, &name, &options).await?;
        } else {
            let mut args: Vec<String> =
                vec!["config".into(), "create".into(), name.clone(), "sftp".into()];
            args.extend(options.clone());
            args.extend(["--non-interactive".into(), "--no-obscure".into()]);
            let out = sync::run_rclone_quiet(&app, &args).await?;
            if !out.success {
                return Err(if en {
                    "Could not create rclone remote".into()
                } else {
                    "rclone bağlantısı oluşturulamadı".into()
                });
            }
        }
        if use_password && !password.is_empty() {
            let obscured = sync::obscure(&app, &password).await?;
            write_rclone_option(&conf_path, &name, "pass", &obscured)?;
        }
        Ok::<(), String>(())
    };

    if let Err(err) = apply.await {
        restore_rclone_config(&conf_path, backup.as_deref());
        return Err(err);
    }

    let out = test_remote(&app, &name).await?;
    if !out.success {
        restore_rclone_config(&conf_path, backup.as_deref());
        let lower = out.output.to_lowercase();
        let hint = if lower.contains("unable to authenticate") {
            if use_password {
                if en {
                    "Wrong password or SSH support is disabled on the Storage Box."
                } else {
                    "Şifre yanlış ya da Storage Box'ta SSH desteği kapalı."
                }
            } else if en {
                "Key is not authorized on the Storage Box. Add your public key (.pub) under SSH keys in Hetzner panel."
            } else {
                "Anahtar Storage Box'ta yetkili değil. Açık anahtarı (.pub) Hetzner panelindeki SSH keys bölümüne ekle."
            }
        } else if lower.contains("knownhosts")
            || lower.contains("key mismatch")
            || lower.contains("host key")
        {
            if en {
                "Server host key does not match known_hosts. Connection aborted for safety."
            } else {
                "Sunucu anahtarı known_hosts kaydıyla uyuşmuyor. Bağlantı güvenlik için durduruldu."
            }
        } else {
            ""
        };
        let detail = out
            .output
            .lines()
            .rev()
            .map(str::trim)
            .find(|l| !l.is_empty())
            .unwrap_or("");
        return Err(if en {
            format!("Connection test failed. {hint}\n{detail}")
        } else {
            format!("Bağlantı testi başarısız. {hint}\n{detail}")
        });
    }

    {
        let engine = app.state::<Arc<Engine>>();
        update_config(&app, &engine, |c| c.remote = remote.clone())?;
    }

    let listing = out
        .output
        .lines()
        .filter(|l| !l.contains("NOTICE:"))
        .collect::<Vec<_>>()
        .join("\n");
    sync::log(
        &app,
        None,
        if en {
            format!("Connection \"{name}\" saved and verified")
        } else {
            format!("\"{name}\" bağlantısı kaydedildi ve test edildi")
        },
    );
    if en {
        let note = "Server key is verified via known_hosts.";
        Ok(if listing.trim().is_empty() {
            format!("Connection successful (folder is empty). {note}")
        } else {
            format!("Connection successful. {note}\nRoot folder contents:\n{listing}")
        })
    } else {
        let note = "Sunucu anahtarı known_hosts ile doğrulanıyor.";
        Ok(if listing.trim().is_empty() {
            format!("Bağlantı başarılı (klasör boş). {note}")
        } else {
            format!("Bağlantı başarılı. {note}\nKök klasördekiler:\n{listing}")
        })
    }
}

fn restore_rclone_config(path: &Path, backup: Option<&[u8]>) {
    match backup {
        Some(bytes) => {
            let _ = config::write_private(path, bytes);
        }
        None => {
            let _ = std::fs::remove_file(path);
        }
    }
}

fn show_main(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

fn create_tray_menu(app: &AppHandle, en: bool) -> tauri::Result<Menu<tauri::Wry>> {
    let show = MenuItem::with_id(
        app,
        "show",
        if en { "Open window" } else { "Pencereyi aç" },
        true,
        None::<&str>,
    )?;
    let sync = MenuItem::with_id(
        app,
        "sync",
        if en { "Sync now" } else { "Şimdi eşitle" },
        true,
        None::<&str>,
    )?;
    let pause = MenuItem::with_id(
        app,
        "pause",
        if en {
            "Pause / Resume"
        } else {
            "Duraklat / Devam et"
        },
        true,
        None::<&str>,
    )?;
    let quit = MenuItem::with_id(
        app,
        "quit",
        if en { "Quit" } else { "Çıkış" },
        true,
        None::<&str>,
    )?;
    Menu::with_items(app, &[&show, &sync, &pause, &quit])
}

fn refresh_tray_menu(app: &AppHandle, en: bool) {
    if let Some(tray) = app.tray_by_id("main")
        && let Ok(menu) = create_tray_menu(app, en)
    {
        let _ = tray.set_menu(Some(menu));
    }
}

fn build_tray(app: &tauri::App, en: bool) -> tauri::Result<()> {
    let menu = create_tray_menu(app.handle(), en)?;

    let mut tray = TrayIconBuilder::with_id("main")
        .tooltip("Storage Box Sync")
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| match event.id.as_ref() {
            "show" => show_main(app),
            "sync" => {
                tauri::async_runtime::spawn(sync::run_all(app.clone(), None, false, true));
            }
            "pause" => {
                let engine = app.state::<Arc<Engine>>();
                let paused = !engine.paused.load(Ordering::SeqCst);
                engine.paused.store(paused, Ordering::SeqCst);
                emit_state(app);
            }
            "quit" => {
                let engine = app.state::<Arc<Engine>>();
                if engine.is_running() {
                    let en = engine.config().is_en();
                    sync::log(
                        app,
                        None,
                        if en {
                            "Sync is in progress; stop it or wait before quitting"
                        } else {
                            "Eşitleme sürüyor, durdurmadan ya da bitmeden çıkılamaz"
                        },
                    );
                    show_main(app);
                } else {
                    app.exit(0);
                }
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                show_main(tray.app_handle());
            }
        });
    if let Some(icon) = app.default_window_icon() {
        tray = tray.icon(icon.clone());
    }
    tray.build(app)?;
    Ok(())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            show_main(app);
        }))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_process::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .plugin(tauri_plugin_autostart::init(
            tauri_plugin_autostart::MacosLauncher::LaunchAgent,
            Some(vec!["--hidden"]),
        ))
        .setup(|app| {
            let config = config::load(app.handle());
            let en = config.is_en();
            app.manage(Arc::new(Engine::new(config)));
            build_tray(app, en)?;
            emit_state(app.handle());
            if let Some(window) = app.get_webview_window("main") {
                if std::env::args().any(|a| a == "--hidden") {
                    window.hide()?;
                } else {
                    window.show()?;
                }
            }
            sync::start_log_flusher(app.handle().clone());
            sync::start_scheduler(app.handle().clone());
            watcher::start_watcher(app.handle().clone());
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let _ = window.hide();
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_config,
            get_state,
            get_logs,
            clear_logs,
            save_settings,
            save_language,
            add_pair,
            remove_pair,
            set_pair_enabled,
            set_paused,
            sync_now,
            reconnect_now,
            cancel_sync,
            confirm_deletes,
            init_pair,
            detect_rclone,
            rclone_version,
            setup_remote,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
