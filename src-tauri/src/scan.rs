use crate::collections::{CollectionEntry, CollectionIndexer, RawCollection};
use crate::realm::{RealmReader, RealmRow};
use md5::{Digest as _, Md5};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::UNIX_EPOCH;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RawTrack {
    pub audio: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cover: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub map: Option<String>,
    #[serde(rename = "setId", skip_serializing_if = "Option::is_none")]
    pub set_id: Option<i64>,
    #[serde(rename = "mapId", skip_serializing_if = "Option::is_none")]
    pub map_id: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub artist: Option<String>,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mapper: Option<String>,
    pub source: String,
    pub added: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub assets: Option<Vec<(String, String)>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub visuals: Option<serde_json::Value>,
    #[serde(skip)]
    pub audio_ext_hint: Option<String>,
    #[serde(skip)]
    pub cover_ext_hint: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct ScanOutput {
    pub tracks: Vec<RawTrack>,
    pub collections: Vec<CollectionEntry>,
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
}

pub fn extract_osu_field(text: &str, key: &str) -> Option<String> {
    let prefix_lower = key.to_ascii_lowercase();
    for line in text.lines() {
        let trimmed = line.trim_start_matches('\u{feff}');
        if let Some((k, rest)) = trimmed.split_once(':') {
            if k.eq_ignore_ascii_case(&prefix_lower) {
                let v = rest.trim_matches(|c| c == ' ' || c == '\t' || c == '\r').trim();
                if !v.is_empty() {
                    return Some(v.to_string());
                }
                return Some(String::new());
            }
        }
    }
    None
}

fn parse_background_line(trimmed: &str) -> Option<String> {
    let rest = trimmed
        .strip_prefix("0,")
        .or_else(|| trimmed.strip_prefix("Background,"))
        .or_else(|| {
            trimmed
                .get(..11)
                .filter(|p| p.eq_ignore_ascii_case("background,"))
                .map(|_| &trimmed[11..])
        })?;
    // Second CSV field is startTime (normally 0, occasionally another integer offset)
    let after_type = rest.trim_start();
    let (_, after_offset) = after_type.split_once(',')?;
    let candidate = after_offset.trim_start();
    let name = if let Some(quoted) = candidate.strip_prefix('"') {
        let end = quoted.find('"')?;
        &quoted[..end]
    } else {
        candidate.split(',').next()?.trim()
    };
    if name.is_empty() {
        None
    } else {
        Some(name.to_string())
    }
}

pub fn extract_osu_background(text: &str) -> Option<String> {
    for line in text.lines() {
        if let Some(bg) = parse_background_line(line.trim()) {
            return Some(bg);
        }
    }
    None
}

#[derive(Default)]
struct OsuHeaderMeta {
    audio: Option<String>,
    cover: Option<String>,
    set_id: Option<i64>,
    map_id: Option<i64>,
    artist: Option<String>,
    title: Option<String>,
    mapper: Option<String>,
}

/// Single-pass `.osu` header parser that skips `[HitObjects]` / `[TimingPoints]` / `[Colours]`
/// and stops as soon as all 7 header fields have been resolved.
fn parse_osu_header(text: &str) -> OsuHeaderMeta {
    let mut out = OsuHeaderMeta::default();
    let mut seen_mask: u8 = 0;
    let mut skip_section = false;

    let mut in_events = false;

    for raw_line in text.lines() {
        let trimmed = raw_line.trim_start_matches('\u{feff}').trim();
        if trimmed.is_empty() || trimmed.starts_with("//") {
            continue;
        }
        if trimmed.starts_with('[') && trimmed.ends_with(']') {
            if trimmed.eq_ignore_ascii_case("[HitObjects]") {
                break;
            }
            in_events = trimmed.eq_ignore_ascii_case("[Events]");
            skip_section = trimmed.eq_ignore_ascii_case("[TimingPoints]")
                || trimmed.eq_ignore_ascii_case("[Colours]");
            continue;
        }
        if skip_section {
            continue;
        }

        if in_events && (seen_mask & (1 << 1)) == 0 {
            if let Some(bg) = parse_background_line(trimmed) {
                out.cover = Some(bg);
                seen_mask |= 1 << 1;
                if seen_mask == 0x7f {
                    break;
                }
                continue;
            }
        }

        let Some((k, rest)) = trimmed.split_once(':') else {
            continue;
        };
        let val = || rest.trim_matches(|c| c == ' ' || c == '\t' || c == '\r').trim();
        if (seen_mask & (1 << 0)) == 0 && k.eq_ignore_ascii_case("AudioFilename") {
            out.audio = Some(val().to_string());
            seen_mask |= 1 << 0;
        } else if (seen_mask & (1 << 2)) == 0 && k.eq_ignore_ascii_case("BeatmapSetID") {
            out.set_id = val().parse::<i64>().ok().filter(|&n| n > 0);
            seen_mask |= 1 << 2;
        } else if (seen_mask & (1 << 3)) == 0 && k.eq_ignore_ascii_case("BeatmapID") {
            out.map_id = val().parse::<i64>().ok().filter(|&n| n > 0);
            seen_mask |= 1 << 3;
        } else if (seen_mask & (1 << 4)) == 0 && k.eq_ignore_ascii_case("Artist") {
            let v = val();
            if !v.is_empty() {
                out.artist = Some(v.to_string());
            }
            seen_mask |= 1 << 4;
        } else if (seen_mask & (1 << 5)) == 0 && k.eq_ignore_ascii_case("Title") {
            let v = val();
            if !v.is_empty() {
                out.title = Some(v.to_string());
            }
            seen_mask |= 1 << 5;
        } else if (seen_mask & (1 << 6)) == 0 && k.eq_ignore_ascii_case("Creator") {
            let v = val();
            if !v.is_empty() {
                out.mapper = Some(v.to_string());
            }
            seen_mask |= 1 << 6;
        }

        if seen_mask == 0x7f {
            break;
        }
    }
    out
}

fn extract_audio_filename_fast(text: &str) -> Option<String> {
    for raw_line in text.lines() {
        let trimmed = raw_line.trim_start_matches('\u{feff}').trim();
        if trimmed.eq_ignore_ascii_case("[HitObjects]") {
            break;
        }
        if let Some((k, rest)) = trimmed.split_once(':') {
            if k.eq_ignore_ascii_case("AudioFilename") {
                return Some(
                    rest.trim_matches(|c| c == ' ' || c == '\t' || c == '\r')
                        .trim()
                        .to_string(),
                );
            }
        }
    }
    None
}

fn resolve_regular_file(
    base: &Path,
    regular_files: &HashMap<String, String>,
    relative: Option<&str>,
) -> Option<(String, PathBuf)> {
    let name = relative?.trim_matches('"');
    if name.is_empty() || name.contains([':', '\\', '/']) {
        return None;
    }
    let key = name.to_lowercase();
    let actual = regular_files.get(&key)?;
    Some((key, base.join(actual)))
}

fn dir_entry_added_ms(entry: &std::fs::DirEntry, fallback_path: &Path) -> f64 {
    if let Ok(meta) = entry.metadata() {
        if let Some(ms) = meta
            .created()
            .or_else(|_| meta.modified())
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs_f64() * 1000.0)
        {
            return ms;
        }
    }
    file_added_ms(fallback_path)
}

