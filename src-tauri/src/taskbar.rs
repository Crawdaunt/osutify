//! Native Win32 + Windows UI Automation taskbar capsule geometry probe and window placer.
//! Replaces both `scripts/bar-metrics.cs` (`bar-metrics.exe`) and `src/taskbar.cjs` in pure Rust.

use serde::Serialize;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, Position, Size};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DipRect {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct CapsuleRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct PillLayoutBox {
    pub left: i32,
    pub top: i32,
    pub width: i32,
    pub height: i32,
}

/// Computes the docked taskbar capsule placement in DIP coordinates inside the primary taskbar gap.
pub fn placement(display_bounds: DipRect, work_area: DipRect, gap: Option<DipRect>) -> Option<CapsuleRect> {
    let gap = gap?;
    let bottom = display_bounds.y + display_bounds.height;
    let top = gap.y;
    if (bottom - gap.y - gap.height).abs() <= 3.0 && (bottom - top) >= 25.0 {
        let left = work_area.x.max(gap.x) + 8.0;
        let right = (work_area.x + work_area.width).min(gap.x + gap.width) - 8.0;
        let width = 162i32.min((right.floor() as i32) - (left.ceil() as i32));
        let y = top.max(gap.y);
        let available = bottom.min(gap.y + gap.height) - y;
        if width >= 114 && (29.0..=106.0).contains(&available) {
            let height = 32i32.min((available.floor() as i32) - 4);
            let rx = (right.floor() as i32) - width;
            let ry = (y + (available - (height as f64)) / 2.0).round() as i32;
            return Some(CapsuleRect {
                x: rx,
                y: ry,
                width,
                height,
            });
        }
    }
    None
}

pub fn content_box(target: CapsuleRect, host: CapsuleRect) -> PillLayoutBox {
    let width = target.width.min(host.width);
    let height = target.height.min(host.height);
    let left = (target.x - host.x).clamp(0, (host.width - width).max(0));
    let top = (target.y - host.y).clamp(0, (host.height - height).max(0));
    PillLayoutBox {
        left,
        top,
        width,
        height,
    }
}

pub struct TaskbarProbeHandle {
    stop: Arc<AtomicBool>,
}

impl TaskbarProbeHandle {
    pub fn detach(&self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

impl Drop for TaskbarProbeHandle {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RawTaskbarGap {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
    covered: bool,
}

pub fn attach_taskbar_capsule(app: AppHandle) -> TaskbarProbeHandle {
    let stop = Arc::new(AtomicBool::new(false));
    let stop_uia = Arc::clone(&stop);
    let stop_fast = Arc::clone(&stop);

    let shared_gap: Arc<Mutex<Option<(i32, i32, i32, i32)>>> = Arc::new(Mutex::new(None));
    let gap_writer = Arc::clone(&shared_gap);

    // Background UI Automation thread: measures the open gap between taskbar app icons and system tray every 1500 ms.
    std::thread::spawn(move || {
        #[cfg(windows)]
        unsafe {
            let _ = windows::Win32::System::Com::CoInitializeEx(
                None,
                windows::Win32::System::Com::COINIT_MULTITHREADED,
            );
        }
        while !stop_uia.load(Ordering::SeqCst) {
            let measured = measure_taskbar_gap_physical();
            if let Ok(mut g) = gap_writer.lock() {
                *g = measured;
            }
            for _ in 0..15 {
                if stop_uia.load(Ordering::SeqCst) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        }
        #[cfg(windows)]
        unsafe {
            windows::Win32::System::Com::CoUninitialize();
        }
    });

    // Fast 30 ms visibility & z-order loop so fullscreen windows hide the capsule immediately.
    std::thread::spawn(move || {
        let mut last_state: Option<Option<RawTaskbarGap>> = None;
        while !stop_fast.load(Ordering::SeqCst) {
            let gap_tuple = shared_gap.lock().ok().and_then(|g| *g);
            let next_state = compute_live_gap(gap_tuple);
            if last_state != Some(next_state) {
                last_state = Some(next_state);
                apply_capsule_position(&app, next_state);
            }
            std::thread::sleep(Duration::from_millis(30));
        }
    });

    TaskbarProbeHandle { stop }
}

fn apply_capsule_position(app: &AppHandle, state: Option<RawTaskbarGap>) {
    let Some(pill) = app.get_webview_window("pill") else {
        return;
    };
    let Some(monitor) = app.primary_monitor().ok().flatten() else {
        let _ = pill.hide();
        return;
    };
    let scale = monitor.scale_factor().max(0.5);
    let m_pos = monitor.position();
    let m_size = monitor.size();
    let display_bounds = DipRect {
        x: (m_pos.x as f64) / scale,
        y: (m_pos.y as f64) / scale,
        width: (m_size.width as f64) / scale,
        height: (m_size.height as f64) / scale,
    };
    let work_area = query_primary_work_area_dip(scale).unwrap_or(DipRect {
        x: display_bounds.x,
        y: display_bounds.y,
        width: display_bounds.width,
        height: (display_bounds.height - 48.0).max(100.0),
    });

    let dip_gap = state.and_then(|g| {
        if g.right > g.left && g.bottom > g.top {
            Some(DipRect {
                x: (g.left as f64) / scale,
                y: (g.top as f64) / scale,
                width: ((g.right - g.left) as f64) / scale,
                height: ((g.bottom - g.top) as f64) / scale,
            })
        } else {
            None
        }
    });

    let Some(rect) = placement(display_bounds, work_area, dip_gap) else {
        if pill.is_visible().unwrap_or(false) {
            let _ = pill.hide();
        }
        return;
    };

    let _ = pill.set_position(Position::Logical(LogicalPosition::new(
        rect.x as f64,
        rect.y as f64,
    )));
    let _ = pill.set_size(Size::Logical(LogicalSize::new(
        rect.width as f64,
        rect.height as f64,
    )));

    if !pill.is_visible().unwrap_or(false) {
        show_window_no_activate(&pill);
    }

    let host = actual_window_dip_rect(&pill, scale).unwrap_or(rect);
    let layout = content_box(rect, host);
    let _ = pill.emit_to("pill", "pill-layout", layout);

    let covered = state.map(|s| s.covered).unwrap_or(false);
    if covered || !pill.is_always_on_top().unwrap_or(false) {
        let _ = pill.set_always_on_top(true);
        raise_topmost_no_activate(&pill);
    }
}

pub fn raise_topmost_no_activate(pill: &tauri::WebviewWindow) {
    #[cfg(windows)]
    if let Ok(hwnd) = pill.hwnd() {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::WindowsAndMessaging::{
            SetWindowPos, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE,
        };
        unsafe {
            let _ = SetWindowPos(
                HWND(hwnd.0),
                HWND_TOPMOST,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
            );
        }
    }
}

fn show_window_no_activate(pill: &tauri::WebviewWindow) {
    #[cfg(windows)]
    if let Ok(hwnd) = pill.hwnd() {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::WindowsAndMessaging::{ShowWindow, SW_SHOWNOACTIVATE};
        unsafe {
            let _ = ShowWindow(HWND(hwnd.0), SW_SHOWNOACTIVATE);
            raise_topmost_no_activate(pill);
            return;
        }
    }
    let _ = pill.show();
}

fn actual_window_dip_rect(pill: &tauri::WebviewWindow, scale: f64) -> Option<CapsuleRect> {
    let pos = pill.outer_position().ok()?;
    let sz = pill.outer_size().ok()?;
    Some(CapsuleRect {
        x: ((pos.x as f64) / scale).round() as i32,
        y: ((pos.y as f64) / scale).round() as i32,
        width: ((sz.width as f64) / scale).round() as i32,
        height: ((sz.height as f64) / scale).round() as i32,
    })
}

#[cfg(windows)]
fn query_primary_work_area_dip(scale: f64) -> Option<DipRect> {
    use windows::Win32::Foundation::RECT;
    use windows::Win32::UI::WindowsAndMessaging::{
        SystemParametersInfoW, SPI_GETWORKAREA, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
    };
    unsafe {
        let mut rc = RECT::default();
        SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some(&mut rc as *mut _ as *mut _),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .ok()?;
        Some(DipRect {
            x: (rc.left as f64) / scale,
            y: (rc.top as f64) / scale,
            width: ((rc.right - rc.left) as f64) / scale,
            height: ((rc.bottom - rc.top) as f64) / scale,
        })
    }
}

#[cfg(not(windows))]
fn query_primary_work_area_dip(_scale: f64) -> Option<DipRect> {
    None
}

#[cfg(windows)]
fn taskbar_visible(
    bar: windows::Win32::Foundation::HWND,
    r: windows::Win32::Foundation::RECT,
) -> bool {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::WindowsAndMessaging::{
        GetAncestor, GetClassNameW, GetForegroundWindow, GetSystemMetrics, GetWindowRect, IsIconic,
        IsWindowVisible, WindowFromPoint, GA_ROOT, SM_CYSCREEN,
    };
    unsafe {
        if bar.0.is_null() || !IsWindowVisible(bar).as_bool() {
            return false;
        }
        let screen_h = GetSystemMetrics(SM_CYSCREEN);
        if r.top < 0 || r.top + 24 > screen_h || r.bottom > screen_h + 2 {
            return false;
        }
        let y = (r.top + r.bottom) / 2;
        let clock = GetAncestor(
            WindowFromPoint(POINT {
                x: r.right - 24,
                y,
            }),
            GA_ROOT,
        );
        let start = GetAncestor(
            WindowFromPoint(POINT { x: r.left + 8, y }),
            GA_ROOT,
        );
        if clock != bar && start != bar {
            return false;
        }
        let fg = GetForegroundWindow();
        if fg != bar && !fg.0.is_null() && !IsIconic(fg).as_bool() {
            let mut bounds = windows::Win32::Foundation::RECT::default();
            if GetWindowRect(fg, &mut bounds).is_ok()
                && bounds.left <= r.left + 1
                && bounds.right >= r.right - 1
                && bounds.top <= 0
                && bounds.bottom >= r.bottom - 1
            {
                let mut cls_buf = [0u16; 128];
                let len = GetClassNameW(fg, &mut cls_buf) as usize;
                let cls = String::from_utf16_lossy(&cls_buf[..len]);
                if cls != "Progman" && cls != "WorkerW" {
                    return false;
                }
            }
        }
        true
    }
}

#[cfg(windows)]
fn compute_live_gap(measured: Option<(i32, i32, i32, i32)>) -> Option<RawTaskbarGap> {
    use windows::core::w;
    use windows::Win32::Foundation::{POINT, RECT};
    use windows::Win32::UI::WindowsAndMessaging::{
        FindWindowW, GetAncestor, GetWindowRect, WindowFromPoint, GA_ROOT,
    };
    let (left, top, right, bottom) = measured?;
    unsafe {
        let bar = FindWindowW(w!("Shell_TrayWnd"), None).ok()?;
        let mut r = RECT::default();
        GetWindowRect(bar, &mut r).ok()?;
        if !taskbar_visible(bar, r) || top != r.top || bottom != r.bottom {
            return None;
        }
        let spot = POINT {
            x: right - 50,
            y: (r.top + r.bottom) / 2,
        };
        let covered = GetAncestor(WindowFromPoint(spot), GA_ROOT) == bar;
        Some(RawTaskbarGap {
            left,
            top,
            right,
            bottom,
            covered,
        })
    }
}

#[cfg(not(windows))]
fn compute_live_gap(_measured: Option<(i32, i32, i32, i32)>) -> Option<RawTaskbarGap> {
    None
}

#[cfg(windows)]
fn measure_taskbar_gap_physical() -> Option<(i32, i32, i32, i32)> {
    use windows::core::{w, VARIANT};
    use windows::Win32::Foundation::RECT;
    use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_INPROC_SERVER};
    use windows::Win32::UI::Accessibility::{
        CUIAutomation, IUIAutomation, TreeScope_Descendants, UIA_ButtonControlTypeId,
        UIA_CheckBoxControlTypeId, UIA_ControlTypePropertyId, UIA_ListItemControlTypeId,
        UIA_MenuItemControlTypeId,
    };
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowExW, FindWindowW, GetWindowRect};

    unsafe {
        let bar = FindWindowW(w!("Shell_TrayWnd"), None).ok()?;
        if bar.0.is_null() {
            return None;
        }
        let mut r = RECT::default();
        GetWindowRect(bar, &mut r).ok()?;

        let mut left = r.left;
        let mut right = if let Ok(tray_hwnd) = FindWindowExW(bar, None, w!("TrayNotifyWnd"), None) {
            let mut tr = RECT::default();
            if !tray_hwnd.0.is_null() && GetWindowRect(tray_hwnd, &mut tr).is_ok() && tr.left > r.left {
                tr.left
            } else {
                r.right
            }
        } else {
            r.right
        };

        // Win32 child window fallback for classic / Windows 10 / Windows 11 ReBarWindow32 / MSTaskSwWClass
        if let Ok(rebar) = FindWindowExW(bar, None, w!("ReBarWindow32"), None) {
            if !rebar.0.is_null() {
                if let Ok(task_sw) = FindWindowExW(rebar, None, w!("MSTaskSwWClass"), None) {
                    let mut tsr = RECT::default();
                    if !task_sw.0.is_null() && GetWindowRect(task_sw, &mut tsr).is_ok() && tsr.right < right {
                        left = left.max(tsr.right);
                    }
                }
            }
        }

        if let Ok(uia) = CoCreateInstance::<_, IUIAutomation>(&CUIAutomation, None, CLSCTX_INPROC_SERVER) {
            if let Ok(root) = uia.ElementFromHandle(bar) {
                let cond_opt = (|| -> Option<_> {
                    let c1 = uia
                        .CreatePropertyCondition(
                            UIA_ControlTypePropertyId,
                            &VARIANT::from(UIA_ButtonControlTypeId.0),
                        )
                        .ok()?;
                    let c2 = uia
                        .CreatePropertyCondition(
                            UIA_ControlTypePropertyId,
                            &VARIANT::from(UIA_ListItemControlTypeId.0),
                        )
                        .ok()?;
                    let c3 = uia
                        .CreatePropertyCondition(
                            UIA_ControlTypePropertyId,
                            &VARIANT::from(UIA_CheckBoxControlTypeId.0),
                        )
                        .ok()?;
                    let c4 = uia
                        .CreatePropertyCondition(
                            UIA_ControlTypePropertyId,
                            &VARIANT::from(UIA_MenuItemControlTypeId.0),
                        )
                        .ok()?;
                    let or12 = uia.CreateOrCondition(&c1, &c2).ok()?;
                    let or34 = uia.CreateOrCondition(&c3, &c4).ok()?;
                    uia.CreateOrCondition(&or12, &or34).ok()
                })();

                if let Some(cond) = cond_opt {
                    if let Ok(elements) = root.FindAll(TreeScope_Descendants, &cond) {
                        let count = elements.Length().unwrap_or(0);
                        // First pass: refine `right` boundary from any SystemTray.* items
                        for i in 0..count {
                            let Ok(el) = elements.GetElement(i) else {
                                continue;
                            };
                            let Ok(b) = el.CurrentBoundingRectangle() else {
                                continue;
                            };
                            if (b.right - b.left) < 2 || (b.bottom - b.top) < 2 || b.bottom <= r.top || b.top >= r.bottom {
                                continue;
                            }
                            let cls = el.CurrentClassName().map(|s| s.to_string()).unwrap_or_default();
                            if cls.starts_with("SystemTray.") && b.left > r.left + 200 {
                                right = right.min(b.left);
                            }
                        }
                        // Second pass: advance `left` past app buttons that lie to the left of the system tray
                        for i in 0..count {
                            let Ok(el) = elements.GetElement(i) else {
                                continue;
                            };
                            let Ok(b) = el.CurrentBoundingRectangle() else {
                                continue;
                            };
                            if (b.right - b.left) < 2 || (b.bottom - b.top) < 2 || b.bottom <= r.top || b.top >= r.bottom {
                                continue;
                            }
                            let cls = el.CurrentClassName().map(|s| s.to_string()).unwrap_or_default();
                            if cls.starts_with("SystemTray.") || b.left >= right - 4 {
                                continue;
                            }
                            if b.right <= right {
                                left = left.max(b.right);
                            }
                        }
                    }
                }
            }
        }

        // If right is still flush with r.right, reserve ~180px for clock/tray; if left is still r.left, reserve central icons
        if right == r.right && (r.right - r.left) > 400 {
            right = r.right - 180;
        }
        if left == r.left && (right - r.left) > 300 {
            left = r.left + ((right - r.left) / 2);
        }
        if right <= left {
            return None;
        }
        Some((left, r.top, right, r.bottom))
    }
}

#[cfg(not(windows))]
fn measure_taskbar_gap_physical() -> Option<(i32, i32, i32, i32)> {
    None
}
