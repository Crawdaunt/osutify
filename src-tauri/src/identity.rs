use crate::oauth::{oauth_identify, OAuthClientInput, OAUTH_REDIRECT};
use crate::profile::{fetch_public_profile, OsuProfile};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Manager, WebviewUrl, WebviewWindowBuilder};
use tokio::sync::{oneshot, watch};

pub struct IdentityManager {
    profile_file: PathBuf,
    account: Mutex<Option<OsuProfile>>,
    cancel_tx: Mutex<Option<watch::Sender<bool>>>,
    refreshing: AtomicBool,
}

impl IdentityManager {
    pub fn new(user_data_dir: PathBuf) -> Self {
        let profile_file = user_data_dir.join("profile.bin");
        let loaded = std::fs::read(&profile_file)
            .ok()
            .and_then(|enc| dpapi_decrypt(&enc))
            .and_then(|plain| serde_json::from_slice::<OsuProfile>(&plain).ok());

        Self {
            profile_file,
            account: Mutex::new(loaded),
            cancel_tx: Mutex::new(None),
            refreshing: AtomicBool::new(false),
        }
    }

    pub fn cancel_pending(&self) {
        if let Ok(mut guard) = self.cancel_tx.lock() {
            if let Some(tx) = guard.take() {
                let _ = tx.send(true);
            }
        }
    }

    fn save_profile(&self, data: OsuProfile) -> Result<Value, String> {
        let json_bytes = serde_json::to_vec(&data).map_err(|_| "storage".to_string())?;
        let encrypted = dpapi_encrypt(&json_bytes).ok_or_else(|| "storage".to_string())?;
        let tmp = self.profile_file.with_extension("bin.tmp");
        if let Some(parent) = self.profile_file.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        std::fs::write(&tmp, encrypted).map_err(|_| "storage".to_string())?;
        std::fs::rename(&tmp, &self.profile_file).map_err(|_| "storage".to_string())?;
        if let Ok(mut acc) = self.account.lock() {
            *acc = Some(data.clone());
        }
        Ok(json!({ "account": data }))
    }

