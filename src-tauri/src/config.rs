use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Manager};

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RemoteConfig {
    pub name: String,
    pub host: String,
    pub port: u16,
    pub user: String,
    /// "key" or "password". The password itself is only stored (obscured) in rclone.conf.
    pub auth: String,
    pub key_file: String,
}

impl Default for RemoteConfig {
    fn default() -> Self {
        Self {
            name: "storagebox".into(),
            host: String::new(),
            port: 23,
            user: String::new(),
            auth: "key".into(),
            key_file: String::new(),
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SyncPair {
    pub id: String,
    pub name: String,
    pub local: String,
    pub remote: String,
    pub enabled: bool,
    pub initialized: bool,
}

impl Default for SyncPair {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            local: String::new(),
            remote: String::new(),
            enabled: true,
            initialized: false,
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Config {
    pub pairs: Vec<SyncPair>,
    pub interval_minutes: u64,
    /// bisync --max-delete, percentage of files allowed to be deleted in one run.
    pub max_delete: u32,
    pub watch_changes: bool,
    pub rclone_path: String,
    pub remote: RemoteConfig,
    /// "auto", "tr", or "en".
    pub language: String,
    /// rclone --transfers concurrency (1..=32).
    pub transfers: u32,
    /// Additional user-configured rclone --exclude patterns.
    pub extra_excludes: Vec<String>,
    /// Automatically probe and reconnect when the remote server goes offline.
    pub auto_reconnect: bool,
    /// Seconds between automatic offline reconnect checks (10..=600).
    pub reconnect_interval_seconds: u64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            pairs: Vec::new(),
            interval_minutes: 15,
            max_delete: 25,
            watch_changes: true,
            rclone_path: String::new(),
            remote: RemoteConfig::default(),
            language: "auto".into(),
            transfers: 8,
            extra_excludes: Vec::new(),
            auto_reconnect: true,
            reconnect_interval_seconds: 30,
        }
    }
}

impl Config {
    pub fn rclone_binary(&self) -> String {
        let custom = self.rclone_path.trim();
        if !custom.is_empty() {
            return custom.into();
        }
        detect_rclone_binary().unwrap_or_else(|| "rclone".into())
    }

    pub fn effective_lang(&self) -> &'static str {
        match self.language.trim().to_ascii_lowercase().as_str() {
            "en" => "en",
            "tr" => "tr",
            _ => {
                let env_lang = std::env::var("LC_ALL")
                    .or_else(|_| std::env::var("LANG"))
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                if env_lang.starts_with("en") {
                    "en"
                } else {
                    "tr"
                }
            }
        }
    }

    pub fn is_en(&self) -> bool {
        self.effective_lang() == "en"
    }
}

/// Normalizes a remote path so Windows backslashes and duplicate slashes never leak to rclone or Linux.
pub fn normalize_remote_path(remote: &str) -> String {
    let remote = remote.trim();
    if let Some((name, raw_path)) = remote.split_once(':') {
        let mut collapsed = String::with_capacity(raw_path.len());
        let mut prev_slash = false;
        for ch in raw_path.chars() {
            let c = if ch == '\\' { '/' } else { ch };
            if c == '/' {
                if !prev_slash {
                    collapsed.push('/');
                    prev_slash = true;
                }
            } else {
                collapsed.push(c);
                prev_slash = false;
            }
        }
        let path = collapsed.trim_matches('/');
        if path.is_empty() {
            format!("{name}:")
        } else {
            format!("{name}:{path}")
        }
    } else {
        remote.replace('\\', "/").trim_end_matches('/').to_string()
    }
}

/// Searches PATH and common platform installation folders (including Windows WinGet/Scoop/Chocolatey)
/// for the `rclone` binary so elevated installer relaunches or minimal PATH environments still work.
pub fn detect_rclone_binary() -> Option<String> {
    #[cfg(windows)]
    let exe_name = "rclone.exe";
    #[cfg(not(windows))]
    let exe_name = "rclone";

    if let Some(paths) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&paths) {
            let candidate = dir.join(exe_name);
            if candidate.is_file() {
                return Some(candidate.to_string_lossy().into_owned());
            }
        }
    }

    let mut candidates: Vec<PathBuf> = Vec::new();

    #[cfg(windows)]
    {
        if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
            let lad = PathBuf::from(&local_app_data);
            candidates.push(lad.join("Microsoft").join("WinGet").join("Links").join(exe_name));
            candidates.push(lad.join("Programs").join("rclone").join(exe_name));
            let winget_pkgs = lad.join("Microsoft").join("WinGet").join("Packages");
            if let Ok(entries) = std::fs::read_dir(&winget_pkgs) {
                for entry in entries.flatten() {
                    let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
                    if !name.contains("rclone") {
                        continue;
                    }
                    let pkg_dir = entry.path();
                    candidates.push(pkg_dir.join(exe_name));
                    if let Ok(sub_entries) = std::fs::read_dir(&pkg_dir) {
                        for sub in sub_entries.flatten() {
                            candidates.push(sub.path().join(exe_name));
                        }
                    }
                }
            }
        }
        if let Some(home) = home_dir() {
            candidates.push(home.join("scoop").join("shims").join(exe_name));
            candidates.push(
                home.join("AppData")
                    .join("Local")
                    .join("Microsoft")
                    .join("WinGet")
                    .join("Links")
                    .join(exe_name),
            );
            let winget_pkgs = home
                .join("AppData")
                .join("Local")
                .join("Microsoft")
                .join("WinGet")
                .join("Packages");
            if let Ok(entries) = std::fs::read_dir(&winget_pkgs) {
                for entry in entries.flatten() {
                    let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
                    if !name.contains("rclone") {
                        continue;
                    }
                    let pkg_dir = entry.path();
                    candidates.push(pkg_dir.join(exe_name));
                    if let Ok(sub_entries) = std::fs::read_dir(&pkg_dir) {
                        for sub in sub_entries.flatten() {
                            candidates.push(sub.path().join(exe_name));
                        }
                    }
                }
            }
        }
        candidates.push(PathBuf::from(r"C:\Program Files\rclone\rclone.exe"));
        candidates.push(PathBuf::from(r"C:\Program Files (x86)\rclone\rclone.exe"));
        candidates.push(PathBuf::from(r"C:\ProgramData\chocolatey\bin\rclone.exe"));
        candidates.push(PathBuf::from(r"C:\rclone\rclone.exe"));
    }

    #[cfg(not(windows))]
    {
        candidates.push(PathBuf::from("/usr/bin/rclone"));
        candidates.push(PathBuf::from("/usr/local/bin/rclone"));
        candidates.push(PathBuf::from("/snap/bin/rclone"));
        candidates.push(PathBuf::from("/opt/rclone/rclone"));
        if let Some(home) = home_dir() {
            candidates.push(home.join(".local").join("bin").join("rclone"));
        }
    }

    candidates
        .into_iter()
        .find(|p| p.is_file())
        .map(|p| p.to_string_lossy().into_owned())
}

