use crate::collections::CollectionEntry;
use crate::media_protocol::{
    media_url_to_path, path_to_media_url_with_hint, MediaAllowlist,
};
use crate::scan::{scan_roots, RawTrack};
use crate::watch::SourceWatcher;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LibraryResponse {
    pub tracks: Vec<RawTrack>,
    pub collections: Vec<CollectionEntry>,
    pub errors: Vec<String>,
    pub roots: Vec<String>,
    #[serde(rename = "hasDownloads")]
    pub has_downloads: bool,
}

#[derive(Serialize, Deserialize)]
struct SavedCache {
    roots: Vec<String>,
    tracks: Vec<Vec<RawTrack>>,
    #[serde(default)]
    collections: Vec<Vec<CollectionEntry>>,
}

struct SourceSlot {
    tracks: Vec<RawTrack>,
    collections: Vec<CollectionEntry>,
    errors: Vec<String>,
    dirty: bool,
    failures: u32,
    _watcher: Option<SourceWatcher>,
}

pub struct LibraryManager {
    sources: Mutex<HashMap<String, SourceSlot>>,
    index: Mutex<HashMap<String, RawTrack>>,
    allowlist: MediaAllowlist,
    notify_sync: Arc<dyn Fn() + Send + Sync>,
}

impl LibraryManager {
    pub fn new(allowlist: MediaAllowlist, notify_sync: Arc<dyn Fn() + Send + Sync>) -> Self {
        Self {
            sources: Mutex::new(HashMap::new()),
            index: Mutex::new(HashMap::new()),
            allowlist,
            notify_sync,
        }
    }

    pub fn get_track(&self, audio_url: &str) -> Option<RawTrack> {
        self.index.lock().ok()?.get(audio_url).cloned()
    }

    pub fn invalidate(&self, root: &str) {
        let mut notify = false;
        if let Ok(mut map) = self.sources.lock() {
            if let Some(slot) = map.get_mut(root) {
                slot.dirty = true;
                notify = true;
            }
        }
        if notify {
            (self.notify_sync)();
        }
    }

    fn sync_slots(self: &Arc<Self>, roots: &[String]) {
        let mut allowed_paths: Vec<PathBuf> = Vec::new();
        for r in roots {
            let p = PathBuf::from(r);
            allowed_paths.push(p.clone());
            if let Ok(canon) = std::fs::canonicalize(&p) {
                allowed_paths.push(canon);
            }
        }
        self.allowlist.set_roots(&allowed_paths);

        let Ok(mut map) = self.sources.lock() else {
            return;
        };
        let keep: HashSet<&String> = roots.iter().collect();
        map.retain(|k, _| keep.contains(k));

        for root in roots {
            if map.contains_key(root) {
                continue;
            }
            let mgr = Arc::clone(self);
            let root_key = root.clone();
            let watcher = SourceWatcher::start(PathBuf::from(root), move || {
                mgr.invalidate(&root_key);
            });
            map.insert(
                root.clone(),
                SourceSlot {
                    tracks: Vec::new(),
                    collections: Vec::new(),
                    errors: Vec::new(),
                    dirty: true,
                    failures: 0,
                    _watcher: watcher,
                },
            );
        }
    }