    pub async fn handle(&self, app: &AppHandle, action: &str, value: Option<Value>) -> Value {
        match action {
            "resume" => {
                if let Some(w) = app.get_webview_window("osu-login") {
                    let _ = w.unminimize();
                    let _ = w.show();
                    let _ = w.set_focus();
                    json!({ "resumed": true })
                } else {
                    if let Ok(mut g) = self.cancel_tx.lock() {
                        if let Some(tx) = g.take() {
                            let _ = tx.send(true);
                        }
                    }
                    json!({ "error": "missing" })
                }
            }
            "info" => {
                let acc = self.account.lock().ok().and_then(|g| g.clone());
                json!({ "account": acc, "redirect": OAUTH_REDIRECT })
            }
            "register" => {
                let _ = open::that("https://osu.ppy.sh/home/account/edit#oauth");
                Value::Bool(true)
            }
            "policy" => {
                let _ = open::that("https://osu.ppy.sh/legal/en/Privacy");
                Value::Bool(true)
            }
            "visit" => {
                if let Some(id) = value.and_then(|v| v.as_i64()).filter(|&n| n > 0) {
                    let _ = open::that(format!("https://osu.ppy.sh/users/{id}"));
                }
                Value::Bool(true)
            }
            "cancel" => {
                self.cancel_pending();
                if let Some(w) = app.get_webview_window("osu-login") {
                    let _ = w.close();
                }
                Value::Null
            }
            "logout" => {
                self.cancel_pending();
                let _ = std::fs::remove_file(&self.profile_file);
                let _ = std::fs::remove_file(self.profile_file.with_extension("bin.tmp"));
                if let Ok(mut acc) = self.account.lock() {
                    *acc = None;
                }
                json!({ "account": Value::Null })
            }
            "login" | "site" => {
                let already_signed_in = self
                    .account
                    .lock()
                    .ok()
                    .map(|g| g.is_some())
                    .unwrap_or(false);
                if action == "site" && app.get_webview_window("osu-login").is_none() {
                    if let Ok(mut g) = self.cancel_tx.lock() {
                        if let Some(tx) = g.take() {
                            let _ = tx.send(true);
                        }
                    }
                }
                let has_pending = self
                    .cancel_tx
                    .lock()
                    .ok()
                    .map(|g| g.is_some())
                    .unwrap_or(false);
                if already_signed_in || has_pending {
                    return json!({ "error": "failed" });
                }

                let (tx, rx) = watch::channel(false);
                if let Ok(mut g) = self.cancel_tx.lock() {
                    *g = Some(tx);
                }

                let res = tokio::time::timeout(Duration::from_secs(180), async {
                    if action == "site" {
                        site_login_window(app, rx).await
                    } else {
                        let parsed: OAuthClientInput = serde_json::from_value(
                            value.unwrap_or(Value::Null),
                        )
                        .map_err(|_| "client".to_string())?;
                        oauth_identify(parsed, rx).await
                    }
                })
                .await;

                if let Ok(mut g) = self.cancel_tx.lock() {
                    *g = None;
                }

                match res {
                    Ok(Ok((id, username))) if id > 0 && !username.trim().is_empty() => {
                        let profile = OsuProfile {
                            id,
                            username,
                            avatar: format!("https://a.ppy.sh/{id}"),
                            banner: None,
                            favorites: Vec::new(),
                            played: Vec::new(),
                            updated: 0,
                        };
                        self.save_profile(profile)
                            .unwrap_or_else(|e| json!({ "error": e }))
                    }
                    Ok(Err(code))
                        if matches!(code.as_str(), "port" | "denied" | "client" | "cancelled") =>
                    {
                        json!({ "error": code })
                    }
                    Err(_) => json!({ "error": "cancelled" }),
                    _ => json!({ "error": "failed" }),
                }
            }
            "refresh" => {
                let Some(owner) = self.account.lock().ok().and_then(|g| g.clone()) else {
                    return json!({ "error": "failed" });
                };
                if self
                    .refreshing
                    .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
                    .is_err()
                {
                    return json!({ "error": "failed" });
                }
                let fetched = fetch_public_profile(&owner.id.to_string()).await;
                self.refreshing.store(false, Ordering::SeqCst);

                if let Ok(data) = fetched {
                    let still_same = self
                        .account
                        .lock()
                        .ok()
                        .and_then(|g| g.as_ref().map(|a| a.id == owner.id))
                        .unwrap_or(false);
                    if still_same && data.id == owner.id {
                        if let Ok(saved) = self.save_profile(data) {
                            return saved;
                        }
                    }
                }
                json!({ "error": "failed" })
            }
            _ => json!({ "error": "failed" }),
        }
    }
}

pub fn extract_verified_user_payload(raw: &str) -> Option<(i64, String)> {
    let json_str = if let Some(rest) = raw.strip_prefix("__OSUWAVE_AUTH__:") {
        std::borrow::Cow::Borrowed(rest)
    } else if let Some(encoded) = raw
        .strip_prefix("#osuwave_verified=")
        .or_else(|| raw.strip_prefix("osuwave_verified="))
    {
        std::borrow::Cow::Owned(
            percent_encoding::percent_decode_str(encoded)
                .decode_utf8()
                .ok()?
                .into_owned(),
        )
    } else {
        return None;
    };

    let val = serde_json::from_str::<Value>(&json_str).ok()?;
    let id = val.get("id").and_then(|v| v.as_i64())?;
    let name = val.get("username").and_then(|v| v.as_str())?.trim();
    if id <= 0 || name.is_empty() {
        return None;
    }
    Some((id, name.to_string()))
}

fn finish_site_login(
    cell: &Mutex<Option<oneshot::Sender<Result<(i64, String), String>>>>,
    result: Result<(i64, String), String>,
) {
    if let Ok(mut g) = cell.lock() {
        if let Some(sender) = g.take() {
            let _ = sender.send(result);
        }
    }
}

