use crate::scan::{extract_osu_background, extract_osu_field};
use flate2::read::DeflateDecoder;
use std::collections::HashMap;
use std::io::{Cursor, Read};
use std::path::Path;
use std::sync::{LazyLock, Mutex};
use std::time::Duration;
use zip::ZipArchive;

const MB: usize = 1024 * 1024;
const MAX_ARCHIVE_BYTES: usize = 128 * MB;

#[derive(Clone)]
pub struct WantedMap {
    pub set_id: i64,
    pub map_id: i64,
}

struct CachedTail {
    size: u64,
    tail: Vec<u8>,
}

static PACK_TAILS: LazyLock<Mutex<HashMap<String, CachedTail>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn is_valid_pack_url(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    let Some(rest) = lower.strip_prefix("https://packs.ppy.sh/") else {
        return false;
    };
    let path_part = rest.split('?').next().unwrap_or(rest);
    !path_part.contains('/') && path_part.ends_with(".zip")
}

/// Downloads a single `<setId>*.osz` entry from a remote `packs.ppy.sh` tournament ZIP
/// using HTTP Range requests (reading only the 128 KB ZIP Central Directory tail + the chosen `.osz`).
pub async fn download_from_pack(raw_url: &str, set_id: i64) -> Result<Vec<u8>, String> {
    if !is_valid_pack_url(raw_url) {
        return Err("pack".to_string());
    }
    let url = raw_url.replace('!', "%21");
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(60))
        .build()
        .map_err(|_| "pack".to_string())?;

    let cached = PACK_TAILS
        .lock()
        .ok()
        .and_then(|m| m.get(&url).cloned());

    let (total_size, tail) = if let Some(c) = cached {
        (c.size, c.tail)
    } else {
        let resp = client
            .get(&url)
            .header("Range", "bytes=-131072")
            .header("Accept-Encoding", "identity")
            .timeout(Duration::from_secs(20))
            .send()
            .await
            .map_err(|_| "pack".to_string())?;
        if resp.status().as_u16() != 206 {
            return Err("pack".to_string());
        }
        let cr = resp
            .headers()
            .get("content-range")
            .and_then(|v| v.to_str().ok())
            .ok_or_else(|| "pack".to_string())?
            .to_string();
        let (start, end, total) = parse_content_range(&cr).ok_or_else(|| "pack".to_string())?;
        if total < 22
            || total > 1024 * (MB as u64)
            || end != total - 1
            || start != total.saturating_sub(131072)
        {
            return Err("pack".to_string());
        }
        let bytes = resp.bytes().await.map_err(|_| "pack".to_string())?.to_vec();
        if bytes.len() as u64 != total - start {
            return Err("truncated".to_string());
        }
        if let Ok(mut m) = PACK_TAILS.lock() {
            m.insert(
                url.clone(),
                CachedTail {
                    size: total,
                    tail: bytes.clone(),
                },
            );
        }
        (total, bytes)
    };

    let tail_offset = total_size - (tail.len() as u64);
    let cd_entry = find_osz_in_central_dir(&tail, tail_offset, set_id)?;

    // Fetch local file header + filename + extra + compressed payload in one range request
    let fetch_start = cd_entry.local_header_offset;
    let fetch_end = fetch_start
        .saturating_add(30 + 512 + cd_entry.compressed_size)
        .min(total_size);
    if (fetch_end - fetch_start) as usize > MAX_ARCHIVE_BYTES + 1024 {
        return Err("size".to_string());
    }

    let slice = if fetch_start >= tail_offset {
        let s = (fetch_start - tail_offset) as usize;
        let e = ((fetch_end - tail_offset) as usize).min(tail.len());
        tail[s..e].to_vec()
    } else {
        let range_hdr = format!("bytes={}-{}", fetch_start, fetch_end - 1);
        let resp = client
            .get(&url)
            .header("Range", &range_hdr)
            .header("Accept-Encoding", "identity")
            .send()
            .await
            .map_err(|_| "range".to_string())?;
        if resp.status().as_u16() != 206 {
            return Err("range".to_string());
        }
        let bytes = resp.bytes().await.map_err(|_| "range".to_string())?;
        if bytes.len() > MAX_ARCHIVE_BYTES + 1024 {
            return Err("size".to_string());
        }
        bytes.to_vec()
    };

    extract_local_zip_entry(&slice, &cd_entry)
}

impl Clone for CachedTail {
    fn clone(&self) -> Self {
        Self {
            size: self.size,
            tail: self.tail.clone(),
        }
    }
}

struct CdEntry {
    compression_method: u16,
    crc32: u32,
    compressed_size: u64,
    uncompressed_size: u64,
    local_header_offset: u64,
}

