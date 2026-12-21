use std::path::Path;
use std::process::Command;

use crate::config;

#[cfg(windows)]
pub const WINDOWS_SERVICE_NAME: &str = "StorageBoxSyncServer";
#[cfg(windows)]
const FIREWALL_RULE_NAME: &str = "Storage Box Sync Server";

pub fn install_service(
    config_dir: &Path,
    bind: Option<String>,
    port: Option<u16>,
    firewall_cidr: Option<String>,
) -> Result<(), String> {
    std::fs::create_dir_all(config_dir).map_err(|e| e.to_string())?;
    let mut cfg = config::load(config_dir);
    if let Some(b) = bind {
        cfg.bind_address = b;
    }
    if let Some(p) = port {
        cfg.port = p;
    }
    config::save(config_dir, &cfg)?;

    let exe = std::env::current_exe().map_err(|e| e.to_string())?;

    #[cfg(windows)]
    {
        let bin_path = format!(
            "\"{}\" service --config-dir \"{}\"",
            exe.display(),
            config_dir.display()
        );
        // Stop & delete existing service if reinstalling.
        let _ = Command::new("sc.exe")
            .args(["stop", WINDOWS_SERVICE_NAME])
            .status();
        let _ = Command::new("sc.exe")
            .args(["delete", WINDOWS_SERVICE_NAME])
            .status();
        std::thread::sleep(std::time::Duration::from_millis(800));

        let create = Command::new("sc.exe")
            .args([
                "create",
                WINDOWS_SERVICE_NAME,
                "binPath=",
                &bin_path,
                "start=",
                "auto",
                "DisplayName=",
                "Storage Box Sync Server",
            ])
            .output()
            .map_err(|e| format!("Failed to run sc.exe: {e}"))?;
        if !create.status.success() {
            return Err(format!(
                "sc.exe create failed (run as Administrator): {}",
                String::from_utf8_lossy(&create.stdout)
            ));
        }
        let _ = Command::new("sc.exe")
            .args([
                "description",
                WINDOWS_SERVICE_NAME,
                "Headless Hetzner Storage Box bisync service with embedded Web UI",
            ])
            .status();
        let _ = Command::new("sc.exe")
            .args([
                "failure",
                WINDOWS_SERVICE_NAME,
                "reset=",
                "86400",
                "actions=",
                "restart/5000/restart/15000/restart/30000",
            ])
            .status();

        if let Some(cidr) = firewall_cidr
            && !cidr.eq_ignore_ascii_case("none")
        {
            let _ = Command::new("netsh")
                .args([
                    "advfirewall",
                    "firewall",
                    "delete",
                    "rule",
                    &format!("name={FIREWALL_RULE_NAME}"),
                ])
                .status();
            let remote_arg = format!("remoteip={cidr}");
            let port_arg = format!("localport={}", cfg.port);
            let fw = Command::new("netsh")
                .args([
                    "advfirewall",
                    "firewall",
                    "add",
                    "rule",
                    &format!("name={FIREWALL_RULE_NAME}"),
                    "dir=in",
                    "action=allow",
                    "protocol=TCP",
                    &port_arg,
                    &remote_arg,
                ])
                .output()
                .map_err(|e| format!("Failed to configure Windows Firewall: {e}"))?;
            if !fw.status.success() {
                eprintln!(
                    "Warning: Firewall rule failed: {}",
                    String::from_utf8_lossy(&fw.stdout)
                );
            } else {
                println!(
                    "Firewall rule added: TCP port {} allowed for {}",
                    cfg.port, cidr
                );
            }
        }

        let start = Command::new("sc.exe")
            .args(["start", WINDOWS_SERVICE_NAME])
            .output()
            .map_err(|e| format!("Failed to start service: {e}"))?;
        if !start.status.success() {
            return Err(format!(
                "Service installed but failed to start: {}",
                String::from_utf8_lossy(&start.stdout)
            ));
        }

        println!("Windows Service '{WINDOWS_SERVICE_NAME}' installed and started.");
        println!("Config directory: {}", config_dir.display());
        println!("Web UI: http://{}:{}", cfg.bind_address, cfg.port);
        Ok(())
    }

    #[cfg(not(windows))]
    {
        let _ = firewall_cidr;
        let unit = format!(
            "[Unit]\nDescription=Storage Box Sync Server\nAfter=network-online.target\nWants=network-online.target\n\n[Service]\nType=simple\nExecStart=\"{}\" run --config-dir \"{}\"\nRestart=always\nRestartSec=5\n\n[Install]\nWantedBy=multi-user.target\n",
            exe.display(),
            config_dir.display()
        );
        let unit_path = Path::new("/etc/systemd/system/storagebox-sync-server.service");
        std::fs::write(unit_path, unit)
            .map_err(|e| format!("Could not write {} (run with sudo): {e}", unit_path.display()))?;
        let _ = Command::new("systemctl").arg("daemon-reload").status();
        let enable = Command::new("systemctl")
            .args(["enable", "--now", "storagebox-sync-server.service"])
            .status()
            .map_err(|e| format!("systemctl failed: {e}"))?;
        if !enable.success() {
            return Err("systemctl enable --now failed".into());
        }
        println!("systemd service 'storagebox-sync-server' installed and started.");
        println!("Config directory: {}", config_dir.display());
        println!("Web UI: http://{}:{}", cfg.bind_address, cfg.port);
        Ok(())
    }
}

