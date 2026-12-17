use crate::collections::stable_collection_file;
use notify::{Config, Event, RecommendedWatcher, RecursiveMode, Watcher};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub struct SourceWatcher {
    closed: Arc<AtomicBool>,
}

impl Drop for SourceWatcher {
    fn drop(&mut self) {
        self.closed.store(true, Ordering::SeqCst);
    }
}

fn relevant_event(is_lazer: bool, root: &Path, ev: &Event) -> bool {
    if ev.paths.is_empty() {
        return true;
    }
    for p in &ev.paths {
        let name = p
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if is_lazer {
            if name == "client.realm" {
                return true;
            }
            if let Ok(rel) = p.strip_prefix(root) {
                let rel_s = rel.to_string_lossy().to_ascii_lowercase();
                if rel_s.starts_with("files\\") || rel_s.starts_with("files/") {
                    return true;
                }
            }
        } else {
            if name == "collection.db" {
                return true;
            }
            const EXTS: &[&str] = &[
                ".osu", ".mp3", ".ogg", ".flac", ".wav", ".m4a", ".aac", ".opus", ".jpg", ".jpeg",
                ".png", ".webp",
            ];
            if EXTS.iter().any(|ext| name.ends_with(ext)) {
                return true;
            }
        }
    }
    false
}

impl SourceWatcher {
    pub fn start(root: PathBuf, on_change: impl Fn() + Send + Sync + 'static) -> Option<Self> {
        let closed = Arc::new(AtomicBool::new(false));
        let closed_bg = Arc::clone(&closed);

        std::thread::spawn(move || {
            let quiet = Duration::from_millis(1600);
            let max_wait = Duration::from_millis(10000);
            let poll = Duration::from_millis(3000);

            let (tx, rx) = mpsc::channel::<Result<Event, notify::Error>>();
            let is_lazer = root.join("client.realm").exists();
            let watch_target = if is_lazer {
                root.clone()
            } else if root.join("Songs").exists() {
                root.join("Songs")
            } else {
                root.clone()
            };
            let col_file = if is_lazer {
                None
            } else {
                Some(stable_collection_file(&root))
            };

            let mut watcher: Option<RecommendedWatcher> =
                RecommendedWatcher::new(tx, Config::default()).ok();
            if let Some(ref mut w) = watcher {
                let _ = w.watch(&watch_target, RecursiveMode::Recursive);
                if let Some(ref cf) = col_file {
                    if let Some(parent) = cf.parent() {
                        if parent != watch_target {
                            let _ = w.watch(parent, RecursiveMode::NonRecursive);
                        }
                    }
                }
            }

            let mut last_col_mtime = col_file
                .as_ref()
                .and_then(|f| std::fs::metadata(f).ok())
                .and_then(|m| m.modified().ok());

            let mut pending_since: Option<Instant> = None;
            let mut last_mark: Option<Instant> = None;

            while !closed_bg.load(Ordering::SeqCst) {
                let timeout = if let (Some(first), Some(last)) = (pending_since, last_mark) {
                    let quiet_rem = quiet.saturating_sub(last.elapsed());
                    let max_rem = max_wait.saturating_sub(first.elapsed());
                    quiet_rem.min(max_rem)
                } else {
                    poll
                };

                match rx.recv_timeout(timeout) {
                    Ok(Ok(ev)) => {
                        if relevant_event(is_lazer, &root, &ev) {
                            let now = Instant::now();
                            pending_since.get_or_insert(now);
                            last_mark = Some(now);
                        }
                    }
                    Ok(Err(_)) => {}
                    Err(RecvTimeoutError::Timeout) => {
                        if let Some(ref cf) = col_file {
                            let cur = std::fs::metadata(cf).ok().and_then(|m| m.modified().ok());
                            if cur != last_col_mtime {
                                last_col_mtime = cur;
                                let now = Instant::now();
                                pending_since.get_or_insert(now);
                                last_mark = Some(now);
                            }
                        }
                    }
                    Err(RecvTimeoutError::Disconnected) => break,
                }

                if let (Some(first), Some(last)) = (pending_since, last_mark) {
                    if last.elapsed() >= quiet || first.elapsed() >= max_wait {
                        pending_since = None;
                        last_mark = None;
                        if !closed_bg.load(Ordering::SeqCst) {
                            on_change();
                        }
                    }
                }
            }
        });

        Some(Self { closed })
    }
}
