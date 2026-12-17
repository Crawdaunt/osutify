pub mod collections;
pub mod cover;
pub mod discord;
pub mod i18n_tr;
pub mod identity;
pub mod library;
pub mod media_protocol;
pub mod oauth;
pub mod packs;
pub mod profile;
pub mod realm;
pub mod scan;
pub mod story;
pub mod taskbar;
pub mod updates;
pub mod watch;

use crate::discord::{DiscordPresence, TrackPresenceInput};
use crate::i18n_tr::tr;
use crate::identity::IdentityManager;
use crate::library::{LibraryManager, LibraryResponse};
use crate::media_protocol::{
    handle_media_request, path_to_media_url, start_local_media_server, MediaAllowlist,
};
use crate::packs::{download_from_pack, import_osz_file, unpack_osz, WantedMap};
use crate::profile::{fetch_beatmapset_preview, fetch_public_profile, OsuProfile, WebPreviewTrack};
use crate::story::StoryManager;
use crate::taskbar::{attach_taskbar_capsule, raise_topmost_no_activate, TaskbarProbeHandle};
use crate::updates::{check_latest_release, release_tag};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};
use tauri::menu::{CheckMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{
    AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, PhysicalPosition, PhysicalSize,
    Position, Size, State,
};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

const OWC_JSON: &str = include_str!("../owc.json");

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct OwcRow {
    pub year: i64,
    pub stage: String,
    #[serde(rename = "mod")]
    pub mod_name: String,
    pub slot: i64,
    #[serde(rename = "setId")]
    pub set_id: i64,
    #[serde(rename = "mapId")]
    pub map_id: i64,
    pub artist: String,
    pub title: String,
    pub mapper: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub custom: Option<bool>,
    #[serde(default)]
    pub downloadable: bool,
}

#[derive(Deserialize)]
struct OwcFile {
    packs: HashMap<String, String>,
    rows: Vec<OwcRow>,
}

static OWC_DATA: LazyLock<OwcFile> =
    LazyLock::new(|| serde_json::from_str(OWC_JSON).expect("valid embedded owc.json"));

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MediaState {
    #[serde(default = "default_label")]
    pub label: String,
    #[serde(default)]
    pub playing: bool,
    #[serde(default = "default_speed")]
    pub speed: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cover: Option<String>,
    #[serde(default = "default_volume")]
    pub volume: i32,
}

fn default_label() -> String {
    "osu!wave".to_string()
}
fn default_speed() -> String {
    "nm".to_string()
}
fn default_volume() -> i32 {
    40
}

impl Default for MediaState {
    fn default() -> Self {
        Self {
            label: default_label(),
            playing: false,
            speed: default_speed(),
            cover: None,
            volume: default_volume(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ViewMode {
    Full,
    Mini,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BarMode {
    Auto,
    Visible,
    Off,
}

struct WindowUiState {
    view: ViewMode,
    full_bounds: Option<(PhysicalPosition<i32>, PhysicalSize<u32>)>,
    hide_after_mini: bool,
    bar_mode: BarMode,
    pill_ready: bool,
    custom_cursor: bool,
    language: String,
    media: MediaState,
    tray_menu_key: String,
    bar_probe: Option<TaskbarProbeHandle>,
    shortcuts_by_key: HashMap<Shortcut, String>,
}

pub struct AppState {
    folders_config: PathBuf,
    cache_file: PathBuf,
    downloads_dir: PathBuf,
    roots: Mutex<Vec<String>>,
    allowlist: MediaAllowlist,
    library: Arc<LibraryManager>,
    story: Arc<StoryManager>,
    identity: IdentityManager,
    discord: DiscordPresence,
    ui: Mutex<WindowUiState>,
    mini_delay_ms: Arc<AtomicI32>,
    map_working: AtomicBool,
    profile_syncing: AtomicBool,
}

fn send_action(app: &AppHandle, id: &str, value: Value) {
    let _ = app.emit_to("main", "action", json!([id, value]));
}

fn default_osu_roots() -> Vec<String> {
    let mut out = Vec::new();
    if let Some(appdata) = std::env::var_os("APPDATA") {
        let lazer = PathBuf::from(appdata).join("osu");
        if lazer.exists() {
            out.push(lazer.to_string_lossy().to_string());
        }
    }
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        let stable = PathBuf::from(local).join("osu!").join("Songs");
        if stable.exists() {
            out.push(stable.to_string_lossy().to_string());
        }
    }
    for drive in ["C:\\osu!\\Songs", "D:\\osu!\\Songs", "E:\\osu!\\Songs"] {
        let p = PathBuf::from(drive);
        if p.exists() {
            let s = p.to_string_lossy().to_string();
            if !out.contains(&s) {
                out.push(s);
            }
        }
    }
    out
}

fn normalize_accelerator(combo: &str) -> String {
    combo
        .split('+')
        .map(|part| match part {
            "Left" => "ArrowLeft".to_string(),
            "Right" => "ArrowRight".to_string(),
            "Up" => "ArrowUp".to_string(),
            "Down" => "ArrowDown".to_string(),
            "MediaNextTrack" => "MediaTrackNext".to_string(),
            "MediaPreviousTrack" => "MediaTrackPrevious".to_string(),
            "VolumeMute" => "AudioVolumeMute".to_string(),
            "VolumeUp" => "AudioVolumeUp".to_string(),
            "VolumeDown" => "AudioVolumeDown".to_string(),
            "numdec" => "NumpadDecimal".to_string(),
            "numadd" => "NumpadAdd".to_string(),
            "numsub" => "NumpadSubtract".to_string(),
            "nummult" => "NumpadMultiply".to_string(),
            "numdiv" => "NumpadDivide".to_string(),
            other if other.starts_with("num") && other.len() == 4 => {
                format!("Numpad{}", &other[3..])
            }
            other => other.to_string(),
        })
        .collect::<Vec<_>>()
        .join("+")
}

fn guard_capsule_transition(app: &AppHandle) {
    if let Some(pill) = app.get_webview_window("pill") {
        if pill.is_visible().unwrap_or(false) {
            raise_topmost_no_activate(&pill);
            for ms in [35u64, 110, 220, 350, 520] {
                let handle = app.clone();
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(ms));
                    if let Some(p) = handle.get_webview_window("pill") {
                        if p.is_visible().unwrap_or(false) {
                            raise_topmost_no_activate(&p);
                        }
                    }
                });
            }
        }
    }
}

fn sync_bar(app: &AppHandle, state: &AppState) {
    let (should_show, pill_ready, payload, need_probe) = {
        let Ok(ui) = state.ui.lock() else {
            return;
        };
        let visible = ui.bar_mode == BarMode::Visible;
        let payload = json!({
            "label": ui.media.label,
            "playing": ui.media.playing,
            "speed": ui.media.speed,
            "cover": ui.media.cover,
            "volume": ui.media.volume,
            "customCursor": ui.custom_cursor,
            "language": ui.language,
        });
        (visible, ui.pill_ready, payload, ui.bar_probe.is_none())
    };

    if !should_show {
        if let Ok(mut ui) = state.ui.lock() {
            if let Some(probe) = ui.bar_probe.take() {
                probe.detach();
            }
        }
        if let Some(pill) = app.get_webview_window("pill") {
            let _ = pill.hide();
        }
        return;
    }

    if pill_ready {
        let _ = app.emit_to("pill", "media", payload);
        if need_probe {
            let probe = attach_taskbar_capsule(app.clone());
            if let Ok(mut ui) = state.ui.lock() {
                if ui.bar_mode == BarMode::Visible && ui.bar_probe.is_none() {
                    ui.bar_probe = Some(probe);
                } else {
                    probe.detach();
                }
            }
        }
    }
}

fn show_bar(app: &AppHandle, state: &AppState) {
    let is_off = state
        .ui
        .lock()
        .ok()
        .map(|u| u.bar_mode == BarMode::Off)
        .unwrap_or(false);
    if is_off {
        send_action(app, "taskbar", Value::Bool(true));
        return;
    }
    if let Ok(mut ui) = state.ui.lock() {
        ui.bar_mode = BarMode::Visible;
    }
    sync_bar(app, state);
    update_tray(app, state);
}

fn switch_mode(app: &AppHandle, state: &AppState, next: &str) {
    let Some(win) = app.get_webview_window("main") else {
        return;
    };
    if next == "bar" {
        show_bar(app, state);
        guard_capsule_transition(app);
        let _ = win.hide();
        return;
    }

    if win.is_minimized().unwrap_or(false) {
        let _ = win.unminimize();
    }

    let target_view = if next == "mini" {
        ViewMode::Mini
    } else {
        ViewMode::Full
    };

    let was_maximized = win.is_maximized().unwrap_or(false);

    let saved_bounds = {
        let Ok(mut ui) = state.ui.lock() else {
            return;
        };
        if ui.view == target_view {
            let _ = win.show();
            let _ = win.set_focus();
            if target_view == ViewMode::Mini {
                let _ = win.set_always_on_top(true);
            }
            return;
        }
        if ui.view == ViewMode::Full && !was_maximized {
            if let (Ok(pos), Ok(sz)) = (win.outer_position(), win.inner_size()) {
                ui.full_bounds = Some((pos, sz));
            }
        }
        ui.view = target_view;
        ui.full_bounds
    };

    if target_view == ViewMode::Mini && was_maximized {
        let _ = win.unmaximize();
    }

    let _ = win.set_min_size(Some(Size::Logical(LogicalSize::new(1.0, 1.0))));
    let _ = win.set_resizable(true);
    let _ = win.set_always_on_top(false);

    if target_view == ViewMode::Mini {
        let (wx, wy, ww, wh) = query_nearest_work_area_logical(app).unwrap_or((0.0, 0.0, 1920.0, 1040.0));
        let _ = win.set_size(Size::Logical(LogicalSize::new(420.0, 150.0)));
        let _ = win.set_position(Position::Logical(LogicalPosition::new(
            wx + ww - 438.0,
            wy + wh - 168.0,
        )));
        let _ = win.set_resizable(false);
    } else {
        if let Some((pos, sz)) = saved_bounds {
            let _ = win.set_size(Size::Physical(sz));
            let _ = win.set_position(Position::Physical(pos));
        } else {
            let _ = win.set_size(Size::Logical(LogicalSize::new(1160.0, 760.0)));
        }
        let _ = win.set_min_size(Some(Size::Logical(LogicalSize::new(820.0, 550.0))));
    }

    let _ = win.show();
    let _ = win.set_focus();
    if target_view == ViewMode::Mini {
        let _ = win.set_always_on_top(true);
    }
    send_action(app, "miniIdle", Value::Bool(false));
}

fn query_nearest_work_area_logical(app: &AppHandle) -> Option<(f64, f64, f64, f64)> {
    let mon = app.primary_monitor().ok().flatten()?;
    let scale = mon.scale_factor().max(0.5);
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::RECT;
        use windows::Win32::UI::WindowsAndMessaging::{
            SystemParametersInfoW, SPI_GETWORKAREA, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
        };
        unsafe {
            let mut rc = RECT::default();
            if SystemParametersInfoW(
                SPI_GETWORKAREA,
                0,
                Some(&mut rc as *mut _ as *mut _),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )
            .is_ok()
            {
                return Some((
                    (rc.left as f64) / scale,
                    (rc.top as f64) / scale,
                    ((rc.right - rc.left) as f64) / scale,
                    ((rc.bottom - rc.top) as f64) / scale,
                ));
            }
        }
    }
    let pos = mon.position();
    let sz = mon.size();
    Some((
        (pos.x as f64) / scale,
        (pos.y as f64) / scale,
        (sz.width as f64) / scale,
        ((sz.height as f64) / scale - 48.0).max(200.0),
    ))
}

fn run_shortcut_action(app: &AppHandle, state: &AppState, id: &str) {
    match id {
        "bar" => {
            let is_vis = state
                .ui
                .lock()
                .ok()
                .map(|u| u.bar_mode == BarMode::Visible)
                .unwrap_or(false);
            if is_vis {
                send_action(app, "taskbar", Value::Bool(false));
            } else {
                show_bar(app, state);
            }
        }
        "mini" => {
            let Some(win) = app.get_webview_window("main") else {
                return;
            };
            let visible = win.is_visible().unwrap_or(false) && !win.is_minimized().unwrap_or(false);
            let mut hide_now = false;
            let mut go_full = false;
            if let Ok(mut ui) = state.ui.lock() {
                if ui.view == ViewMode::Mini && visible {
                    if ui.hide_after_mini {
                        hide_now = true;
                    } else {
                        go_full = true;
                    }
                } else {
                    ui.hide_after_mini = !visible;
                }
            }
            if hide_now {
                guard_capsule_transition(app);
                let _ = win.hide();
            } else if go_full {
                switch_mode(app, state, "full");
            } else {
                switch_mode(app, state, "mini");
            }
        }
        "full" => switch_mode(app, state, "full"),
        other => send_action(app, other, Value::Null),
    }
}

fn update_tray(app: &AppHandle, state: &AppState) {
    let (label, playing, speed, bar_visible, lang) = {
        let Ok(mut ui) = state.ui.lock() else {
            return;
        };
        let bar_vis = ui.bar_mode == BarMode::Visible;
        let key = format!(
            "{}|{}|{}|{}|{}",
            ui.media.label, ui.media.playing, ui.media.speed, bar_vis, ui.language
        );
        if key == ui.tray_menu_key {
            return;
        }
        ui.tray_menu_key = key;
        (
            ui.media.label.clone(),
            ui.media.playing,
            ui.media.speed.clone(),
            bar_vis,
            ui.language.clone(),
        )
    };

    send_action(app, "barState", Value::Bool(bar_visible));

    let Some(tray) = app.tray_by_id("main-tray") else {
        return;
    };
    let _ = tray.set_tooltip(Some(&label));

    if let Ok(menu) = build_tray_menu(app, &lang, &label, playing, &speed, bar_visible) {
        let _ = tray.set_menu(Some(menu));
    }
}

fn build_tray_menu(
    app: &AppHandle,
    lang: &str,
    label: &str,
    playing: bool,
    speed: &str,
    bar_visible: bool,
) -> tauri::Result<Menu<tauri::Wry>> {
    let header = MenuItem::with_id(app, "hdr", label, false, None::<&str>)?;
    let prev = MenuItem::with_id(app, "act:prev", tr(lang, "Назад"), true, None::<&str>)?;
    let play = MenuItem::with_id(
        app,
        "act:play",
        tr(lang, if playing { "Пауза" } else { "Играть" }),
        true,
        None::<&str>,
    )?;
    let next = MenuItem::with_id(app, "act:next", tr(lang, "Дальше"), true, None::<&str>)?;
    let sep1 = PredefinedMenuItem::separator(app)?;

    let cur_spd = if speed.is_empty() { "nm" } else { speed };
    let ht = CheckMenuItem::with_id(
        app,
        "act:ht",
        tr(lang, "HT   ×0,75"),
        true,
        cur_spd == "ht",
        None::<&str>,
    )?;
    let nm = CheckMenuItem::with_id(
        app,
        "act:nm",
        tr(lang, "Обычная   ×1"),
        true,
        cur_spd == "nm",
        None::<&str>,
    )?;
    let dt = CheckMenuItem::with_id(
        app,
        "act:dt",
        tr(lang, "DT   ×1,5"),
        true,
        cur_spd == "dt",
        None::<&str>,
    )?;
    let nc = CheckMenuItem::with_id(
        app,
        "act:nc",
        tr(lang, "NC   ×1,5"),
        true,
        cur_spd == "nc",
        None::<&str>,
    )?;
    let sep2 = PredefinedMenuItem::separator(app)?;

    let lib = MenuItem::with_id(app, "mode:full", tr(lang, "Библиотека"), true, None::<&str>)?;
    let mini = MenuItem::with_id(
        app,
        "mode:mini",
        tr(lang, "Мини-плеер"),
        true,
        None::<&str>,
    )?;
    let toggle_bar = if bar_visible {
        MenuItem::with_id(
            app,
            "bar:hide",
            tr(lang, "Скрыть с панели задач"),
            true,
            None::<&str>,
        )?
    } else {
        MenuItem::with_id(
            app,
            "bar:show",
            tr(lang, "Показать на панели задач"),
            true,
            None::<&str>,
        )?
    };
    let only_bar = MenuItem::with_id(
        app,
        "mode:bar",
        tr(lang, "Оставить только капсулу"),
        true,
        None::<&str>,
    )?;
    let sep3 = PredefinedMenuItem::separator(app)?;
    let quit = MenuItem::with_id(app, "app:quit", tr(lang, "Выход"), true, None::<&str>)?;

    Menu::with_items(
        app,
        &[
            &header,
            &prev,
            &play,
            &next,
            &sep1,
            &ht,
            &nm,
            &dt,
            &nc,
            &sep2,
            &lib,
            &mini,
            &toggle_bar,
            &only_bar,
            &sep3,
            &quit,
        ],
    )
}

fn spawn_mini_hover_watcher(app: AppHandle) {
    std::thread::spawn(move || {
        let mut outside_since = Instant::now();
        let mut is_idle = false;
        loop {
            std::thread::sleep(Duration::from_millis(75));
            let Some(state) = app.try_state::<AppState>() else {
                continue;
            };
            let delay_ms = state.mini_delay_ms.load(Ordering::Relaxed);
            let in_mini = state
                .ui
                .lock()
                .ok()
                .map(|u| u.view == ViewMode::Mini)
                .unwrap_or(false);
            let Some(win) = app.get_webview_window("main") else {
                break;
            };
            let vis = win.is_visible().unwrap_or(false) && !win.is_minimized().unwrap_or(false);
            if !in_mini || !vis || delay_ms < 0 {
                if is_idle {
                    is_idle = false;
                    send_action(&app, "miniIdle", Value::Bool(false));
                }
                outside_since = Instant::now();
                continue;
            }

            let over = is_cursor_over_window(&win);
            if over {
                outside_since = Instant::now();
            }
            let next_idle =
                !over && outside_since.elapsed() >= Duration::from_millis(delay_ms as u64);
            if next_idle != is_idle {
                is_idle = next_idle;
                send_action(&app, "miniIdle", Value::Bool(is_idle));
            }
        }
    });
}

fn is_cursor_over_window(win: &tauri::WebviewWindow) -> bool {
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::POINT;
        use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;
        let (Ok(pos), Ok(sz)) = (win.outer_position(), win.outer_size()) else {
            return false;
        };
        unsafe {
            let mut pt = POINT::default();
            if GetCursorPos(&mut pt).is_ok() {
                return pt.x >= pos.x
                    && pt.x < pos.x + (sz.width as i32)
                    && pt.y >= pos.y
                    && pt.y < pos.y + (sz.height as i32);
            }
        }
    }
    false
}

