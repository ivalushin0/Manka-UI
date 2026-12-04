use std::sync::atomic::{AtomicI64, Ordering};
use std::time::Duration;

use tauri::image::Image;
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, PhysicalPosition, WebviewUrl, WebviewWindowBuilder};
use windows_sys::Win32::Foundation::{POINT, RECT};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetWindowRect, IsWindowVisible, ShowWindow, SW_HIDE,
};

use crate::state::{settings_of, CoreState, TraySnapshot};

/// The click that opens the panel also moves focus away from it on Windows.
/// Ignore the resulting blur for a moment, otherwise the panel closes and the
/// same click immediately reopens it.
static LAST_TRAY_CLICK: AtomicI64 = AtomicI64::new(0);
const TRAY_CLICK_BLUR_GUARD_MS: i64 = 600;

fn mark_tray_click() {
    LAST_TRAY_CLICK.store(manka_core::util::now_ms(), Ordering::Relaxed);
}

pub(crate) fn should_hide_on_blur() -> bool {
    manka_core::util::now_ms() - LAST_TRAY_CLICK.load(Ordering::Relaxed) > TRAY_CLICK_BLUR_GUARD_MS
}

const TRAY_ICON_ON: &[u8] = include_bytes!("../icons/32x32.png");
const TRAY_ICON_OFF: &[u8] = include_bytes!("../icons/tray-off.png");

fn tray_image(healthy: bool) -> tauri::Result<Image<'static>> {
    Image::from_bytes(if healthy { TRAY_ICON_ON } else { TRAY_ICON_OFF })
}

async fn tray_snapshot(state: &CoreState) -> TraySnapshot {
    let settings = settings_of(state);
    let engine = state
        .processes
        .engine_status(&state.paths.logs().join("engine.log"))
        .await;
    let proxy = state
        .processes
        .proxy_status(&state.paths.logs().join("tgws.log"))
        .await;

    let healthy = settings.enabled && engine.running && (!settings.tgws_enabled || proxy.running);
    let reason = if !settings.enabled {
        "обход интернета выключен"
    } else if !engine.running {
        "движок обхода не запущен"
    } else if settings.tgws_enabled && !proxy.running {
        "прокси Telegram не запущен"
    } else if settings.tgws_enabled {
        "обход и Telegram работают"
    } else {
        "обход работает, Telegram выключен"
    };

    TraySnapshot {
        healthy,
        tooltip: if healthy {
            format!("Manka — {reason}")
        } else {
            format!("Manka — не работает: {reason}")
        },
    }
}

fn apply_tray(app: &tauri::AppHandle, snap: TraySnapshot) {
    let handle = app.clone();
    let _ = app.run_on_main_thread(move || {
        let Some(tray) = handle.tray_by_id("main") else {
            return;
        };
        if let Ok(icon) = tray_image(snap.healthy) {
            let _ = tray.set_icon(Some(icon));
        }
        let _ = tray.set_tooltip(Some(snap.tooltip.as_str()));
    });
}

/// Recompute tray icon/tooltip. Cheap enough to call after every engine/proxy
/// action and from the polling watcher that catches crashes.
pub(crate) async fn refresh_tray(app: &tauri::AppHandle) {
    let state = app.state::<CoreState>();
    let snap = tray_snapshot(&state).await;
    let changed = match state.tray.lock() {
        Ok(mut last) => {
            if last.as_ref() == Some(&snap) {
                false
            } else {
                *last = Some(snap.clone());
                true
            }
        }
        Err(_) => true,
    };
    if changed {
        apply_tray(app, snap);
    }
}

