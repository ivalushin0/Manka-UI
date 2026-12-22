use std::sync::atomic::{AtomicI64, Ordering};

use tauri::image::Image;
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, LogicalSize, Manager, PhysicalPosition, WebviewUrl, WebviewWindowBuilder};
use windows_sys::Win32::UI::WindowsAndMessaging::SetForegroundWindow;

use crate::state::{settings_of, CoreState, TraySnapshot};

/// The click that opens the panel also moves focus away from it on Windows.
/// Ignore the resulting blur briefly so the open/close toggle does not fight
/// the focus event.
static LAST_TRAY_CLICK: AtomicI64 = AtomicI64::new(0);
const TRAY_CLICK_BLUR_GUARD_MS: i64 = 320;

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
    let (engine, proxy) = crate::engine::statuses(state).await;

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

fn position_panel(panel: &tauri::WebviewWindow, anchor: PhysicalPosition<f64>) {
    if let Ok(size) = panel.outer_size() {
        let mut x = anchor.x - size.width as f64 / 2.0;
        let mut y = anchor.y - size.height as f64 - 12.0;
        if let Ok(Some(monitor)) = panel.monitor_from_point(anchor.x, anchor.y) {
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

    let anchor = panel.cursor_position().unwrap_or(cursor);
    position_panel(&panel, anchor);
    let _ = panel.show();
    let _ = panel.set_focus();
    // Explicitly claim foreground activation so Windows reliably fires
    // `WindowEvent::Focused(false)` when the user clicks anywhere outside
    // (desktop, taskbar or another app) — no `GetAsyncKeyState` polling loop.
    if let Ok(raw) = panel.hwnd() {
        unsafe {
            let _ = SetForegroundWindow(raw.0);
        }
    }
}

/// Resize the tray panel height dynamically to match the modular tiles actually
/// rendered (e.g., with or without Telegram / WARP / AI), keeping it anchored
/// cleanly above the taskbar.
#[tauri::command]
pub fn resize_tray_panel(app: AppHandle, height: f64) -> Result<(), String> {
    let Some(panel) = app.get_webview_window("tray") else {
        return Ok(());
    };
    let clamped = height.clamp(220.0, 560.0).ceil();
    let _ = panel.set_size(LogicalSize::new(344.0, clamped));
    if panel.is_visible().unwrap_or(false) {
        if let Ok(pos) = panel.outer_position() {
            if let Ok(size) = panel.outer_size() {
                let cx = pos.x as f64 + size.width as f64 / 2.0;
                let cy = pos.y as f64 + size.height as f64;
                if let Ok(Some(monitor)) = panel.monitor_from_point(cx, cy) {
                    let work = monitor.work_area();
                    let min_y = work.position.y as f64 + 8.0;
                    let max_y = (work.position.y + work.size.height as i32) as f64
                        - size.height as f64
                        - 8.0;
                    let new_y = (pos.y as f64).clamp(min_y, max_y.max(min_y));
                    let _ = panel.set_position(PhysicalPosition::new(pos.x, new_y as i32));
                }
            }
        }
    }
    Ok(())
}

/// Build the compact Material 3 Quick Tiles popup that opens from the tray icon.
pub(crate) fn create_tray_panel(app: &tauri::App) -> tauri::Result<()> {
    let panel = WebviewWindowBuilder::new(app, "tray", WebviewUrl::App("index.html".into()))
        .title("Manka")
        .inner_size(344.0, 380.0)
        .resizable(false)
        .decorations(false)
        .transparent(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .shadow(true)
        .visible(false)
        .build()?;
    let _ = panel.set_always_on_top(true);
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
