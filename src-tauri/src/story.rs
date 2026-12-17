use crate::media_protocol::{
    media_url_to_path, path_to_media_url_with_hint, MediaAllowlist,
};
use crate::packs::read_zip_entry_limited;
use crate::scan::RawTrack;
use serde::Serialize;
use std::collections::HashMap;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tempfile::TempDir;
use zip::ZipArchive;

const MB: usize = 1024 * 1024;

#[derive(Debug, Clone, Serialize)]
pub struct StoryPayload {
    pub text: String,
    pub urls: HashMap<String, String>,
    pub wide: bool,
    pub warning: bool,
}

pub struct StoryManager {
    temp_root: Mutex<Option<TempDir>>,
    archive_cache: Mutex<Vec<(PathBuf, StoryPayload)>>,
    allowlist: MediaAllowlist,
}

impl StoryManager {
    pub fn new(allowlist: MediaAllowlist) -> Self {
        Self {
            temp_root: Mutex::new(None),
            archive_cache: Mutex::new(Vec::new()),
            allowlist,
        }
    }

    pub fn clear(&self) {
        if let Ok(mut c) = self.archive_cache.lock() {
            c.clear();
        }
        if let Ok(mut t) = self.temp_root.lock() {
            *t = None;
        }
    }

    pub fn get(&self, track: &RawTrack, load: bool) -> Result<serde_json::Value, String> {
        let Some(ref map_url) = track.map else {
            return Ok(serde_json::Value::Null);
        };
        let Some(map_path) = media_url_to_path(map_url) else {
            return Ok(serde_json::Value::Null);
        };
        let Some(dir) = map_path.parent() else {
            return Ok(serde_json::Value::Null);
        };

        let base = read_small_text(&map_path);
        let inline = extract_events_section(&base);
        let embedded = has_inline_storyboard_events(&inline);
        let mut files = collect_story_sources(track, dir);

        let mut board = String::new();
        let archive_path = track
            .set_id
            .filter(|&id| id > 0)
            .map(|id| dir.join(format!("{id}.osz")));

        if track.source == "osu!wave" {
            if let Some(ref arch) = archive_path {
                if arch.exists() {
                    if let Ok(cache) = self.archive_cache.lock() {
                        if let Some((_, cached_payload)) = cache.iter().find(|(k, _)| k == arch) {
                            return if load {
                                serde_json::to_value(cached_payload).map_err(|e| e.to_string())
                            } else {
                                Ok(serde_json::Value::Bool(true))
                            };
                        }
                    }
                    board = self.read_archived_story(arch, load, &mut files)?;
                }
            }
        }

        let osb_key = files.keys().find(|name| is_script(name)).cloned();
        let text = if !board.is_empty() {
            board
        } else if let Some(k) = osb_key {
            files
                .get(&k)
                .and_then(|opt| opt.as_ref())
                .map(|p| read_small_text(p))
                .unwrap_or_default()
        } else {
            String::new()
        };

        if !load {
            if !embedded && text.is_empty() {
                return Ok(serde_json::Value::Bool(false));
            }
            let combined = format!("{text}\n[Events]\n{inline}");
            let has_playable_media = check_storyboard_has_present_media(&combined, &files);
            return Ok(serde_json::Value::Bool(has_playable_media));
        }

        if text.is_empty() && !embedded {
            return Ok(serde_json::Value::Null);
        }

        let mut urls = HashMap::new();
        for (name, file_opt) in &files {
            if is_media(name) {
                if let Some(ref p) = file_opt {
                    urls.insert(name.clone(), path_to_media_url_with_hint(p, Some(name)));
                }
            }
        }

        let wide = has_osu_flag(&base, "WidescreenStoryboard");
        let warning = has_osu_flag(&base, "EpilepsyWarning");
        let result = StoryPayload {
            text: format!("{text}\n[Events]\n{inline}"),
            urls,
            wide,
            warning,
        };

        if track.source == "osu!wave" {
            if let Some(arch) = archive_path {
                if let Ok(mut cache) = self.archive_cache.lock() {
                    if cache.len() >= 5 {
                        cache.remove(0);
                    }
                    cache.push((arch, result.clone()));
                }
            }
        }

        serde_json::to_value(result).map_err(|e| e.to_string())
    }

