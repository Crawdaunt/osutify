use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub struct RawCollection {
    pub id: Option<String>,
    pub name: String,
    pub hashes: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CollectionEntry {
    pub id: String,
    pub name: String,
    pub source: String,
    pub count: usize,
    pub missing: usize,
    pub songs: Vec<String>,
}

pub fn stable_collection_file(root: &Path) -> PathBuf {
    let is_songs = root
        .file_name()
        .and_then(|s| s.to_str())
        .map(|s| s.eq_ignore_ascii_case("songs"))
        .unwrap_or(false);
    let base = if is_songs {
        root.parent().unwrap_or(root)
    } else {
        root
    };
    base.join("collection.db")
}

/// Parses osu!stable's legacy binary `collection.db` format:
/// https://github.com/ppy/osu/wiki/Legacy-database-file-structure#collectiondb-format
pub fn parse_stable_collections(data: &[u8]) -> Result<Vec<RawCollection>, String> {
    if data.len() < 8 {
        return Err("Invalid collection.db header".to_string());
    }
    let mut offset = 4usize; // skip 4-byte client version

    let read_count = |offset: &mut usize| -> Result<usize, String> {
        if *offset + 4 > data.len() {
            return Err("Invalid collection.db count".to_string());
        }
        let n = i32::from_le_bytes(data[*offset..*offset + 4].try_into().unwrap());
        *offset += 4;
        if n < 0 || (n as usize) > data.len().saturating_sub(*offset) {
            return Err("Invalid collection.db count".to_string());
        }
        Ok(n as usize)
    };

    let read_string = |offset: &mut usize| -> Result<String, String> {
        if *offset >= data.len() {
            return Err("Unexpected EOF in collection.db string".to_string());
        }
        let flag = data[*offset];
        *offset += 1;
        if flag == 0x00 {
            return Ok(String::new());
        }
        if flag != 0x0b {
            return Err("Invalid collection.db string".to_string());
        }
        let mut length: usize = 0;
        for shift in (0..=28).step_by(7) {
            if *offset >= data.len() {
                return Err("Invalid collection.db length".to_string());
            }
            let byte = data[*offset];
            *offset += 1;
            length = length.saturating_add(((byte & 0x7f) as usize) << shift);
            if (byte & 0x80) != 0 {
                continue;
            }
            if length > data.len().saturating_sub(*offset) {
                return Err("Invalid collection.db length".to_string());
            }
            let start = *offset;
            *offset += length;
            let text = std::str::from_utf8(&data[start..*offset])
                .map_err(|_| "Invalid UTF-8 in collection.db".to_string())?;
            return Ok(text.to_string());
        }
        Err("Invalid collection.db length".to_string())
    };

    let num_collections = read_count(&mut offset)?;
    let mut rows = Vec::with_capacity(num_collections.min(4096));
    for _ in 0..num_collections {
        let name = read_string(&mut offset)?;
        let num_hashes = read_count(&mut offset)?;
        let mut hashes = Vec::with_capacity(num_hashes.min(16384));
        for _ in 0..num_hashes {
            hashes.push(read_string(&mut offset)?);
        }
        rows.push(RawCollection {
            id: None,
            name,
            hashes,
        });
    }
    Ok(rows)
}

pub fn load_stable_collections(root: &Path) -> Result<Vec<RawCollection>, String> {
    let file = stable_collection_file(root);
    if !file.exists() {
        return Ok(Vec::new());
    }
    let bytes = std::fs::read(&file).map_err(|e| e.to_string())?;
    parse_stable_collections(&bytes)
}

pub struct CollectionIndexer {
    root_key: String,
    source: &'static str,
    rows: Vec<RawCollection>,
    wanted: HashSet<String>,
    by_hash: HashMap<String, String>,
}

impl CollectionIndexer {
    fn build_wanted(rows: &[RawCollection]) -> HashSet<String> {
        let mut set = HashSet::new();
        for row in rows {
            for h in &row.hashes {
                if !h.is_empty() {
                    set.insert(h.to_ascii_lowercase());
                }
            }
        }
        set
    }

    pub fn for_stable(root: &Path, warnings: &mut Vec<String>) -> Self {
        let rows = match load_stable_collections(root) {
            Ok(r) => r,
            Err(e) => {
                warnings.push(format!("{} — {}", root.display(), e));
                Vec::new()
            }
        };
        let wanted = Self::build_wanted(&rows);
        let root_key = stable_collection_file(root).to_string_lossy().to_string();
        Self {
            root_key,
            source: "stable",
            rows,
            wanted,
            by_hash: HashMap::new(),
        }
    }

    pub fn for_lazer(root: &Path, rows: Vec<RawCollection>) -> Self {
        let wanted = Self::build_wanted(&rows);
        Self {
            root_key: root.to_string_lossy().to_string(),
            source: "lazer",
            rows,
            wanted,
            by_hash: HashMap::new(),
        }
    }

    pub fn is_active(&self) -> bool {
        !self.rows.is_empty()
    }

    pub fn wanted_hashes(&self) -> Option<&HashSet<String>> {
        if self.wanted.is_empty() {
            None
        } else {
            Some(&self.wanted)
        }
    }

    pub fn match_hash(&mut self, hash: Option<&str>, audio: &str, original: Option<&str>) {
        if let Some(h) = hash.filter(|s| !s.is_empty()) {
            let key = h.to_ascii_lowercase();
            if self.wanted.contains(&key) {
                self.by_hash.insert(key, audio.to_string());
            }
        }
        if let Some(orig) = original.filter(|s| !s.is_empty()) {
            let key = orig.to_ascii_lowercase();
            if self.wanted.contains(&key) {
                self.by_hash.entry(key).or_insert_with(|| audio.to_string());
            }
        }
    }

    pub fn finish(self) -> Vec<CollectionEntry> {
        let Self {
            root_key,
            source,
            rows,
            wanted: _,
            by_hash,
        } = self;
        rows.into_iter()
            .map(|row| {
                let mut seen = HashSet::new();
                let mut songs = Vec::new();
                let mut missing = 0usize;
                for h in &row.hashes {
                    if let Some(audio) = by_hash.get(&h.to_ascii_lowercase()) {
                        if seen.insert(audio.clone()) {
                            songs.push(audio.clone());
                        }
                    } else {
                        missing += 1;
                    }
                }
                let ident = row.id.as_deref().unwrap_or(&row.name);
                let id = serde_json::to_string(&(source, &root_key, ident))
                    .unwrap_or_else(|_| format!("{source}:{root_key}:{ident}"));
                CollectionEntry {
                    id,
                    name: row.name,
                    source: source.to_string(),
                    count: row.hashes.len(),
                    missing,
                    songs,
                }
            })
            .collect()
    }
}
