use std::path::PathBuf;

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
            key_file: default_key_file(),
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
    pub rclone_path: String,
    pub remote: RemoteConfig,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            pairs: Vec::new(),
            interval_minutes: 15,
            max_delete: 25,
            rclone_path: String::new(),
            remote: RemoteConfig::default(),
        }
    }
}

impl Config {
    pub fn rclone_binary(&self) -> String {
        if self.rclone_path.trim().is_empty() {
            "rclone".into()
        } else {
            self.rclone_path.trim().into()
        }
    }
}

fn config_path(app: &AppHandle) -> Option<PathBuf> {
    app.path()
        .app_config_dir()
        .ok()
        .map(|dir| dir.join("config.json"))
}

pub fn load(app: &AppHandle) -> Config {
    config_path(app)
        .and_then(|path| std::fs::read_to_string(path).ok())
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

pub fn save(app: &AppHandle, config: &Config) -> Result<(), String> {
    let path = config_path(app).ok_or("Ayar klasörü bulunamadı")?;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    }
    let text = serde_json::to_string_pretty(config).map_err(|e| e.to_string())?;
    std::fs::write(path, text).map_err(|e| e.to_string())
}

fn ssh_dir() -> Option<PathBuf> {
    let home = std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .ok()
        .filter(|h| !h.is_empty())?;
    Some(PathBuf::from(home).join(".ssh"))
}

pub fn default_key_file() -> String {
    let Some(dir) = ssh_dir() else {
        return String::new();
    };
    ["id_ed25519_storagebox", "id_ed25519", "id_rsa"]
        .iter()
        .map(|name| dir.join(name))
        .find(|key| key.exists())
        .map(|key| key.to_string_lossy().into_owned())
        .unwrap_or_default()
}

pub fn known_hosts_file() -> Option<String> {
    let path = ssh_dir()?.join("known_hosts");
    path.exists().then(|| path.to_string_lossy().into_owned())
}