fn parse_content_range(s: &str) -> Option<(u64, u64, u64)> {
    let rest = s.strip_prefix("bytes ")?;
    let (range, total_s) = rest.split_once('/')?;
    let (start_s, end_s) = range.split_once('-')?;
    Some((
        start_s.parse().ok()?,
        end_s.parse().ok()?,
        total_s.parse().ok()?,
    ))
}

fn find_osz_in_central_dir(tail: &[u8], tail_offset: u64, wanted_set_id: i64) -> Result<CdEntry, String> {
    // Locate End of Central Directory signature 0x06054b50 from the end
    let min_eocd = 22usize;
    if tail.len() < min_eocd {
        return Err("pack".to_string());
    }
    let mut eocd_pos = None;
    let search_start = tail.len().saturating_sub(min_eocd + 65535);
    for i in (search_start..=tail.len() - min_eocd).rev() {
        if tail[i..i + 4] == [0x50, 0x4b, 0x05, 0x06] {
            eocd_pos = Some(i);
            break;
        }
    }
    let eocd = eocd_pos.ok_or_else(|| "pack".to_string())?;
    let entry_count = u16::from_le_bytes(tail[eocd + 10..eocd + 12].try_into().unwrap()) as usize;
    if entry_count > 512 {
        return Err("pack".to_string());
    }
    let cd_size = u32::from_le_bytes(tail[eocd + 12..eocd + 16].try_into().unwrap()) as u64;
    let cd_offset = u32::from_le_bytes(tail[eocd + 16..eocd + 20].try_into().unwrap()) as u64;
    if cd_offset < tail_offset || cd_offset + cd_size > tail_offset + (tail.len() as u64) {
        return Err("pack".to_string());
    }

    let mut pos = (cd_offset - tail_offset) as usize;
    let cd_end = pos + (cd_size as usize);
    let wanted_str = wanted_set_id.to_string();

    for _ in 0..entry_count {
        if pos + 46 > cd_end || tail[pos..pos + 4] != [0x50, 0x4b, 0x01, 0x02] {
            return Err("pack".to_string());
        }
        let flags = u16::from_le_bytes(tail[pos + 8..pos + 10].try_into().unwrap());
        let method = u16::from_le_bytes(tail[pos + 10..pos + 12].try_into().unwrap());
        let crc = u32::from_le_bytes(tail[pos + 16..pos + 20].try_into().unwrap());
        let comp_sz = u32::from_le_bytes(tail[pos + 20..pos + 24].try_into().unwrap()) as u64;
        let uncomp_sz = u32::from_le_bytes(tail[pos + 24..pos + 28].try_into().unwrap()) as u64;
        let name_len = u16::from_le_bytes(tail[pos + 28..pos + 30].try_into().unwrap()) as usize;
        let extra_len = u16::from_le_bytes(tail[pos + 30..pos + 32].try_into().unwrap()) as usize;
        let comment_len = u16::from_le_bytes(tail[pos + 32..pos + 34].try_into().unwrap()) as usize;
        let local_off = u32::from_le_bytes(tail[pos + 42..pos + 46].try_into().unwrap()) as u64;

        let next_pos = pos + 46 + name_len + extra_len + comment_len;
        if next_pos > cd_end {
            return Err("pack".to_string());
        }

        let raw_name = String::from_utf8_lossy(&tail[pos + 46..pos + 46 + name_len]);
        let base_name = raw_name.rsplit(['/', '\\']).next().unwrap_or(&raw_name);
        let is_osz = Path::new(base_name)
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("osz"))
            .unwrap_or(false);
        if is_osz {
            let leading_digits: String = base_name
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .collect();
            let boundary_ok = base_name
                .chars()
                .nth(leading_digits.len())
                .map(|c| !c.is_ascii_alphanumeric() && c != '_')
                .unwrap_or(false);
            if leading_digits == wanted_str && boundary_ok {
                if (flags & 1) != 0
                    || (comp_sz as usize) > MAX_ARCHIVE_BYTES
                    || (uncomp_sz as usize) > MAX_ARCHIVE_BYTES
                {
                    return Err("size".to_string());
                }
                return Ok(CdEntry {
                    compression_method: method,
                    crc32: crc,
                    compressed_size: comp_sz,
                    uncompressed_size: uncomp_sz,
                    local_header_offset: local_off,
                });
            }
        }
        pos = next_pos;
    }

    Err("missing".to_string())
}