// ======================= TAURI IPC COMMANDS =======================

#[tauri::command]
async fn cmd_setup(
    app: AppHandle,
    state: State<'_, AppState>,
    lang: String,
    bindings: Option<HashMap<String, String>>,
) -> Result<Vec<String>, String> {
    let _ = app.global_shortcut().unregister_all();
    let mut new_map: HashMap<Shortcut, String> = HashMap::new();
    let mut failed = Vec::new();

    const IDS: &[&str] = &[
        "play", "prev", "next", "ht", "nm", "dt", "nc", "mini", "bar", "full",
    ];
    if let Some(bmap) = bindings {
        for &id in IDS {
            let Some(combo) = bmap.get(id).filter(|s| !s.is_empty()) else {
                continue;
            };
            let norm = normalize_accelerator(combo);
            match norm.parse::<Shortcut>() {
                Ok(sc) if !new_map.contains_key(&sc) => {
                    if app.global_shortcut().register(sc).is_ok() {
                        new_map.insert(sc, id.to_string());
                    } else {
                        failed.push(id.to_string());
                    }
                }
                _ => failed.push(id.to_string()),
            }
        }
    }

    if let Ok(mut ui) = state.ui.lock() {
        ui.language = if matches!(lang.as_str(), "ru" | "en" | "ja") {
            lang
        } else {
            "en".to_string()
        };
        ui.shortcuts_by_key = new_map;
        ui.tray_menu_key.clear();
    }

    sync_bar(&app, &state);
    update_tray(&app, &state);
    Ok(failed)
}

