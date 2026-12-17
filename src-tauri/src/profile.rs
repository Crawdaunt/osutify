use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const OSU_ORIGIN: &str = "https://osu.ppy.sh";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProfileSong {
    #[serde(rename = "setId")]
    pub set_id: i64,
    #[serde(rename = "mapId", skip_serializing_if = "Option::is_none")]
    pub map_id: Option<i64>,
    pub artist: String,
    pub title: String,
    pub mapper: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub count: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OsuProfile {
    pub id: i64,
    pub username: String,
    pub avatar: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub banner: Option<String>,
    pub favorites: Vec<ProfileSong>,
    pub played: Vec<ProfileSong>,
    pub updated: u64,
}

pub fn normalize_user_key(input: &str) -> Result<String, String> {
    const URI_COMPONENT: &percent_encoding::AsciiSet = &percent_encoding::NON_ALPHANUMERIC
        .remove(b'-')
        .remove(b'_')
        .remove(b'.')
        .remove(b'!')
        .remove(b'~')
        .remove(b'*')
        .remove(b'\'')
        .remove(b'(')
        .remove(b')');

    let trimmed = input.trim();
    let lower = trimmed.to_ascii_lowercase();
    let stripped = if lower.starts_with("https://osu.ppy.sh/users/") {
        &trimmed["https://osu.ppy.sh/users/".len()..]
    } else if lower.starts_with("http://osu.ppy.sh/users/") {
        &trimmed["http://osu.ppy.sh/users/".len()..]
    } else if lower.starts_with("https://osu.ppy.sh/u/") {
        &trimmed["https://osu.ppy.sh/u/".len()..]
    } else if lower.starts_with("http://osu.ppy.sh/u/") {
        &trimmed["http://osu.ppy.sh/u/".len()..]
    } else {
        trimmed
    };
    let raw_key = stripped.split(['/', '?', '#']).next().unwrap_or("");
    let decoded = percent_encoding::percent_decode_str(raw_key)
        .decode_utf8()
        .map_err(|_| "name".to_string())?;
    if decoded.is_empty()
        || decoded.len() > 32
        || !decoded.chars().all(|c| {
            c.is_ascii_alphanumeric() || matches!(c, '_' | ' ' | '[' | ']' | '-')
        })
    {
        return Err("name".to_string());
    }
    Ok(percent_encoding::utf8_percent_encode(&decoded, URI_COMPONENT).to_string())
}

fn decode_html_entities(s: &str) -> String {
    s.replace("&quot;", "\"")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&apos;", "'")
        .replace("&#039;", "'")
}

pub fn parse_profile_html(html: &str) -> Result<(i64, String, String, Option<String>), String> {
    let marker = "data-initial-data=\"";
    let mut rest = html;
    while let Some(idx) = rest.find(marker) {
        let after = &rest[idx + marker.len()..];
        let Some(end_q) = after.find('"') else {
            break;
        };
        let encoded = &after[..end_q];
        rest = &after[end_q + 1..];
        let decoded = decode_html_entities(encoded);
        let Ok(val) = serde_json::from_str::<Value>(&decoded) else {
            continue;
        };
        let Some(user) = val.get("user") else {
            continue;
        };
        let Some(id) = user.get("id").and_then(|v| v.as_i64()).filter(|&n| n > 0) else {
            continue;
        };
        let Some(username) = user
            .get("username")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let avatar = user
            .get("avatar_url")
            .and_then(|v| v.as_str())
            .filter(|u| u.starts_with("https://a.ppy.sh/"))
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("https://a.ppy.sh/{id}"));
        let banner = user
            .get("cover_url")
            .and_then(|v| v.as_str())
            .filter(|u| {
                u.starts_with("https://assets.ppy.sh/") || u.starts_with("https://osu.ppy.sh/")
            })
            .map(|s| s.to_string());
        return Ok((id, username.to_string(), avatar, banner));
    }
    Err("profile".to_string())
}

pub fn simplify_beatmap_items(items: &[Value], ranked: bool) -> Vec<ProfileSong> {
    let mut order = Vec::new();
    let mut songs: HashMap<i64, ProfileSong> = HashMap::new();

    for record in items {
        let target = if ranked {
            record.get("beatmapset")
        } else {
            Some(record)
        };
        let Some(t) = target else {
            continue;
        };
        let Some(set_id) = t.get("id").and_then(|v| v.as_i64()).filter(|&n| n > 0) else {
            continue;
        };
        let Some(title) = t
            .get("title")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let entry = songs.entry(set_id).or_insert_with(|| {
            order.push(set_id);
            ProfileSong {
                set_id,
                map_id: None,
                artist: t
                    .get("artist")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                title: title.to_string(),
                mapper: t
                    .get("creator")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                count: None,
            }
        });
        if ranked {
            if entry.map_id.is_none() {
                entry.map_id = record.get("beatmap_id").and_then(|v| v.as_i64());
            }
            let delta = record.get("count").and_then(|v| v.as_i64()).unwrap_or(0);
            entry.count = Some(entry.count.unwrap_or(0) + delta);
        }
    }

    let mut rows: Vec<ProfileSong> = order
        .into_iter()
        .filter_map(|id| songs.remove(&id))
        .collect();
    if ranked {
        rows.sort_by(|a, b| b.count.unwrap_or(0).cmp(&a.count.unwrap_or(0)));
    }
    rows
}