fn file_added_ms(path: &Path) -> f64 {
    let Ok(meta) = std::fs::metadata(path) else {
        return 0.0;
    };
    let time = meta.created().or_else(|_| meta.modified()).ok();
    time.and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs_f64() * 1000.0)
        .unwrap_or(0.0)
}

fn is_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn is_story_or_media_asset(name_lower: &str) -> bool {
    const EXTS: &[&str] = &[
        ".jpg", ".jpeg", ".png", ".webp", ".gif", ".osb", ".mp4", ".m4v", ".avi", ".mkv", ".webm",
        ".mov", ".mpg", ".wmv",
    ];
    EXTS.iter().any(|ext| name_lower.ends_with(ext))
}

fn lazer_hashed_path(root: &Path, hash: &str) -> Option<PathBuf> {
    if !is_sha256_hex(hash) {
        return None;
    }
    let h = hash.to_ascii_lowercase();
    Some(root.join("files").join(&h[0..1]).join(&h[0..2]).join(&h))
}

#[derive(Default)]
struct FolderScanResult {
    tracks: Vec<RawTrack>,
    hash_matches: Vec<(String, String)>,
}

fn scan_stable_folder(
    base: &Path,
    added: f64,
    wanted_hashes: Option<&HashSet<String>>,
) -> FolderScanResult {
    let mut result = FolderScanResult::default();
    let Ok(sub_entries) = std::fs::read_dir(base) else {
        return result;
    };

    let mut regular_files: HashMap<String, String> = HashMap::new();
    let mut osu_names: Vec<String> = Vec::new();

    for sub in sub_entries.flatten() {
        let Ok(ft) = sub.file_type() else {
            continue;
        };
        if !ft.is_file() {
            continue;
        }
        let Ok(name) = sub.file_name().into_string() else {
            continue;
        };
        if Path::new(&name)
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("osu"))
            .unwrap_or(false)
        {
            osu_names.push(name.clone());
        }
        regular_files.entry(name.to_lowercase()).or_insert(name);
    }

    if osu_names.is_empty() {
        return result;
    }
    osu_names.sort();

    let mut seen_folder_audio: HashSet<String> = HashSet::new();

    for name in osu_names {
        let map_path = base.join(&name);

        // Fast-path when collection.db is inactive: peek 4 KB for redundant difficulties.
        if wanted_hashes.is_none() && !seen_folder_audio.is_empty() {
            if let Ok(mut f) = std::fs::File::open(&map_path) {
                let mut peek = [0u8; 4096];
                if let Ok(n) = f.read(&mut peek) {
                    if n < peek.len() {
                        let text = String::from_utf8_lossy(&peek[..n]);
                        let audio_rel = extract_audio_filename_fast(&text);
                        let Some((audio_key, audio_path)) =
                            resolve_regular_file(base, &regular_files, audio_rel.as_deref())
                        else {
                            continue;
                        };
                        if !seen_folder_audio.insert(audio_key) {
                            continue;
                        }
                        let meta = parse_osu_header(&text);
                        let cover =
                            resolve_regular_file(base, &regular_files, meta.cover.as_deref())
                                .map(|(_, p)| p.to_string_lossy().to_string());
                        result.tracks.push(RawTrack {
                            audio: audio_path.to_string_lossy().to_string(),
                            cover,
                            map: Some(map_path.to_string_lossy().to_string()),
                            set_id: meta.set_id,
                            map_id: meta.map_id,
                            artist: meta.artist,
                            title: meta.title.unwrap_or(name),
                            mapper: meta.mapper,
                            source: "stable".to_string(),
                            added,
                            assets: None,
                            visuals: None,
                            audio_ext_hint: None,
                            cover_ext_hint: None,
                        });
                        continue;
                    } else if let Some(last_nl) = peek[..n].iter().rposition(|&b| b == b'\n') {
                        let head_text = String::from_utf8_lossy(&peek[..last_nl]);
                        if let Some(audio_rel) = extract_audio_filename_fast(&head_text) {
                            let Some((audio_key, _)) =
                                resolve_regular_file(base, &regular_files, Some(&audio_rel))
                            else {
                                continue;
                            };
                            if seen_folder_audio.contains(&audio_key) {
                                continue;
                            }
                        }
                    }
                }
            }
        }

        let Ok(bytes) = std::fs::read(&map_path) else {
            continue;
        };

        if let Some(wanted) = wanted_hashes {
            if !seen_folder_audio.is_empty() {
                let data = String::from_utf8_lossy(&bytes);
                let audio_rel = extract_audio_filename_fast(&data);
                let Some((audio_key, audio_path)) =
                    resolve_regular_file(base, &regular_files, audio_rel.as_deref())
                else {
                    continue;
                };
                let audio_str = audio_path.to_string_lossy().to_string();
                let digest = hex::encode(Md5::digest(&bytes));
                if wanted.contains(&digest) {
                    result.hash_matches.push((digest, audio_str.clone()));
                }
                if !seen_folder_audio.insert(audio_key) {
                    continue;
                }
                let meta = parse_osu_header(&data);
                let cover = resolve_regular_file(base, &regular_files, meta.cover.as_deref())
                    .map(|(_, p)| p.to_string_lossy().to_string());
                result.tracks.push(RawTrack {
                    audio: audio_str,
                    cover,
                    map: Some(map_path.to_string_lossy().to_string()),
                    set_id: meta.set_id,
                    map_id: meta.map_id,
                    artist: meta.artist,
                    title: meta.title.unwrap_or(name),
                    mapper: meta.mapper,
                    source: "stable".to_string(),
                    added,
                    assets: None,
                    visuals: None,
                    audio_ext_hint: None,
                    cover_ext_hint: None,
                });
                continue;
            }
        }

        let data = String::from_utf8_lossy(&bytes);
        let meta = parse_osu_header(&data);
        let Some((audio_key, audio_path)) =
            resolve_regular_file(base, &regular_files, meta.audio.as_deref())
        else {
            continue;
        };
        let audio_str = audio_path.to_string_lossy().to_string();
        if let Some(wanted) = wanted_hashes {
            let digest = hex::encode(Md5::digest(&bytes));
            if wanted.contains(&digest) {
                result.hash_matches.push((digest, audio_str.clone()));
            }
        }
        if !seen_folder_audio.insert(audio_key) {
            continue;
        }
        let cover = resolve_regular_file(base, &regular_files, meta.cover.as_deref())
            .map(|(_, p)| p.to_string_lossy().to_string());

        result.tracks.push(RawTrack {
            audio: audio_str,
            cover,
            map: Some(map_path.to_string_lossy().to_string()),
            set_id: meta.set_id,
            map_id: meta.map_id,
            artist: meta.artist,
            title: meta.title.unwrap_or(name),
            mapper: meta.mapper,
            source: "stable".to_string(),
            added,
            assets: None,
            visuals: None,
            audio_ext_hint: None,
            cover_ext_hint: None,
        });
    }

    // Fallback: if the first difficulty lacked a background (or referenced a missing file),
    // scan sibling difficulties or pick the sole root-level image in the beatmap folder.
    if result.tracks.iter().any(|t| t.cover.is_none()) {
        let mut fallback_cover: Option<String> = result
            .tracks
            .iter()
            .find_map(|t| t.cover.clone());
        if fallback_cover.is_none() {
            for (lower, actual) in &regular_files {
                if !lower.ends_with(".osu") {
                    continue;
                }
                if let Ok(bytes) = std::fs::read(base.join(actual)) {
                    let data = String::from_utf8_lossy(&bytes);
                    if let Some(bg) = extract_osu_background(&data) {
                        if let Some((_, p)) = resolve_regular_file(base, &regular_files, Some(&bg))
                        {
                            fallback_cover = Some(p.to_string_lossy().to_string());
                            break;
                        }
                    }
                }
            }
        }
        if fallback_cover.is_none() {
            let mut root_imgs: Vec<&String> = regular_files
                .iter()
                .filter_map(|(lower, actual)| {
                    if lower.ends_with(".jpg")
                        || lower.ends_with(".jpeg")
                        || lower.ends_with(".png")
                        || lower.ends_with(".webp")
                    {
                        Some(actual)
                    } else {
                        None
                    }
                })
                .collect();
            if root_imgs.len() == 1 {
                fallback_cover = Some(base.join(root_imgs.pop().unwrap()).to_string_lossy().to_string());
            }
        }
        if let Some(cov) = fallback_cover {
            for t in &mut result.tracks {
                if t.cover.is_none() {
                    t.cover = Some(cov.clone());
                }
            }
        }
    }

    result
}

