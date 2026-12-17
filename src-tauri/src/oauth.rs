use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine as _};
use serde::Deserialize;
use sha2::{Digest as _, Sha256};
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::watch;

pub const OAUTH_REDIRECT: &str = "http://127.0.0.1:42819/callback";
const OSU_ORIGIN: &str = "https://osu.ppy.sh";

#[derive(Debug, Clone, Deserialize)]
pub struct OAuthClientInput {
    pub id: String,
    pub secret: String,
}

fn random_token() -> String {
    let mut bytes = [0u8; 32];
    let u1 = uuid::Uuid::new_v4();
    let u2 = uuid::Uuid::new_v4();
    bytes[0..16].copy_from_slice(u1.as_bytes());
    bytes[16..32].copy_from_slice(u2.as_bytes());
    URL_SAFE_NO_PAD.encode(bytes)
}

pub async fn oauth_identify(
    client_input: OAuthClientInput,
    mut cancel_rx: watch::Receiver<bool>,
) -> Result<(i64, String), String> {
    let id = client_input.id.trim();
    let secret = client_input.secret.trim();
    if id.is_empty()
        || id.len() > 10
        || id.starts_with('0')
        || !id.bytes().all(|b| b.is_ascii_digit())
        || secret.len() < 16
        || secret.len() > 256
        || !secret.bytes().all(|b| (0x21..=0x7e).contains(&b))
    {
        return Err("client".to_string());
    }

    let state = random_token();
    let verifier = random_token();
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));

    let mut auth_url = url::Url::parse(&format!("{OSU_ORIGIN}/oauth/authorize"))
        .map_err(|_| "client".to_string())?;
    auth_url
        .query_pairs_mut()
        .append_pair("client_id", id)
        .append_pair("redirect_uri", OAUTH_REDIRECT)
        .append_pair("response_type", "code")
        .append_pair("scope", "identify")
        .append_pair("state", &state)
        .append_pair("code_challenge_method", "S256")
        .append_pair("code_challenge", &challenge);

    let listener = TcpListener::bind("127.0.0.1:42819")
        .await
        .map_err(|_| "port".to_string())?;

    if open::that(auth_url.as_str()).is_err() {
        return Err("failed".to_string());
    }

    let code = loop {
        let accepted = tokio::select! {
            _ = cancel_rx.changed() => {
                return Err("cancelled".to_string());
            }
            res = listener.accept() => res.map_err(|_| "failed".to_string())?,
        };
        let (mut socket, _) = accepted;
        let mut buf = vec![0u8; 8192];
        let Ok(Ok(n)) = tokio::time::timeout(Duration::from_secs(5), socket.read(&mut buf)).await
        else {
            continue;
        };
        let req_text = String::from_utf8_lossy(&buf[..n]);
        let mut lines = req_text.lines();
        let req_line = lines.next().unwrap_or("");
        let parts: Vec<&str> = req_line.split_whitespace().collect();
        let host_ok = lines.any(|l| {
            if let Some((k, v)) = l.split_once(':') {
                k.trim().eq_ignore_ascii_case("host") && v.trim() == "127.0.0.1:42819"
            } else {
                false
            }
        });

        let parsed_url = if parts.len() >= 2 && parts[0] == "GET" && host_ok {
            url::Url::parse(&format!("http://127.0.0.1:42819{}", parts[1])).ok()
        } else {
            None
        };

        let valid_state = parsed_url
            .as_ref()
            .filter(|u| u.path() == "/callback")
            .and_then(|u| {
                u.query_pairs()
                    .find(|(k, _)| k == "state")
                    .map(|(_, v)| v.into_owned())
            })
            .as_deref()
            == Some(state.as_str());

        if !valid_state {
            let bad = b"HTTP/1.1 400 Bad Request\r\nConnection: close\r\nCache-Control: no-store\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nInvalid callback.";
            let _ = socket.write_all(bad).await;
            continue;
        }

        let u = parsed_url.unwrap();
        let has_err = u.query_pairs().any(|(k, _)| k == "error");
        let code_opt = u
            .query_pairs()
            .find(|(k, _)| k == "code")
            .map(|(_, v)| v.into_owned())
            .filter(|s| !s.is_empty());

        let ok_resp = b"HTTP/1.1 200 OK\r\nConnection: close\r\nCache-Control: no-store\r\nContent-Security-Policy: default-src 'none'; frame-ancestors 'none'; base-uri 'none'\r\nReferrer-Policy: no-referrer\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nosu!wave \xe2\x80\x94 You can close this tab and return to the player.";
        let _ = socket.write_all(ok_resp).await;
        drop(listener);

        if has_err || code_opt.is_none() {
            return Err("denied".to_string());
        }
        break code_opt.unwrap();
    };

    let http = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(15))
        .build()
        .map_err(|_| "failed".to_string())?;

    let token_resp = http
        .post(format!("{OSU_ORIGIN}/oauth/token"))
        .header("Accept", "application/json")
        .form(&[
            ("client_id", id),
            ("client_secret", secret),
            ("code", code.as_str()),
            ("redirect_uri", OAUTH_REDIRECT),
            ("grant_type", "authorization_code"),
            ("code_verifier", verifier.as_str()),
        ])
        .send()
        .await
        .map_err(|_| "client".to_string())?;
    if !token_resp.status().is_success() {
        return Err("client".to_string());
    }
    let token_json: serde_json::Value = token_resp.json().await.map_err(|_| "client".to_string())?;
    let token = token_json
        .get("access_token")
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "client".to_string())?
        .to_string();

    let auth_hdr = format!("Bearer {token}");
    let me_res = http
        .get(format!("{OSU_ORIGIN}/api/v2/me"))
        .header("Authorization", &auth_hdr)
        .header("Accept", "application/json")
        .send()
        .await;

    // Always revoke token immediately; only the verified account ID is needed.
    let _ = http
        .delete(format!("{OSU_ORIGIN}/api/v2/oauth/tokens/current"))
        .header("Authorization", &auth_hdr)
        .header("Accept", "application/json")
        .timeout(Duration::from_secs(5))
        .send()
        .await;

    let resp = me_res.map_err(|_| "identity".to_string())?;
    if !resp.status().is_success() {
        return Err("identity".to_string());
    }
    let user: serde_json::Value = resp.json().await.map_err(|_| "identity".to_string())?;
    let user_id = user
        .get("id")
        .and_then(|v| v.as_i64())
        .filter(|&n| n > 0)
        .ok_or_else(|| "identity".to_string())?;
    let username = user
        .get("username")
        .and_then(|v| v.as_str())
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| "identity".to_string())?
        .to_string();

    Ok((user_id, username))
}
