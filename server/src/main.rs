mod config;
mod service;
mod sync;
mod updater;
mod watcher;
mod web;

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use tokio::sync::Notify;

fn print_help() {
    println!(
        "Storage Box Sync Server v{}

Usage:
  storagebox-sync-server [run] [options]
  storagebox-sync-server status [--config-dir <DIR>]
  storagebox-sync-server update [--check] [--force]
  storagebox-sync-server install-service [options]
  storagebox-sync-server restart-service
  storagebox-sync-server uninstall-service
  storagebox-sync-server set-password <PASSWORD|--clear> [--config-dir <DIR>]
  storagebox-sync-server service [--config-dir <DIR>]   (Windows SCM internal)

Options:
  --bind <IP>             Bind IP (default: 127.0.0.1; use 0.0.0.0 for NetBird/VPN/LAN)
  --port <PORT>           HTTP port (default: 8765)
  --firewall-cidr <CIDR>  (Windows install-service) Allow inbound TCP port for CIDR
                          e.g. 100.64.0.0/10 (NetBird/Tailscale), LocalSubnet,
                          LocalSubnet,100.64.0.0/10, Any, or none
  --config-dir <DIR>      Override config/state directory
  --check                 (update) Only check for updates without installing
  --force                 (update) Reinstall even if already on latest version
  --no-browser            Do not auto-open browser on interactive Windows launch
  --version, -V           Show version
  --help, -h              Show this help",
        env!("CARGO_PKG_VERSION")
    );
}

struct CliOpts {
    cmd: String,
    bind: Option<String>,
    port: Option<u16>,
    firewall_cidr: Option<String>,
    config_dir: Option<PathBuf>,
    password_arg: Option<String>,
    clear_password: bool,
    check_only: bool,
    force_update: bool,
    no_browser: bool,
    double_clicked: bool,
}

fn parse_cli() -> Result<CliOpts, String> {
    let raw_args: Vec<String> = std::env::args().skip(1).collect();
    let double_clicked = raw_args.is_empty();
    let mut args = raw_args.into_iter().peekable();
    let cmd = match args.peek().map(String::as_str) {
        Some(
            "run"
            | "service"
            | "status"
            | "update"
            | "install-service"
            | "restart-service"
            | "uninstall-service"
            | "set-password",
        ) => args.next().unwrap(),
        Some("-h" | "--help") => {
            print_help();
            std::process::exit(0);
        }
        Some("-V" | "--version") => {
            println!("storagebox-sync-server {}", env!("CARGO_PKG_VERSION"));
            std::process::exit(0);
        }
        _ => "run".to_string(),
    };

    let mut opts = CliOpts {
        cmd,
        bind: None,
        port: None,
        firewall_cidr: None,
        config_dir: None,
        password_arg: None,
        clear_password: false,
        check_only: false,
        force_update: false,
        no_browser: false,
        double_clicked,
    };

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "-h" | "--help" => {
                print_help();
                std::process::exit(0);
            }
            "-V" | "--version" => {
                println!("storagebox-sync-server {}", env!("CARGO_PKG_VERSION"));
                std::process::exit(0);
            }
            "--bind" => {
                opts.bind = Some(args.next().ok_or("--bind requires an IP address")?);
            }
            "--port" => {
                let raw = args.next().ok_or("--port requires a port number")?;
                opts.port = Some(raw.parse::<u16>().map_err(|_| "Invalid port number")?);
            }
            "--firewall-cidr" => {
                opts.firewall_cidr = Some(args.next().ok_or("--firewall-cidr requires a value")?);
            }
            "--config-dir" => {
                opts.config_dir = Some(PathBuf::from(
                    args.next().ok_or("--config-dir requires a path")?,
                ));
            }
            "--clear" => {
                opts.clear_password = true;
            }
            "--check" => {
                opts.check_only = true;
            }
            "--force" => {
                opts.force_update = true;
            }
            "--no-browser" => {
                opts.no_browser = true;
            }
            other if !other.starts_with('-') && opts.cmd == "set-password" => {
                opts.password_arg = Some(other.to_string());
            }
            unknown => return Err(format!("Unknown argument: {unknown}")),
        }
    }
    Ok(opts)
}

#[cfg(windows)]
fn maybe_open_browser(port: u16) {
    if std::env::var("SSH_CONNECTION").is_ok() || std::env::var("SSH_CLIENT").is_ok() {
        return;
    }
    use std::os::windows::process::CommandExt;
    let url = format!("http://127.0.0.1:{port}");
    let _ = std::process::Command::new("cmd.exe")
        .args(["/C", "start", "", &url])
        .creation_flags(0x0800_0000)
        .spawn();
}

#[cfg(not(windows))]
fn maybe_open_browser(_port: u16) {}

