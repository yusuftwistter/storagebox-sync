use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant};

use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use tauri::{AppHandle, Manager};
use tokio::sync::mpsc;

use crate::config::SyncPair;
use crate::sync::{self, Engine, PairState};

const DEBOUNCE: Duration = Duration::from_secs(5);

fn should_ignore_path(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    name == "RCLONE_TEST"
        || name == ".directory"
        || name.eq_ignore_ascii_case("Thumbs.db")
        || name.starts_with("~$")
        || name.starts_with(".sync_")
        || name.ends_with(".partial")
        || name.ends_with(".lck")
}

fn match_pair<'a>(pairs: &'a [SyncPair], path: &Path) -> Option<&'a SyncPair> {
    if should_ignore_path(path) {
        return None;
    }
    pairs
        .iter()
        .filter(|p| p.enabled && p.initialized)
        .find(|p| path.starts_with(Path::new(&p.local)))
}

fn is_relevant_event(kind: &EventKind) -> bool {
    matches!(
        kind,
        EventKind::Create(_) | EventKind::Modify(_) | EventKind::Remove(_)
    )
}

fn pair_blocked(engine: &Engine, id: &str) -> bool {
    matches!(
        engine.snapshot().pairs.get(id).map(|s| s.state),
        Some(PairState::Blocked | PairState::NeedsInit | PairState::Syncing | PairState::Offline)
    )
}

fn format_watch_error(path: &Path, err: &notify::Error, en: bool) -> String {
    let raw = err.to_string();
    let lower = raw.to_ascii_lowercase();
    let is_inotify_limit = lower.contains("no space left on device")
        || lower.contains("os error 28")
        || lower.contains("max_user_watches")
        || lower.contains("inotify");
    if is_inotify_limit {
        if en {
            format!(
                "Could not watch folder ({}) — Linux inotify watch limit reached. Run: echo \"fs.inotify.max_user_watches=524288\" | sudo tee /etc/sysctl.d/99-inotify.conf && sudo sysctl --system",
                path.display()
            )
        } else {
            format!(
                "Klasör izlenemedi ({}) — Linux inotify izleme limiti doldu. Çözüm için terminalde çalıştır: echo \"fs.inotify.max_user_watches=524288\" | sudo tee /etc/sysctl.d/99-inotify.conf && sudo sysctl --system",
                path.display()
            )
        }
    } else if en {
        format!("Could not watch folder ({}): {raw}", path.display())
    } else {
        format!("Klasör izlenemedi ({}): {raw}", path.display())
    }
}

