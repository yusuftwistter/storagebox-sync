use std::path::{Path, PathBuf};

use rand::RngCore;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RemoteConfig {
    pub name: String,
    pub host: String,
    pub port: u16,
    pub user: String,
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
    pub max_delete: u32,
    pub watch_changes: bool,
    pub rclone_path: String,
    pub remote: RemoteConfig,
    pub language: String,
    pub transfers: u32,
    pub extra_excludes: Vec<String>,
    /// Automatically probe and reconnect when the remote server goes offline.
    pub auto_reconnect: bool,
    /// Seconds between automatic offline reconnect checks (10..=600).
    pub reconnect_interval_seconds: u64,
    pub bind_address: String,
    pub port: u16,
    /// Windows Firewall inbound rule scope: "none" | "local" | "vpn" | "local_vpn" | "any".
    pub firewall_scope: String,
    pub password_hash: String,
    /// Per-installation secret for signing session cookies across restarts.
    pub session_secret: String,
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
            bind_address: "127.0.0.1".into(),
            port: 8765,
            firewall_scope: "local_vpn".into(),
            password_hash: String::new(),
            session_secret: random_token(),
        }
    }
}

/// Safe view of Config returned over HTTP (never includes secrets).
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PublicConfig {
    pub pairs: Vec<SyncPair>,
    pub interval_minutes: u64,
    pub max_delete: u32,
    pub watch_changes: bool,
    pub rclone_path: String,
    pub remote: RemoteConfig,
    pub language: String,
    pub transfers: u32,
    pub extra_excludes: Vec<String>,
    pub auto_reconnect: bool,
    pub reconnect_interval_seconds: u64,
    pub bind_address: String,
    pub port: u16,
    pub firewall_scope: String,
    pub has_password: bool,
}

impl Config {
    pub fn to_public(&self) -> PublicConfig {
        PublicConfig {
            pairs: self.pairs.clone(),
            interval_minutes: self.interval_minutes,
            max_delete: self.max_delete,
            watch_changes: self.watch_changes,
            rclone_path: self.rclone_path.clone(),
            remote: self.remote.clone(),
            language: self.language.clone(),
            transfers: self.transfers,
            extra_excludes: self.extra_excludes.clone(),
            auto_reconnect: self.auto_reconnect,
            reconnect_interval_seconds: self.reconnect_interval_seconds,
            bind_address: self.bind_address.clone(),
            port: self.port,
            firewall_scope: self.firewall_scope.clone(),
            has_password: !self.password_hash.is_empty(),
        }
    }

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

pub fn normalize_firewall_scope(scope: &str) -> String {
    match scope.trim().to_ascii_lowercase().as_str() {
        "none" | "manual" => "none".into(),
        "local" | "lan" | "localsubnet" => "local".into(),
        "vpn" | "netbird" | "tailscale" => "vpn".into(),
        "local_vpn" | "lan_vpn" | "both" => "local_vpn".into(),
        "any" | "all" => "any".into(),
        _ => "local_vpn".into(),
    }
}

pub fn firewall_scope_to_remoteip(scope: &str) -> Option<&'static str> {
    match normalize_firewall_scope(scope).as_str() {
        "local" => Some("LocalSubnet"),
        "vpn" => Some("100.64.0.0/10"),
        "local_vpn" => Some("LocalSubnet,100.64.0.0/10"),
        "any" => Some("Any"),
        _ => None,
    }
}

pub fn default_config_dir() -> PathBuf {
    if let Ok(env_dir) = std::env::var("STORAGEBOX_SYNC_CONFIG_DIR")
        && !env_dir.trim().is_empty()
    {
        return PathBuf::from(env_dir.trim());
    }
    #[cfg(windows)]
    {
        if let Ok(pd) = std::env::var("ProgramData")
            && !pd.trim().is_empty()
        {
            return PathBuf::from(pd).join("StorageBoxSyncServer");
        }
        PathBuf::from(r"C:\ProgramData\StorageBoxSyncServer")
    }
    #[cfg(not(windows))]
    {
        if std::env::var("USER").as_deref() == Ok("root") {
            return PathBuf::from("/etc/storagebox-sync-server");
        }
        if let Ok(xdg) = std::env::var("XDG_CONFIG_HOME")
            && !xdg.trim().is_empty()
        {
            return PathBuf::from(xdg).join("storagebox-sync-server");
        }
        home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join(".config")
            .join("storagebox-sync-server")
    }
}

