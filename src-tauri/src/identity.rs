use crate::oauth::{oauth_identify, OAuthClientInput, OAUTH_REDIRECT};
use crate::profile::{fetch_public_profile, OsuProfile};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Listener, Manager, WebviewUrl, WebviewWindowBuilder};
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
                }
                Value::Null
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

async fn site_login_window(
    app: &AppHandle,
    mut cancel_rx: watch::Receiver<bool>,
) -> Result<(i64, String), String> {
    let temp_session = tempfile::Builder::new()
        .prefix("osu-wave-login-")
        .tempdir()
        .map_err(|_| "failed".to_string())?;
    let data_dir = temp_session.path().to_path_buf();

    let (done_tx, done_rx) = oneshot::channel::<Result<(i64, String), String>>();
    let done_tx_cell = std::sync::Arc::new(Mutex::new(Some(done_tx)));

    let probe_script = r#"
      (function(){
        if (location.origin !== 'https://osu.ppy.sh') return;
        function checkDoc(html) {
          const m = html.match(/<script\b[^>]*\sid\s*=\s*["']json-current-user["'][^>]*>([\s\S]*?)<\/script>/i);
          if (!m) return false;
          try {
            const u = JSON.parse(m[1]);
            if (Number.isSafeInteger(u?.id) && u.id > 0 && typeof u.username === 'string' && u.username.trim()) {
              location.hash = '#osuwave_verified=' + encodeURIComponent(JSON.stringify({ id: u.id, username: u.username }));
              return true;
            }
          } catch {}
          return false;
        }
        window.addEventListener('DOMContentLoaded', () => {
          document.querySelector('.js-user-login--menu')?.click();
          if (checkDoc(document.documentElement.outerHTML)) return;
          setInterval(async () => {
            try {
              const r = await fetch('https://osu.ppy.sh/', { credentials: 'same-origin', cache: 'no-store', redirect: 'error' });
              if (r.status === 200 && !r.redirected) checkDoc(await r.text());
            } catch {}
          }, 1800);
        });
      })();
    "#;

    let tx_for_nav = std::sync::Arc::clone(&done_tx_cell);
    let url = url::Url::parse("https://osu.ppy.sh/").unwrap();
    let win = WebviewWindowBuilder::new(app, "osu-login", WebviewUrl::External(url))
        .title("https://osu.ppy.sh")
        .inner_size(1020.0, 770.0)
        .data_directory(data_dir)
        .initialization_script(probe_script)
        .on_navigation(move |nav_url| {
            let is_official = nav_url.origin().ascii_serialization() == "https://osu.ppy.sh";
            if !is_official {
                return false;
            }
            if let Some(frag) = nav_url.fragment() {
                if let Some(encoded) = frag.strip_prefix("osuwave_verified=") {
                    if let Ok(decoded) = percent_encoding::percent_decode_str(encoded).decode_utf8()
                    {
                        if let Ok(val) = serde_json::from_str::<Value>(&decoded) {
                            if let (Some(id), Some(name)) = (
                                val.get("id").and_then(|v| v.as_i64()),
                                val.get("username").and_then(|v| v.as_str()),
                            ) {
                                if let Ok(mut g) = tx_for_nav.lock() {
                                    if let Some(sender) = g.take() {
                                        let _ = sender.send(Ok((id, name.to_string())));
                                    }
                                }
                                return false;
                            }
                        }
                    }
                }
            }
            true
        })
        .build()
        .map_err(|_| "failed".to_string())?;

    let tx_for_close = std::sync::Arc::clone(&done_tx_cell);
    let _id = win.listen("tauri://destroyed", move |_| {
        if let Ok(mut g) = tx_for_close.lock() {
            if let Some(sender) = g.take() {
                let _ = sender.send(Err("cancelled".to_string()));
            }
        }
    });

    let result = tokio::select! {
        _ = cancel_rx.changed() => Err("cancelled".to_string()),
        r = done_rx => r.unwrap_or_else(|_| Err("cancelled".to_string())),
    };

    let _ = win.close();
    drop(temp_session);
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