pub fn start_watcher(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let (tx, mut rx) = mpsc::unbounded_channel::<Vec<PathBuf>>();

        let mut watcher: RecommendedWatcher =
            match notify::recommended_watcher(move |res: Result<Event, notify::Error>| {
                if let Ok(event) = res
                    && is_relevant_event(&event.kind)
                    && !event.paths.is_empty()
                {
                    let _ = tx.send(event.paths);
                }
            }) {
                Ok(w) => w,
                Err(err) => {
                    let en = app.state::<Arc<Engine>>().config().is_en();
                    sync::log(
                        &app,
                        None,
                        if en {
                            format!("Could not start file watcher: {err}")
                        } else {
                            format!("Dosya izleyici başlatılamadı: {err}")
                        },
                    );
                    return;
                }
            };

        let mut watched: HashMap<String, PathBuf> = HashMap::new();
        let mut pending: HashMap<String, Instant> = HashMap::new();
        let mut watch_failed: HashSet<String> = HashSet::new();
        let mut watch_logged: HashSet<String> = HashSet::new();
        let mut ticks: u32 = 0;
        let mut tick = tokio::time::interval(Duration::from_secs(1));

        loop {
            tokio::select! {
                Some(paths) = rx.recv() => {
                    let engine = app.state::<Arc<Engine>>();
                    let config = engine.config();
                    if !config.watch_changes || engine.paused.load(Ordering::SeqCst) {
                        continue;
                    }
                    // Keep events even while a sync is running. Dropping them loses
                    // edits made in other folders during a long sync.
                    for path in paths {
                        if let Some(pair) = match_pair(&config.pairs, &path)
                            && !pair_blocked(&engine, &pair.id)
                        {
                            pending.insert(pair.id.clone(), Instant::now());
                        }
                    }
                }
                _ = tick.tick() => {
                    ticks = ticks.wrapping_add(1);
                    if ticks.is_multiple_of(30) {
                        watch_failed.clear();
                    }
                    let engine = app.state::<Arc<Engine>>();
                    let config = engine.config();
                    let en = config.is_en();

                    let desired: HashMap<String, PathBuf> = if config.watch_changes {
                        config
                            .pairs
                            .iter()
                            .filter(|p| p.enabled && p.initialized)
                            .map(|p| (p.id.clone(), PathBuf::from(&p.local)))
                            .collect()
                    } else {
                        HashMap::new()
                    };

                    let to_remove: Vec<String> = watched
                        .keys()
                        .filter(|id| desired.get(*id) != watched.get(*id))
                        .cloned()
                        .collect();
                    for id in to_remove {
                        if let Some(path) = watched.remove(&id) {
                            let _ = watcher.unwatch(&path);
                        }
                        pending.remove(&id);
                        watch_failed.remove(&id);
                        watch_logged.remove(&id);
                    }

                    for (id, path) in desired {
                        if !watched.contains_key(&id)
                            && !watch_failed.contains(&id)
                            && path.is_dir()
                        {
                            match watcher.watch(&path, RecursiveMode::Recursive) {
                                Ok(()) => {
                                    watched.insert(id.clone(), path);
                                    watch_failed.remove(&id);
                                    watch_logged.remove(&id);
                                }
                                Err(err) => {
                                    watch_failed.insert(id.clone());
                                    if watch_logged.insert(id.clone()) {
                                        sync::log(
                                            &app,
                                            None,
                                            format_watch_error(&path, &err, en),
                                        );
                                    }
                                }
                            }
                        }
                    }

                    if !config.watch_changes
                        || engine.paused.load(Ordering::SeqCst)
                        || engine.is_running()
                    {
                        continue;
                    }

                    let ready: Vec<String> = pending
                        .iter()
                        .filter(|(_, at)| at.elapsed() >= DEBOUNCE)
                        .map(|(id, _)| id.clone())
                        .collect();

                    for id in ready {
                        pending.remove(&id);
                        if pair_blocked(&engine, &id) {
                            continue;
                        }
                        let local = config
                            .pairs
                            .iter()
                            .find(|p| p.id == id)
                            .map(|p| p.local.clone());
                        sync::run_all(app.clone(), Some(id.clone()), false, false).await;
                        // Drop only the events caused by this sync's own writes.
                        // Keep events that belong to other folders.
                        while let Ok(paths) = rx.try_recv() {
                            for path in paths {
                                let Some(local) = local.as_deref() else { continue };
                                if path.starts_with(Path::new(local)) {
                                    continue;
                                }
                                if let Some(pair) = match_pair(&config.pairs, &path)
                                    && !pair_blocked(&engine, &pair.id)
                                {
                                    pending.insert(pair.id.clone(), Instant::now());
                                }
                            }
                        }
                    }
                }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pair(id: &str, local: &str, enabled: bool, initialized: bool) -> SyncPair {
        SyncPair {
            id: id.into(),
            name: id.into(),
            local: local.into(),
            remote: format!("storagebox:{id}"),
            enabled,
            initialized,
        }
    }

    #[test]
    fn matches_only_enabled_and_initialized_pairs() {
        let pairs = vec![
            pair("a", "/home/u/Belgeler", true, true),
            pair("b", "/home/u/Resimler", false, true),
            pair("c", "/home/u/Yeni", true, false),
        ];
        assert_eq!(
            match_pair(&pairs, Path::new("/home/u/Belgeler/not.txt")).map(|p| p.id.as_str()),
            Some("a")
        );
        assert!(match_pair(&pairs, Path::new("/home/u/Resimler/a.jpg")).is_none());
        assert!(match_pair(&pairs, Path::new("/home/u/Yeni/a.txt")).is_none());
        assert!(match_pair(&pairs, Path::new("/home/u/Diger/a.txt")).is_none());
    }

    #[test]
    fn ignores_check_and_temp_files() {
        let pairs = vec![pair("a", "/home/u/Belgeler", true, true)];
        assert!(match_pair(&pairs, Path::new("/home/u/Belgeler/RCLONE_TEST")).is_none());
        assert!(match_pair(&pairs, Path::new("/home/u/Belgeler/file.partial")).is_none());
        assert!(match_pair(&pairs, Path::new("/home/u/Belgeler/bisync.lck")).is_none());
        assert!(match_pair(&pairs, Path::new("/home/u/Belgeler/.directory")).is_none());
        assert!(match_pair(&pairs, Path::new("/home/u/Belgeler/Thumbs.db")).is_none());
    }
}