fn config_path(app: &AppHandle) -> Option<PathBuf> {
    app.path()
        .app_config_dir()
        .ok()
        .map(|dir| dir.join("config.json"))
}

pub fn home_dir() -> Option<PathBuf> {
    std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .ok()
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
}

/// Expands a leading `~` to the home directory.
pub fn expand_home(path: &str) -> String {
    let path = path.trim();
    if path == "~" {
        return home_dir()
            .map(|h| h.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.to_string());
    }
    if let Some(rest) = path.strip_prefix("~/").or_else(|| path.strip_prefix("~\\"))
        && let Some(home) = home_dir()
    {
        return home.join(rest).to_string_lossy().into_owned();
    }
    path.to_string()
}

pub fn load(app: &AppHandle) -> Config {
    let Some(path) = config_path(app) else {
        return Config::default();
    };
    let Ok(text) = std::fs::read_to_string(&path) else {
        return Config::default();
    };
    match serde_json::from_str::<Config>(&text) {
        Ok(mut config) => {
            for pair in &mut config.pairs {
                pair.remote = normalize_remote_path(&pair.remote);
            }
            config.transfers = config.transfers.clamp(1, 32);
            config.reconnect_interval_seconds = config.reconnect_interval_seconds.clamp(10, 600);
            config
        }
        Err(_) => {
            // Keep the broken file so the user can recover it instead of silently wiping settings.
            let backup = path.with_extension("json.corrupt");
            let _ = std::fs::rename(&path, &backup);
            Config::default()
        }
    }
}

pub fn save(app: &AppHandle, config: &Config) -> Result<(), String> {
    let path = config_path(app).ok_or("Ayar klasörü bulunamadı")?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        restrict_dir(dir);
    }
    let text = serde_json::to_string_pretty(config).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.tmp");
    write_private(&tmp, text.as_bytes())?;
    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
    restrict_file(&path);
    Ok(())
}

pub fn write_private(path: &Path, bytes: &[u8]) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .truncate(true)
            .write(true)
            .mode(0o600)
            .open(path)
            .map_err(|e| e.to_string())?;
        file.write_all(bytes).map_err(|e| e.to_string())?;
    }
    #[cfg(not(unix))]
    std::fs::write(path, bytes).map_err(|e| e.to_string())?;
    Ok(())
}

pub fn restrict_file(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    #[cfg(not(unix))]
    let _ = path;
}

pub fn restrict_dir(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o700));
    }
    #[cfg(not(unix))]
    let _ = path;
}

fn ssh_dir() -> Option<PathBuf> {
    Some(home_dir()?.join(".ssh"))
}

pub fn known_hosts_path() -> Option<PathBuf> {
    Some(ssh_dir()?.join("known_hosts"))
}

/// True if known_hosts already contains an entry for this host (and port, when not 22).
pub fn known_hosts_has(host: &str, port: u16) -> bool {
    let Some(path) = known_hosts_path() else {
        return false;
    };
    let Ok(text) = std::fs::read_to_string(path) else {
        return false;
    };
    let plain = host.to_string();
    let bracketed = format!("[{host}]:{port}");
    text.lines().any(|line| {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            return false;
        }
        let Some(names) = line.split_whitespace().next() else {
            return false;
        };
        names.split(',').any(|name| {
            if port == 22 {
                name == plain || name == bracketed
            } else {
                name == bracketed
            }
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expand_home_replaces_tilde() {
        let home = home_dir().unwrap();
        assert_eq!(
            expand_home("~/.ssh/id_ed25519"),
            home.join(".ssh/id_ed25519").to_string_lossy()
        );
        assert_eq!(expand_home("/abs/path"), "/abs/path");
    }

    #[test]
    fn normalize_remote_converts_backslashes_and_slashes() {
        assert_eq!(
            normalize_remote_path(r"storagebox:Yapıcı Metal\İş Bilgisayarım\Powermill\"),
            "storagebox:Yapıcı Metal/İş Bilgisayarım/Powermill"
        );
        assert_eq!(
            normalize_remote_path("storagebox:///Belgeler//Alt/"),
            "storagebox:Belgeler/Alt"
        );
        assert_eq!(normalize_remote_path("storagebox:\\"), "storagebox:");
    }
}