fn extract_local_zip_entry(slice: &[u8], entry: &CdEntry) -> Result<Vec<u8>, String> {
    if slice.len() < 30 || slice[0..4] != [0x50, 0x4b, 0x03, 0x04] {
        return Err("pack".to_string());
    }
    let name_len = u16::from_le_bytes(slice[26..28].try_into().unwrap()) as usize;
    let extra_len = u16::from_le_bytes(slice[28..30].try_into().unwrap()) as usize;
    let data_start = 30 + name_len + extra_len;
    let data_end = data_start + (entry.compressed_size as usize);
    if data_end > slice.len() {
        return Err("truncated".to_string());
    }
    let payload = &slice[data_start..data_end];
    let out = match entry.compression_method {
        0 => payload.to_vec(),
        8 => {
            let mut decoder = DeflateDecoder::new(payload);
            let mut buf = Vec::with_capacity(entry.uncompressed_size as usize);
            decoder
                .by_ref()
                .take((entry.uncompressed_size as u64) + 1)
                .read_to_end(&mut buf)
                .map_err(|_| "crc".to_string())?;
            buf
        }
        _ => return Err("pack".to_string()),
    };
    if out.len() as u64 != entry.uncompressed_size || crc32fast::hash(&out) != entry.crc32 {
        return Err("crc".to_string());
    }
    Ok(out)
}

/// Unpacks an `.osz` buffer into `<target>/<setId>` using fixed output filenames (`track.<ext>`, `cover.<ext>`, `map.osu`, `<setId>.osz`).
pub fn unpack_osz(data: &[u8], target: &Path, wanted: Option<&WantedMap>) -> Result<i64, String> {
    if data.is_empty() || data.len() > MAX_ARCHIVE_BYTES {
        return Err("size".to_string());
    }
    let mut archive = ZipArchive::new(Cursor::new(data)).map_err(|_| "map".to_string())?;
    if archive.len() > 4096 {
        return Err("size".to_string());
    }

    let mut index_by_lower: HashMap<String, usize> = HashMap::new();
    let mut chosen_map: Option<String> = None;
    let mut chosen_set_id: i64 = 0;
    let mut chosen_audio_name = String::new();
    let mut chosen_cover_name: Option<String> = None;
    let mut scanned_bytes = 0usize;

    for i in 0..archive.len() {
        let mut file = archive.by_index(i).map_err(|_| "map".to_string())?;
        let lower = file.name().to_ascii_lowercase();
        index_by_lower.insert(lower.clone(), i);

        if !lower.ends_with(".osu") || (chosen_map.is_some() && wanted.is_none()) {
            continue;
        }
        let uncomp = file.size() as usize;
        if uncomp > 10 * MB {
            return Err("size".to_string());
        }
        scanned_bytes = scanned_bytes.saturating_add(uncomp);
        if scanned_bytes > 48 * MB {
            return Err("size".to_string());
        }
        let mut body_bytes = Vec::with_capacity(uncomp);
        file.by_ref()
            .take((10 * MB + 1) as u64)
            .read_to_end(&mut body_bytes)
            .map_err(|_| "crc".to_string())?;
        if body_bytes.len() != uncomp {
            return Err("size".to_string());
        }
        let body = String::from_utf8_lossy(&body_bytes).into_owned();
        let set_id = extract_osu_field(&body, "BeatmapSetID")
            .and_then(|s| s.parse::<i64>().ok())
            .unwrap_or(0);
        let map_id = extract_osu_field(&body, "BeatmapID")
            .and_then(|s| s.parse::<i64>().ok())
            .unwrap_or(0);
        let Some(audio_raw) = extract_osu_field(&body, "AudioFilename").filter(|s| !s.is_empty())
        else {
            continue;
        };
        if set_id <= 0 {
            continue;
        }
        if let Some(w) = wanted {
            if set_id != w.set_id || map_id != w.map_id {
                continue;
            }
        }
        chosen_set_id = set_id;
        chosen_audio_name = audio_raw.trim_matches('"').to_ascii_lowercase();
        chosen_cover_name = extract_osu_background(&body).map(|s| s.to_ascii_lowercase());
        chosen_map = Some(body);
    }

    let mut map_text = chosen_map.ok_or_else(|| "map".to_string())?;
    let audio_ext = Path::new(&chosen_audio_name)
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| format!(".{}", s.to_ascii_lowercase()))
        .unwrap_or_default();
    if ![".mp3", ".ogg", ".wav", ".flac", ".m4a", ".opus"].contains(&audio_ext.as_str()) {
        return Err("audio".to_string());
    }
    let &audio_idx = index_by_lower
        .get(&chosen_audio_name)
        .ok_or_else(|| "audio".to_string())?;
    let audio_bytes = read_zip_entry_limited(&mut archive, audio_idx, 64 * MB)?;
    let song_filename = format!("track{audio_ext}");
    map_text = replace_audio_filename(&map_text, &song_filename);

    let mut cover_out: Option<(String, Vec<u8>)> = None;
    if let Some(ref cov_name) = chosen_cover_name {
        let cov_ext = Path::new(cov_name)
            .extension()
            .and_then(|e| e.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        if ["jpg", "jpeg", "png", "webp"].contains(&cov_ext.as_str()) {
            if let Some(&cov_idx) = index_by_lower.get(cov_name) {
                let img_bytes = read_zip_entry_limited(&mut archive, cov_idx, 16 * MB)?;
                let cover_file = format!("cover.{cov_ext}");
                map_text = replace_background_filename(&map_text, &cover_file);
                cover_out = Some((cover_file, img_bytes));
            }
        }
    }

    std::fs::create_dir_all(target).map_err(|e| e.to_string())?;
    let dest = target.join(chosen_set_id.to_string());
    let temp_parent = target.parent().unwrap_or(target);
    let temp_dir = tempfile::Builder::new()
        .prefix("osu-wave-import-")
        .tempdir_in(temp_parent)
        .map_err(|e| e.to_string())?;
    let temp_path = temp_dir.path();

    std::fs::write(temp_path.join(&song_filename), &audio_bytes).map_err(|e| e.to_string())?;
    if let Some((cov_file, cov_bytes)) = cover_out {
        std::fs::write(temp_path.join(cov_file), cov_bytes).map_err(|e| e.to_string())?;
    }
    std::fs::write(temp_path.join("map.osu"), map_text.as_bytes()).map_err(|e| e.to_string())?;
    std::fs::write(temp_path.join(format!("{chosen_set_id}.osz")), data)
        .map_err(|e| e.to_string())?;

    if let Err(e) = std::fs::rename(temp_path, &dest) {
        if !dest.join("map.osu").exists() {
            return Err(e.to_string());
        }
    }
    Ok(chosen_set_id)
}