pub fn scan_stable(
    root: &Path,
    mut add_track: impl FnMut(RawTrack),
    warnings: &mut Vec<String>,
) -> Result<Vec<CollectionEntry>, String> {
    let mut collections = CollectionIndexer::for_stable(root, warnings);
    let songs_sub = root.join("Songs");
    let songs_dir = if songs_sub.exists() { &songs_sub } else { root };

    let entries = std::fs::read_dir(songs_dir).map_err(|e| e.to_string())?;
    let mut folders: Vec<(PathBuf, f64)> = Vec::new();
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if !ft.is_dir() {
            continue;
        }
        let path = entry.path();
        let added = dir_entry_added_ms(&entry, &path);
        folders.push((path, added));
    }

    let wanted_ref = collections.wanted_hashes();
    let folder_count = folders.len();

    let results: Vec<FolderScanResult> = if folder_count <= 4 {
        folders
            .iter()
            .map(|(base, added)| scan_stable_folder(base, *added, wanted_ref))
            .collect()
    } else {
        let workers = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4)
            .clamp(2, 12)
            .min(folder_count);
        let next_idx = AtomicUsize::new(0);
        let folders_slice = folders.as_slice();

        let mut indexed: Vec<(usize, FolderScanResult)> = std::thread::scope(|s| {
            let mut handles = Vec::with_capacity(workers);
            for _ in 0..workers {
                let next_idx_ref = &next_idx;
                handles.push(s.spawn(move || {
                    let mut local = Vec::new();
                    loop {
                        let idx = next_idx_ref.fetch_add(1, Ordering::Relaxed);
                        if idx >= folder_count {
                            break;
                        }
                        let (ref base, added) = folders_slice[idx];
                        let out = scan_stable_folder(base, added, wanted_ref);
                        if !out.tracks.is_empty() || !out.hash_matches.is_empty() {
                            local.push((idx, out));
                        }
                    }
                    local
                }));
            }
            let mut merged = Vec::new();
            for h in handles {
                if let Ok(part) = h.join() {
                    merged.extend(part);
                }
            }
            merged
        });
        indexed.sort_unstable_by_key(|(idx, _)| *idx);
        indexed.into_iter().map(|(_, r)| r).collect()
    };

    for folder_res in results {
        for (digest, audio_str) in folder_res.hash_matches {
            collections.match_hash(Some(&digest), &audio_str, None);
        }
        for track in folder_res.tracks {
            add_track(track);
        }
    }

    Ok(collections.finish())
}