async fn site_login_window(
    app: &AppHandle,
    mut cancel_rx: watch::Receiver<bool>,
) -> Result<(i64, String), String> {
    if let Some(existing) = app.get_webview_window("osu-login") {
        let _ = existing.destroy();
    }

    let (done_tx, done_rx) = oneshot::channel::<Result<(i64, String), String>>();
    let done_tx_cell = std::sync::Arc::new(Mutex::new(Some(done_tx)));

    let probe_script = r#"
      (function(){
        if (window.top !== window || location.origin !== 'https://osu.ppy.sh') return;
        let sent = false;
        let timer = null;
        let loginPrompted = false;

        function notifyUser(u) {
          if (sent) return true;
          if (!u || !Number.isSafeInteger(u.id) || u.id <= 0 || typeof u.username !== 'string' || !u.username.trim()) {
            return false;
          }
          sent = true;
          if (timer) {
            clearInterval(timer);
            timer = null;
          }
          const payload = JSON.stringify({ id: u.id, username: u.username.trim() });
          document.title = '__OSUWAVE_AUTH__:' + payload;
          location.hash = '#osuwave_verified=' + encodeURIComponent(payload);
          return true;
        }

        function checkDom() {
          if (sent) return true;
          const el = document.getElementById('json-current-user');
          if (!el || !el.textContent) return false;
          try {
            return notifyUser(JSON.parse(el.textContent));
          } catch {
            return false;
          }
        }

        function checkHtml(html) {
          if (sent || typeof html !== 'string') return false;
          const m = html.match(/<script\b[^>]*\bid\s*=\s*["']json-current-user["'][^>]*>([\s\S]*?)<\/script>/i);
          if (!m) return false;
          try {
            return notifyUser(JSON.parse(m[1]));
          } catch {
            return false;
          }
        }

        function maybeOpenLogin() {
          if (sent || loginPrompted) return;
          if (checkDom()) return;
          if (document.querySelector('.login-box--visible, form[action*="/session"]')) {
            loginPrompted = true;
            return;
          }
          const btn = document.querySelector('.js-user-login--menu');
          if (btn) {
            loginPrompted = true;
            btn.click();
          }
        }

        function start() {
          if (checkDom()) return;
          setTimeout(maybeOpenLogin, 350);
          timer = setInterval(async () => {
            if (sent) return;
            if (checkDom()) return;
            try {
              const r = await fetch('https://osu.ppy.sh/', {
                credentials: 'same-origin',
                cache: 'no-store',
                redirect: 'follow',
              });
              if (r.ok && r.url && r.url.startsWith('https://osu.ppy.sh/')) {
                checkHtml(await r.text());
              }
            } catch {}
          }, 1500);
        }

        if (document.readyState === 'complete') {
          start();
        } else {
          window.addEventListener('load', start, { once: true });
          window.addEventListener('DOMContentLoaded', () => { checkDom(); }, { once: true });
        }
      })();
    "#;

    let tx_for_title = std::sync::Arc::clone(&done_tx_cell);
    let tx_for_nav = std::sync::Arc::clone(&done_tx_cell);
    let url = url::Url::parse("https://osu.ppy.sh/").unwrap();
    let win = WebviewWindowBuilder::new(app, "osu-login", WebviewUrl::External(url))
        .title("https://osu.ppy.sh")
        .inner_size(1020.0, 770.0)
        .incognito(true)
        .initialization_script(probe_script)
        .on_new_window(|_, _| tauri::webview::NewWindowResponse::Deny)
        .on_document_title_changed(move |_win, title| {
            if let Some((id, name)) = extract_verified_user_payload(&title) {
                finish_site_login(&tx_for_title, Ok((id, name)));
            }
        })
        .on_page_load(|win, payload| {
            if matches!(payload.event(), tauri::webview::PageLoadEvent::Finished)
                && payload.url().origin().ascii_serialization() == "https://osu.ppy.sh"
            {
                let _ = win.eval(
                    r#"(function(){
                        const el = document.getElementById('json-current-user');
                        if (!el || !el.textContent) return;
                        try {
                          const u = JSON.parse(el.textContent);
                          if (Number.isSafeInteger(u?.id) && u.id > 0 && typeof u.username === 'string' && u.username.trim()) {
                            document.title = '__OSUWAVE_AUTH__:' + JSON.stringify({ id: u.id, username: u.username.trim() });
                          }
                        } catch {}
                    })();"#,
                );
            }
        })
        .on_navigation(move |nav_url| {
            let origin = nav_url.origin().ascii_serialization();
            let allowed_frame = origin == "https://osu.ppy.sh"
                || nav_url.as_str() == "about:blank"
                || origin == "https://challenges.cloudflare.com"
                || origin == "https://hcaptcha.com"
                || origin == "https://newassets.hcaptcha.com";
            if !allowed_frame {
                return false;
            }
            if origin == "https://osu.ppy.sh" {
                if let Some(frag) = nav_url.fragment() {
                    let full_frag = format!("#{frag}");
                    if let Some((id, name)) = extract_verified_user_payload(&full_frag) {
                        finish_site_login(&tx_for_nav, Ok((id, name)));
                        return false;
                    }
                }
            }
            true
        })
        .build()
        .map_err(|_| "failed".to_string())?;

    let tx_for_close = std::sync::Arc::clone(&done_tx_cell);
    win.on_window_event(move |event| {
        if matches!(
            event,
            tauri::WindowEvent::CloseRequested { .. } | tauri::WindowEvent::Destroyed
        ) {
            finish_site_login(&tx_for_close, Err("cancelled".to_string()));
        }
    });

    let result = tokio::select! {
        _ = cancel_rx.changed() => Err("cancelled".to_string()),
        r = done_rx => r.unwrap_or_else(|_| Err("cancelled".to_string())),
    };

    let _ = win.clear_all_browsing_data();
    let _ = win.destroy();
    result
}

