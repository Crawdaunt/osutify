use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::time::Duration;

const RELEASE_ENDPOINT: &str = "https://api.github.com/repos/tohrumeow/osu-wave/releases/latest";

#[derive(Debug, Clone, Serialize)]
pub struct UpdateCheckResult {
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    #[serde(rename = "sameVersion", skip_serializing_if = "Option::is_none")]
    pub same_version: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub notes: Option<HashMap<String, Vec<String>>>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct GithubRelease {
    pub tag_name: Option<String>,
    #[serde(default)]
    pub draft: bool,
    #[serde(default)]
    pub prerelease: bool,
    pub body: Option<String>,
    pub assets: Option<Vec<GithubAsset>>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct GithubAsset {
    pub id: Option<u64>,
    pub name: String,
    pub state: String,
    pub created_at: Option<String>,
    pub digest: Option<String>,
}

pub fn parse_version(tag: &str) -> Option<[u32; 3]> {
    let s = tag.strip_prefix('v').or_else(|| tag.strip_prefix('V')).unwrap_or(tag);
    let parts: Vec<&str> = s.split('.').collect();
    if parts.len() < 2 || parts.len() > 3 {
        return None;
    }
    if parts.iter().any(|p| p.is_empty() || p.len() > 6 || !p.bytes().all(|b| b.is_ascii_digit())) {
        return None;
    }
    let major = parts[0].parse().ok()?;
    let minor = parts[1].parse().ok()?;
    let patch = if parts.len() == 3 {
        parts[2].parse().ok()?
    } else {
        0
    };
    Some([major, minor, patch])
}

pub fn release_tag(input: &str) -> String {
    let Some([major, minor, patch]) = parse_version(input) else {
        return format!("v{input}");
    };
    let minor_part = if minor > 0 {
        format!("{minor:02}")
    } else {
        "0".to_string()
    };
    if patch > 0 {
        format!("v{major}.{minor_part}.{patch}")
    } else {
        format!("v{major}.{minor_part}")
    }
}

pub fn extract_notes(body: Option<&str>) -> HashMap<String, Vec<String>> {
    let Some(raw_body) = body else {
        return HashMap::new();
    };
    let truncated: String = raw_body.chars().take(32000).collect();
    let without_comments = strip_html_comments(&truncated);

    let mut sections: HashMap<String, Vec<String>> = HashMap::new();
    let mut current_key: Option<&'static str> = Some("default");
    let mut localized = false;

    for raw_line in without_comments.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let hashes = line.bytes().take_while(|&b| b == b'#').count();
        if (1..=6).contains(&hashes) && line[hashes..].starts_with(char::is_whitespace) {
            let heading = line[hashes..].trim().to_lowercase();
            let lang = if heading.starts_with("what's new")
                || heading.starts_with("what’s new")
                || heading.starts_with("changes")
                || heading == "english"
                || heading == "en"
            {
                Some("en")
            } else if heading.starts_with("что нового")
                || heading.starts_with("изменения")
                || heading == "русский"
                || heading == "ru"
            {
                Some("ru")
            } else if heading.starts_with("更新内容")
                || heading.starts_with("変更点")
                || heading == "日本語"
                || heading == "ja"
            {
                Some("ja")
            } else {
                None
            };

            if let Some(l) = lang {
                current_key = Some(l);
                localized = true;
            } else if localized
                || heading.starts_with("download")
                || heading.starts_with("скачать")
                || heading.starts_with("ダウンロード")
            {
                current_key = None;
            }
            continue;
        }

        let Some(key) = current_key else {
            continue;
        };
        if sections.get(key).map(|v| v.len() >= 4).unwrap_or(false) {
            continue;
        }

        let cleaned = clean_note_line(line);
        if !cleaned.is_empty() {
            let limited = if cleaned.chars().count() > 154 {
                let prefix: String = cleaned.chars().take(151).collect();
                format!("{prefix}…")
            } else {
                cleaned
            };
            sections.entry(key.to_string()).or_default().push(limited);
        }
    }

    sections.retain(|_, v| !v.is_empty());
    sections
}

fn strip_html_comments(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(start) = rest.find("<!--") {
        out.push_str(&rest[..start]);
        if let Some(end) = rest[start + 4..].find("-->") {
            rest = &rest[start + 4 + end + 3..];
        } else {
            return out;
        }
    }
    out.push_str(rest);
    out
}

fn clean_note_line(line: &str) -> String {
    let mut s = line.trim();
    // Strip bullet or numbered list marker
    if let Some(after) = s.strip_prefix(['-', '*', '+', '•']) {
        if after.starts_with(char::is_whitespace) {
            s = after.trim_start();
        }
    } else {
        let digits = s.bytes().take_while(|b| b.is_ascii_digit()).count();
        if digits > 0 {
            let rem = &s[digits..];
            if let Some(after) = rem.strip_prefix(['.', ')']) {
                if after.starts_with(char::is_whitespace) {
                    s = after.trim_start();
                }
            }
        }
    }

    // Strip markdown images ![alt](url)
    let mut no_img = String::new();
    let mut cur = s;
    while let Some(idx) = cur.find("![") {
        no_img.push_str(&cur[..idx]);
        if let Some(close_b) = cur[idx + 2..].find("](") {
            let after_b = &cur[idx + 2 + close_b + 2..];
            if let Some(close_p) = after_b.find(')') {
                cur = &after_b[close_p + 1..];
                continue;
            }
        }
        no_img.push_str("![");
        cur = &cur[idx + 2..];
    }
    no_img.push_str(cur);

    // Replace markdown links [label](url) -> label
    let mut no_links = String::new();
    let mut cur2 = no_img.as_str();
    while let Some(idx) = cur2.find('[') {
        no_links.push_str(&cur2[..idx]);
        if let Some(close_b) = cur2[idx + 1..].find("](") {
            let label = &cur2[idx + 1..idx + 1 + close_b];
            let after_b = &cur2[idx + 1 + close_b + 2..];
            if let Some(close_p) = after_b.find(')') {
                no_links.push_str(label);
                cur2 = &after_b[close_p + 1..];
                continue;
            }
        }
        no_links.push('[');
        cur2 = &cur2[idx + 1..];
    }
    no_links.push_str(cur2);

    // Strip HTML tags <...>
    let mut no_tags = String::new();
    let mut in_tag = false;
    for ch in no_links.chars() {
        if ch == '<' {
            in_tag = true;
        } else if ch == '>' && in_tag {
            in_tag = false;
        } else if !in_tag {
            no_tags.push(ch);
        }
    }

    // Strip raw URLs, **, __, backticks, and bidi chars
    let stripped = no_tags.replace("**", "").replace("__", "").replace('`', "");
    let tokens: Vec<&str> = stripped
        .split_whitespace()
        .filter(|w| !w.starts_with("http://") && !w.starts_with("https://"))
        .collect();
    let joined = tokens.join(" ");
    joined
        .chars()
        .filter(|&c| {
            let u = c as u32;
            !(0x202a..=0x202e).contains(&u) && !(0x2066..=0x2069).contains(&u)
        })
        .collect::<String>()
        .trim()
        .to_string()
}

pub fn compare_release(release: &GithubRelease, installed_version: &str) -> UpdateCheckResult {
    let unavailable = || UpdateCheckResult {
        status: "unavailable".to_string(),
        tag: None,
        same_version: None,
        revision: None,
        notes: None,
    };
    let current = || UpdateCheckResult {
        status: "current".to_string(),
        tag: None,
        same_version: None,
        revision: None,
        notes: None,
    };

    let Some(cur_v) = parse_version(installed_version) else {
        return unavailable();
    };
    let Some(ref tag_name) = release.tag_name else {
        return unavailable();
    };
    let Some(lat_v) = parse_version(tag_name) else {
        return unavailable();
    };
    if release.draft || release.prerelease {
        return unavailable();
    }

    let ord = lat_v.cmp(&cur_v);
    if ord.is_lt() {
        return current();
    }
    let Some(asset) = release
        .assets
        .as_ref()
        .and_then(|list| list.iter().find(|a| a.name == "osu-wave.exe" && a.state == "uploaded"))
    else {
        return unavailable();
    };

    if ord.is_eq() {
        return current();
    }

    let tag = release_tag(tag_name);
    let rev_suffix = asset
        .digest
        .clone()
        .or_else(|| asset.id.map(|i| i.to_string()))
        .unwrap_or_default();
    UpdateCheckResult {
        status: "available".to_string(),
        tag: Some(tag.clone()),
        same_version: Some(false),
        revision: Some(format!("{tag}-{rev_suffix}")),
        notes: Some(extract_notes(release.body.as_deref())),
    }
}

pub async fn check_latest_release(installed_version: &str) -> UpdateCheckResult {
    let unavailable = || UpdateCheckResult {
        status: "unavailable".to_string(),
        tag: None,
        same_version: None,
        revision: None,
        notes: None,
    };
    let Ok(client) = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(10))
        .build()
    else {
        return unavailable();
    };
    let Ok(resp) = client
        .get(RELEASE_ENDPOINT)
        .header("Accept", "application/vnd.github+json")
        .header("User-Agent", "osu-wave-rs")
        .send()
        .await
    else {
        return unavailable();
    };
    if !resp.status().is_success() {
        return unavailable();
    }
    let Ok(release) = resp.json::<GithubRelease>().await else {
        return unavailable();
    };
    compare_release(&release, installed_version)
}
