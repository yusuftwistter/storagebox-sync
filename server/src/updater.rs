use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::service;

const REPO: &str = "yusuftwistter/storagebox-sync";

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    pub current_version: String,
    pub latest_version: String,
    pub update_available: bool,
    pub tag: String,
    pub release_url: String,
    pub download_url: String,
    pub sha256: Option<String>,
}

#[derive(Deserialize)]
struct GhAsset {
    name: String,
    browser_download_url: String,
}

#[derive(Deserialize)]
struct GhRelease {
    tag_name: String,
    draft: bool,
    html_url: String,
    assets: Vec<GhAsset>,
}

#[derive(Deserialize)]
struct ServerManifest {
    checksums: Option<ServerChecksums>,
}

#[derive(Deserialize)]
#[allow(dead_code)]
struct ServerChecksums {
    windows: Option<String>,
    linux: Option<String>,
}

fn asset_name_for_os() -> &'static str {
    #[cfg(windows)]
    {
        "storagebox-sync-server-windows-x64.exe"
    }
    #[cfg(not(windows))]
    {
        "storagebox-sync-server-linux-x64"
    }
}

pub fn compare_semver(a: &str, b: &str) -> std::cmp::Ordering {
    let parse = |s: &str| -> Vec<u64> {
        s.trim()
            .trim_start_matches("server-v")
            .trim_start_matches('v')
            .split('.')
            .map(|part| {
                part.chars()
                    .take_while(|c| c.is_ascii_digit())
                    .collect::<String>()
                    .parse::<u64>()
                    .unwrap_or(0)
            })
            .collect()
    };
    let pa = parse(a);
    let pb = parse(b);
    let max_len = pa.len().max(pb.len());
    for i in 0..max_len {
        let va = *pa.get(i).unwrap_or(&0);
        let vb = *pb.get(i).unwrap_or(&0);
        if va != vb {
            return va.cmp(&vb);
        }
    }
    std::cmp::Ordering::Equal
}

fn http_client() -> Result<reqwest::Client, String> {
    reqwest::Client::builder()
        .user_agent(format!(
            "storagebox-sync-server/{}",
            env!("CARGO_PKG_VERSION")
        ))
        .timeout(std::time::Duration::from_secs(120))
        .build()
        .map_err(|e| format!("HTTP client error: {e}"))
}

pub async fn check_latest() -> Result<UpdateInfo, String> {
    let client = http_client()?;
    let url = format!("https://api.github.com/repos/{REPO}/releases?per_page=25");
    let resp = client
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| format!("Failed to reach GitHub: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("GitHub API error: HTTP {}", resp.status()));
    }
    let releases: Vec<GhRelease> = resp
        .json()
        .await
        .map_err(|e| format!("Invalid GitHub response: {e}"))?;

    let latest = releases
        .into_iter()
        .find(|r| !r.draft && r.tag_name.starts_with("server-v"))
        .ok_or_else(|| "No server-v* release found on GitHub".to_string())?;

    let latest_version = latest
        .tag_name
        .trim_start_matches("server-v")
        .to_string();
    let current_version = env!("CARGO_PKG_VERSION").to_string();
    let update_available =
        compare_semver(&latest_version, &current_version) == std::cmp::Ordering::Greater;

    let want = asset_name_for_os();
    let download_url = latest
        .assets
        .iter()
        .find(|a| a.name == want)
        .map(|a| a.browser_download_url.clone())
        .ok_or_else(|| format!("Asset '{want}' not found in release {}", latest.tag_name))?;

    let mut sha256 = None;
    if let Some(manifest_asset) = latest.assets.iter().find(|a| a.name == "server-latest.json")
        && let Ok(mresp) = client.get(&manifest_asset.browser_download_url).send().await
        && mresp.status().is_success()
        && let Ok(manifest) = mresp.json::<ServerManifest>().await
        && let Some(cs) = manifest.checksums
    {
        #[cfg(windows)]
        {
            sha256 = cs.windows;
        }
        #[cfg(not(windows))]
        {
            sha256 = cs.linux;
        }
    }

    Ok(UpdateInfo {
        current_version,
        latest_version,
        update_available,
        tag: latest.tag_name,
        release_url: latest.html_url,
        download_url,
        sha256,
    })
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut s = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write;
        let _ = write!(&mut s, "{b:02x}");
    }
    s
}

/// Removes leftover `.old` binary created during a previous Windows foreground self-update.
pub fn cleanup_old_binary() {
    if let Ok(exe) = std::env::current_exe() {
        let old = exe.with_extension("old");
        if old.is_file() {
            let _ = std::fs::remove_file(&old);
        }
    }
}