pub fn home_dir() -> Option<PathBuf> {
    std::env::var("HOME")
        .or_else(|_| std::env::var("USERPROFILE"))
        .ok()
        .filter(|h| !h.is_empty())
        .map(PathBuf::from)
}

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
        candidates.push(PathBuf::from(r"C:\Program Files\rclone\rclone.exe"));
        candidates.push(PathBuf::from(r"C:\Program Files (x86)\rclone\rclone.exe"));
        candidates.push(PathBuf::from(r"C:\ProgramData\chocolatey\bin\rclone.exe"));
        candidates.push(PathBuf::from(r"C:\rclone\rclone.exe"));

        let mut local_roots: Vec<PathBuf> = Vec::new();
        if let Ok(lad) = std::env::var("LOCALAPPDATA") {
            local_roots.push(PathBuf::from(lad));
        }
        if let Some(home) = home_dir() {
            candidates.push(home.join("scoop").join("shims").join(exe_name));
            local_roots.push(home.join("AppData").join("Local"));
        }
        if let Ok(users) = std::fs::read_dir(r"C:\Users") {
            for u in users.flatten() {
                let p = u.path();
                if p.is_dir() {
                    candidates.push(p.join("scoop").join("shims").join(exe_name));
                    local_roots.push(p.join("AppData").join("Local"));
                }
            }
        }
        for lad in local_roots {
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

pub fn load(config_dir: &Path) -> Config {
    let path = config_dir.join("config.json");
    let Ok(text) = std::fs::read_to_string(&path) else {
        return Config::default();
    };
    match serde_json::from_str::<Config>(&text) {
        Ok(mut cfg) => {
            for pair in &mut cfg.pairs {
                pair.remote = normalize_remote_path(&pair.remote);
            }
            cfg.transfers = cfg.transfers.clamp(1, 32);
            cfg.reconnect_interval_seconds = cfg.reconnect_interval_seconds.clamp(10, 600);
            if cfg.bind_address.trim().is_empty() {
                cfg.bind_address = "127.0.0.1".into();
            }
            if cfg.port == 0 {
                cfg.port = 8765;
            }
            cfg.firewall_scope = normalize_firewall_scope(&cfg.firewall_scope);
            if cfg.session_secret.trim().is_empty() {
                cfg.session_secret = random_token();
            }
            cfg
        }
        Err(_) => {
            let backup = path.with_extension("json.corrupt");
            let _ = std::fs::rename(&path, &backup);
            Config::default()
        }
    }
}

pub fn save(config_dir: &Path, config: &Config) -> Result<(), String> {
    std::fs::create_dir_all(config_dir).map_err(|e| e.to_string())?;
    restrict_dir(config_dir);
    let path = config_dir.join("config.json");
    let text = serde_json::to_string_pretty(config).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.tmp");
    write_private(&tmp, text.as_bytes())?;
    std::fs::rename(&tmp, &path).map_err(|e| e.to_string())?;
    restrict_file(&path);
    Ok(())
}

pub fn rclone_conf_path(config_dir: &Path) -> PathBuf {
    config_dir.join("rclone.conf")
}

pub fn known_hosts_path(config_dir: &Path) -> PathBuf {
    config_dir.join("known_hosts")
}

pub fn rclone_cache_dir(config_dir: &Path) -> PathBuf {
    config_dir.join("rclone-cache")
}

pub fn log_file_path(config_dir: &Path) -> PathBuf {
    config_dir.join("storagebox-sync-server.log")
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

pub fn known_hosts_has(path: &Path, host: &str, port: u16) -> bool {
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

fn hex_encode(bytes: &[u8]) -> String {
    let mut s = String::with_capacity(bytes.len() * 2);
    for b in bytes {
        use std::fmt::Write;
        let _ = write!(&mut s, "{b:02x}");
    }
    s
}

pub fn hash_password(password: &str) -> String {
    let mut salt = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut salt);
    let salt_hex = hex_encode(&salt);
    let digest = stretch_hash(&salt_hex, password);
    format!("sha256${salt_hex}${digest}")
}

fn stretch_hash(salt_hex: &str, password: &str) -> String {
    let mut cur = Sha256::digest(format!("{salt_hex}:{password}").as_bytes());
    for _ in 0..10_000 {
        let mut h = Sha256::new();
        h.update(cur);
        h.update(salt_hex.as_bytes());
        cur = h.finalize();
    }
    hex_encode(&cur)
}

pub fn constant_time_eq(a: &str, b: &str) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (x, y) in a.bytes().zip(b.bytes()) {
        diff |= x ^ y;
    }
    diff == 0
}

pub fn verify_password(stored: &str, candidate: &str) -> bool {
    let mut parts = stored.split('$');
    let Some("sha256") = parts.next() else {
        return false;
    };
    let Some(salt_hex) = parts.next() else {
        return false;
    };
    let Some(expected) = parts.next() else {
        return false;
    };
    let actual = stretch_hash(salt_hex, candidate);
    constant_time_eq(&actual, expected)
}

/// Signs a stateless session cookie (`<nonce>.<sig>`) bound to `session_secret` + `password_hash`.
/// Survives hot-rebinds and service restarts, and invalidates automatically when password changes.
pub fn sign_session(session_secret: &str, password_hash: &str) -> String {
    let mut nonce = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut nonce);
    let nonce_hex = hex_encode(&nonce);
    let sig = session_sig(session_secret, password_hash, &nonce_hex);
    format!("{nonce_hex}.{sig}")
}