pub fn import_osz_file(file: &Path, target: &Path) -> Result<i64, String> {
    let meta = std::fs::metadata(file).map_err(|e| e.to_string())?;
    if meta.len() as usize > MAX_ARCHIVE_BYTES {
        return Err("size".to_string());
    }
    let bytes = std::fs::read(file).map_err(|e| e.to_string())?;
    unpack_osz(&bytes, target, None)
}

pub fn read_zip_entry_limited<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    index: usize,
    limit: usize,
) -> Result<Vec<u8>, String> {
    let mut entry = archive.by_index(index).map_err(|_| "crc".to_string())?;
    if entry.encrypted()
        || (entry.size() as usize) > limit
        || (entry.compressed_size() as usize) > MAX_ARCHIVE_BYTES
    {
        return Err("size".to_string());
    }
    let expected = entry.size() as usize;
    let expected_crc = entry.crc32();
    let mut out = Vec::with_capacity(expected);
    entry
        .by_ref()
        .take((limit + 1) as u64)
        .read_to_end(&mut out)
        .map_err(|_| "crc".to_string())?;
    if out.len() != expected || crc32fast::hash(&out) != expected_crc {
        return Err("crc".to_string());
    }
    Ok(out)
}

fn replace_audio_filename(map_text: &str, replacement: &str) -> String {
    let mut replaced = false;
    map_text
        .lines()
        .map(|line| {
            if !replaced {
                if let Some((k, _)) = line.split_once(':') {
                    if k.trim_start_matches('\u{feff}').eq_ignore_ascii_case("audiofilename") {
                        replaced = true;
                        return format!("AudioFilename: {replacement}");
                    }
                }
            }
            line.to_string()
        })
        .collect::<Vec<_>>()
        .join("\r\n")
}

fn replace_background_filename(map_text: &str, replacement: &str) -> String {
    let mut replaced = false;
    map_text
        .lines()
        .map(|line| {
            if !replaced {
                let t = line.trim_start();
                let is_bg = t.starts_with("0,")
                    || t.get(..11)
                        .map(|p| p.eq_ignore_ascii_case("background,"))
                        .unwrap_or(false);
                if is_bg {
                    if let Some(first_q) = line.find('"') {
                        if let Some(second_q) = line[first_q + 1..].find('"') {
                            replaced = true;
                            let end_q = first_q + 1 + second_q;
                            return format!("{}\"{}\"{}", &line[..first_q], replacement, &line[end_q + 1..]);
                        }
                    }
                }
            }
            line.to_string()
        })
        .collect::<Vec<_>>()
        .join("\r\n")
}