/// Downloads and verifies the update binary next to `target_exe`, returning the staged `.new` path.
pub async fn download_staged(info: &UpdateInfo, target_exe: &Path) -> Result<PathBuf, String> {
    let client = http_client()?;
    let resp = client
        .get(&info.download_url)
        .send()
        .await
        .map_err(|e| format!("Download failed: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("Download failed: HTTP {}", resp.status()));
    }
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| format!("Failed reading download body: {e}"))?;
    if bytes.len() < 100_000 {
        return Err(format!(
            "Downloaded binary looks unexpectedly small ({} bytes); aborting update",
            bytes.len()
        ));
    }

    if let Some(expected) = info.sha256.as_deref() {
        let expected_clean = expected.trim().to_ascii_lowercase();
        if expected_clean.len() == 64 {
            let actual = sha256_hex(&bytes);
            if actual != expected_clean {
                return Err(format!(
                    "SHA-256 verification failed (expected {expected_clean}, got {actual})"
                ));
            }
        }
    }

    let staged = target_exe.with_extension("new");
    std::fs::write(&staged, &bytes).map_err(|e| {
        format!(
            "Could not write staged update to {} (check permissions/run as Admin/sudo): {e}",
            staged.display()
        )
    })?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755))
            .map_err(|e| format!("chmod +x failed: {e}"))?;
    }

    Ok(staged)
}

/// Applies a staged update from inside the running server (Web UI self-update).
/// Returns `(message, should_trigger_shutdown)`.
pub async fn apply_self_update_from_running(
    info: &UpdateInfo,
    config_dir: &Path,
    running_as_service: bool,
    en: bool,
) -> Result<(String, bool), String> {
    let current_exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let staged = download_staged(info, &current_exe).await?;

    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use std::process::Stdio;
        const DETACHED_FLAGS: u32 = 0x0800_0000 | 0x0000_0008 | 0x0000_0200; // CREATE_NO_WINDOW | DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP

        // Windows allows renaming a running executable to .old and moving .new into its place atomically.
        // Doing this BEFORE stopping the service eliminates file-lock races and rolls back cleanly on failure.
        let old_exe = current_exe.with_extension("old");
        let _ = std::fs::remove_file(&old_exe);
        std::fs::rename(&current_exe, &old_exe)
            .map_err(|e| format!("Could not move current executable aside: {e}"))?;
        if let Err(e) = std::fs::rename(&staged, &current_exe) {
            let _ = std::fs::rename(&old_exe, &current_exe);
            return Err(format!("Could not install new executable: {e}"));
        }

        let svc = service::query_service_status();
        if running_as_service || svc.running {
            let svc_name = service::WINDOWS_SERVICE_NAME;
            let script = format!(
                "ping -n 3 127.0.0.1 >nul & sc.exe stop {svc_name} >nul 2>&1 & ping -n 3 127.0.0.1 >nul & sc.exe start {svc_name} >nul 2>&1 & ping -n 4 127.0.0.1 >nul & sc.exe start {svc_name} >nul 2>&1"
            );
            Command::new("cmd.exe")
                .args(["/C", &script])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .creation_flags(DETACHED_FLAGS)
                .spawn()
                .map_err(|e| format!("Failed to spawn service restarter: {e}"))?;
            let msg = if en {
                format!(
                    "Updated Windows Service binary to v{}. Restarting service…",
                    info.latest_version
                )
            } else {
                format!(
                    "Windows Hizmeti v{} sürümüne güncellendi. Servis yeniden başlatılıyor…",
                    info.latest_version
                )
            };
            // Trigger clean self-shutdown after flushing HTTP response so the service stops immediately.
            return Ok((msg, true));
        }

        // Foreground mode on Windows: binary is already swapped; spawn the new exe after 2s and exit.
        let relaunch = format!(
            "ping -n 3 127.0.0.1 >nul & start \"\" \"{}\" run --no-browser --config-dir \"{}\"",
            current_exe.display(),
            config_dir.display()
        );
        let _ = Command::new("cmd.exe")
            .args(["/C", &relaunch])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(DETACHED_FLAGS)
            .spawn();
        let msg = if en {
            format!("Updated to v{}. Restarting server…", info.latest_version)
        } else {
            format!("v{} sürümüne güncellendi. Sunucu yeniden başlatılıyor…", info.latest_version)
        };
        Ok((msg, true))
    }

    #[cfg(not(windows))]
    {
        // Linux supports atomic rename over a running executable!
        std::fs::rename(&staged, &current_exe)
            .map_err(|e| format!("Could not replace binary (check sudo/permissions): {e}"))?;

        if running_as_service {
            let msg = if en {
                format!(
                    "Updated to v{}. Restarting systemd service…",
                    info.latest_version
                )
            } else {
                format!(
                    "v{} sürümüne güncellendi. systemd servisi yeniden başlatılıyor…",
                    info.latest_version
                )
            };
            // Exiting cleanly causes systemd (`Restart=always`) to start the new binary immediately.
            return Ok((msg, true));
        }

        let cmd_str = format!(
            "sleep 2 && \"{}\" run --no-browser --config-dir \"{}\" >/dev/null 2>&1 &",
            current_exe.display(),
            config_dir.display()
        );
        let _ = Command::new("sh").args(["-c", &cmd_str]).spawn();
        let msg = if en {
            format!("Updated to v{}. Restarting server…", info.latest_version)
        } else {
            format!("v{} sürümüne güncellendi. Sunucu yeniden başlatılıyor…", info.latest_version)
        };
        Ok((msg, true))
    }
}

