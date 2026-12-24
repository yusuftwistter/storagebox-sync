use std::net::IpAddr;
use std::path::Path;
#[cfg(windows)]
use std::path::PathBuf;
use std::process::Command;

use serde::Serialize;

use crate::config;

#[cfg(windows)]
pub const WINDOWS_SERVICE_NAME: &str = "StorageBoxSyncServer";
#[cfg(windows)]
const FIREWALL_RULE_NAME: &str = "Storage Box Sync Server";
#[cfg(windows)]
const WINDOWS_INSTALL_DIR: &str = r"C:\Program Files\StorageBoxSyncServer";

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccessUrl {
    pub kind: String, // "local" | "lan" | "vpn" | "other"
    pub label: String,
    pub url: String,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServiceStatusInfo {
    pub installed: bool,
    pub running: bool,
}

fn is_cgnat_vpn(octets: [u8; 4]) -> bool {
    // 100.64.0.0/10 (NetBird / Tailscale)
    octets[0] == 100 && (octets[1] & 0xC0) == 64
}

fn is_private_lan(octets: [u8; 4]) -> bool {
    octets[0] == 10
        || (octets[0] == 192 && octets[1] == 168)
        || (octets[0] == 172 && (16..=31).contains(&octets[1]))
}

pub fn detect_access_urls(bind_address: &str, port: u16) -> Vec<AccessUrl> {
    let mut urls = Vec::new();
    let trimmed = bind_address.trim();

    if trimmed == "127.0.0.1" || trimmed == "::1" || trimmed == "localhost" {
        urls.push(AccessUrl {
            kind: "local".into(),
            label: "Localhost".into(),
            url: format!("http://127.0.0.1:{port}"),
        });
        return urls;
    }

    if trimmed != "0.0.0.0" && trimmed != "::" {
        let kind = match trimmed.parse::<IpAddr>() {
            Ok(IpAddr::V4(v4)) if v4.is_loopback() => "local",
            Ok(IpAddr::V4(v4)) if is_cgnat_vpn(v4.octets()) => "vpn",
            Ok(IpAddr::V4(v4)) if is_private_lan(v4.octets()) => "lan",
            _ => "other",
        };
        urls.push(AccessUrl {
            kind: kind.into(),
            label: match kind {
                "vpn" => "VPN / NetBird".into(),
                "lan" => "LAN".into(),
                "local" => "Localhost".into(),
                _ => "Custom".into(),
            },
            url: format!("http://{trimmed}:{port}"),
        });
        return urls;
    }

    // Bound to 0.0.0.0 — enumerate all real IPv4 interfaces.
    urls.push(AccessUrl {
        kind: "local".into(),
        label: "Localhost".into(),
        url: format!("http://127.0.0.1:{port}"),
    });

    if let Ok(ifaces) = if_addrs::get_if_addrs() {
        let mut seen = std::collections::HashSet::new();
        for iface in ifaces {
            if iface.is_loopback() {
                continue;
            }
            let IpAddr::V4(v4) = iface.ip() else {
                continue;
            };
            let octets = v4.octets();
            if octets[0] == 169 && octets[1] == 254 {
                continue; // APIPA link-local
            }
            let lower_name = iface.name.to_ascii_lowercase();
            if lower_name.contains("vethernet")
                || lower_name.contains("docker")
                || lower_name.contains("br-")
                || lower_name.starts_with("veth")
            {
                continue;
            }
            let ip_str = v4.to_string();
            if !seen.insert(ip_str.clone()) {
                continue;
            }
            let (kind, label) = if is_cgnat_vpn(octets) {
                ("vpn", format!("VPN / NetBird ({})", iface.name))
            } else if is_private_lan(octets) {
                ("lan", format!("LAN ({})", iface.name))
            } else {
                ("other", iface.name.clone())
            };
            urls.push(AccessUrl {
                kind: kind.into(),
                label,
                url: format!("http://{ip_str}:{port}"),
            });
        }
    }

    // Sort: local -> lan -> vpn -> other
    urls.sort_by_key(|u| match u.kind.as_str() {
        "local" => 0,
        "lan" => 1,
        "vpn" => 2,
        _ => 3,
    });
    urls
}

/// Applies or removes the Windows Firewall inbound TCP rule for the configured port & scope.
/// On Linux this is a no-op returning Ok(note).
pub fn apply_firewall_rule(
    bind_address: &str,
    port: u16,
    scope: &str,
    en: bool,
) -> Result<String, String> {
    #[cfg(windows)]
    {
        let _ = Command::new("netsh")
            .args([
                "advfirewall",
                "firewall",
                "delete",
                "rule",
                &format!("name={FIREWALL_RULE_NAME}"),
            ])
            .output();

        let is_local_only = bind_address == "127.0.0.1" || bind_address == "::1";
        let remote_ip = if is_local_only {
            None
        } else {
            config::firewall_scope_to_remoteip(scope)
        };

        let Some(remote_ip) = remote_ip else {
            return Ok(if en {
                "Windows Firewall rule removed (localhost/manual mode).".into()
            } else {
                "Windows Güvenlik Duvarı kuralı kaldırıldı (yerel/elle mod).".into()
            });
        };

        let port_arg = format!("localport={port}");
        let remote_arg = format!("remoteip={remote_ip}");
        let out = Command::new("netsh")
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
            .map_err(|e| format!("netsh failed: {e}"))?;

        if out.status.success() {
            Ok(if en {
                format!("Windows Firewall opened TCP {port} for {remote_ip}.")
            } else {
                format!("Windows Güvenlik Duvarı TCP {port} portunu {remote_ip} için açtı.")
            })
        } else {
            let detail = String::from_utf8_lossy(&out.stdout).trim().to_string();
            Err(if en {
                format!("Could not update Windows Firewall (Administrator rights required): {detail}")
            } else {
                format!("Windows Güvenlik Duvarı güncellenemedi (Yönetici yetkisi gerekir): {detail}")
            })
        }
    }

    #[cfg(not(windows))]
    {
        let _ = (bind_address, port, scope);
        Ok(if en {
            "Linux firewall is managed by your system (ufw/firewalld/nftables).".into()
        } else {
            "Linux güvenlik duvarı sisteminiz tarafından (ufw/firewalld) yönetilir.".into()
        })
    }
}

#[cfg(windows)]
pub fn installed_service_exe_path() -> PathBuf {
    PathBuf::from(WINDOWS_INSTALL_DIR).join("storagebox-sync-server.exe")
}

pub fn restart_service(en: bool) -> Result<String, String> {
    #[cfg(windows)]
    {
        let _ = Command::new("sc.exe")
            .args(["stop", WINDOWS_SERVICE_NAME])
            .output();
        std::thread::sleep(std::time::Duration::from_secs(2));
        let st = Command::new("sc.exe")
            .args(["start", WINDOWS_SERVICE_NAME])
            .output()
            .map_err(|e| format!("sc.exe start failed: {e}"))?;
        if !st.status.success() {
            return Err(format!(
                "Could not restart service (run as Administrator): {}",
                String::from_utf8_lossy(&st.stdout).trim()
            ));
        }
        Ok(if en {
            format!("Windows Service '{WINDOWS_SERVICE_NAME}' restarted.")
        } else {
            format!("Windows Hizmeti '{WINDOWS_SERVICE_NAME}' yeniden başlatıldı.")
        })
    }

    #[cfg(not(windows))]
    {
        let st = Command::new("systemctl")
            .args(["restart", "storagebox-sync-server.service"])
            .status()
            .map_err(|e| format!("systemctl restart failed: {e}"))?;
        if !st.success() {
            return Err("systemctl restart failed (run with sudo)".into());
        }
        Ok(if en {
            "systemd service restarted.".into()
        } else {
            "systemd servisi yeniden başlatıldı.".into()
        })
    }
}

pub fn query_service_status() -> ServiceStatusInfo {
    #[cfg(windows)]
    {
        let Ok(out) = Command::new("sc.exe")
            .args(["query", WINDOWS_SERVICE_NAME])
            .output()
        else {
            return ServiceStatusInfo {
                installed: false,
                running: false,
            };
        };
        if !out.status.success() {
            return ServiceStatusInfo {
                installed: false,
                running: false,
            };
        }
        let text = String::from_utf8_lossy(&out.stdout).to_ascii_uppercase();
        ServiceStatusInfo {
            installed: true,
            running: text.contains("RUNNING"),
        }
    }

    #[cfg(not(windows))]
    {
        let installed = Path::new("/etc/systemd/system/storagebox-sync-server.service").exists();
        let running = if installed {
            Command::new("systemctl")
                .args(["is-active", "--quiet", "storagebox-sync-server.service"])
                .status()
                .map(|s| s.success())
                .unwrap_or(false)
        } else {
            false
        };
        ServiceStatusInfo { installed, running }
    }
}

#[cfg(windows)]
fn stage_service_binary() -> Result<PathBuf, String> {
    let current = std::env::current_exe().map_err(|e| e.to_string())?;
    let target_dir = PathBuf::from(WINDOWS_INSTALL_DIR);
    let target_exe = target_dir.join("storagebox-sync-server.exe");
    if current
        .to_string_lossy()
        .eq_ignore_ascii_case(&target_exe.to_string_lossy())
    {
        return Ok(target_exe);
    }
    if std::fs::create_dir_all(&target_dir).is_ok() && std::fs::copy(&current, &target_exe).is_ok()
    {
        Ok(target_exe)
    } else {
        Ok(current)
    }
}

pub fn install_service(
    config_dir: &Path,
    bind: Option<String>,
    port: Option<u16>,
    firewall_cidr: Option<String>,
    defer_start: bool,
) -> Result<String, String> {
    std::fs::create_dir_all(config_dir).map_err(|e| e.to_string())?;
    let mut cfg = config::load(config_dir);
    if let Some(b) = bind {
        cfg.bind_address = b;
    }
    if let Some(p) = port {
        cfg.port = p;
    }
    if let Some(ref cidr) = firewall_cidr {
        if cidr.eq_ignore_ascii_case("none") {
            cfg.firewall_scope = "none".into();
        } else if cidr.eq_ignore_ascii_case("localsubnet") {
            cfg.firewall_scope = "local".into();
        } else if cidr == "100.64.0.0/10" {
            cfg.firewall_scope = "vpn".into();
        } else if cidr.eq_ignore_ascii_case("any") {
            cfg.firewall_scope = "any".into();
        }
    }
    config::save(config_dir, &cfg)?;
    let en = cfg.is_en();

    #[cfg(windows)]
    {
        let exe = stage_service_binary()?;
        let bin_path = format!(
            "\"{}\" service --config-dir \"{}\"",
            exe.display(),
            config_dir.display()
        );

        let _ = Command::new("sc.exe")
            .args(["stop", WINDOWS_SERVICE_NAME])
            .output();
        let _ = Command::new("sc.exe")
            .args(["delete", WINDOWS_SERVICE_NAME])
            .output();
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
                String::from_utf8_lossy(&create.stdout).trim()
            ));
        }
        let _ = Command::new("sc.exe")
            .args([
                "description",
                WINDOWS_SERVICE_NAME,
                "Headless Hetzner Storage Box bisync service with embedded Web UI",
            ])
            .output();
        let _ = Command::new("sc.exe")
            .args([
                "failure",
                WINDOWS_SERVICE_NAME,
                "reset=",
                "86400",
                "actions=",
                "restart/5000/restart/15000/restart/30000",
            ])
            .output();

        // Apply firewall rule: explicit CLI CIDR takes precedence, otherwise use config firewall_scope.
        if let Some(cidr) = firewall_cidr {
            if !cidr.eq_ignore_ascii_case("none") {
                let _ = Command::new("netsh")
                    .args([
                        "advfirewall",
                        "firewall",
                        "delete",
                        "rule",
                        &format!("name={FIREWALL_RULE_NAME}"),
                    ])
                    .output();
                let port_arg = format!("localport={}", cfg.port);
                let remote_arg = format!("remoteip={cidr}");
                let _ = Command::new("netsh")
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
                    .output();
            }
        } else {
            let _ = apply_firewall_rule(&cfg.bind_address, cfg.port, &cfg.firewall_scope, en);
        }

        if defer_start {
            // Handoff from foreground process: start the service 2 seconds later once this process releases the port.
            use std::os::windows::process::CommandExt;
            use std::process::Stdio;
            let _ = Command::new("cmd.exe")
                .args([
                    "/C",
                    &format!("ping -n 3 127.0.0.1 >nul & sc.exe start {WINDOWS_SERVICE_NAME} >nul 2>&1"),
                ])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .creation_flags(0x0800_0000 | 0x0000_0008 | 0x0000_0200)
                .spawn();
            return Ok(if en {
                format!(
                    "Windows Service installed at {}. Switching to background service…",
                    exe.display()
                )
            } else {
                format!(
                    "Windows Hizmeti {} konumuna kuruldu. Arka plan servisine geçiliyor…",
                    exe.display()
                )
            });
        }

        let start = Command::new("sc.exe")
            .args(["start", WINDOWS_SERVICE_NAME])
            .output()
            .map_err(|e| format!("Failed to start service: {e}"))?;
        if !start.status.success() {
            return Err(format!(
                "Service installed but failed to start: {}",
                String::from_utf8_lossy(&start.stdout).trim()
            ));
        }

        Ok(if en {
            format!(
                "Windows Service '{WINDOWS_SERVICE_NAME}' installed and started ({}). Web UI: http://{}:{}",
                exe.display(),
                cfg.bind_address,
                cfg.port
            )
        } else {
            format!(
                "Windows Hizmeti '{WINDOWS_SERVICE_NAME}' kuruldu ve başlatıldı ({}). Web Paneli: http://{}:{}",
                exe.display(),
                cfg.bind_address,
                cfg.port
            )
        })
    }

    #[cfg(not(windows))]
    {
        let _ = (firewall_cidr, defer_start);
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let unit = format!(
            "[Unit]\nDescription=Storage Box Sync Server\nAfter=network-online.target\nWants=network-online.target\n\n[Service]\nType=simple\nExecStart=\"{}\" run --config-dir \"{}\"\nRestart=always\nRestartSec=5\n\n[Install]\nWantedBy=multi-user.target\n",
            exe.display(),
            config_dir.display()
        );
        let unit_path = Path::new("/etc/systemd/system/storagebox-sync-server.service");
        std::fs::write(unit_path, unit).map_err(|e| {
            format!(
                "Could not write {} (run with sudo): {e}",
                unit_path.display()
            )
        })?;
        let _ = Command::new("systemctl").arg("daemon-reload").status();
        let enable = Command::new("systemctl")
            .args(["enable", "--now", "storagebox-sync-server.service"])
            .status()
            .map_err(|e| format!("systemctl failed: {e}"))?;
        if !enable.success() {
            return Err("systemctl enable --now failed".into());
        }
        Ok(if en {
            format!(
                "systemd service installed and started. Web UI: http://{}:{}",
                cfg.bind_address, cfg.port
            )
        } else {
            format!(
                "systemd servisi kuruldu ve başlatıldı. Web Paneli: http://{}:{}",
                cfg.bind_address, cfg.port
            )
        })
    }
}

