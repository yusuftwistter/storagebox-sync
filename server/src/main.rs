mod config;
mod service;
mod sync;
mod watcher;
mod web;

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;

use tokio::sync::Notify;

fn print_help() {
    println!(
        "Storage Box Sync Server v{}

Usage:
  storagebox-sync-server [run] [options]
  storagebox-sync-server install-service [options]
  storagebox-sync-server uninstall-service
  storagebox-sync-server set-password <PASSWORD|--clear> [--config-dir <DIR>]
  storagebox-sync-server service [--config-dir <DIR>]   (Windows SCM internal)

Options:
  --bind <IP>             Bind IP (default: 127.0.0.1; use 0.0.0.0 for NetBird/VPN/LAN)
  --port <PORT>           HTTP port (default: 8765)
  --firewall-cidr <CIDR>  (Windows install-service) Allow inbound TCP port for CIDR
                          e.g. 100.64.0.0/10 (NetBird/Tailscale), LocalSubnet, or none
  --config-dir <DIR>      Override config/state directory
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
}

fn parse_cli() -> Result<CliOpts, String> {
    let mut args = std::env::args().skip(1).peekable();
    let cmd = match args.peek().map(String::as_str) {
        Some("run" | "service" | "install-service" | "uninstall-service" | "set-password") => {
            args.next().unwrap()
        }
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
            other if !other.starts_with('-') && opts.cmd == "set-password" => {
                opts.password_arg = Some(other.to_string());
            }
            unknown => return Err(format!("Unknown argument: {unknown}")),
        }
    }
    Ok(opts)
}

pub async fn run_server(
    config_dir: PathBuf,
    bind_override: Option<String>,
    port_override: Option<u16>,
    external_shutdown: Option<Arc<Notify>>,
) -> Result<(), String> {
    std::fs::create_dir_all(&config_dir).map_err(|e| e.to_string())?;
    let mut cfg = config::load(&config_dir);
    if let Some(b) = bind_override {
        cfg.bind_address = b;
    }
    if let Some(p) = port_override {
        cfg.port = p;
    }
    let addr: SocketAddr = format!("{}:{}", cfg.bind_address, cfg.port)
        .parse()
        .map_err(|e| format!("Invalid bind address '{}:{}': {e}", cfg.bind_address, cfg.port))?;

    let engine = Arc::new(sync::Engine::new(config_dir.clone(), cfg));
    engine.log(
        None,
        format!(
            "Storage Box Sync Server v{} started on http://{}",
            env!("CARGO_PKG_VERSION"),
            addr
        ),
    );
    sync::start_log_flusher(engine.clone());
    sync::start_scheduler(engine.clone());
    watcher::start_watcher(engine.clone());

    let state = Arc::new(web::AppState::new(engine.clone()));
    let router = web::build_router(state);

    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .map_err(|e| format!("Failed to bind {addr}: {e}"))?;
    println!("Storage Box Sync Server listening on http://{addr}");
    println!("Config directory: {}", config_dir.display());

    let engine_for_shutdown = engine.clone();
    let shutdown_fut = async move {
        if let Some(notify) = external_shutdown {
            notify.notified().await;
        } else {
            let _ = tokio::signal::ctrl_c().await;
        }
        let _ = sync::cancel_current(&engine_for_shutdown);
    };

    axum::serve(
        listener,
        router.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .with_graceful_shutdown(shutdown_fut)
    .await
    .map_err(|e| format!("HTTP server error: {e}"))
}

fn main() {
    let opts = match parse_cli() {
        Ok(o) => o,
        Err(e) => {
            eprintln!("Error: {e}");
            std::process::exit(1);
        }
    };
    let config_dir = opts.config_dir.unwrap_or_else(config::default_config_dir);

    match opts.cmd.as_str() {
        "install-service" => {
            if let Err(e) = service::install_service(
                &config_dir,
                opts.bind,
                opts.port,
                opts.firewall_cidr,
            ) {
                eprintln!("Error: {e}");
                std::process::exit(1);
            }
        }
        "uninstall-service" => {
            if let Err(e) = service::uninstall_service() {
                eprintln!("Error: {e}");
                std::process::exit(1);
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
            if let Err(e) = rt.block_on(run_server(config_dir, opts.bind, opts.port, None)) {
                eprintln!("Error: {e}");
                std::process::exit(1);
            }
        }
    }
}