async fn osu_users_get(client: &reqwest::Client, path: &str) -> Result<reqwest::Response, String> {
    let mut url = url::Url::parse(&format!("{OSU_ORIGIN}/users/{path}"))
        .map_err(|_| "offline".to_string())?;
    for _ in 0..3 {
        if url.origin().ascii_serialization() != OSU_ORIGIN || !url.path().starts_with("/users/") {
            break;
        }
        let resp = client
            .get(url.clone())
            .header(
                "User-Agent",
                "osu!wave-rs/1.3 (https://github.com/tohrumeow/osu-wave)",
            )
            .send()
            .await
            .map_err(|_| "offline".to_string())?;
        if resp.status().is_success() {
            return Ok(resp);
        }
        let status = resp.status().as_u16();
        if ![301, 302, 307, 308].contains(&status) {
            break;
        }
        let Some(loc) = resp.headers().get("location").and_then(|v| v.to_str().ok()) else {
            break;
        };
        url = url.join(loc).map_err(|_| "offline".to_string())?;
    }
    Err("offline".to_string())
}

pub async fn fetch_public_profile(input: &str) -> Result<OsuProfile, String> {
    let key = normalize_user_key(input)?;
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(|_| "offline".to_string())?;

    let html = osu_users_get(&client, &key)
        .await?
        .text()
        .await
        .map_err(|_| "offline".to_string())?;
    let (id, username, avatar, banner) = parse_profile_html(&html)?;

    let fetch_list = |kind: &'static str, offset: usize| {
        let c = client.clone();
        async move {
            let p = format!("{id}/beatmapsets/{kind}?limit=100&offset={offset}");
            let r = osu_users_get(&c, &p).await?;
            let arr: Vec<Value> = r.json().await.map_err(|_| "data".to_string())?;
            Ok::<Vec<Value>, String>(arr)
        }
    };

    let (mut fav_raw, played_raw) = tokio::try_join!(
        fetch_list("favourite", 0),
        fetch_list("most_played", 0)
    )?;

    let mut offset = 100usize;
    while fav_raw.len() == offset && offset < 1000 {
        let page = fetch_list("favourite", offset).await?;
        let dup = !page.is_empty()
            && page[0].get("id") == fav_raw.first().and_then(|f| f.get("id"));
        if dup {
            break;
        }
        fav_raw.extend(page);
        offset += 100;
    }

    let updated = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0);

    Ok(OsuProfile {
        id,
        username,
        avatar,
        banner,
        favorites: simplify_beatmap_items(&fav_raw, false),
        played: simplify_beatmap_items(&played_raw, true),
        updated,
    })
}

#[derive(Debug, Clone, Serialize)]
pub struct WebPreviewTrack {
    pub artist: String,
    pub title: String,
    pub mapper: String,
    #[serde(rename = "setId")]
    pub set_id: i64,
    pub source: String,
    pub audio: String,
    pub cover: String,
}

pub async fn fetch_beatmapset_preview(id: &str) -> Option<WebPreviewTrack> {
    if id.is_empty() || id.len() > 10 || !id.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let set_num: i64 = id.parse().ok()?;
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(9))
        .build()
        .ok()?;
    let url = format!("{OSU_ORIGIN}/beatmapsets/{id}");
    let html = client
        .get(&url)
        .header("User-Agent", "osu!wave-rs/1.3")
        .send()
        .await
        .ok()?
        .text()
        .await
        .ok()?;

    let mut rest = html.as_str();
    while let Some(s_idx) = rest.find("<script") {
        let after_open = &rest[s_idx + 7..];
        let Some(gt) = after_open.find('>') else {
            break;
        };
        let script_content = &after_open[gt + 1..];
        let Some(end_tag) = script_content.find("</script>") else {
            break;
        };
        let body = script_content[..end_tag].trim();
        rest = &script_content[end_tag + 9..];
        if !body.contains("\"preview_url\"") {
            continue;
        }
        let Ok(data) = serde_json::from_str::<Value>(body) else {
            continue;
        };
        if data.get("id").and_then(|v| v.as_i64()) == Some(set_num)
            && data
                .get("preview_url")
                .and_then(|v| v.as_str())
                .map(|s| !s.is_empty())
                .unwrap_or(false)
        {
            return Some(WebPreviewTrack {
                artist: data
                    .get("artist")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                title: data
                    .get("title")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                mapper: data
                    .get("creator")
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .to_string(),
                set_id: set_num,
                source: "превью".to_string(),
                audio: format!("https://b.ppy.sh/preview/{id}.mp3"),
                cover: format!("https://assets.ppy.sh/beatmaps/{id}/covers/cover.jpg"),
            });
        }
    }
    None
}