fn first_existing_table<'a>(reader: &RealmReader, candidates: &[&'a str]) -> Option<&'a str> {
    candidates.iter().copied().find(|name| reader.has_table(name))
}

pub fn scan_lazer(
    root: &Path,
    mut add_track: impl FnMut(RawTrack),
    warnings: &mut Vec<String>,
) -> Result<Vec<CollectionEntry>, String> {
    let temp_dir = tempfile::Builder::new()
        .prefix("osu-wave-realm-")
        .tempdir()
        .map_err(|e| e.to_string())?;
    let temp_realm = temp_dir.path().join("client.realm");
    std::fs::copy(root.join("client.realm"), &temp_realm).map_err(|e| e.to_string())?;

    let reader = RealmReader::open(&temp_realm)?;

    let raw_collections = if reader.has_table("BeatmapCollection") {
        match reader.read_table_entries("BeatmapCollection") {
            Ok(rows) => rows
                .into_iter()
                .filter_map(|(_, row)| {
                    if row.get("DeletePending").and_then(|v| v.as_bool()) == Some(true) {
                        return None;
                    }
                    let name = row.get("Name").and_then(|v| v.as_str())?.to_string();
                    let id = row.get("ID").and_then(|v| v.to_id_string());
                    let hashes = row
                        .get("BeatmapMD5Hashes")
                        .map(|v| v.as_string_list().to_vec())
                        .unwrap_or_default();
                    Some(RawCollection { id, name, hashes })
                })
                .collect(),
            Err(e) => {
                warnings.push(format!("{} — {}", root.display(), e));
                Vec::new()
            }
        }
    } else {
        Vec::new()
    };
    let mut collections = CollectionIndexer::for_lazer(root, raw_collections);

    let Some(set_table) = first_existing_table(&reader, &["BeatmapSet", "BeatmapSetInfo"]) else {
        return Ok(collections.finish());
    };
    let beatmaps: HashMap<i64, RealmRow> =
        first_existing_table(&reader, &["Beatmap", "BeatmapInfo", "Map"])
            .and_then(|t| reader.read_table_by_key(t).ok())
            .unwrap_or_default();
    let metadata_rows: HashMap<i64, RealmRow> =
        first_existing_table(&reader, &["BeatmapMetadata", "Metadata"])
            .and_then(|t| reader.read_table_by_key(t).ok())
            .unwrap_or_default();
    let users: HashMap<i64, RealmRow> =
        first_existing_table(&reader, &["RealmUser", "BeatmapUser", "User"])
            .and_then(|t| reader.read_table_by_key(t).ok())
            .unwrap_or_default();
    let named_files: HashMap<i64, RealmRow> =
        first_existing_table(&reader, &["RealmNamedFileUsage", "NamedFile"])
            .and_then(|t| reader.read_table_by_key(t).ok())
            .unwrap_or_default();
    let files_table: HashMap<i64, RealmRow> =
        first_existing_table(&reader, &["RealmFile", "File"])
            .and_then(|t| reader.read_table_by_key(t).ok())
            .unwrap_or_default();

    struct WantedAudio {
        set_id: Option<i64>,
        map_id: Option<i64>,
        artist: Option<String>,
        title: String,
        mapper: Option<String>,
        map_path: Option<String>,
        hashes: Vec<(Option<String>, Option<String>)>,
        image_key: Option<String>,
        added: f64,
    }

    for (_, set_row) in reader.read_table_entries(set_table)? {
        if set_row.get("DeletePending").and_then(|v| v.as_bool()) == Some(true) {
            continue;
        }
        let added = set_row
            .get("DateAdded")
            .and_then(|v| v.as_i64())
            .unwrap_or(0) as f64;
        let set_online_id = set_row
            .get("OnlineID")
            .and_then(|v| v.as_i64())
            .filter(|&id| id > 0);

        let mut wanted_order: Vec<String> = Vec::new();
        let mut wanted: HashMap<String, WantedAudio> = HashMap::new();

        let beat_links = set_row
            .get("Beatmaps")
            .map(|v| v.as_link_list())
            .unwrap_or(&[]);
        for &beat_key in beat_links {
            let Some(beat) = beatmaps.get(&beat_key) else {
                continue;
            };
            // Metadata can live on Beatmap.Metadata or directly on BeatmapSet.Metadata in older schemas
            let meta = beat
                .get("Metadata")
                .and_then(|v| v.as_link())
                .and_then(|mk| metadata_rows.get(&mk))
                .or_else(|| {
                    set_row
                        .get("Metadata")
                        .and_then(|v| v.as_link())
                        .and_then(|mk| metadata_rows.get(&mk))
                });
            let Some(meta) = meta else {
                continue;
            };
            let Some(audio_file) = meta
                .get("AudioFile")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
            else {
                continue;
            };
            let key = audio_file.to_ascii_lowercase();
            let md5 = beat
                .get("MD5Hash")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());
            let online_md5 = beat
                .get("OnlineMD5Hash")
                .and_then(|v| v.as_str())
                .map(|s| s.to_string());

            if let Some(existing) = wanted.get_mut(&key) {
                if collections.is_active() {
                    existing.hashes.push((md5, online_md5));
                }
                continue;
            }

            let map_path = beat
                .get("Hash")
                .and_then(|v| v.as_str())
                .and_then(|h| lazer_hashed_path(root, h))
                .map(|p| p.to_string_lossy().to_string());
            let beat_online_id = beat
                .get("OnlineID")
                .and_then(|v| v.as_i64())
                .filter(|&id| id > 0);
            let artist = meta
                .get("Artist")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string());
            let title = meta
                .get("Title")
                .and_then(|v| v.as_str())
                .unwrap_or(audio_file)
                .to_string();
            let mapper = meta
                .get("Author")
                .and_then(|v| v.as_link())
                .and_then(|uk| users.get(&uk))
                .and_then(|u| u.get("Username"))
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string());
            let image_key = meta
                .get("BackgroundFile")
                .and_then(|v| v.as_str())
                .filter(|s| !s.is_empty())
                .map(|s| s.to_ascii_lowercase());

            let hashes = if collections.is_active() {
                vec![(md5, online_md5)]
            } else {
                Vec::new()
            };

            wanted_order.push(key.clone());
            wanted.insert(
                key,
                WantedAudio {
                    set_id: set_online_id,
                    map_id: beat_online_id,
                    artist,
                    title,
                    mapper,
                    map_path,
                    hashes,
                    image_key,
                    added,
                },
            );
        }

        let mut files_map: HashMap<String, PathBuf> = HashMap::new();
        let mut assets: Vec<(String, String)> = Vec::new();
        let mut fallback_osu_path: Option<String> = None;

        let file_links = set_row
            .get("Files")
            .map(|v| v.as_link_list())
            .unwrap_or(&[]);
        for &nf_key in file_links {
            let Some(nf) = named_files.get(&nf_key) else {
                continue;
            };
            let Some(filename) = nf.get("Filename").and_then(|v| v.as_str()) else {
                continue;
            };
            let name_lower = filename.to_ascii_lowercase();
            let is_osu = name_lower.ends_with(".osu");
            let is_wanted = wanted.contains_key(&name_lower);
            if !is_wanted && !is_osu && !is_story_or_media_asset(&name_lower) {
                continue;
            }
            let Some(f_row) = nf
                .get("File")
                .and_then(|v| v.as_link())
                .and_then(|fk| files_table.get(&fk))
            else {
                continue;
            };
            let Some(hash) = f_row.get("Hash").and_then(|v| v.as_str()) else {
                continue;
            };
            let Some(disk_path) = lazer_hashed_path(root, hash) else {
                continue;
            };
            if is_osu {
                if fallback_osu_path.is_none() {
                    fallback_osu_path = Some(disk_path.to_string_lossy().to_string());
                }
                continue;
            }
            files_map.insert(name_lower.clone(), disk_path);
            if !is_wanted && assets.len() < 6000 {
                assets.push((name_lower, hash.to_ascii_lowercase()));
            }
        }

        for key in wanted_order {
            let Some(w) = wanted.remove(&key) else {
                continue;
            };
            let Some(audio_path) = files_map.get(&key) else {
                continue;
            };
            if !audio_path.exists() {
                continue;
            }
            let audio_str = audio_path.to_string_lossy().to_string();
            for (h, orig) in &w.hashes {
                collections.match_hash(h.as_deref(), &audio_str, orig.as_deref());
            }
            let cover_hint = w.image_key.clone();
            let cover = w
                .image_key
                .as_deref()
                .and_then(|img| files_map.get(img))
                .filter(|p| p.exists())
                .map(|p| p.to_string_lossy().to_string());
            let has_extra_assets = assets.len() > 1
                || assets
                    .iter()
                    .any(|(name, _)| Some(name.as_str()) != w.image_key.as_deref());

            add_track(RawTrack {
                audio: audio_str,
                cover,
                map: w.map_path.or_else(|| fallback_osu_path.clone()),
                set_id: w.set_id,
                map_id: w.map_id,
                artist: w.artist,
                title: w.title,
                mapper: w.mapper,
                source: "lazer".to_string(),
                added: w.added,
                assets: if has_extra_assets {
                    Some(assets.clone())
                } else {
                    None
                },
                visuals: None,
                audio_ext_hint: Some(key),
                cover_ext_hint: cover_hint,
            });
        }
    }

    Ok(collections.finish())
}