pub fn uninstall_service() -> Result<(), String> {
    #[cfg(windows)]
    {
        let _ = Command::new("sc.exe")
            .args(["stop", WINDOWS_SERVICE_NAME])
            .status();
        std::thread::sleep(std::time::Duration::from_millis(800));
        let del = Command::new("sc.exe")
            .args(["delete", WINDOWS_SERVICE_NAME])
            .output()
            .map_err(|e| format!("sc.exe delete failed: {e}"))?;
        let _ = Command::new("netsh")
            .args([
                "advfirewall",
                "firewall",
                "delete",
                "rule",
                &format!("name={FIREWALL_RULE_NAME}"),
            ])
            .status();
        if !del.status.success() {
            return Err(format!(
                "Could not remove service (run as Administrator): {}",
                String::from_utf8_lossy(&del.stdout)
            ));
        }
        println!("Windows Service '{WINDOWS_SERVICE_NAME}' uninstalled.");
        Ok(())
    }

    #[cfg(not(windows))]
    {
        let _ = Command::new("systemctl")
            .args(["disable", "--now", "storagebox-sync-server.service"])
            .status();
        let unit_path = Path::new("/etc/systemd/system/storagebox-sync-server.service");
        if unit_path.exists() {
            std::fs::remove_file(unit_path)
                .map_err(|e| format!("Could not remove {} (run with sudo): {e}", unit_path.display()))?;
        }
        let _ = Command::new("systemctl").arg("daemon-reload").status();
        println!("systemd service 'storagebox-sync-server' uninstalled.");
        Ok(())
    }
}

#[cfg(windows)]
pub mod win_scm {
    use std::ffi::OsString;
    use std::path::PathBuf;
    use std::sync::{Arc, OnceLock};
    use std::time::Duration;

    use tokio::sync::Notify;
    use windows_service::service::{
        ServiceControl, ServiceControlAccept, ServiceExitCode, ServiceState, ServiceStatus,
        ServiceType,
    };
    use windows_service::service_control_handler::{self, ServiceControlHandlerResult};
    use windows_service::{define_windows_service, service_dispatcher};

    use super::WINDOWS_SERVICE_NAME;

    static SERVICE_CONFIG_DIR: OnceLock<PathBuf> = OnceLock::new();

    define_windows_service!(ffi_service_main, service_main);

    pub fn run_as_windows_service(config_dir: PathBuf) -> Result<(), String> {
        let _ = SERVICE_CONFIG_DIR.set(config_dir);
        service_dispatcher::start(WINDOWS_SERVICE_NAME, ffi_service_main)
            .map_err(|e| format!("Windows service dispatcher failed: {e}"))
    }

    fn service_main(_arguments: Vec<OsString>) {
        let config_dir = SERVICE_CONFIG_DIR
            .get()
            .cloned()
            .unwrap_or_else(crate::config::default_config_dir);

        let shutdown = Arc::new(Notify::new());
        let shutdown_cb = shutdown.clone();

        let status_handle = match service_control_handler::register(
            WINDOWS_SERVICE_NAME,
            move |control_event| match control_event {
                ServiceControl::Stop | ServiceControl::Shutdown => {
                    shutdown_cb.notify_waiters();
                    ServiceControlHandlerResult::NoError
                }
                ServiceControl::Interrogate => ServiceControlHandlerResult::NoError,
                _ => ServiceControlHandlerResult::NotImplemented,
            },
        ) {
            Ok(h) => h,
            Err(_) => return,
        };

        let _ = status_handle.set_service_status(ServiceStatus {
            service_type: ServiceType::OWN_PROCESS,
            current_state: ServiceState::Running,
            controls_accepted: ServiceControlAccept::STOP | ServiceControlAccept::SHUTDOWN,
            exit_code: ServiceExitCode::Win32(0),
            checkpoint: 0,
            wait_hint: Duration::default(),
            process_id: None,
        });

        let rt = tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build();
        if let Ok(rt) = rt {
            let _ = rt.block_on(crate::run_server(config_dir, None, None, Some(shutdown)));
        }

        let _ = status_handle.set_service_status(ServiceStatus {
            service_type: ServiceType::OWN_PROCESS,
            current_state: ServiceState::Stopped,
            controls_accepted: ServiceControlAccept::empty(),
            exit_code: ServiceExitCode::Win32(0),
            checkpoint: 0,
            wait_hint: Duration::default(),
            process_id: None,
        });
    }
}