    fn build_snapshot(
        &self,
        source_roots: &[String],
        visible_roots: &[String],
        downloads_dir: &Path,
    ) -> LibraryResponse {
        let has_downloads = downloads_dir.exists();
        let downloads_norm = crate::media_protocol::normalize_path(downloads_dir);

        let mut merged_tracks: Vec<RawTrack> = Vec::new();
        let mut seen_audio = HashSet::new();
        let mut merged_cols: Vec<CollectionEntry> = Vec::new();
        let mut seen_cols = HashSet::new();
        let mut errors = Vec::new();

        if let Ok(map) = self.sources.lock() {
            for root in source_roots {
                let Some(slot) = map.get(root) else {
                    continue;
                };
                errors.extend(slot.errors.iter().cloned());
                for t in &slot.tracks {
                    if seen_audio.insert(t.audio.clone()) {
                        merged_tracks.push(t.clone());
                    }
                }
                for c in &slot.collections {
                    if seen_cols.insert(c.id.clone()) {
                        merged_cols.push(c.clone());
                    }
                }
            }
        }

        if has_downloads {
            for track in &mut merged_tracks {
                if let Some(p) = media_url_to_path(&track.audio) {
                    if crate::media_protocol::normalize_path(&p).starts_with(&downloads_norm) {
                        track.source = "osu!wave".to_string();
                    }
                }
            }
        }

        if let Ok(mut idx) = self.index.lock() {
            idx.clear();
            for t in &merged_tracks {
                idx.insert(t.audio.clone(), t.clone());
            }
        }

        let visible_tracks: Vec<RawTrack> = merged_tracks
            .into_iter()
            .map(|mut t| {
                if let Some(assets) = t.assets.take() {
                    let vis = assets
                        .iter()
                        .find(|(name, _)| name.ends_with(".osb"))
                        .map(|(_, hash)| serde_json::Value::String(hash.clone()))
                        .unwrap_or_else(|| serde_json::Value::from(assets.len()));
                    t.visuals = Some(vis);
                }
                t
            })
            .collect();

        LibraryResponse {
            tracks: visible_tracks,
            collections: merged_cols,
            errors,
            roots: visible_roots.to_vec(),
            has_downloads,
        }
    }

    pub fn restore(
        self: &Arc<Self>,
        source_roots: &[String],
        visible_roots: &[String],
        cache_file: &Path,
        downloads_dir: &Path,
    ) -> Option<LibraryResponse> {
        let text = std::fs::read_to_string(cache_file).ok()?;
        let saved: SavedCache = serde_json::from_str(&text).ok()?;
        if saved.roots != source_roots || saved.tracks.len() != source_roots.len() {
            return None;
        }
        let rebind_url = |u: &str| -> String {
            let ext_hint = Path::new(u).extension().and_then(|e| e.to_str());
            if let Some(p) = media_url_to_path(u) {
                path_to_media_url_with_hint(&p, ext_hint)
            } else {
                u.to_string()
            }
        };
        self.sync_slots(source_roots);
        if let Ok(mut map) = self.sources.lock() {
            for (i, root) in source_roots.iter().enumerate() {
                if let Some(slot) = map.get_mut(root) {
                    slot.tracks = saved.tracks[i]
                        .iter()
                        .cloned()
                        .map(|mut t| {
                            if t.source == "ozu!wave" {
                                t.source = "osu!wave".to_string();
                            }
                            t.audio = rebind_url(&t.audio);
                            if let Some(ref c) = t.cover {
                                t.cover = Some(rebind_url(c));
                            }
                            if let Some(ref m) = t.map {
                                t.map = Some(rebind_url(m));
                            }
                            t
                        })
                        .collect();
                    slot.collections = saved
                        .collections
                        .get(i)
                        .cloned()
                        .unwrap_or_default()
                        .into_iter()
                        .map(|mut c| {
                            c.songs = c.songs.into_iter().map(|s| rebind_url(&s)).collect();
                            c
                        })
                        .collect();
                    slot.errors.clear();
                }
            }
        }
        let snap = self.build_snapshot(source_roots, visible_roots, downloads_dir);
        if snap.tracks.is_empty() && snap.collections.is_empty() {
            None
        } else {
            Some(snap)
        }
    }