#[tauri::command]
async fn cmd_library(
    state: State<'_, AppState>,
    action: Option<Value>,
) -> Result<Option<LibraryResponse>, String> {
    let lang = state
        .ui
        .lock()
        .ok()
        .map(|u| u.language.clone())
        .unwrap_or_else(|| "en".to_string());

    let act_str = action.as_ref().and_then(|v| v.as_str()).map(|s| s.to_string());
    let act_idx = action.as_ref().and_then(|v| v.as_u64()).map(|n| n as usize);

    if act_str.as_deref() == Some("add") {
        let title = tr(&lang, "Папка Songs или папка с client.realm").to_string();
        let picked = tokio::task::spawn_blocking(move || {
            rfd::FileDialog::new().set_title(&title).pick_folder()
        })
        .await
        .map_err(|e| e.to_string())?;
        let Some(folder) = picked else {
            return Ok(None);
        };
        let folder_s = folder.to_string_lossy().to_string();
        if let Ok(mut roots) = state.roots.lock() {
            if !roots.contains(&folder_s) {
                roots.push(folder_s);
            }
        }
    } else if let Some(idx) = act_idx {
        if let Ok(mut roots) = state.roots.lock() {
            if idx < roots.len() {
                roots.remove(idx);
            }
        }
    }

    let visible_roots = state
        .roots
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default();

    if act_str.as_deref() != Some("auto") && act_str.as_deref() != Some("cache") {
        if let Some(parent) = state.folders_config.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json_s) = serde_json::to_string(&visible_roots) {
            let _ = std::fs::write(&state.folders_config, json_s);
        }
    }

    let mut source_roots = visible_roots.clone();
    if state.downloads_dir.exists() {
        let dl_s = state.downloads_dir.to_string_lossy().to_string();
        if !source_roots.contains(&dl_s) {
            source_roots.push(dl_s);
        }
    }

    let lib = Arc::clone(&state.library);
    let cache_file = state.cache_file.clone();
    let downloads_dir = state.downloads_dir.clone();

    if act_str.as_deref() == Some("cache") {
        let restored = tokio::task::spawn_blocking(move || {
            lib.restore(&source_roots, &visible_roots, &cache_file, &downloads_dir)
        })
        .await
        .map_err(|e| e.to_string())?;
        return Ok(restored);
    }

    let is_auto = matches!(act_str.as_deref(), Some("auto") | Some("install"));
    let updated_dl = if act_str.as_deref() == Some("install") {
        Some(state.downloads_dir.to_string_lossy().to_string())
    } else {
        None
    };

    let refreshed = tokio::task::spawn_blocking(move || {
        let res = lib.refresh(
            &source_roots,
            &visible_roots,
            is_auto,
            updated_dl.as_deref(),
            &downloads_dir,
        );
        if let Some(ref snap) = res {
            if snap.errors.is_empty() {
                let _ = lib.save(&source_roots, &cache_file);
            }
        }
        res
    })
    .await
    .map_err(|e| e.to_string())?;

    Ok(refreshed)
}

#[tauri::command]
async fn cmd_updates(app: AppHandle, action: String) -> Result<Value, String> {
    let ver = app.package_info().version.to_string();
    match action.as_str() {
        "version" => Ok(Value::String(release_tag(&ver))),
        "check" => {
            let res = check_latest_release(&ver).await;
            serde_json::to_value(res).map_err(|e| e.to_string())
        }
        "open" => {
            let _ = open::that("https://github.com/Crawdaunt/osutify/releases/latest");
            Ok(Value::Bool(true))
        }
        _ => Ok(Value::Null),
    }
}

#[tauri::command]
async fn cmd_catalogue() -> Vec<OwcRow> {
    OWC_DATA
        .rows
        .iter()
        .map(|r| {
            let key = format!("{} {}", r.year, r.stage);
            let mut row = r.clone();
            row.downloadable = OWC_DATA.packs.contains_key(&key);
            row
        })
        .collect()
}

#[tauri::command]
async fn cmd_profile(state: State<'_, AppState>, key: String) -> Result<Option<OsuProfile>, String> {
    if key.len() > 200 {
        return Ok(None);
    }
    if state
        .profile_syncing
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Ok(None);
    }
    let res = fetch_public_profile(&key).await.ok();
    state.profile_syncing.store(false, Ordering::SeqCst);
    Ok(res)
}

#[tauri::command]
async fn cmd_identity(
    app: AppHandle,
    state: State<'_, AppState>,
    action: String,
    value: Option<Value>,
) -> Result<Value, String> {
    Ok(state.identity.handle(&app, &action, value).await)
}

#[tauri::command]
async fn cmd_save_cover(
    state: State<'_, AppState>,
    audio: String,
    cover: String,
) -> Result<String, String> {
    let track = state.library.get_track(&audio);
    let lang = state
        .ui
        .lock()
        .ok()
        .map(|u| u.language.clone())
        .unwrap_or_else(|| "en".to_string());
    let title = tr(&lang, "Сохранить оригинал").to_string();
    let res = tokio::task::spawn_blocking(move || {
        crate::cover::save_original_cover(track.as_ref(), &cover, &title)
    })
    .await
    .map_err(|_| "error".to_string())?;
    Ok(res.to_string())
}

#[tauri::command]
async fn cmd_story(
    state: State<'_, AppState>,
    audio: String,
    load: Option<bool>,
) -> Result<Value, String> {
    let Some(track) = state.library.get_track(&audio) else {
        return Ok(Value::Null);
    };
    let should_load = load == Some(true);
    let story = Arc::clone(&state.story);
    tokio::task::spawn_blocking(move || Ok(story.get(&track, should_load).unwrap_or(Value::Null)))
        .await
        .unwrap_or(Ok(Value::Null))
}

#[tauri::command]
async fn cmd_map(
    state: State<'_, AppState>,
    action: String,
    id: Option<i64>,
) -> Result<Value, String> {
    if action == "set" {
        if let Some(set_id) = id.filter(|&n| n > 0) {
            let _ = open::that(format!("https://osu.ppy.sh/beatmapsets/{set_id}"));
            return Ok(Value::Bool(true));
        }
        return Ok(Value::Null);
    }

    let row = id.and_then(|mid| OWC_DATA.rows.iter().find(|r| r.map_id == mid));

    if action == "site" {
        if let Some(t) = row {
            let _ = open::that(format!(
                "https://osu.ppy.sh/beatmapsets/{}#osu/{}",
                t.set_id, t.map_id
            ));
            return Ok(Value::Bool(true));
        }
        return Ok(Value::Null);
    }

    if action == "folder" {
        if state.downloads_dir.exists() {
            let _ = open::that(&state.downloads_dir);
        }
        return Ok(Value::Bool(true));
    }

    if state
        .map_working
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Ok(Value::String("busy".to_string()));
    }

    let downloads_dir = state.downloads_dir.clone();
    let lang = state
        .ui
        .lock()
        .ok()
        .map(|u| u.language.clone())
        .unwrap_or_else(|| "en".to_string());

    let result: Value = async {
        if action == "import" {
            let title = tr(&lang, "Импорт карты").to_string();
            let picked = tokio::task::spawn_blocking(move || {
                rfd::FileDialog::new()
                    .set_title(&title)
                    .add_filter("osu! (.osz)", &["osz"])
                    .pick_file()
            })
            .await
            .ok()
            .flatten();
            let Some(path) = picked else {
                return Value::Null;
            };
            match tokio::task::spawn_blocking(move || import_osz_file(&path, &downloads_dir)).await
            {
                Ok(Ok(set_id)) => Value::from(set_id),
                _ => Value::String("unavailable".to_string()),
            }
        } else if action == "download" {
            let Some(t) = row else {
                return Value::String("unavailable".to_string());
            };
            let key = format!("{} {}", t.year, t.stage);
            let Some(pack_url) = OWC_DATA.packs.get(&key).cloned() else {
                return Value::String("unavailable".to_string());
            };
            let wanted = WantedMap {
                set_id: t.set_id,
                map_id: t.map_id,
            };
            let Ok(bytes) = download_from_pack(&pack_url, t.set_id).await else {
                return Value::String("unavailable".to_string());
            };
            match tokio::task::spawn_blocking(move || {
                unpack_osz(&bytes, &downloads_dir, Some(&wanted))
            })
            .await
            {
                Ok(Ok(set_id)) => Value::from(set_id),
                _ => Value::String("unavailable".to_string()),
            }
        } else {
            Value::String("unavailable".to_string())
        }
    }
    .await;

    state.map_working.store(false, Ordering::SeqCst);
    Ok(result)
}

#[tauri::command]
async fn cmd_wallpaper(state: State<'_, AppState>) -> Result<Option<String>, String> {
    let lang = state
        .ui
        .lock()
        .ok()
        .map(|u| u.language.clone())
        .unwrap_or_else(|| "en".to_string());
    let title = tr(&lang, "Фон мини-плеера").to_string();
    let filter_name = tr(&lang, "Изображения").to_string();
    let picked = tokio::task::spawn_blocking(move || {
        rfd::FileDialog::new()
            .set_title(&title)
            .add_filter(&filter_name, &["png", "jpg", "jpeg", "webp"])
            .pick_file()
    })
    .await
    .map_err(|e| e.to_string())?;

    let Some(file) = picked else {
        return Ok(None);
    };
    state.allowlist.allow_file(&file);
    Ok(Some(path_to_media_url(&file)))
}

#[tauri::command]
async fn cmd_preview(id: String) -> Option<WebPreviewTrack> {
    fetch_beatmapset_preview(&id).await
}

#[tauri::command]
async fn cmd_status(app: AppHandle, state: State<'_, AppState>, mut media: MediaState) -> Result<(), String> {
    media.label = media.label.chars().take(120).collect();
    if media.label.is_empty() {
        media.label = "osu!wave".to_string();
    }
    if let Ok(mut ui) = state.ui.lock() {
        if media.playing && ui.bar_mode == BarMode::Auto {
            ui.bar_mode = BarMode::Visible;
        }
        ui.media = media;
    }
    sync_bar(&app, &state);
    update_tray(&app, &state);
    Ok(())
}

#[tauri::command]
async fn cmd_discord(state: State<'_, AppState>, track: Option<TrackPresenceInput>) -> Result<(), String> {
    state.discord.update(track);
    Ok(())
}

#[tauri::command]
async fn cmd_appearance(app: AppHandle, state: State<'_, AppState>, enabled: bool, cursor: bool) -> Result<(), String> {
    if let Ok(mut ui) = state.ui.lock() {
        ui.custom_cursor = cursor;
        if !enabled {
            ui.bar_mode = BarMode::Off;
        } else if ui.bar_mode == BarMode::Off {
            ui.bar_mode = BarMode::Visible;
        }
    }
    sync_bar(&app, &state);
    update_tray(&app, &state);
    Ok(())
}

#[tauri::command]
async fn cmd_mini_delay(state: State<'_, AppState>, ms: i32) -> Result<(), String> {
    if (-1..=10000).contains(&ms) {
        state.mini_delay_ms.store(ms, Ordering::Relaxed);
    }
    Ok(())
}

