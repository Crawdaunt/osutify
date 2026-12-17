use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::sync::Arc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::mpsc;

#[derive(Debug, Clone, Deserialize)]
pub struct TrackPresenceInput {
    pub title: Option<String>,
    pub artist: Option<String>,
    pub speed: Option<String>,
    #[serde(rename = "setId")]
    pub set_id: Option<i64>,
    pub duration: Option<f64>,
    pub position: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DiscordActivity {
    #[serde(rename = "type")]
    pub kind: u8,
    pub status_display_type: u8,
    pub details: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub state: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub assets: Option<DiscordAssets>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timestamps: Option<DiscordTimestamps>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DiscordAssets {
    pub large_image: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct DiscordTimestamps {
    pub start: i64,
    pub end: i64,
}

fn rate_for(speed: &str) -> Option<f64> {
    match speed {
        "nm" => Some(1.0),
        "ht" => Some(0.75),
        "dt" | "nc" => Some(1.5),
        _ => None,
    }
}

pub fn clean_discord_text(value: Option<&str>) -> String {
    let Some(raw) = value else {
        return String::new();
    };
    let trimmed = raw.trim();
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("file:")
        || lower.starts_with("wmedia:")
        || lower.starts_with("http://wmedia.localhost")
        || lower.starts_with("\\\\")
        || (trimmed.len() >= 3
            && trimmed.as_bytes()[0].is_ascii_alphabetic()
            && trimmed.as_bytes()[1] == b':'
            && matches!(trimmed.as_bytes()[2], b'\\' | b'/'))
    {
        return String::new();
    }
    let replaced: String = raw
        .chars()
        .map(|c| {
            let code = c as u32;
            if code <= 0x1f
                || code == 0x7f
                || (0x202a..=0x202e).contains(&code)
                || (0x2066..=0x2069).contains(&code)
            {
                ' '
            } else {
                c
            }
        })
        .collect();
    replaced.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn format_field(text: &str, suffix: &str) -> String {
    let suffix_u16 = suffix.encode_utf16().count();
    let max_u16 = 128usize.saturating_sub(suffix_u16);
    let mut acc = String::new();
    let mut used = 0usize;
    for ch in text.chars() {
        let len16 = ch.len_utf16();
        if used + len16 > max_u16 {
            break;
        }
        acc.push(ch);
        used += len16;
    }
    let mut val = format!("{}{}", acc.trim(), suffix);
    if val.chars().count() == 1 {
        val.push('\u{200b}');
    }
    val
}

pub fn activity_for(track: Option<&TrackPresenceInput>, now_ms: i64) -> Option<DiscordActivity> {
    let track = track?;
    let title = clean_discord_text(track.title.as_deref());
    if title.is_empty() {
        return None;
    }
    let speed_raw = track.speed.as_deref().unwrap_or("nm");
    let (speed, rate) = match rate_for(speed_raw) {
        Some(r) => (speed_raw, r),
        None => ("nm", 1.0),
    };
    let artist = clean_discord_text(track.artist.as_deref());
    let mod_suffix = if speed == "nm" {
        String::new()
    } else {
        format!(" · {}", speed.to_ascii_uppercase())
    };
    let state = if !artist.is_empty() || !mod_suffix.is_empty() {
        let base = if artist.is_empty() {
            "osu!wave"
        } else {
            &artist
        };
        Some(format_field(base, &mod_suffix))
    } else {
        None
    };

    let assets = track.set_id.filter(|&id| id > 0).map(|id| DiscordAssets {
        large_image: format!("https://assets.ppy.sh/beatmaps/{id}/covers/list@2x.jpg"),
    });

    let timestamps = match (track.duration, track.position) {
        (Some(dur), Some(pos))
            if dur.is_finite()
                && dur > 0.0
                && dur < 86400.0
                && pos.is_finite()
                && pos >= 0.0
                && pos < dur =>
        {
            let ms = 1000.0 / rate;
            let start = (now_ms as f64 - pos * ms).round() as i64;
            let end = (now_ms as f64 + (dur - pos) * ms).round() as i64;
            Some(DiscordTimestamps { start, end })
        }
        _ => None,
    };

    Some(DiscordActivity {
        kind: 2,
        status_display_type: 2,
        details: format_field(&title, ""),
        state,
        assets,
        timestamps,
    })
}

pub fn encode_frame(op: u32, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(8 + payload.len());
    out.extend_from_slice(&op.to_le_bytes());
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(payload);
    out
}

fn encode_json_frame(op: u32, val: &Value) -> Vec<u8> {
    let bytes = serde_json::to_vec(val).unwrap_or_default();
    encode_frame(op, &bytes)
}

fn now_epoch_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

enum RpcMsg {
    Update(Option<DiscordActivity>),
    Stop,
}

#[derive(Clone)]
pub struct DiscordPresence {
    tx: mpsc::UnboundedSender<RpcMsg>,
}

impl DiscordPresence {
    pub fn new(client_id: &'static str, notify: Arc<dyn Fn(&str) + Send + Sync>) -> Self {
        let (tx, rx) = mpsc::unbounded_channel();
        tauri::async_runtime::spawn(run_rpc_actor(client_id, notify, rx));
        Self { tx }
    }

    pub fn update(&self, track: Option<TrackPresenceInput>) {
        let act = activity_for(track.as_ref(), now_epoch_ms());
        let _ = self.tx.send(RpcMsg::Update(act));
    }

    pub fn stop(&self) {
        let _ = self.tx.send(RpcMsg::Stop);
    }
}

#[cfg(windows)]
async fn open_discord_pipe() -> Option<tokio::net::windows::named_pipe::NamedPipeClient> {
    use tokio::net::windows::named_pipe::ClientOptions;
    for idx in 0..10 {
        let pipe_name = format!(r"\\.\pipe\discord-ipc-{idx}");
        if let Ok(client) = ClientOptions::new().open(&pipe_name) {
            return Some(client);
        }
    }
    None
}

async fn run_rpc_actor(
    client_id: &'static str,
    notify: Arc<dyn Fn(&str) + Send + Sync>,
    mut rx: mpsc::UnboundedReceiver<RpcMsg>,
) {
    let mut current_state = "idle".to_string();
    let set_status = |next: &str, cur: &mut String| {
        if cur != next {
            *cur = next.to_string();
            notify(next);
        }
    };

    let mut desired: Option<DiscordActivity> = None;
    let mut last_sent: Option<DiscordActivity> = None;
    let mut rejected_image: Option<String> = None;
    let mut sent_times: VecDeque<Instant> = VecDeque::new();

    #[cfg(windows)]
    let mut pipe: Option<tokio::net::windows::named_pipe::NamedPipeClient> = None;
    let mut pipe_ready = false;

    loop {
        let has_desired = desired.is_some();
        let needs_connect = has_desired && !pipe_ready;
        let needs_flush = has_desired && pipe_ready && desired != last_sent;

        let sleep_dur = if needs_connect {
            Duration::from_millis(50)
        } else if needs_flush {
            let now = Instant::now();
            while sent_times
                .front()
                .map(|t| now.duration_since(*t) >= Duration::from_secs(20))
                .unwrap_or(false)
            {
                sent_times.pop_front();
            }
            if sent_times.len() >= 5 {
                let oldest = *sent_times.front().unwrap();
                Duration::from_secs(20)
                    .saturating_sub(now.duration_since(oldest))
                    .max(Duration::from_millis(200))
            } else {
                Duration::from_millis(200)
            }
        } else {
            Duration::from_secs(3600)
        };

        tokio::select! {
            msg = rx.recv() => {
                match msg {
                    Some(RpcMsg::Update(Some(mut act))) => {
                        if let (Some(ref assets), Some(ref rej)) = (&act.assets, &rejected_image) {
                            if &assets.large_image == rej {
                                act.assets = None;
                            }
                        }
                        desired = Some(act);
                        if !pipe_ready {
                            set_status("connecting", &mut current_state);
                        }
                    }
                    Some(RpcMsg::Update(None)) | Some(RpcMsg::Stop) => {
                        desired = None;
                        last_sent = None;
                        #[cfg(windows)]
                        if let Some(mut p) = pipe.take() {
                            if pipe_ready {
                                let clear_cmd = encode_json_frame(1, &json!({
                                    "cmd": "SET_ACTIVITY",
                                    "args": { "pid": std::process::id(), "activity": Value::Null },
                                    "nonce": uuid::Uuid::new_v4().to_string()
                                }));
                                let _ = p.write_all(&clear_cmd).await;
                            }
                        }
                        pipe_ready = false;
                        set_status("idle", &mut current_state);
                    }
                    None => break,
                }
            }
            _ = tokio::time::sleep(sleep_dur) => {
                #[cfg(windows)]
                {
                    if desired.is_some() && pipe.is_none() {
                        match open_discord_pipe().await {
                            Some(mut p) => {
                                let hs = encode_json_frame(0, &json!({ "v": 1, "client_id": client_id }));
                                if p.write_all(&hs).await.is_ok() {
                                    match read_discord_packet(&mut p).await {
                                        Ok((1, ref payload)) if payload.get("evt").and_then(|v| v.as_str()) == Some("READY") => {
                                            pipe = Some(p);
                                            pipe_ready = true;
                                            last_sent = None;
                                        }
                                        _ => {
                                            set_status("offline", &mut current_state);
                                            tokio::time::sleep(Duration::from_secs(15)).await;
                                        }
                                    }
                                } else {
                                    set_status("offline", &mut current_state);
                                    tokio::time::sleep(Duration::from_secs(15)).await;
                                }
                            }
                            None => {
                                set_status("offline", &mut current_state);
                                tokio::time::sleep(Duration::from_secs(15)).await;
                            }
                        }
                    } else if let (Some(ref mut p), Some(ref act)) = (&mut pipe, &desired) {
                        if pipe_ready && desired != last_sent {
                            if let Some(ref ts) = act.timestamps {
                                if ts.end <= now_epoch_ms() {
                                    desired = None;
                                    last_sent = None;
                                    pipe = None;
                                    pipe_ready = false;
                                    set_status("idle", &mut current_state);
                                    continue;
                                }
                            }
                            let nonce = uuid::Uuid::new_v4().to_string();
                            let frame = encode_json_frame(1, &json!({
                                "cmd": "SET_ACTIVITY",
                                "args": { "pid": std::process::id(), "activity": act },
                                "nonce": nonce
                            }));
                            sent_times.push_back(Instant::now());
                            if p.write_all(&frame).await.is_err() {
                                pipe = None;
                                pipe_ready = false;
                                set_status("offline", &mut current_state);
                                continue;
                            }
                            match read_discord_packet(p).await {
                                Ok((1, ref payload)) => {
                                    if payload.get("evt").and_then(|v| v.as_str()) == Some("ERROR") {
                                        if let Some(img) = act.assets.as_ref().map(|a| a.large_image.clone()) {
                                            rejected_image = Some(img.clone());
                                            if let Some(ref mut d) = desired {
                                                if d.assets.as_ref().map(|a| a.large_image.as_str()) == Some(img.as_str()) {
                                                    d.assets = None;
                                                }
                                            }
                                            last_sent = None;
                                        } else {
                                            pipe = None;
                                            pipe_ready = false;
                                            set_status("error", &mut current_state);
                                        }
                                    } else {
                                        last_sent = Some(act.clone());
                                        set_status("connected", &mut current_state);
                                    }
                                }
                                _ => {
                                    pipe = None;
                                    pipe_ready = false;
                                    set_status("offline", &mut current_state);
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[cfg(windows)]
async fn read_discord_packet(
    pipe: &mut tokio::net::windows::named_pipe::NamedPipeClient,
) -> Result<(u32, Value), ()> {
    loop {
        let mut hdr = [0u8; 8];
        tokio::time::timeout(Duration::from_secs(8), pipe.read_exact(&mut hdr))
            .await
            .map_err(|_| ())?
            .map_err(|_| ())?;
        let op = u32::from_le_bytes(hdr[0..4].try_into().unwrap());
        let len = u32::from_le_bytes(hdr[4..8].try_into().unwrap()) as usize;
        if len > 1024 * 1024 {
            return Err(());
        }
        let mut body = vec![0u8; len];
        tokio::time::timeout(Duration::from_secs(8), pipe.read_exact(&mut body))
            .await
            .map_err(|_| ())?
            .map_err(|_| ())?;
        if op == 3 {
            let pong = encode_frame(4, &body);
            let _ = pipe.write_all(&pong).await;
            continue;
        }
        if op == 4 {
            continue;
        }
        let val: Value = serde_json::from_slice(&body).map_err(|_| ())?;
        return Ok((op, val));
    }
}