pub async fn run_server(
    config_dir: PathBuf,
    bind_override: Option<String>,
    port_override: Option<u16>,
    external_shutdown: Option<Arc<Notify>>,
    running_as_service: bool,
    auto_open_browser: bool,
) -> Result<(), String> {
    std::fs::create_dir_all(&config_dir).map_err(|e| e.to_string())?;
    let mut cfg = config::load(&config_dir);
    if let Some(b) = bind_override {
        cfg.bind_address = b;
    }
    if let Some(p) = port_override {
        cfg.port = p;
    }
    // Persist initial defaults (e.g. generated session_secret) cleanly on first boot.
    let _ = config::save(&config_dir, &cfg);

    let engine = Arc::new(sync::Engine::new(
        config_dir.clone(),
        cfg,
        running_as_service,
    ));
    sync::start_log_flusher(engine.clone());
    sync::start_scheduler(engine.clone());
    watcher::start_watcher(engine.clone());

    let state = Arc::new(web::AppState::new(engine.clone()));

    let stop_flag = Arc::new(AtomicBool::new(false));
    let stop_notify = engine.shutdown_notify.clone();

    // Forward Ctrl+C or Windows SCM shutdown into the shared shutdown signal.
    {
        let stop_flag_c = stop_flag.clone();
        let eng_stop = engine.clone();
        tokio::spawn(async move {
            if let Some(ext) = external_shutdown {
                ext.notified().await;
            } else {
                let _ = tokio::signal::ctrl_c().await;
            }
            stop_flag_c.store(true, Ordering::SeqCst);
            eng_stop.trigger_shutdown();
        });
    }

    let mut last_working: Option<(String, u16)> = None;
    let mut opened_browser = false;

    loop {
        if stop_flag.load(Ordering::SeqCst) {
            break;
        }

        let cfg = engine.config();
        let desired = (cfg.bind_address.clone(), cfg.port);
        let desired_addr: Result<SocketAddr, _> = format!("{}:{}", desired.0, desired.1).parse();

        let (listener, active_bind, active_port) = match desired_addr {
            Ok(addr) => match tokio::net::TcpListener::bind(addr).await {
                Ok(l) => (l, desired.0.clone(), desired.1),
                Err(bind_err) => {
                    engine.log(
                        None,
                        format!("Failed to bind http://{addr}: {bind_err}"),
                    );
                    if let Some((fb_bind, fb_port)) = last_working.clone() {
                        let fb_addr: SocketAddr = format!("{fb_bind}:{fb_port}")
                            .parse()
                            .map_err(|e| format!("Fallback address error: {e}"))?;
                        let l = tokio::net::TcpListener::bind(fb_addr)
                            .await
                            .map_err(|e| format!("Failed to bind fallback {fb_addr}: {e}"))?;
                        engine.log(
                            None,
                            format!("Reverted listener to http://{fb_addr}"),
                        );
                        (l, fb_bind, fb_port)
                    } else {
                        return Err(format!("Failed to bind http://{addr}: {bind_err}"));
                    }
                }
            },
            Err(parse_err) => {
                if let Some((fb_bind, fb_port)) = last_working.clone() {
                    let fb_addr: SocketAddr = format!("{fb_bind}:{fb_port}")
                        .parse()
                        .map_err(|e| format!("Fallback address error: {e}"))?;
                    let l = tokio::net::TcpListener::bind(fb_addr)
                        .await
                        .map_err(|e| format!("Failed to bind fallback {fb_addr}: {e}"))?;
                    (l, fb_bind, fb_port)
                } else {
                    return Err(format!("Invalid bind address: {parse_err}"));
                }
            }
        };

        last_working = Some((active_bind.clone(), active_port));
        engine.set_active_address(active_bind.clone(), active_port);
        engine.log(
            None,
            format!(
                "Storage Box Sync Server v{} listening on http://{}:{}",
                env!("CARGO_PKG_VERSION"),
                active_bind,
                active_port
            ),
        );

        if !running_as_service {
            println!("====================================================");
            println!(
                " Storage Box Sync Server v{}",
                env!("CARGO_PKG_VERSION")
            );
            println!(" Listening: http://{active_bind}:{active_port}");
            for u in service::detect_access_urls(&active_bind, active_port) {
                println!("   -> {:<18} {}", u.label, u.url);
            }
            println!(" Config dir: {}", config_dir.display());
            println!("====================================================");
        }

        if auto_open_browser && !opened_browser {
            opened_browser = true;
            maybe_open_browser(active_port);
        }

        let router = web::build_router(state.clone());
        let rebind_notify = engine.rebind_notify.clone();
        let stop_notify_loop = stop_notify.clone();
        let stop_flag_loop = stop_flag.clone();
        let mut did_rebind = false;
        let rebind_flag = Arc::new(AtomicBool::new(false));
        let rebind_flag_c = rebind_flag.clone();
        let grace_done = Arc::new(Notify::new());
        let grace_done_c = grace_done.clone();

        let graceful = async move {
            tokio::select! {
                _ = rebind_notify.notified() => {
                    rebind_flag_c.store(true, Ordering::SeqCst);
                }
                _ = stop_notify_loop.notified() => {
                    stop_flag_loop.store(true, Ordering::SeqCst);
                }
            }
            grace_done_c.notify_waiters();
        };

        let server_fut = axum::serve(
            listener,
            router.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .with_graceful_shutdown(graceful);

        tokio::select! {
            res = server_fut => {
                if let Err(err) = res {
                    engine.log(None, format!("HTTP server error: {err}"));
                }
            }
            _ = async {
                grace_done.notified().await;
                tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            } => {
                engine.log(None, "Graceful HTTP shutdown timeout; closing remaining connections");
            }
        }

        if rebind_flag.load(Ordering::SeqCst) && !stop_flag.load(Ordering::SeqCst) {
            did_rebind = true;
        }
        if !did_rebind {
            break;
        }
    }

    let _ = sync::cancel_current(&engine);
    Ok(())
}

fn main() {
    updater::cleanup_old_binary();
    let opts = match parse_cli() {
        Ok(o) => o,
        Err(e) => {
            eprintln!("Error: {e}");
            std::process::exit(1);
        }
    };
    let config_dir = opts.config_dir.unwrap_or_else(config::default_config_dir);
    let running_under_systemd = std::env::var("INVOCATION_ID").is_ok();

    match opts.cmd.as_str() {
        "status" => {
            let cfg = config::load(&config_dir);
            let svc = service::query_service_status();
            let rclone_bin = cfg.rclone_binary();
            println!("Storage Box Sync Server v{}", env!("CARGO_PKG_VERSION"));
            println!(
                "Service:    installed={}, running={}",
                svc.installed, svc.running
            );
            println!("Listen:     http://{}:{}", cfg.bind_address, cfg.port);
            for u in service::detect_access_urls(&cfg.bind_address, cfg.port) {
                println!("  -> {:<18} {}", u.label, u.url);
            }
            println!("Firewall:   {}", cfg.firewall_scope);
            println!(
                "Password:   {}",
                if cfg.password_hash.is_empty() {
                    "not set"
                } else {
                    "enabled"
                }
            );
            println!("Pairs:      {}", cfg.pairs.len());
            println!("rclone:     {rclone_bin}");
            println!("Config dir: {}", config_dir.display());
            println!("Log file:   {}", config::log_file_path(&config_dir).display());
        }
        "update" => {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .expect("tokio runtime");
            if let Err(e) = rt.block_on(updater::run_cli_update(opts.check_only, opts.force_update))
            {
                eprintln!("Error: {e}");
                std::process::exit(1);
            }
        }
        "restart-service" => {
            let en = config::load(&config_dir).is_en();
            match service::restart_service(en) {
                Ok(msg) => println!("{msg}"),
                Err(e) => {
                    eprintln!("Error: {e}");
                    std::process::exit(1);
                }
            }
        }
        "install-service" => {
            match service::install_service(
                &config_dir,
                opts.bind,
                opts.port,
                opts.firewall_cidr,
                false,
            ) {
                Ok(msg) => println!("{msg}"),
                Err(e) => {
                    eprintln!("Error: {e}");
                    std::process::exit(1);
                }
            }
        }
        "uninstall-service" => {
            let en = config::load(&config_dir).is_en();
            match service::uninstall_service(en) {
                Ok(msg) => println!("{msg}"),
                Err(e) => {
                    eprintln!("Error: {e}");
                    std::process::exit(1);
                }
            }
        }
        "set-password" => {
            let mut cfg = config::load(&config_dir);
            if opts.clear_password {
                cfg.password_hash.clear();
                if let Err(e) = config::save(&config_dir, &cfg) {
                    eprintln!("Error: {e}");
                    std::process::exit(1);
                }
                println!("Web panel password cleared.");
            } else if let Some(pw) = opts.password_arg {
                if pw.trim().len() < 4 {
                    eprintln!("Error: Password must be at least 4 characters.");
                    std::process::exit(1);
                }
                cfg.password_hash = config::hash_password(pw.trim());
                if let Err(e) = config::save(&config_dir, &cfg) {
                    eprintln!("Error: {e}");
                    std::process::exit(1);
                }
                println!("Web panel password updated.");
            } else {
                eprintln!("Usage: storagebox-sync-server set-password <PASSWORD|--clear>");
                std::process::exit(1);
            }
        }
        "service" => {
            #[cfg(windows)]
            {
                if let Err(e) = service::win_scm::run_as_windows_service(config_dir) {
                    eprintln!("Error: {e}");
                    std::process::exit(1);
                }
            }
            #[cfg(not(windows))]
            {
                eprintln!("'service' subcommand is only for Windows SCM; use 'run' on Linux.");
                std::process::exit(1);
            }
        }
        _ => {
            let rt = tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
                .expect("tokio runtime");
            let auto_open = opts.double_clicked && !opts.no_browser && !running_under_systemd;
            if let Err(e) = rt.block_on(run_server(
                config_dir,
                opts.bind,
                opts.port,
                None,
                running_under_systemd,
                auto_open,
            )) {
                eprintln!("Error: {e}");
                std::process::exit(1);
            }
        }
    }
}