fn show_main_window(app: &AppHandle) {
    if let Some(panel) = app.get_webview_window("tray") {
        let _ = panel.hide();
    }
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

fn toggle_tray_panel(app: &AppHandle, cursor: PhysicalPosition<f64>) {
    let Some(panel) = app.get_webview_window("tray") else {
        show_main_window(app);
        return;
    };
    if panel.is_visible().unwrap_or(false) {
        let _ = panel.hide();
        return;
    }

    // Anchor the panel above the cursor/tray icon. Prefer the live cursor
    // position over the event payload: on Windows the tray event can arrive
    // late or report a stale point, and the panel then appeared in the middle
    // of the screen. Tauri reports physical pixels, so outer_size is used in
    // the same coordinate space.
    let cursor = panel.cursor_position().unwrap_or(cursor);
    if let Ok(size) = panel.outer_size() {
        let mut x = cursor.x - size.width as f64 / 2.0;
        let mut y = cursor.y - size.height as f64 - 12.0;
        if let Ok(Some(monitor)) = panel.monitor_from_point(cursor.x, cursor.y) {
            // Work area excludes the taskbar. Using the full monitor size let
            // the panel overlap the taskbar, which then drew over its bottom.
            let work = monitor.work_area();
            let min_x = work.position.x as f64 + 8.0;
            let min_y = work.position.y as f64 + 8.0;
            let max_x = (work.position.x + work.size.width as i32) as f64 - size.width as f64 - 8.0;
            let max_y =
                (work.position.y + work.size.height as i32) as f64 - size.height as f64 - 8.0;
            x = x.clamp(min_x, max_x.max(min_x));
            y = y.clamp(min_y, max_y.max(min_y));
        }
        let _ = panel.set_position(PhysicalPosition::new(x as i32, y as i32));
    }

    let _ = panel.show();
    let _ = panel.set_focus();
}

/// Focus events are unreliable for this always-on-top borderless window on
/// Windows: clicking the desktop may not move focus to a normal app, so the
/// panel stayed open. Poll the mouse button and the cursor rectangle while the
/// panel is visible; a click outside closes it just like a native popup.
fn cursor_over_tray(app: &AppHandle, point: POINT) -> bool {
    let Some(tray) = app.tray_by_id("main") else {
        return false;
    };
    let Ok(Some(rect)) = tray.rect() else {
        return false;
    };
    let scale = app
        .get_webview_window("tray")
        .and_then(|w| w.current_monitor().ok().flatten())
        .map(|m| m.scale_factor())
        .unwrap_or(1.0);
    let pos = rect.position.to_physical::<i32>(scale);
    let size = rect.size.to_physical::<u32>(scale);
    const PAD: i32 = 6;
    point.x >= pos.x - PAD
        && point.y >= pos.y - PAD
        && point.x < pos.x + size.width as i32 + PAD
        && point.y < pos.y + size.height as i32 + PAD
}

fn spawn_outside_click_watcher(app: &tauri::App) {
    let handle = app.handle().clone();
    tauri::async_runtime::spawn(async move {
        let mut was_down = false;
        loop {
            tokio::time::sleep(Duration::from_millis(80)).await;
            let Some(panel) = handle.get_webview_window("tray") else {
                continue;
            };
            let Ok(raw) = panel.hwnd() else {
                continue;
            };
            let hwnd = raw.0;
            // Use native visibility/rect instead of Tauri's cached state: the
            // panel can be shown by the tray click before the async state
            // catches up, and then the watcher would skip every click.
            if unsafe { IsWindowVisible(hwnd) } == 0 {
                was_down = false;
                continue;
            }
            let down = unsafe {
                GetAsyncKeyState(VK_LBUTTON as i32) < 0 || GetAsyncKeyState(VK_RBUTTON as i32) < 0
            };
            if down && !was_down && should_hide_on_blur() {
                let mut point = POINT { x: 0, y: 0 };
                let mut rect = RECT {
                    left: 0,
                    top: 0,
                    right: 0,
                    bottom: 0,
                };
                if unsafe { GetCursorPos(&mut point) } != 0
                    && unsafe { GetWindowRect(hwnd, &mut rect) } != 0
                {
                    let inside = point.x >= rect.left
                        && point.y >= rect.top
                        && point.x < rect.right
                        && point.y < rect.bottom;
                    // A click on the tray icon itself must reach the toggle
                    // handler; hiding here first would turn "close" into
                    // "hide, then immediately reopen".
                    if !inside && !cursor_over_tray(&handle, point) {
                        let _ = panel.hide();
                        // Tauri state can lag behind; hide the native window
                        // even if hide() saw a stale value.
                        unsafe { ShowWindow(hwnd, SW_HIDE) };
                    }
                }
            }
            was_down = down;
        }
    });
}

/// Build the small borderless dashboard that opens from the tray icon. The
/// native checkmark menu is intentionally gone: it could not show the current
/// strategy, proxy address or actions in a readable way.
pub(crate) fn create_tray_panel(app: &tauri::App) -> tauri::Result<()> {
    let panel = WebviewWindowBuilder::new(app, "tray", WebviewUrl::App("index.html".into()))
        .title("Manka")
        .inner_size(360.0, 470.0)
        .resizable(false)
        .decorations(false)
        .transparent(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .shadow(true)
        .visible(false)
        .build()?;
    let _ = panel.set_always_on_top(true);
    spawn_outside_click_watcher(app);
    Ok(())
}

pub(crate) fn build_tray(app: &tauri::App) -> tauri::Result<()> {
    let settings = settings_of(&app.state::<CoreState>());
    let initial = TraySnapshot {
        healthy: settings.enabled,
        tooltip: "Manka".to_string(),
    };
    let mut builder = TrayIconBuilder::with_id("main")
        .tooltip("Manka")
        .on_tray_icon_event(|tray, event| match event {
            TrayIconEvent::Click {
                button: MouseButton::Left | MouseButton::Right,
                button_state: MouseButtonState::Up,
                position,
                ..
            } => {
                mark_tray_click();
                toggle_tray_panel(tray.app_handle(), position);
            }
            TrayIconEvent::DoubleClick {
                button: MouseButton::Left,
                ..
            } => show_main_window(tray.app_handle()),
            _ => {}
        });
    if let Ok(icon) = tray_image(initial.healthy) {
        builder = builder.icon(icon);
    }
    builder.build(app)?;
    Ok(())
}