#[cfg(windows)]
fn dpapi_encrypt(plain: &[u8]) -> Option<Vec<u8>> {
    use windows::Win32::Foundation::{LocalFree, HLOCAL};
    use windows::Win32::Security::Cryptography::{
        CryptProtectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    unsafe {
        let in_blob = CRYPT_INTEGER_BLOB {
            cbData: plain.len() as u32,
            pbData: plain.as_ptr() as *mut u8,
        };
        let mut out_blob = CRYPT_INTEGER_BLOB::default();
        CryptProtectData(
            &in_blob,
            None,
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
        .ok()?;
        let slice = std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize);
        let vec = slice.to_vec();
        let _ = LocalFree(HLOCAL(out_blob.pbData as *mut _));
        Some(vec)
    }
}

#[cfg(windows)]
fn dpapi_decrypt(encrypted: &[u8]) -> Option<Vec<u8>> {
    use windows::Win32::Foundation::{LocalFree, HLOCAL};
    use windows::Win32::Security::Cryptography::{
        CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };

    unsafe {
        let in_blob = CRYPT_INTEGER_BLOB {
            cbData: encrypted.len() as u32,
            pbData: encrypted.as_ptr() as *mut u8,
        };
        let mut out_blob = CRYPT_INTEGER_BLOB::default();
        CryptUnprotectData(
            &in_blob,
            None,
            None,
            None,
            None,
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
        .ok()?;
        let slice = std::slice::from_raw_parts(out_blob.pbData, out_blob.cbData as usize);
        let vec = slice.to_vec();
        let _ = LocalFree(HLOCAL(out_blob.pbData as *mut _));
        Some(vec)
    }
}

#[cfg(not(windows))]
fn dpapi_encrypt(plain: &[u8]) -> Option<Vec<u8>> {
    Some(plain.to_vec())
}

#[cfg(not(windows))]
fn dpapi_decrypt(encrypted: &[u8]) -> Option<Vec<u8>> {
    Some(encrypted.to_vec())
}