    fn read_archived_story(
        &self,
        archive_path: &Path,
        load: bool,
        files: &mut HashMap<String, Option<PathBuf>>,
    ) -> Result<String, String> {
        let f = File::open(archive_path).map_err(|e| e.to_string())?;
        let mut z = ZipArchive::new(f).map_err(|_| "size".to_string())?;
        if z.len() > 4096 {
            return Err("size".to_string());
        }

        let mut board = String::new();
        let mut relevant_indices = Vec::new();

        for i in 0..z.len() {
            let (name, uncomp) = {
                let e = z.by_index(i).map_err(|_| "size".to_string())?;
                (e.name().to_string(), e.size())
            };
            if !load && is_script(&name) && board.is_empty() {
                let bytes = read_zip_entry_limited(&mut z, i, 18 * MB)?;
                board = String::from_utf8_lossy(&bytes).into_owned();
            }
            if !load && is_media(&name) && uncomp > 0 {
                files.insert(normalize_story_name(&name), None);
            }
            if is_script(&name) || is_media(&name) {
                relevant_indices.push((i, name));
            }
        }

        if load {
            let root_path = {
                let mut guard = self.temp_root.lock().map_err(|e| e.to_string())?;
                if guard.is_none() {
                    let td = tempfile::Builder::new()
                        .prefix("osu-wave-board-")
                        .tempdir()
                        .map_err(|e| e.to_string())?;
                    self.allowlist.add_root(td.path());
                    *guard = Some(td);
                }
                guard.as_ref().unwrap().path().to_path_buf()
            };
            let set_folder = root_path.join(format!("set-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&set_folder).map_err(|e| e.to_string())?;

            let mut total_bytes = 0usize;
            for (idx, raw_name) in relevant_indices {
                let bytes = read_zip_entry_limited(&mut z, idx, 128 * MB)?;
                total_bytes = total_bytes.saturating_add(bytes.len());
                if total_bytes > 192 * MB {
                    return Err("size".to_string());
                }
                let ext = Path::new(&raw_name)
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|s| format!(".{s}"))
                    .unwrap_or_default();
                let dest = set_folder.join(format!("{}-{}{}", files.len(), idx, ext));
                std::fs::write(&dest, &bytes).map_err(|e| e.to_string())?;
                if is_script(&raw_name) && board.is_empty() {
                    board = String::from_utf8_lossy(&bytes).into_owned();
                }
                files.insert(normalize_story_name(&raw_name), Some(dest));
            }
        }

        Ok(board)
    }
}

fn normalize_story_name(s: &str) -> String {
    let lower = s
        .trim()
        .trim_matches('"')
        .replace('\\', "/")
        .to_ascii_lowercase();
    lower.strip_prefix("./").unwrap_or(&lower).to_string()
}

fn is_media(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    const EXTS: &[&str] = &[
        ".jpg", ".jpeg", ".png", ".gif", ".webp", ".mp4", ".m4v", ".avi", ".mkv", ".webm", ".mov",
        ".mpg", ".wmv",
    ];
    EXTS.iter().any(|ext| lower.ends_with(ext))
}

fn is_script(name: &str) -> bool {
    name.to_ascii_lowercase().ends_with(".osb")
}

fn read_small_text(file: &Path) -> String {
    let Ok(meta) = std::fs::metadata(file) else {
        return String::new();
    };
    if meta.len() as usize > 18 * MB {
        return String::new();
    }
    std::fs::read_to_string(file).unwrap_or_default()
}

pub fn extract_events_section(text: &str) -> String {
    let mut in_events = false;
    let mut out = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if !in_events {
            if trimmed.eq_ignore_ascii_case("[events]") {
                in_events = true;
            }
        } else if trimmed.starts_with('[') {
            break;
        } else {
            out.push(line);
        }
    }
    out.join("\n")
}

fn has_inline_storyboard_events(inline: &str) -> bool {
    inline.lines().any(|l| {
        let t = l.trim_start();
        for p in ["sprite,", "animation,", "video,", "1,", "4,", "6,"] {
            if t.get(..p.len())
                .map(|s| s.eq_ignore_ascii_case(p))
                .unwrap_or(false)
            {
                return true;
            }
        }
        false
    })
}

fn has_osu_flag(base: &str, key: &str) -> bool {
    base.lines().any(|line| {
        if let Some((k, v)) = line.split_once(':') {
            k.trim().eq_ignore_ascii_case(key) && v.trim() == "1"
        } else {
            false
        }
    })
}

fn collect_story_sources(track: &RawTrack, dir: &Path) -> HashMap<String, Option<PathBuf>> {
    let mut files = HashMap::new();
    if track.source == "lazer" {
        // `dir` is `<lazer>/files/<h0>/<h01>`, so parent.parent is `<lazer>/files`
        if let Some(files_root) = dir.parent().and_then(|p| p.parent()) {
            for (name, h) in track.assets.as_deref().unwrap_or(&[]) {
                if h.len() == 64 && h.bytes().all(|b| b.is_ascii_hexdigit()) {
                    let hl = h.to_ascii_lowercase();
                    files.insert(
                        normalize_story_name(name),
                        Some(files_root.join(&hl[0..1]).join(&hl[0..2]).join(&hl)),
                    );
                }
            }
        }
    } else {
        let mut remaining = 8000i32;
        walk_story_dir(dir, dir, 0, &mut remaining, &mut files);
    }
    files
}