#[tauri::command]
async fn cmd_window(app: AppHandle, state: State<'_, AppState>, cmd: String) -> Result<(), String> {
    match cmd.as_str() {
        "telegram" => {
            let _ = open::that("https://t.me/osuwave");
        }
        "drag" => {
            if let Some(win) = app.get_webview_window("main") {
                let _ = win.start_dragging();
            }
        }
        "max" => {
            let is_mini = state
                .ui
                .lock()
                .ok()
                .map(|u| u.view == ViewMode::Mini)
                .unwrap_or(false);
            if !is_mini {
                if let Some(win) = app.get_webview_window("main") {
                    if win.is_maximized().unwrap_or(false) {
                        let _ = win.unmaximize();
                    } else {
                        let _ = win.maximize();
                    }
                }
            }
        }
        "mini" => {
            let next = state
                .ui
                .lock()
                .ok()
                .map(|u| if u.view == ViewMode::Mini { "full" } else { "mini" })
                .unwrap_or("mini");
            switch_mode(&app, &state, next);
        }
        "bar" | "full" => switch_mode(&app, &state, &cmd),
        "hide" => {
            if let Some(win) = app.get_webview_window("main") {
                guard_capsule_transition(&app);
                let _ = win.hide();
            }
        }
        "toggleBar" => run_shortcut_action(&app, &state, "bar"),
        "min" => {
            if let Some(win) = app.get_webview_window("main") {
                guard_capsule_transition(&app);
                let _ = win.minimize();
            }
        }
        "quit" => {
            state.discord.stop();
            state.identity.cancel_pending();
            state.story.clear();
            app.exit(0);
        }
        _ => {}
    }
    Ok(())
}

#[tauri::command]
async fn cmd_pill_ready(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    if let Ok(mut ui) = state.ui.lock() {
        ui.pill_ready = true;
    }
    sync_bar(&app, &state);
    Ok(())
}

#[tauri::command]
async fn cmd_pill_action(
    app: AppHandle,
    state: State<'_, AppState>,
    id: String,
    value: Option<i32>,
) -> Result<(), String> {
    match id.as_str() {
        "play" | "prev" | "next" => send_action(&app, &id, Value::Null),
        "volume" => {
            if let Some(v) = value.filter(|v| (0..=100).contains(v)) {
                send_action(&app, "volume", Value::from(v));
            }
        }
        "full" | "mini" => switch_mode(&app, &state, &id),
        "hide" => send_action(&app, "taskbar", Value::Bool(false)),
        "menu" => {
            switch_mode(&app, &state, "mini");
        }
        _ => {}
    }
    Ok(())
}

// ======================= APPLICATION ENTRYPOINT =======================

pub fn run() {
    let allowlist = MediaAllowlist::new();
    let allowlist_for_proto = allowlist.clone();

    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(state) = app.try_state::<AppState>() {
                switch_mode(app, &state, "full");
            }
        }))
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, shortcut, event| {
                    if event.state != ShortcutState::Pressed {
                        return;
                    }
                    let Some(state) = app.try_state::<AppState>() else {
                        return;
                    };
                    let action_id = state
                        .ui
                        .lock()
                        .ok()
                        .and_then(|u| u.shortcuts_by_key.get(shortcut).cloned());
                    if let Some(id) = action_id {
                        run_shortcut_action(app, &state, &id);
                    }
                })
                .build(),
        )
        .register_uri_scheme_protocol("wmedia", move |_ctx, request| {
            handle_media_request(&allowlist_for_proto, request)
        })
        .setup(move |app| {
            let _ = start_local_media_server(allowlist.clone());
            let handle = app.handle().clone();
            let user_data_dir = app
                .path()
                .app_data_dir()
                .unwrap_or_else(|_| std::env::temp_dir().join("osu-wave-rs"));
            let _ = std::fs::create_dir_all(&user_data_dir);

            let folders_config = user_data_dir.join("folders.json");
            let cache_file = user_data_dir.join("library-v2.json");
            let downloads_dir = user_data_dir.join("OWC");

            let initial_roots: Vec<String> = std::fs::read_to_string(&folders_config)
                .ok()
                .and_then(|s| serde_json::from_str(&s).ok())
                .unwrap_or_else(default_osu_roots);

            let sync_handle = handle.clone();
            let library = Arc::new(LibraryManager::new(
                allowlist.clone(),
                Arc::new(move || {
                    send_action(&sync_handle, "sync", Value::Null);
                }),
            ));

            let discord_handle = handle.clone();
            let discord = DiscordPresence::new(
                "1582377552784261264",
                Arc::new(move |st| {
                    send_action(&discord_handle, "discordState", Value::String(st.to_string()));
                }),
            );

            let app_state = AppState {
                folders_config,
                cache_file,
                downloads_dir,
                roots: Mutex::new(initial_roots),
                allowlist: allowlist.clone(),
                library,
                story: Arc::new(StoryManager::new(allowlist.clone())),
                identity: IdentityManager::new(user_data_dir),
                discord,
                ui: Mutex::new(WindowUiState {
                    view: ViewMode::Full,
                    full_bounds: None,
                    hide_after_mini: false,
                    bar_mode: BarMode::Auto,
                    pill_ready: false,
                    custom_cursor: true,
                    language: "en".to_string(),
                    media: MediaState::default(),
                    tray_menu_key: String::new(),
                    bar_probe: None,
                    shortcuts_by_key: HashMap::new(),
                }),
                mini_delay_ms: Arc::new(AtomicI32::new(1600)),
                map_working: AtomicBool::new(false),
                profile_syncing: AtomicBool::new(false),
            };
            app.manage(app_state);

            // System Tray setup
            let mut tray_builder = TrayIconBuilder::with_id("main-tray")
                .tooltip("osu!wave")
                .show_menu_on_left_click(false)
                .on_menu_event(|app, event| {
                    let Some(state) = app.try_state::<AppState>() else {
                        return;
                    };
                    let id = event.id().as_ref();
                    if let Some(act) = id.strip_prefix("act:") {
                        send_action(app, act, Value::Null);
                    } else if let Some(m) = id.strip_prefix("mode:") {
                        switch_mode(app, &state, m);
                    } else if id == "bar:hide" {
                        send_action(app, "taskbar", Value::Bool(false));
                    } else if id == "bar:show" {
                        show_bar(app, &state);
                    } else if id == "app:quit" {
                        state.discord.stop();
                        state.identity.cancel_pending();
                        state.story.clear();
                        app.exit(0);
                    }
                })
                .on_tray_icon_event(|tray, event| {
                    if let TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } = event
                    {
                        let app = tray.app_handle();
                        let Some(state) = app.try_state::<AppState>() else {
                            return;
                        };
                        let Some(win) = app.get_webview_window("main") else {
                            return;
                        };
                        let vis = win.is_visible().unwrap_or(false)
                            && !win.is_minimized().unwrap_or(false);
                        let is_full = state
                            .ui
                            .lock()
                            .ok()
                            .map(|u| u.view == ViewMode::Full)
                            .unwrap_or(true);
                        switch_mode(app, &state, if vis && is_full { "mini" } else { "full" });
                    }
                });

            if let Some(icon) = app.default_window_icon().cloned() {
                tray_builder = tray_builder.icon(icon);
            }
            let _ = tray_builder.build(app)?;

            if let Some(st) = app.try_state::<AppState>() {
                update_tray(&handle, &st);
            }
            spawn_mini_hover_watcher(handle);
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            cmd_setup,
            cmd_library,
            cmd_updates,
            cmd_catalogue,
            cmd_profile,
            cmd_identity,
            cmd_save_cover,
            cmd_story,
            cmd_map,
            cmd_wallpaper,
            cmd_preview,
            cmd_status,
            cmd_discord,
            cmd_appearance,
            cmd_mini_delay,
            cmd_window,
            cmd_pill_ready,
            cmd_pill_action,
        ])
        .run(tauri::generate_context!())
        .expect("error while running osu!wave");
}