pub fn uninstall_service(en: bool) -> Result<String, String> {
    #[cfg(windows)]
    {
        let _ = Command::new("sc.exe")
            .args(["stop", WINDOWS_SERVICE_NAME])
            .output();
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
            .output();
        if !del.status.success() {
            return Err(format!(
                "Could not remove service (run as Administrator): {}",
                String::from_utf8_lossy(&del.stdout).trim()
            ));
        }
        Ok(if en {
            format!("Windows Service '{WINDOWS_SERVICE_NAME}' uninstalled.")
        } else {
            format!("Windows Hizmeti '{WINDOWS_SERVICE_NAME}' kaldırıldı.")
        })
    }

    #[cfg(not(windows))]
    {
        let _ = Command::new("systemctl")
            .args(["disable", "--now", "storagebox-sync-server.service"])
            .status();
        let unit_path = Path::new("/etc/systemd/system/storagebox-sync-server.service");
        if unit_path.exists() {
            std::fs::remove_file(unit_path).map_err(|e| {
                format!(
                    "Could not remove {} (run with sudo): {e}",
                    unit_path.display()
                )
            })?;
        }
        let _ = Command::new("systemctl").arg("daemon-reload").status();
        Ok(if en {
            "systemd service uninstalled.".into()
        } else {
            "systemd servisi kaldırıldı.".into()
        })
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
            let _ = rt.block_on(crate::run_server(
                config_dir,
                None,
                None,
                Some(shutdown),
                true,
                false,
            ));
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