pub fn verify_session(session_secret: &str, password_hash: &str, cookie_val: &str) -> bool {
    let Some((nonce_hex, sig)) = cookie_val.split_once('.') else {
        return false;
    };
    if nonce_hex.len() != 32 || sig.len() != 64 {
        return false;
    }
    let expected = session_sig(session_secret, password_hash, nonce_hex);
    constant_time_eq(&expected, sig)
}

fn session_sig(session_secret: &str, password_hash: &str, nonce_hex: &str) -> String {
    let mut h = Sha256::new();
    h.update(b"sbs-session-v1:");
    h.update(session_secret.as_bytes());
    h.update(b":");
    h.update(password_hash.as_bytes());
    h.update(b":");
    h.update(nonce_hex.as_bytes());
    hex_encode(&h.finalize())
}

pub fn random_token() -> String {
    let mut buf = [0u8; 32];
    rand::thread_rng().fill_bytes(&mut buf);
    hex_encode(&buf)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn password_hash_and_verify() {
        let h = hash_password("secret-1234");
        assert!(verify_password(&h, "secret-1234"));
        assert!(!verify_password(&h, "wrong"));
    }

    #[test]
    fn session_cookie_sign_and_invalidate_on_password_change() {
        let secret = random_token();
        let h1 = hash_password("pass1");
        let h2 = hash_password("pass2");
        let token = sign_session(&secret, &h1);
        assert!(verify_session(&secret, &h1, &token));
        assert!(!verify_session(&secret, &h2, &token));
        assert!(!verify_session(&secret, &h1, "tampered.token"));
    }

    #[test]
    fn normalize_remote_windows_backslashes() {
        assert_eq!(
            normalize_remote_path(r"storagebox:Yapıcı Metal\İş Bilgisayarım\Powermill\"),
            "storagebox:Yapıcı Metal/İş Bilgisayarım/Powermill"
        );
    }

    #[test]
    fn firewall_scope_mapping() {
        assert_eq!(firewall_scope_to_remoteip("local"), Some("LocalSubnet"));
        assert_eq!(firewall_scope_to_remoteip("vpn"), Some("100.64.0.0/10"));
        assert_eq!(
            firewall_scope_to_remoteip("local_vpn"),
            Some("LocalSubnet,100.64.0.0/10")
        );
        assert_eq!(firewall_scope_to_remoteip("any"), Some("Any"));
        assert_eq!(firewall_scope_to_remoteip("none"), None);
    }
}
