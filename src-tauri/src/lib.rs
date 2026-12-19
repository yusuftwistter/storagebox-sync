mod config;
mod sync;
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

fn remotes_overlap(a: &str, b: &str) -> bool {
    let a = a.trim_end_matches('/');
    let b = b.trim_end_matches('/');
    let prefix = |p: &str| {
        if p.ends_with(':') {
            p.to_string()
        } else {
            format!("{p}/")
        }
    };
    a == b || a.starts_with(&prefix(b)) || b.starts_with(&prefix(a))
}

fn validate_pair(config: &Config, local: &str, remote: &str) -> Result<(), String> {
    let local_path = Path::new(local);
    if !local_path.is_absolute() {
        return Err("Yerel klasör tam yol olmalı (ör. /home/kullanici/Belgeler)".into());
    }
    if !(remote.contains(':') || Path::new(remote).is_absolute()) {
        return Err(format!(
            "Uzak konum \"{}:Klasör\" biçiminde olmalı",
            config.remote.name
        ));
    }
    for pair in &config.pairs {
        let other = Path::new(&pair.local);
        if other.starts_with(local_path) || local_path.starts_with(other) {
            return Err(format!(
                "Bu yerel klasör \"{}\" eşitlemesiyle aynı ya da iç içe",
                pair.name
            ));
        }
        if remotes_overlap(remote, &pair.remote) {
            return Err(format!(
                "Bu uzak konum \"{}\" eşitlemesiyle aynı ya da iç içe",
                pair.name
            ));
        }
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
        assert!(remotes_overlap("storagebox:", "storagebox:Belgeler"));
        assert!(!remotes_overlap("storagebox:Belgeler", "storagebox:Belgeler2"));
        assert!(!remotes_overlap("storagebox:Belgeler", "gdrive:Belgeler"));
    }

    #[test]
    fn rejects_relative_and_nested_paths() {
        let cfg = config_with(&[("/home/y/Belgeler", "storagebox:Belgeler")]);
        assert!(validate_pair(&cfg, "Belgeler", "storagebox:X").is_err());
        assert!(validate_pair(&cfg, "/home/y/Resimler", "Resimler").is_err());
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
) -> Result<Config, String> {
    update_config(&app, &engine, |c| {
        c.interval_minutes = interval_minutes.max(1);
        c.max_delete = max_delete.clamp(1, 100);
        c.watch_changes = watch_changes;
        c.rclone_path = rclone_path.trim().to_string();
    })
}

#[tauri::command]
fn add_pair(
    app: AppHandle,
    engine: EngineState,
    name: String,
    local: String,
    remote: String,
) -> Result<Config, String> {
    let local = local.trim().trim_end_matches(['/', '\\']).to_string();
    let remote = remote.trim().to_string();
    if local.is_empty() || remote.is_empty() {
        return Err("Yerel klasör ve uzak konum boş olamaz".into());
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
    if engine.is_running() {
        return Err("Eşitleme sürerken klasör kaldırılamaz".into());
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
fn confirm_deletes(app: AppHandle, id: String) {
    tauri::async_runtime::spawn(sync::run_all(app, Some(id), true, true));
}

#[tauri::command]
async fn init_pair(app: AppHandle, id: String, dry_run: bool) -> Result<String, String> {
    sync::init_pair(app, id, dry_run).await
}

#[tauri::command]
async fn rclone_version(app: AppHandle) -> Result<String, String> {
    let out = sync::run_rclone_quiet(&app, &["version".into()]).await?;
    out.output
        .lines()
        .next()
        .filter(|_| out.success)
        .map(str::to_string)
        .ok_or_else(|| "rclone sürümü okunamadı".into())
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

#[tauri::command]
async fn setup_remote(
    app: AppHandle,
    remote: RemoteConfig,
    password: Option<String>,
) -> Result<String, String> {
    let mut remote = remote;
    remote.name = remote.name.trim().to_string();
    remote.host = remote.host.trim().to_string();
    remote.user = remote.user.trim().to_string();
    remote.key_file = remote.key_file.trim().to_string();
    let name = remote.name.clone();
    if name.is_empty() || remote.host.is_empty() || remote.user.is_empty() {
        return Err("Bağlantı adı, sunucu ve kullanıcı adı zorunlu".into());
    }
    if !name
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    {
        return Err("Bağlantı adında sadece harf, rakam, - ve _ kullanılabilir".into());
    }
    let password = password.unwrap_or_default();
    let use_password = remote.auth == "password";
    let exists = match remote_type(&app, &name).await? {
        Some(kind) if kind != "sftp" => {
            return Err(format!(
                "rclone'da \"{name}\" adında {kind} türünde başka bir bağlantı var. Farklı bir ad seç."
            ));
        }
        found => found.is_some(),
    };

    let mut options = vec![
        format!("host={}", remote.host),
        format!("port={}", remote.port),
        format!("user={}", remote.user),
        "known_hosts_file=".to_string(),
    ];
    if use_password {
        options.push("key_file=".into());
        if !password.is_empty() {
            options.push(format!("pass={}", sync::obscure(&app, &password).await?));
        } else if !exists {
            return Err("Şifreyle giriş için şifre girilmeli".into());
        }
    } else {
        if remote.key_file.is_empty() {
            return Err("SSH anahtarıyla giriş için özel anahtar dosyası seçilmeli".into());
        }
        if !Path::new(&remote.key_file).is_file() {
            return Err(format!("Anahtar dosyası bulunamadı: {}", remote.key_file));
        }
        options.push(format!("key_file={}", remote.key_file));
        options.push("pass=".into());
    }

    if exists {
        set_remote_options(&app, &name, &options).await?;
    } else {
        let mut args: Vec<String> = vec!["config".into(), "create".into(), name.clone(), "sftp".into()];
        args.extend(options);
        args.extend(["--non-interactive".into(), "--no-obscure".into()]);
        let out = sync::run_rclone_quiet(&app, &args).await?;
        if !out.success {
            return Err("rclone bağlantısı oluşturulamadı".into());
        }
    }

    {
        let engine = app.state::<Arc<Engine>>();
        update_config(&app, &engine, |c| c.remote = remote.clone())?;
    }

    let out = test_remote(&app, &name).await?;
    if !out.success {
        let hint = if out.output.to_lowercase().contains("unable to authenticate") {
            if use_password {
                "Şifre yanlış ya da Storage Box'ta SSH desteği kapalı."
            } else {
                "Anahtar Storage Box'ta yetkili değil. Açık anahtarı (.pub) Hetzner panelindeki SSH keys bölümüne ekle."
            }
        } else {
            ""
        };
        return Err(format!("Bağlantı testi başarısız. {hint}\n\n{}", out.output));
    }

    let mut host_key_note = "Sunucu anahtarı doğrulaması kapalı (known_hosts kaydı bulunamadı).";
    if let Some(known_hosts) = config::known_hosts_file() {
        set_remote_options(&app, &name, &[format!("known_hosts_file={known_hosts}")]).await?;
        if test_remote(&app, &name).await?.success {
            host_key_note = "Sunucu anahtarı known_hosts ile doğrulanıyor.";
        } else {
            set_remote_options(&app, &name, &["known_hosts_file=".into()]).await?;
        }
    }

    let listing = out
        .output
        .lines()
        .filter(|l| !l.contains("NOTICE:"))
        .collect::<Vec<_>>()
        .join("\n");
    sync::log(&app, None, format!("\"{name}\" bağlantısı kaydedildi ve test edildi"));
    Ok(if listing.trim().is_empty() {
        format!("Bağlantı başarılı (klasör boş). {host_key_note}")
    } else {
        format!("Bağlantı başarılı. {host_key_note}\nKök klasördekiler:\n{listing}")
    })
}

fn show_main(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
    }
}

fn build_tray(app: &tauri::App) -> tauri::Result<()> {
    let show = MenuItem::with_id(app, "show", "Pencereyi aç", true, None::<&str>)?;
    let sync = MenuItem::with_id(app, "sync", "Şimdi eşitle", true, None::<&str>)?;
    let pause = MenuItem::with_id(app, "pause", "Duraklat / Devam et", true, None::<&str>)?;
    let quit = MenuItem::with_id(app, "quit", "Çıkış", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&show, &sync, &pause, &quit])?;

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
            "quit" => app.exit(0),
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
            app.manage(Arc::new(Engine::new(config)));
            build_tray(app)?;
            if std::env::args().any(|a| a == "--hidden") {
                if let Some(window) = app.get_webview_window("main") {
                    window.hide()?;
                }
            }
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
            add_pair,
            remove_pair,
            set_pair_enabled,
            set_paused,
            sync_now,
            confirm_deletes,
            init_pair,
            rclone_version,
            setup_remote,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