fn walk_story_dir(
    root: &Path,
    base: &Path,
    depth: usize,
    remaining: &mut i32,
    files: &mut HashMap<String, Option<PathBuf>>,
) {
    let Ok(entries) = std::fs::read_dir(base) else {
        return;
    };
    for entry in entries.flatten() {
        *remaining -= 1;
        if *remaining < 0 {
            return;
        }
        let local = entry.path();
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if depth < 8 && ft.is_dir() {
            walk_story_dir(root, &local, depth + 1, remaining, files);
        }
        if ft.is_file() {
            let fname = entry.file_name().to_string_lossy().to_string();
            if is_script(&fname) || is_media(&fname) {
                if let Ok(rel) = local.strip_prefix(root) {
                    files.insert(normalize_story_name(&rel.to_string_lossy()), Some(local));
                }
            }
        }
    }
}

/// Checks whether a storyboard script references at least one valid video or active sprite frame on disk.
fn check_storyboard_has_present_media(
    text: &str,
    files: &HashMap<String, Option<PathBuf>>,
) -> bool {
    let is_present = |name: &str| -> bool {
        if !is_media(name) {
            return false;
        }
        match files.get(name) {
            Some(None) => true, // unextracted .osz preview entry verified non-empty
            Some(Some(p)) => p.exists(),
            None => false,
        }
    };

    let mut variables: HashMap<String, String> = HashMap::new();
    let mut current_sprite: Option<(String, usize, bool)> = None;
    let mut sprite_has_duration = false;

    let check_sprite = |sp: &Option<(String, usize, bool)>, has_dur: bool| -> bool {
        if !has_dur {
            return false;
        }
        let Some((ref base_name, frames, _)) = sp else {
            return false;
        };
        let first_frame = if *frames == 0 {
            base_name.clone()
        } else if let Some(dot) = base_name.rfind('.') {
            format!("{}0{}", &base_name[..dot], &base_name[dot..])
        } else {
            base_name.clone()
        };
        is_present(&first_frame)
    };

    for raw_line in text.lines() {
        if raw_line.is_empty() || raw_line.starts_with("//") {
            continue;
        }
        if raw_line.starts_with('$') {
            if let Some((k, v)) = raw_line.split_once('=') {
                if k.len() > 1 {
                    variables.insert(k.to_string(), v.to_string());
                }
            }
            continue;
        }
        let indent = raw_line
            .bytes()
            .take_while(|b| matches!(b, b' ' | b'_' | b'\t'))
            .count();
        let mut line = raw_line.trim().trim_start_matches('_').to_string();
        if !variables.is_empty() && line.contains('$') {
            for (k, v) in &variables {
                line = line.replace(k, v);
            }
        }

        if indent == 0 {
            if check_sprite(&current_sprite, sprite_has_duration) {
                return true;
            }
            current_sprite = None;
            sprite_has_duration = false;

            let parts: Vec<&str> = line.split(',').collect();
            if parts.len() >= 3 && (parts[0].eq_ignore_ascii_case("video") || parts[0] == "1") {
                let vname = normalize_story_name(parts[2]);
                if is_present(&vname) {
                    return true;
                }
                continue;
            }
            if parts.len() >= 6
                && (parts[0].eq_ignore_ascii_case("sprite")
                    || parts[0].eq_ignore_ascii_case("animation")
                    || parts[0] == "4"
                    || parts[0] == "6")
            {
                let layer = parts[1].trim();
                if layer == "1" || layer.eq_ignore_ascii_case("fail") {
                    continue;
                }
                let sname = normalize_story_name(parts[3]);
                let frames = parts
                    .get(6)
                    .and_then(|f| f.trim().parse::<usize>().ok())
                    .unwrap_or(0)
                    .min(4096);
                let once = parts
                    .get(8)
                    .map(|l| l.trim() == "LoopOnce")
                    .unwrap_or(false);
                current_sprite = Some((sname, frames, once));
            }
        } else if current_sprite.is_some() {
            let parts: Vec<&str> = line.split(',').collect();
            if parts.len() >= 4 {
                let cmd = parts[0].trim();
                if cmd == "L" {
                    let count = parts[2].trim().parse::<i64>().unwrap_or(0);
                    if count > 0 {
                        sprite_has_duration = true;
                    }
                } else if matches!(cmd, "F" | "S" | "V" | "M" | "MX" | "MY" | "R" | "C" | "P") {
                    let start = parts[2].trim().parse::<f64>().ok();
                    let end = if parts[3].trim().is_empty() {
                        start
                    } else {
                        parts[3].trim().parse::<f64>().ok()
                    };
                    if let (Some(s), Some(e)) = (start, end) {
                        if e > s {
                            sprite_has_duration = true;
                        }
                    }
                }
            }
        }
    }

    check_sprite(&current_sprite, sprite_has_duration)
}