// ======================= UNIT & INTEGRATION TESTS =======================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::discord::{activity_for, clean_discord_text, TrackPresenceInput};
    use crate::media_protocol::{media_url_to_path, path_to_media_url};
    use crate::packs::unpack_osz;
    use crate::profile::{normalize_user_key, parse_profile_html};
    use crate::scan::scan_roots;
    use crate::taskbar::{content_box, placement, CapsuleRect, DipRect};
    use crate::updates::{compare_release, extract_notes, release_tag, GithubAsset, GithubRelease};
    use md5::{Digest as _, Md5};
    use std::io::Write;

    #[test]
    fn test_release_tag_and_comparison() {
        let tags: Vec<String> = ["1.0.0", "1.1.0", "1.2.0", "1.9.0", "1.10.0", "2.0.0", "2.1.0"]
            .iter()
            .map(|v| release_tag(v))
            .collect();
        assert_eq!(
            tags,
            vec!["v1.0", "v1.01", "v1.02", "v1.09", "v1.10", "v2.0", "v2.01"]
        );

        let asset = GithubAsset {
            id: Some(42),
            name: "osu-wave.exe".to_string(),
            state: "uploaded".to_string(),
            created_at: Some("2026-12-16T09:00:00Z".to_string()),
            digest: Some(format!("sha256:{}", "1".repeat(64))),
        };
        let rel = GithubRelease {
            tag_name: Some("v1.10".to_string()),
            draft: false,
            prerelease: false,
            body: Some("## What's new\n- **Fast** [Rust](https://example.com) engine\n## Что нового\n- Коллекции".to_string()),
            assets: Some(vec![asset]),
        };
        let res = compare_release(&rel, "1.9.0");
        assert_eq!(res.status, "available");
        assert_eq!(res.tag.as_deref(), Some("v1.10"));

        let notes = extract_notes(rel.body.as_deref());
        assert_eq!(notes.get("en").unwrap(), &vec!["Fast Rust engine".to_string()]);
        assert_eq!(notes.get("ru").unwrap(), &vec!["Коллекции".to_string()]);
    }

    #[test]
    fn test_media_url_roundtrip_with_special_chars() {
        let p = PathBuf::from(r"C:\Users\Player\Songs\12345 Artist - Test #1 [Hard]\фон #2.mp3");
        let url = path_to_media_url(&p);
        assert!(url.starts_with("http://wmedia.localhost/f/"));
        assert!(url.ends_with(".mp3"));
        assert_eq!(media_url_to_path(&url).unwrap(), p);
    }

    fn write_stable_collection_db(dir: &std::path::Path, rows: &[(&str, &[&str])]) {
        let mut out = Vec::new();
        out.extend_from_slice(&20250808i32.to_le_bytes());
        out.extend_from_slice(&(rows.len() as i32).to_le_bytes());
        let push_str = |buf: &mut Vec<u8>, s: &str| {
            buf.push(0x0b);
            let mut n = s.len();
            while n >= 128 {
                buf.push(((n & 0x7f) as u8) | 0x80);
                n >>= 7;
            }
            buf.push(n as u8);
            buf.extend_from_slice(s.as_bytes());
        };
        for (name, hashes) in rows {
            push_str(&mut out, name);
            out.extend_from_slice(&(hashes.len() as i32).to_le_bytes());
            for h in *hashes {
                push_str(&mut out, h);
            }
        }
        std::fs::write(dir.join("collection.db"), out).unwrap();
    }

    #[test]
    fn test_stable_scan_and_collections() {
        let tmp = tempfile::tempdir().unwrap();
        let songs = tmp.path().join("Songs");
        let map_dir = songs.join("123 Test");
        std::fs::create_dir_all(&map_dir).unwrap();
        std::fs::write(map_dir.join("a.mp3"), b"mp3").unwrap();
        std::fs::write(map_dir.join("b.ogg"), b"ogg").unwrap();
        std::fs::write(map_dir.join("фон.jpg"), b"jpg").unwrap();
        std::fs::write(songs.join("outside.mp3"), b"outside").unwrap();

        let mk_osu = |name: &str, audio: &str| -> String {
            let body = format!(
                "\u{feff}osu file format v14\r\n[General]\r\nAudioFilename: {audio}\r\n[Metadata]\r\nTitle:Звук\r\nArtist:Artist\r\nCreator:mapper\r\nBeatmapSetID:123\r\nBeatmapID:456\r\n[Events]\r\n0,0,\"фон.jpg\",0,0\r\n"
            );
            std::fs::write(map_dir.join(format!("{name}.osu")), body.as_bytes()).unwrap();
            hex::encode(Md5::digest(body.as_bytes()))
        };

        let h1 = mk_osu("01", "a.mp3");
        let h2 = mk_osu("02", "a.mp3");
        let h3 = mk_osu("03", "b.ogg");
        let _ = mk_osu("04", "../outside.mp3"); // must be rejected

        write_stable_collection_db(
            tmp.path(),
            &[
                ("Favorites", &[&h3, &h2.to_ascii_uppercase(), &h1, &"e".repeat(32)]),
                ("Empty", &[]),
            ],
        );

        let res = scan_roots(&[tmp.path().to_path_buf(), songs.clone()]);
        assert!(res.errors.is_empty());
        assert!(res.warnings.is_empty());
        assert_eq!(res.tracks.len(), 2);
        assert_eq!(res.tracks[0].title, "Звук");
        assert_eq!(res.tracks[0].set_id, Some(123));

        assert_eq!(res.collections.len(), 2);
        assert_eq!(res.collections[0].name, "Favorites");
        assert_eq!(res.collections[0].missing, 1);
        assert_eq!(res.collections[0].songs.len(), 2);

        // Damaged collection.db produces a warning without losing tracks
        std::fs::write(
            tmp.path().join("collection.db"),
            [1u8, 0, 0, 0, 1, 0, 0, 0, 11, 255, 255, 255, 255, 255],
        )
        .unwrap();
        let damaged = scan_roots(&[songs]);
        assert_eq!(damaged.warnings.len(), 1);
        assert_eq!(damaged.tracks.len(), 2);
    }

    /// Minimal Realm `T-DB` binary builder to test our pure-Rust `client.realm` scanner end-to-end!
    struct SyntheticRealmBuilder {
        buf: Vec<u8>,
    }

    impl SyntheticRealmBuilder {
        fn new() -> Self {
            Self {
                buf: vec![0u8; 24], // reserve 24-byte T-DB header
            }
        }

        fn push_node(
            &mut self,
            is_inner: bool,
            has_refs: bool,
            context: bool,
            wtype: u8,
            width_val: usize,
            size: usize,
            payload: &[u8],
        ) -> u64 {
            while self.buf.len() % 8 != 0 {
                self.buf.push(0);
            }
            let offset = self.buf.len() as u64;
            let mut w_code = 0u8;
            let mut v = width_val;
            while v > 0 {
                w_code += 1;
                v >>= 1;
            }
            let flags = ((is_inner as u8) << 7)
                | ((has_refs as u8) << 6)
                | ((context as u8) << 5)
                | ((wtype & 3) << 3)
                | (w_code & 7);
            let mut hdr = [b'A', b'A', b'A', b'A', flags, 0, 0, 0];
            hdr[5] = ((size >> 16) & 0xff) as u8;
            hdr[6] = ((size >> 8) & 0xff) as u8;
            hdr[7] = (size & 0xff) as u8;
            self.buf.extend_from_slice(&hdr);
            self.buf.extend_from_slice(payload);
            while self.buf.len() % 8 != 0 {
                self.buf.push(0);
            }
            offset
        }

        fn push_i64_array(&mut self, has_refs: bool, values: &[i64]) -> u64 {
            let mut payload = Vec::with_capacity(values.len() * 8);
            for &v in values {
                payload.extend_from_slice(&v.to_le_bytes());
            }
            // wtype_Bits (0), width 64 -> w_code = 7
            self.push_node(false, has_refs, false, 0, 64, values.len(), &payload)
        }

        fn push_short_strings(&mut self, strings: &[Option<&str>]) -> u64 {
            // Fixed width = 64 bytes per string (wtype_Multiply = 1, width = 64)
            let w = 64usize;
            let mut payload = Vec::with_capacity(strings.len() * w);
            for opt in strings {
                let mut block = [0u8; 64];
                match opt {
                    Some(s) => {
                        let b = s.as_bytes();
                        assert!(b.len() < w);
                        block[..b.len()].copy_from_slice(b);
                        block[w - 1] = ((w - 1) - b.len()) as u8;
                    }
                    None => {
                        block[w - 1] = w as u8;
                    }
                }
                payload.extend_from_slice(&block);
            }
            self.push_node(false, false, false, 1, w, strings.len(), &payload)
        }

        fn push_long_strings(&mut self, strings: &[&str]) -> u64 {
            // ArraySmallBlobs (has_refs = true, context = false) for strings >= 64 bytes (e.g. 64-char SHA256!)
            let mut offsets = Vec::with_capacity(strings.len());
            let mut blob = Vec::new();
            let mut nulls = Vec::with_capacity(strings.len());
            for s in strings {
                blob.extend_from_slice(s.as_bytes());
                blob.push(0);
                offsets.push(blob.len() as i64);
                nulls.push(0i64);
            }
            let off_ref = self.push_i64_array(false, &offsets) as i64;
            let blob_ref = self.push_node(false, false, false, 2, 0, blob.len(), &blob) as i64;
            let null_ref = self.push_i64_array(false, &nulls) as i64;
            self.push_i64_array(true, &[off_ref, blob_ref, null_ref])
        }

        fn push_table(
            &mut self,
            cols: &[(&str, u8, u32)], // (name, col_type, attr_mask)
            row_count: usize,
            col_leaf_refs: &[u64],
        ) -> u64 {
            let types: Vec<i64> = cols.iter().map(|c| c.1 as i64).collect();
            let names: Vec<Option<&str>> = cols.iter().map(|c| Some(c.0)).collect();
            let attrs: Vec<i64> = cols.iter().map(|c| c.2 as i64).collect();
            let colkeys: Vec<i64> = cols
                .iter()
                .enumerate()
                .map(|(idx, c)| {
                    ((idx as u64) & 0xFFFF)
                        | (((c.1 as u64) & 0x3F) << 16)
                        | (((c.2 as u64) & 0xFF) << 22)
                } as i64)
                .collect();
            let t_ref = self.push_i64_array(false, &types) as i64;
            let n_ref = self.push_short_strings(&names) as i64;
            let a_ref = self.push_i64_array(false, &attrs) as i64;
            let ck_ref = self.push_i64_array(false, &colkeys) as i64;
            let spec_ref = self.push_i64_array(true, &[t_ref, n_ref, a_ref, 0, 0, ck_ref]) as i64;

            let mut cluster_slots = Vec::with_capacity(1 + col_leaf_refs.len());
            cluster_slots.push(((row_count as i64) << 1) | 1); // tagged compact row count
            for &r in col_leaf_refs {
                cluster_slots.push(r as i64);
            }
            let cluster_ref = self.push_i64_array(true, &cluster_slots) as i64;
            self.push_i64_array(true, &[spec_ref, 0, cluster_ref])
        }

        fn finish(mut self, tables: &[(&str, u64)]) -> Vec<u8> {
            let names: Vec<Option<&str>> = tables.iter().map(|(n, _)| Some(*n)).collect();
            let refs: Vec<i64> = tables.iter().map(|(_, r)| *r as i64).collect();
            let names_ref = self.push_short_strings(&names) as i64;
            let tables_ref = self.push_i64_array(true, &refs) as i64;
            let file_size_tagged = ((self.buf.len() as i64) << 1) | 1;
            let group_ref = self.push_i64_array(true, &[names_ref, tables_ref, file_size_tagged]);

            self.buf[0..8].copy_from_slice(&group_ref.to_le_bytes());
            self.buf[8..16].copy_from_slice(&0u64.to_le_bytes());
            self.buf[16..20].copy_from_slice(b"T-DB");
            self.buf[20] = 24;
            self.buf[21] = 24;
            self.buf[22] = 0;
            self.buf[23] = 0; // select slot 0
            self.buf
        }
    }

    #[test]
    fn test_pure_rust_lazer_realm_scanner() {
        let tmp = tempfile::tempdir().unwrap();
        let hash = "a".repeat(64);
        let audio_dir = tmp.path().join("files").join("a").join("aa");
        std::fs::create_dir_all(&audio_dir).unwrap();
        std::fs::write(audio_dir.join(&hash), b"fake-mp3-data").unwrap();

        let mut b = SyntheticRealmBuilder::new();

        // class_File: Hash (String)
        let file_hashes = b.push_long_strings(&[&hash]);
        let file_tbl = b.push_table(&[("Hash", 2, 0)], 1, &[file_hashes]);

        // class_NamedFile: Filename (String), File (Link -> row 0 stored as 0 + 1 = 1)
        let nf_names = b.push_short_strings(&[Some("audio.mp3")]);
        let nf_links = b.push_i64_array(false, &[1]); // ObjKey 0 + 1
        let nf_tbl = b.push_table(&[("Filename", 2, 0), ("File", 12, 0)], 1, &[nf_names, nf_links]);

        // class_Metadata: Title, Artist, AudioFile
        let m_titles = b.push_short_strings(&[Some("Lazer Song")]);
        let m_artists = b.push_short_strings(&[Some("Camellia")]);
        let m_audios = b.push_short_strings(&[Some("audio.mp3")]);
        let meta_tbl = b.push_table(
            &[("Title", 2, 0), ("Artist", 2, 0), ("AudioFile", 2, 0)],
            1,
            &[m_titles, m_artists, m_audios],
        );

        // class_Beatmap: Metadata (Link), MD5Hash (String), OnlineMD5Hash (String?)
        let bm_meta = b.push_i64_array(false, &[1, 1]); // both difficulties share Metadata ObjKey 0
        let md5_1 = "1".repeat(32);
        let md5_2 = "a".repeat(32);
        let md5_online = "b".repeat(32);
        let bm_md5 = b.push_short_strings(&[Some(&md5_1), Some(&md5_2)]);
        let bm_online = b.push_short_strings(&[None, Some(&md5_online)]);
        let bm_tbl = b.push_table(
            &[("Metadata", 12, 16), ("MD5Hash", 2, 0), ("OnlineMD5Hash", 2, 16)],
            2,
            &[bm_meta, bm_md5, bm_online],
        );

        // class_BeatmapSet: OnlineID (Int), Beatmaps (Link[]), Files (Link[])
        let set_ids = b.push_i64_array(false, &[999111]);
        let bm_list_leaf = b.push_i64_array(false, &[0, 1]) as i64; // ObjKeys 0 and 1 (adj == 0 in BPlusTree)
        let set_bms = b.push_i64_array(true, &[bm_list_leaf]);
        let files_list_leaf = b.push_i64_array(false, &[0]) as i64; // ObjKey 0
        let set_files = b.push_i64_array(true, &[files_list_leaf]);
        let set_tbl = b.push_table(
            &[("OnlineID", 0, 0), ("Beatmaps", 12, 32), ("Files", 12, 32)],
            1,
            &[set_ids, set_bms, set_files],
        );

        // class_BeatmapCollection: Name (String), BeatmapMD5Hashes (String[])
        let col_names = b.push_short_strings(&[Some("+DT")]);
        let col_hashes_leaf = b.push_short_strings(&[Some(&md5_online), Some(&"f".repeat(32))]) as i64;
        let col_lists = b.push_i64_array(true, &[col_hashes_leaf]);
        let col_tbl = b.push_table(
            &[("Name", 2, 0), ("BeatmapMD5Hashes", 2, 32)],
            1,
            &[col_names, col_lists],
        );

        let realm_bytes = b.finish(&[
            ("class_RealmFile", file_tbl),
            ("class_RealmNamedFileUsage", nf_tbl),
            ("class_BeatmapMetadata", meta_tbl),
            ("class_Beatmap", bm_tbl),
            ("class_BeatmapSet", set_tbl),
            ("class_BeatmapCollection", col_tbl),
        ]);
        std::fs::write(tmp.path().join("client.realm"), realm_bytes).unwrap();

        let res = scan_roots(&[tmp.path().to_path_buf()]);
        assert!(res.errors.is_empty(), "errors: {:?}", res.errors);
        assert_eq!(res.tracks.len(), 1);
        assert_eq!(res.tracks[0].title, "Lazer Song");
        assert_eq!(res.tracks[0].artist.as_deref(), Some("Camellia"));
        assert_eq!(res.tracks[0].set_id, Some(999111));
        assert_eq!(res.tracks[0].source, "lazer");

        assert_eq!(res.collections.len(), 1);
        assert_eq!(res.collections[0].name, "+DT");
        assert_eq!(res.collections[0].count, 2);
        assert_eq!(res.collections[0].missing, 1);
        assert_eq!(res.collections[0].songs.len(), 1);
    }

    #[test]
    fn test_osz_unpack_fixed_filenames() {
        let tmp = tempfile::tempdir().unwrap();
        let mut zip_buf = Vec::new();
        {
            let mut zw = zip::ZipWriter::new(std::io::Cursor::new(&mut zip_buf));
            let opts = zip::write::SimpleFileOptions::default();
            zw.start_file("My Song.mp3", opts).unwrap();
            zw.write_all(b"MP3DATA").unwrap();
            zw.start_file("BG Image.png", opts).unwrap();
            zw.write_all(&[0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a])
                .unwrap();
            zw.start_file("Artist - Song (Mapper) [Insane].osu", opts)
                .unwrap();
            zw.write_all(
                b"osu file format v14\r\n[General]\r\nAudioFilename: My Song.mp3\r\n[Metadata]\r\nTitle:Song\r\nArtist:Artist\r\nBeatmapSetID:777\r\nBeatmapID:888\r\n[Events]\r\n0,0,\"BG Image.png\",0,0\r\n",
            )
            .unwrap();
            zw.finish().unwrap();
        }
        let target = tmp.path().join("OWC");
        let set_id = unpack_osz(&zip_buf, &target, None).unwrap();
        assert_eq!(set_id, 777);
        let dest = target.join("777");
        assert!(dest.join("track.mp3").exists());
        assert!(dest.join("cover.png").exists());
        assert!(dest.join("map.osu").exists());
        assert!(dest.join("777.osz").exists());
    }

    #[test]
    fn test_discord_activity_sanitization_and_rates() {
        assert_eq!(clean_discord_text(Some("C:\\Users\\secret\\song.mp3")), "");
        assert_eq!(clean_discord_text(Some("file:///C:/song.mp3")), "");
        assert_eq!(
            clean_discord_text(Some("  Camellia \u{202e}  feat. Nanahira ")),
            "Camellia feat. Nanahira"
        );

        let act = activity_for(
            Some(&TrackPresenceInput {
                title: Some("X".to_string()),
                artist: Some("Artist".to_string()),
                speed: Some("dt".to_string()),
                set_id: Some(41823),
                duration: Some(150.0),
                position: Some(30.0),
            }),
            1_000_000,
        )
        .unwrap();
        assert_eq!(act.details, "X\u{200b}");
        assert_eq!(act.state.as_deref(), Some("Artist · DT"));
        assert_eq!(
            act.assets.unwrap().large_image,
            "https://assets.ppy.sh/beatmaps/41823/covers/list@2x.jpg"
        );
        // At 1.5x DT, 120 remaining song seconds = 80,000 real ms
        let ts = act.timestamps.unwrap();
        assert_eq!(ts.end - ts.start, 100_000);
    }

    #[test]
    fn test_taskbar_capsule_placement() {
        let bounds = DipRect {
            x: 0.0,
            y: 0.0,
            width: 1920.0,
            height: 1080.0,
        };
        let work = DipRect {
            x: 0.0,
            y: 0.0,
            width: 1920.0,
            height: 1032.0,
        };
        let gap = DipRect {
            x: 900.0,
            y: 1032.0,
            width: 700.0,
            height: 48.0,
        };
        let rect = placement(bounds, work, Some(gap)).unwrap();
        assert_eq!(rect.width, 162);
        assert_eq!(rect.height, 32);
        assert_eq!(rect.x, 1600 - 8 - 162);
        assert_eq!(
            content_box(
                rect,
                CapsuleRect {
                    x: rect.x - 4,
                    y: rect.y,
                    width: 170,
                    height: 32
                }
            )
            .left,
            4
        );
    }

    #[test]
    fn test_osu_profile_parsing() {
        assert_eq!(
            normalize_user_key("https://osu.ppy.sh/users/peppy/osu").unwrap(),
            "peppy"
        );
        assert_eq!(
            normalize_user_key("https://osu.ppy.sh/users/123/osu?x=3").unwrap(),
            "123"
        );
        assert_eq!(normalize_user_key("  two words  ").unwrap(), "two%20words");
        assert_eq!(normalize_user_key("[example]").unwrap(), "%5Bexample%5D");
        assert_eq!(normalize_user_key("a-b_c").unwrap(), "a-b_c");
        assert!(normalize_user_key("https://example.com/users/2").is_err());
        assert!(normalize_user_key("..").is_err());
        assert!(normalize_user_key("../bad").is_err());

        let html = r#"<div data-initial-data="{&quot;user&quot;:{&quot;id&quot;:2,&quot;username&quot;:&quot;peppy&quot;,&quot;avatar_url&quot;:&quot;https://a.ppy.sh/2&quot;}}"></div>"#;
        let (id, name, avatar, _) = parse_profile_html(html).unwrap();
        assert_eq!(id, 2);
        assert_eq!(name, "peppy");
        assert_eq!(avatar, "https://a.ppy.sh/2");

        // Untrusted avatar/cover origins fall back to official osu! hosts / None
        let untrusted = r#"<div data-initial-data="{&quot;user&quot;:{&quot;id&quot;:123,&quot;username&quot;:&quot;Test&quot;,&quot;avatar_url&quot;:&quot;https://example.com/a.png&quot;,&quot;cover_url&quot;:&quot;http://localhost/c.png&quot;}}"></div>"#;
        let (uid, uname, uavatar, ubanner) = parse_profile_html(untrusted).unwrap();
        assert_eq!((uid, uname.as_str(), uavatar.as_str(), ubanner), (123, "Test", "https://a.ppy.sh/123", None));
    }

    #[test]
    fn test_profile_difficulty_aggregation() {
        use crate::profile::simplify_beatmap_items;
        let set_a = json!({ "title": "One", "id": 10, "artist": "A", "creator": "M" });
        let set_b = json!({ "title": "Two", "id": 20, "artist": "B", "creator": "N" });
        assert_eq!(
            simplify_beatmap_items(&[set_a.clone(), set_b.clone(), set_b.clone()], false).len(),
            2
        );
        let played = simplify_beatmap_items(
            &[
                json!({ "beatmapset": set_b, "count": 6, "beatmap_id": 200 }),
                json!({ "beatmapset": set_a.clone(), "count": 5, "beatmap_id": 100 }),
                json!({ "beatmapset": set_a, "count": 4, "beatmap_id": 101 }),
                json!({ "beatmapset": Value::Null, "count": 44 }),
            ],
            true,
        );
        let pairs: Vec<(i64, Option<i64>)> = played.iter().map(|p| (p.set_id, p.count)).collect();
        assert_eq!(pairs, vec![(10, Some(9)), (20, Some(6))]);
    }

    #[test]
    fn test_owc_catalogue_and_local_artwork() {
        use std::collections::HashSet;
        let rows = tauri::async_runtime::block_on(cmd_catalogue());
        let years: HashSet<i64> = rows.iter().map(|r| r.year).collect();
        assert_eq!(years.len(), 17);
        assert!(rows
            .iter()
            .all(|t| !t.title.is_empty() && t.map_id > 0 && t.set_id > 0 && !t.stage.is_empty() && t.slot > 0));
        assert_eq!(rows.iter().filter(|t| t.year == 2026).count(), 127);
        assert!(rows.iter().filter(|t| t.custom == Some(true)).count() >= 75);
        let tb = rows
            .iter()
            .find(|t| t.year == 2026 && t.stage == "Grand Finals" && t.mod_name == "TB")
            .unwrap();
        assert_eq!(tb.set_id, 2665984);
        assert_eq!(tb.custom, Some(true));
        assert_eq!(OWC_DATA.packs.len(), 28);
        assert_eq!(rows.iter().filter(|t| t.downloadable).count(), 492);
        for u in OWC_DATA.packs.values() {
            assert!(u.starts_with("https://packs.ppy.sh/"));
        }

        // Verify every OWC tournament year has its local banner image in ui/assets/owc
        let owc_assets = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .join("ui")
            .join("assets")
            .join("owc");
        let files: Vec<String> = std::fs::read_dir(&owc_assets)
            .unwrap()
            .flatten()
            .filter_map(|e| e.file_name().into_string().ok())
            .collect();
        for y in years {
            let prefix = format!("{y}.");
            assert_eq!(
                files.iter().filter(|n| n.starts_with(&prefix)).count(),
                1,
                "Missing OWC banner for year {y}"
            );
        }
    }

    #[test]
    fn test_taskbar_narrow_short_and_hidden_edge_cases() {
        let bounds = DipRect {
            x: 0.0,
            y: 0.0,
            width: 1920.0,
            height: 1080.0,
        };
        let work = DipRect {
            x: 0.0,
            y: 0.0,
            width: 1920.0,
            height: 1032.0,
        };
        assert_eq!(
            placement(
                bounds,
                work,
                Some(DipRect {
                    x: 1181.0,
                    y: 1032.0,
                    width: 513.0,
                    height: 48.0
                })
            ),
            Some(CapsuleRect {
                x: 1524,
                y: 1040,
                width: 162,
                height: 32
            })
        );
        assert_eq!(
            placement(
                bounds,
                work,
                Some(DipRect {
                    x: 1440.0,
                    y: 1032.0,
                    width: 150.0,
                    height: 48.0
                })
            )
            .unwrap()
            .width,
            134
        );
        let short = placement(
            bounds,
            DipRect {
                height: 1050.0,
                ..work
            },
            Some(DipRect {
                x: 1181.0,
                y: 1050.0,
                width: 513.0,
                height: 30.0,
            }),
        )
        .unwrap();
        assert_eq!((short.height, short.y), (26, 1052));
        assert_eq!(placement(bounds, work, None), None);
        assert_eq!(
            placement(
                bounds,
                work,
                Some(DipRect {
                    x: 1630.0,
                    y: 1032.0,
                    width: 120.0,
                    height: 48.0
                })
            ),
            None
        );
        // Moved or top taskbar returns None
        assert_eq!(
            placement(
                bounds,
                bounds,
                Some(DipRect {
                    x: 1200.0,
                    y: 950.0,
                    width: 500.0,
                    height: 40.0
                })
            ),
            None
        );

        for h in [30.0, 39.0, 40.0, 47.0, 48.0, 60.0] {
            let b = DipRect {
                x: 0.0,
                y: 0.0,
                width: 1536.0,
                height: 864.0,
            };
            let w = DipRect {
                x: 0.0,
                y: 0.0,
                width: 1536.0,
                height: 864.0 - h,
            };
            let g = DipRect {
                x: 915.0,
                y: 864.0 - h,
                width: 389.0,
                height: h,
            };
            let target = placement(b, w, Some(g)).unwrap();
            let host = CapsuleRect {
                x: target.x - 4,
                y: target.y - 5,
                width: target.width + 8,
                height: target.height + 7,
            };
            let cb = content_box(target, host);
            assert_eq!(host.x + cb.left + cb.width, (g.x + g.width - 8.0) as i32);
            let center_diff =
                ((host.y + cb.top) as f64 + (cb.height as f64) / 2.0) - (g.y + h / 2.0);
            assert!(center_diff.abs() <= 0.5);
        }
    }

    #[test]
    fn test_cover_exporter_extensionless_lazer_and_security() {
        use crate::cover::{detect_image_format, export_cover_with_chooser};
        use crate::scan::RawTrack;

        let tmp = tempfile::tempdir().unwrap();
        let src = tmp.path().join("extensionless_sha256_hash");
        let dst = tmp.path().join("saved.png");
        let png_bytes = hex::decode("89504e470d0a1a0a0000000d49484452").unwrap();
        std::fs::write(&src, &png_bytes).unwrap();

        let cover_url = path_to_media_url(&src);
        let track = RawTrack {
            audio: "http://wmedia.localhost/f/x/media.mp3".to_string(),
            cover: Some(cover_url.clone()),
            map: None,
            set_id: None,
            map_id: None,
            artist: Some("Artist".to_string()),
            title: "Title / Test".to_string(),
            mapper: None,
            source: "lazer".to_string(),
            added: 0.0,
            assets: None,
            visuals: None,
            audio_ext_hint: None,
            cover_ext_hint: None,
        };

        let status = export_cover_with_chooser(Some(&track), &cover_url, |name, ext| {
            assert_eq!(ext, "png");
            assert_eq!(name, "Artist - Title _ Test - cover.png");
            Some(dst.clone())
        });
        assert_eq!(status, "saved");
        assert_eq!(std::fs::read(&dst).unwrap(), png_bytes);

        assert_eq!(
            export_cover_with_chooser(Some(&track), &cover_url, |_, _| None),
            "cancel"
        );
        assert_eq!(
            export_cover_with_chooser(Some(&track), "http://wmedia.localhost/f/other/media.png", |_, _| {
                panic!("must not prompt on mismatched cover URL")
            }),
            "error"
        );
        assert_eq!(
            export_cover_with_chooser(Some(&track), &cover_url, |_, _| {
                Some(tmp.path().join("evil.exe"))
            }),
            "error"
        );
        assert_eq!(detect_image_format(&[0xff, 0xd8, 0xff, 0xe0]), Some("jpg"));
        assert_eq!(detect_image_format(b"RIFF1234WEBP"), Some("webp"));
        assert_eq!(detect_image_format(b"invalid"), None);
    }

    #[test]
    fn test_storyboard_media_isolation_and_empty_templates() {
        use crate::scan::RawTrack;

        let tmp = tempfile::tempdir().unwrap();
        let allow = MediaAllowlist::new();
        allow.add_root(tmp.path());
        let mgr = StoryManager::new(allow);

        let map_path = tmp.path().join("track.osu");
        let mk_track = |p: &std::path::Path| RawTrack {
            audio: "http://wmedia.localhost/f/a/media.mp3".to_string(),
            cover: None,
            map: Some(path_to_media_url(p)),
            set_id: Some(1),
            map_id: None,
            artist: None,
            title: "Test".to_string(),
            mapper: None,
            source: "stable".to_string(),
            added: 0.0,
            assets: None,
            visuals: None,
            audio_ext_hint: None,
            cover_ext_hint: None,
        };

        // Empty storyboard template -> false
        std::fs::write(&map_path, "[Events]\n0,0,\"bg.jpg\"\n").unwrap();
        std::fs::write(tmp.path().join("empty.osb"), "[Events]\n//Storyboard Layer 0").unwrap();
        std::fs::write(tmp.path().join("unreferenced.mp4"), b"video").unwrap();
        assert_eq!(mgr.get(&mk_track(&map_path), false).unwrap(), Value::Bool(false));

        // Missing video -> false
        std::fs::write(&map_path, "[Events]\nVideo,0,\"missing.mp4\"\n").unwrap();
        assert_eq!(mgr.get(&mk_track(&map_path), false).unwrap(), Value::Bool(false));

        // Untrusted ../ path in .osb must not escape directory, while valid local sprite works
        std::fs::write(
            &map_path,
            "[General]\nWidescreenStoryboard: 1\n[Events]\n0,0,\"bg.jpg\"\n",
        )
        .unwrap();
        std::fs::write(
            tmp.path().join("empty.osb"),
            "[Events]\nSprite,Background,Centre,\"../outside.png\",320,240\n F,0,0,100,0,1\nSprite,Foreground,Centre,\"SB\\Art.png\",320,240\n F,0,0,100,0,1\n",
        )
        .unwrap();
        assert_eq!(mgr.get(&mk_track(&map_path), false).unwrap(), Value::Bool(false));

        std::fs::create_dir_all(tmp.path().join("SB")).unwrap();
        std::fs::write(tmp.path().join("SB").join("Art.png"), b"png").unwrap();
        std::fs::write(tmp.path().join("notes.txt"), b"ignored").unwrap();
        assert_eq!(mgr.get(&mk_track(&map_path), false).unwrap(), Value::Bool(true));

        let loaded = mgr.get(&mk_track(&map_path), true).unwrap();
        assert_eq!(loaded.get("wide").and_then(|v| v.as_bool()), Some(true));
        let urls = loaded.get("urls").and_then(|v| v.as_object()).unwrap();
        assert!(urls.contains_key("sb/art.png"));
        assert!(!urls.contains_key("../outside.png"));
        assert!(!urls.contains_key("notes.txt"));
    }

    #[test]
    fn test_pack_download_rejects_untrusted_origins_and_invalid_zips() {
        for bad_url in [
            "https://example.org/1.zip",
            "https://packs.ppy.sh.example.org/a.zip",
            "file:///map.zip",
            "http://packs.ppy.sh/P1.zip",
        ] {
            let res = tauri::async_runtime::block_on(download_from_pack(bad_url, 1));
            assert!(res.is_err(), "Expected rejection for {bad_url}");
        }
        let tmp = tempfile::tempdir().unwrap();
        assert!(unpack_osz(b"not a zip archive", tmp.path(), None).is_err());
    }

    #[test]
    fn test_discord_surrogate_pair_truncation_and_invalid_set_ids() {
        assert!(activity_for(None, 1000).is_none());
        assert!(activity_for(
            Some(&TrackPresenceInput {
                title: Some("file:///C:/Users/Example".to_string()),
                artist: None,
                speed: None,
                set_id: None,
                duration: None,
                position: None,
            }),
            1000
        )
        .is_none());

        let long_title = format!("{}🎵", "a".repeat(127));
        let long_artist = "x".repeat(150);
        let act = activity_for(
            Some(&TrackPresenceInput {
                title: Some(long_title),
                artist: Some(long_artist),
                speed: Some("dt".to_string()),
                set_id: Some(0),
                duration: Some(f64::INFINITY),
                position: Some(10.0),
            }),
            1000,
        )
        .unwrap();
        assert_eq!(act.details, "a".repeat(127));
        let st = act.state.unwrap();
        assert_eq!(st.encode_utf16().count(), 128);
        assert!(st.ends_with(" · DT"));
        assert!(act.timestamps.is_none());
        assert!(act.assets.is_none());
    }

    #[test]
    fn test_library_warm_start_cache_and_incremental_owc_refresh() {
        let tmp = tempfile::tempdir().unwrap();
        let songs_dir = tmp.path().join("Songs").join("100 Map");
        let owc_dir = tmp.path().join("OWC").join("200 Map");
        std::fs::create_dir_all(&songs_dir).unwrap();
        std::fs::create_dir_all(&owc_dir).unwrap();

        std::fs::write(songs_dir.join("a.mp3"), b"mp3").unwrap();
        std::fs::write(
            songs_dir.join("a.osu"),
            b"[General]\nAudioFilename: a.mp3\n[Metadata]\nTitle:First\n",
        )
        .unwrap();

        let allow = MediaAllowlist::new();
        let mgr = Arc::new(LibraryManager::new(allow, Arc::new(|| {})));
        let cache_file = tmp.path().join("library-v1.json");
        let dl_root = tmp.path().join("OWC");
        let root_str = tmp.path().join("Songs").to_string_lossy().to_string();
        let roots = vec![root_str.clone()];

        assert!(mgr.restore(&roots, &roots, &cache_file, &dl_root).is_none());
        let snap = mgr
            .refresh(&roots, &roots, false, None, &dl_root)
            .unwrap();
        assert_eq!(snap.tracks.len(), 1);
        assert_eq!(snap.tracks[0].title, "First");
        mgr.save(&roots, &cache_file).unwrap();

        // Update file on disk; warm-start restore returns cached "First", then refresh reconciles "Updated"
        std::fs::write(
            songs_dir.join("a.osu"),
            b"[General]\nAudioFilename: a.mp3\n[Metadata]\nTitle:Updated\n",
        )
        .unwrap();
        let mgr2 = Arc::new(LibraryManager::new(MediaAllowlist::new(), Arc::new(|| {})));
        assert!(mgr2.restore(&[], &[], &cache_file, &dl_root).is_none());
        let warm = mgr2.restore(&roots, &roots, &cache_file, &dl_root).unwrap();
        assert_eq!(warm.tracks[0].title, "First");
        let live = mgr2
            .refresh(&roots, &roots, false, None, &dl_root)
            .unwrap();
        assert_eq!(live.tracks[0].title, "Updated");

        // Incremental OWC install marks track source as "osu!wave"
        std::fs::write(owc_dir.join("track.mp3"), b"owcmp3").unwrap();
        std::fs::write(
            owc_dir.join("map.osu"),
            b"[General]\nAudioFilename: track.mp3\n[Metadata]\nTitle:Tournament\nBeatmapSetID:200\n",
        )
        .unwrap();
        let dl_str = dl_root.to_string_lossy().to_string();
        let with_dl = vec![root_str, dl_str.clone()];
        let after_install = mgr2
            .refresh(&with_dl, &roots, true, Some(&dl_str), &dl_root)
            .unwrap();
        assert_eq!(after_install.tracks.len(), 2);
        assert!(after_install.tracks.iter().any(|t| t.title == "Tournament" && t.source == "osu!wave"));
    }

    #[test]
    fn test_media_protocol_allowlist_and_http_range_206() {
        use tauri::http::{header, Request, StatusCode};

        let tmp = tempfile::tempdir().unwrap();
        let allowed_dir = tmp.path().join("allowed");
        std::fs::create_dir_all(&allowed_dir).unwrap();
        let secret_file = tmp.path().join("secret.mp3");
        let ok_file = allowed_dir.join("song.mp3");
        std::fs::write(&secret_file, b"0123456789ABCDEF").unwrap();
        std::fs::write(&ok_file, b"0123456789ABCDEF").unwrap();

        let allow = MediaAllowlist::new();
        allow.add_root(&allowed_dir);

        // Unauthorized file outside allowlist -> 403 FORBIDDEN
        let bad_req = Request::builder()
            .uri(path_to_media_url(&secret_file))
            .body(Vec::new())
            .unwrap();
        let bad_resp = handle_media_request(&allow, bad_req);
        assert_eq!(bad_resp.status(), StatusCode::FORBIDDEN);

        // Authorized full GET -> 200 OK
        let ok_url = path_to_media_url(&ok_file);
        let full_req = Request::builder().uri(&ok_url).body(Vec::new()).unwrap();
        let full_resp = handle_media_request(&allow, full_req);
        assert_eq!(full_resp.status(), StatusCode::OK);
        assert_eq!(full_resp.body(), b"0123456789ABCDEF");

        // Authorized Range GET -> 206 PARTIAL_CONTENT
        let range_req = Request::builder()
            .uri(&ok_url)
            .header(header::RANGE, "bytes=4-9")
            .body(Vec::new())
            .unwrap();
        let range_resp = handle_media_request(&allow, range_req);
        assert_eq!(range_resp.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(
            range_resp
                .headers()
                .get(header::CONTENT_RANGE)
                .unwrap()
                .to_str()
                .unwrap(),
            "bytes 4-9/16"
        );
        assert_eq!(range_resp.body(), b"456789");

        // Extensionless osu!lazer SHA256 cover file -> magic-byte sniffed as image/png (never application/octet-stream!)
        let lazer_hash_cover =
            allowed_dir.join("a1b2c3d4e5f6a1b2c3d4e5f6a1b2c3d4e5f6a1b2c3d4e5f6a1b2c3d4e5f6a1b2");
        let png_bytes = hex::decode("89504e470d0a1a0a0000000d49484452").unwrap();
        std::fs::write(&lazer_hash_cover, &png_bytes).unwrap();
        let cover_url_no_hint = path_to_media_url(&lazer_hash_cover);
        let cover_req = Request::builder()
            .uri(&cover_url_no_hint)
            .body(Vec::new())
            .unwrap();
        let cover_resp = handle_media_request(&allow, cover_req);
        assert_eq!(cover_resp.status(), StatusCode::OK);
        assert_eq!(
            cover_resp
                .headers()
                .get(header::CONTENT_TYPE)
                .unwrap()
                .to_str()
                .unwrap(),
            "image/png"
        );

        // Live Tokio HTTP/1.1 streaming server test (keep-alive, Range 206, MIME sniffing, 403 allowlist)
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let port = start_local_media_server(allow.clone()).unwrap();
            assert!(port > 0);
            let live_ok_url = path_to_media_url(&ok_file);
            assert!(live_ok_url.starts_with(&format!("http://127.0.0.1:{port}/f/")));
            assert_eq!(media_url_to_path(&live_ok_url).unwrap(), ok_file);

            let client = reqwest::Client::new();

            // 1. Forbidden file -> 403
            let live_bad_url = path_to_media_url(&secret_file);
            let r_bad = client.get(&live_bad_url).send().await.unwrap();
            assert_eq!(r_bad.status().as_u16(), 403);

            // 2. Range stream -> 206 Partial Content
            let r_part = client
                .get(&live_ok_url)
                .header("Range", "bytes=2-7")
                .send()
                .await
                .unwrap();
            assert_eq!(r_part.status().as_u16(), 206);
            assert_eq!(
                r_part.headers().get("content-range").unwrap().to_str().unwrap(),
                "bytes 2-7/16"
            );
            assert_eq!(r_part.bytes().await.unwrap().as_ref(), b"234567");

            // 3. Extensionless lazer PNG over live HTTP -> Content-Type: image/png
            let live_png_url = path_to_media_url(&lazer_hash_cover);
            let r_png = client.get(&live_png_url).send().await.unwrap();
            assert_eq!(r_png.status().as_u16(), 200);
            assert_eq!(
                r_png.headers().get("content-type").unwrap().to_str().unwrap(),
                "image/png"
            );
            assert_eq!(r_png.bytes().await.unwrap().as_ref(), png_bytes.as_slice());

            crate::media_protocol::set_media_server_port(0);
        });
    }

    #[test]
    fn test_i18n_translations_and_accelerator_normalization() {
        assert_eq!(tr("en", "Библиотека"), "Library");
        assert_eq!(tr("ja", "Библиотека"), "ライブラリ");
        assert_eq!(tr("ru", "Библиотека"), "Библиотека");
        assert_eq!(tr("en", "Untranslated Track"), "Untranslated Track");

        assert_eq!(normalize_accelerator("Ctrl+Alt+Left"), "Ctrl+Alt+ArrowLeft");
        assert_eq!(normalize_accelerator("Shift+num8"), "Shift+Numpad8");
        assert_eq!(normalize_accelerator("MediaNextTrack"), "MediaTrackNext");
    }

    #[test]
    fn test_site_login_payload_and_profile_cover_urls() {
        use crate::identity::extract_verified_user_payload;

        assert_eq!(
            extract_verified_user_payload(r#"__OSUWAVE_AUTH__:{"id":2,"username":"peppy"}"#),
            Some((2, "peppy".to_string()))
        );
        assert_eq!(
            extract_verified_user_payload(
                "#osuwave_verified=%7B%22id%22%3A42%2C%22username%22%3A%22Cookiezi%22%7D"
            ),
            Some((42, "Cookiezi".to_string()))
        );
        assert_eq!(
            extract_verified_user_payload(r#"__OSUWAVE_AUTH__:{"id":0,"username":"bad"}"#),
            None
        );
        assert_eq!(
            extract_verified_user_payload(r#"__OSUWAVE_AUTH__:{"id":5,"username":"   "}"#),
            None
        );
        assert_eq!(extract_verified_user_payload("https://osu.ppy.sh"), None);

        assert_eq!(
            normalize_user_key("http://osu.ppy.sh/users/2/osu").unwrap(),
            "2"
        );
        assert_eq!(
            normalize_user_key("http://osu.ppy.sh/u/peppy").unwrap(),
            "peppy"
        );

        let default_banner_html = r#"<div data-initial-data="{&quot;user&quot;:{&quot;id&quot;:2,&quot;username&quot;:&quot;peppy&quot;,&quot;avatar_url&quot;:&quot;https://a.ppy.sh/2&quot;,&quot;cover_url&quot;:&quot;https://osu.ppy.sh/images/headers/profile-covers/c1.jpg&quot;}}"></div>"#;
        let (_, _, _, banner) = parse_profile_html(default_banner_html).unwrap();
        assert_eq!(
            banner.as_deref(),
            Some("https://osu.ppy.sh/images/headers/profile-covers/c1.jpg")
        );
    }

    #[test]
    #[ignore]
    fn test_real_local_osu_libraries_if_present() {
        let roots = default_osu_roots();
        println!("Detected default roots: {:?}", roots);
        for r in roots {
            let t0 = std::time::Instant::now();
            let out = scan_roots(&[PathBuf::from(&r)]);
            println!(
                "Root: {} | Elapsed: {:.2?} | Tracks: {} | Collections: {} | Errors: {:?} | Warnings: {:?}",
                r,
                t0.elapsed(),
                out.tracks.len(),
                out.collections.len(),
                out.errors,
                out.warnings
            );
            if let Some(sample) = out.tracks.first() {
                println!(
                    "  Sample track: {:?} - {} (set={:?}, source={})",
                    sample.artist, sample.title, sample.set_id, sample.source
                );
            }
        }
    }
}