/// CLI `update` subcommand for SSH / RDP / PowerShell administrators.
pub async fn run_cli_update(check_only: bool, force: bool) -> Result<(), String> {
    println!(
        "Current version: v{}",
        env!("CARGO_PKG_VERSION")
    );
    println!("Checking server-v* release channel on GitHub...");
    let info = check_latest().await?;
    println!(
        "Latest server release: v{} ({})",
        info.latest_version, info.tag
    );

    if !info.update_available && !force {
        println!("Already up to date.");
        return Ok(());
    }
    if check_only {
        if info.update_available {
            println!("Update available! Run `storagebox-sync-server update` to install.");
            println!("Release notes: {}", info.release_url);
        }
        return Ok(());
    }

    let current_exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let svc = service::query_service_status();

    // On Windows, if the service is installed at C:\Program Files\StorageBoxSyncServer\..., update that binary too.
    #[cfg(windows)]
    let target_exe = {
        let svc_exe = service::installed_service_exe_path();
        if svc.installed && svc_exe.is_file() {
            svc_exe
        } else {
            current_exe.clone()
        }
    };
    #[cfg(not(windows))]
    let target_exe = current_exe.clone();

    println!("Downloading {} ...", info.download_url);
    let staged = download_staged(&info, &target_exe).await?;
    if info.sha256.is_some() {
        println!("SHA-256 verified OK.");
    }

    #[cfg(windows)]
    {
        if svc.running {
            println!("Stopping Windows Service '{}'...", service::WINDOWS_SERVICE_NAME);
            let _ = Command::new("sc.exe")
                .args(["stop", service::WINDOWS_SERVICE_NAME])
                .status();
            std::thread::sleep(std::time::Duration::from_secs(2));
        }

        // If target_exe is the same file we're currently executing from CLI, rename current -> .old first.
        if target_exe
            .to_string_lossy()
            .eq_ignore_ascii_case(&current_exe.to_string_lossy())
        {
            let old_exe = target_exe.with_extension("old");
            let _ = std::fs::remove_file(&old_exe);
            std::fs::rename(&target_exe, &old_exe)
                .map_err(|e| format!("Could not move current exe aside: {e}"))?;
            if let Err(e) = std::fs::rename(&staged, &target_exe) {
                let _ = std::fs::rename(&old_exe, &target_exe);
                return Err(format!("Could not install new exe: {e}"));
            }
        } else {
            let _ = std::fs::remove_file(&target_exe);
            std::fs::rename(&staged, &target_exe)
                .map_err(|e| format!("Could not replace {}: {e}", target_exe.display()))?;
        }

        if svc.installed {
            println!("Starting Windows Service '{}'...", service::WINDOWS_SERVICE_NAME);
            let st = Command::new("sc.exe")
                .args(["start", service::WINDOWS_SERVICE_NAME])
                .status()
                .map_err(|e| format!("Failed to start service: {e}"))?;
            if !st.success() {
                return Err("Binary updated, but failed to start Windows Service.".into());
            }
        }
        println!(
            "Updated {} to v{} successfully!",
            target_exe.display(),
            info.latest_version
        );
        Ok(())
    }

    #[cfg(not(windows))]
    {
        std::fs::rename(&staged, &target_exe)
            .map_err(|e| format!("Could not replace {} (try sudo): {e}", target_exe.display()))?;
        if svc.running {
            println!("Restarting systemd service 'storagebox-sync-server'...");
            let st = Command::new("systemctl")
                .args(["restart", "storagebox-sync-server.service"])
                .status()
                .map_err(|e| format!("systemctl restart failed: {e}"))?;
            if !st.success() {
                return Err("Binary updated, but systemctl restart failed.".into());
            }
        }
        println!(
            "Updated {} to v{} successfully!",
            target_exe.display(),
            info.latest_version
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_comparison() {
        assert_eq!(compare_semver("0.3.0", "0.2.0"), std::cmp::Ordering::Greater);
        assert_eq!(compare_semver("server-v0.10.0", "0.2.9"), std::cmp::Ordering::Greater);
        assert_eq!(compare_semver("0.2.0", "0.2.0"), std::cmp::Ordering::Equal);
        assert_eq!(compare_semver("0.1.9", "0.2.0"), std::cmp::Ordering::Less);
    }

    #[test]
    fn sha256_matches_known_vector() {
        assert_eq!(
            sha256_hex(b"hello"),
            "2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824"
        );
    }
}