pub fn scan_roots(roots: &[PathBuf]) -> ScanOutput {
    let mut seen_audio = HashSet::new();
    let mut tracks = Vec::new();
    let mut errors = Vec::new();
    let mut warnings = Vec::new();
    let mut collections_map: Vec<CollectionEntry> = Vec::new();
    let mut seen_col_ids = HashSet::new();

    for root in roots {
        let dir = std::fs::canonicalize(root).unwrap_or_else(|_| root.clone());
        let is_lazer = dir.join("client.realm").exists();
        let res = if is_lazer {
            scan_lazer(
                &dir,
                |t| {
                    if seen_audio.insert(t.audio.clone()) {
                        tracks.push(t);
                    }
                },
                &mut warnings,
            )
        } else {
            scan_stable(
                &dir,
                |t| {
                    if seen_audio.insert(t.audio.clone()) {
                        tracks.push(t);
                    }
                },
                &mut warnings,
            )
        };

        match res {
            Ok(rows) => {
                for row in rows {
                    if seen_col_ids.insert(row.id.clone()) {
                        collections_map.push(row);
                    } else if let Some(existing) =
                        collections_map.iter_mut().find(|c| c.id == row.id)
                    {
                        *existing = row;
                    }
                }
            }
            Err(e) => errors.push(format!("{} — {}", root.display(), e)),
        }
    }

    ScanOutput {
        tracks,
        collections: collections_map,
        errors,
        warnings,
    }
}