    pub fn save(&self, source_roots: &[String], cache_file: &Path) -> Result<(), String> {
        let (tracks, collections) = {
            let map = self.sources.lock().map_err(|e| e.to_string())?;
            let mut tr = Vec::with_capacity(source_roots.len());
            let mut co = Vec::with_capacity(source_roots.len());
            for r in source_roots {
                if let Some(slot) = map.get(r) {
                    tr.push(slot.tracks.clone());
                    co.push(slot.collections.clone());
                } else {
                    tr.push(Vec::new());
                    co.push(Vec::new());
                }
            }
            (tr, co)
        };
        let payload = SavedCache {
            roots: source_roots.to_vec(),
            tracks,
            collections,
        };
        let body = serde_json::to_string(&payload).map_err(|e| e.to_string())?;
        let tmp = cache_file.with_extension("json.tmp");
        std::fs::write(&tmp, body).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, cache_file).map_err(|e| e.to_string())?;
        Ok(())
    }

    pub fn refresh(
        self: &Arc<Self>,
        source_roots: &[String],
        visible_roots: &[String],
        automatic: bool,
        updated_root: Option<&str>,
        downloads_dir: &Path,
    ) -> Option<LibraryResponse> {
        self.sync_slots(source_roots);

        let changed: Vec<String> = {
            let Ok(mut map) = self.sources.lock() else {
                return None;
            };
            if let Some(u) = updated_root {
                if let Some(slot) = map.get_mut(u) {
                    slot.dirty = true;
                }
            }
            let list: Vec<String> = source_roots
                .iter()
                .filter(|r| !automatic || map.get(*r).map(|s| s.dirty).unwrap_or(false))
                .cloned()
                .collect();
            if automatic && list.is_empty() {
                return None;
            }
            for r in &list {
                if let Some(slot) = map.get_mut(r) {
                    slot.dirty = false;
                }
            }
            list
        };

        let results: Vec<(String, crate::scan::ScanOutput)> = changed
            .into_iter()
            .map(|r| {
                let out = scan_roots(&[PathBuf::from(&r)]);
                (r, out)
            })
            .collect();

        if let Ok(mut map) = self.sources.lock() {
            for (root, out) in results {
                let Some(slot) = map.get_mut(&root) else {
                    continue;
                };
                let mut combined_errors = out.errors.clone();
                combined_errors.extend(out.warnings.clone());
                slot.errors = combined_errors;

                if !slot.errors.is_empty() {
                    slot.failures += 1;
                    if slot.failures <= 3 {
                        let delay_secs = 4 * (slot.failures as u64);
                        let mgr = Arc::clone(self);
                        let root_copy = root.clone();
                        std::thread::spawn(move || {
                            std::thread::sleep(std::time::Duration::from_secs(delay_secs));
                            mgr.invalidate(&root_copy);
                        });
                    }
                    if !out.errors.is_empty() {
                        // Retain previous snapshot when database/folder fails to open
                        continue;
                    }
                } else {
                    slot.failures = 0;
                }

                let mut url_by_raw_path: HashMap<String, String> = HashMap::new();
                let mut converted_tracks = Vec::with_capacity(out.tracks.len());
                for mut t in out.tracks {
                    let raw_audio = t.audio.clone();
                    let audio_url =
                        path_to_media_url_with_hint(Path::new(&raw_audio), t.audio_ext_hint.as_deref());
                    url_by_raw_path.insert(raw_audio, audio_url.clone());
                    t.audio = audio_url;
                    if let Some(c) = t.cover.take() {
                        t.cover = Some(path_to_media_url_with_hint(
                            Path::new(&c),
                            t.cover_ext_hint.as_deref(),
                        ));
                    }
                    if let Some(m) = t.map.take() {
                        t.map = Some(path_to_media_url_with_hint(Path::new(&m), Some("osu")));
                    }
                    converted_tracks.push(t);
                }
                slot.tracks = converted_tracks;

                if out.warnings.is_empty() {
                    slot.collections = out
                        .collections
                        .into_iter()
                        .map(|mut c| {
                            c.songs = c
                                .songs
                                .into_iter()
                                .filter_map(|p| url_by_raw_path.get(&p).cloned())
                                .collect();
                            c
                        })
                        .collect();
                }
            }
        }

        Some(self.build_snapshot(source_roots, visible_roots, downloads_dir))
    }
}
