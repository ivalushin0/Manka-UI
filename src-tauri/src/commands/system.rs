use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_opener::OpenerExt;

use crate::engine::stop_everything;
use crate::state::{app_log, persist_settings, settings_of, CoreState};

fn log_path(state: &CoreState, name: &str) -> std::path::PathBuf {
    match name {
        "engine" => state.paths.logs().join("engine.log"),
        "tgws" | "proxy" => state.paths.logs().join("tgws.log"),
        _ => state.paths.logs().join("app.log"),
    }
}

#[derive(Serialize)]
pub struct LogInfoDto {
    pub exists: bool,
    pub size: u64,
    pub modified: i64,
}

#[tauri::command]
pub fn log_info(state: State<'_, CoreState>, name: String) -> LogInfoDto {
    let path = log_path(&state, &name);
    match std::fs::metadata(&path) {
        Ok(meta) => {
            let modified = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as i64)
                .unwrap_or(0);
            LogInfoDto {
                exists: true,
                size: meta.len(),
                modified,
            }
        }
        Err(_) => LogInfoDto {
            exists: false,
            size: 0,
            modified: 0,
        },
    }
}

#[tauri::command]
pub fn read_log(state: State<'_, CoreState>, name: String, lines: usize) -> Vec<String> {
    manka_core::util::tail_lines(&log_path(&state, &name), lines.clamp(1, 2000))
}

#[tauri::command]
pub fn clear_log(state: State<'_, CoreState>, name: String) -> Result<(), String> {
    std::fs::write(log_path(&state, &name), b"").map_err(|e| e.to_string())
}

#[tauri::command]
pub fn is_elevated() -> bool {
    manka_core::util::is_elevated()
}

#[tauri::command]
pub async fn relaunch_elevated(state: State<'_, CoreState>) -> Result<(), String> {
    relaunch_elevated_impl(&state).await
}

/// Shared with the startup path: a non-elevated launch with bypass enabled
/// must not sit there doing nothing until the user notices.
pub(crate) async fn relaunch_elevated_impl(state: &CoreState) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe = exe.to_string_lossy().replace('\'', "''");
    // Stop our children first: the process used to exit immediately, leaving
    // an orphaned winws intercepting traffic with no manager around. Settings
    // stay untouched, so the elevated instance starts the engine again.
    let engine_log = state.paths.logs().join("engine.log");
    let proxy_log = state.paths.logs().join("tgws.log");
    state.processes.stop_all(&engine_log, &proxy_log).await;
    // The single-instance lock is held by this process, so the elevated copy
    // must start after we exit. PowerShell waits 2s, shows the UAC prompt and
    // launches the app; this process then terminates to release the lock.
    let script = format!("Start-Sleep -Seconds 2; Start-Process -FilePath '{exe}' -Verb RunAs");
    manka_core::util::hidden_command("powershell")
        .args(["-NoProfile", "-WindowStyle", "Hidden", "-Command", &script])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .map_err(|e| e.to_string())?;
    std::process::exit(0);
}

#[tauri::command]
pub fn open_url(app: tauri::AppHandle, url: String) -> Result<(), String> {
    // The URL can come from remote markdown (kit descriptions, release notes),
    // so only allow the two schemes we ever intend to open.
    let lower = url.to_lowercase();
    if !(lower.starts_with("https://") || lower.starts_with("tg://")) {
        return Err(format!("Запрещённая схема URL: {url}"));
    }
    app.opener()
        .open_url(url, None::<&str>)
        .map_err(|e| e.to_string())
}

/// Show the main window from the tray panel and optionally switch its screen.
/// The screen goes through an allowlist because it crosses the webview boundary.
#[tauri::command]
pub fn show_main(app: AppHandle, screen: Option<String>) -> Result<(), String> {
    if let Some(panel) = app.get_webview_window("tray") {
        let _ = panel.hide();
    }
    let main = app
        .get_webview_window("main")
        .ok_or("Главное окно Manka не найдено")?;
    let _ = main.show();
    let _ = main.unminimize();
    let _ = main.set_focus();
    if let Some(screen) = screen {
        const ALLOWED: &[&str] = &[
            "home",
            "bypass",
            "strategies",
            "auto",
            "components",
            "telegram",
            "warp",
            "monitor",
            "doctor",
            "settings",
            "logs",
        ];
        if ALLOWED.contains(&screen.as_str()) {
            let _ = app.emit_to("main", "navigate", screen);
        }
    }
    Ok(())
}

#[tauri::command]
pub async fn quit_app(app: AppHandle, state: State<'_, CoreState>) -> Result<(), String> {
    stop_everything(&state).await;
    app.exit(0);
    Ok(())
}

#[tauri::command]
pub fn open_data_dir(state: State<'_, CoreState>) -> Result<(), String> {
    std::process::Command::new("explorer")
        .arg(state.paths.root())
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn open_logs_dir(state: State<'_, CoreState>) -> Result<(), String> {
    std::process::Command::new("explorer")
        .arg(state.paths.logs())
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub fn open_lists_dir(state: State<'_, CoreState>) -> Result<(), String> {
    std::process::Command::new("explorer")
        .arg(state.paths.lists())
        .spawn()
        .map(|_| ())
        .map_err(|e| e.to_string())
}

/// HKCU Run key without the prefix: the native helper is rooted at HKCU.
const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

#[tauri::command]
pub fn set_autostart(state: State<'_, CoreState>, enabled: bool) -> Result<(), String> {
    apply_autostart(state.inner(), enabled)
}

/// Also called at startup to migrate an existing task created by an older
/// build (AC-power-only, stop-on-idle) to the current settings.
pub(crate) fn apply_autostart(state: &CoreState, enabled: bool) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe = exe.to_string_lossy().to_string();
    if enabled {
        // A scheduled task with the highest run level starts Manka elevated at
        // logon without a UAC prompt (the task is created by the elevated app).
        // The default schtasks settings start only on AC power and can stop the
        // task when the machine is no longer idle — on a laptop that meant
        // "Manka worked yesterday but not this morning".
        let script = format!(
            r#"$ErrorActionPreference='Stop'
$exe = '{exe}'
$action = New-ScheduledTaskAction -Execute $exe
$trigger = New-ScheduledTaskTrigger -AtLogOn
$settings = New-ScheduledTaskSettingsSet -AllowStartIfOnBatteries -DontStopIfGoingOnBatteries -DontStopOnIdleEnd -ExecutionTimeLimit ([TimeSpan]::Zero) -MultipleInstances IgnoreNew -StartWhenAvailable
$principal = New-ScheduledTaskPrincipal -UserId "$env:USERDOMAIN\$env:USERNAME" -LogonType Interactive -RunLevel Highest
Register-ScheduledTask -TaskName 'Manka' -Action $action -Trigger $trigger -Settings $settings -Principal $principal -Force | Out-Null
"#,
            exe = exe.replace('\'', "''")
        );
        let task_ok = manka_core::util::hidden_command("powershell")
            .args([
                "-NoProfile",
                "-WindowStyle",
                "Hidden",
                "-ExecutionPolicy",
                "Bypass",
                "-Command",
                &script,
            ])
            .status()
            .map(|s| s.success())
            .unwrap_or(false);
        if !task_ok {
            // Older Windows versions without the ScheduledTasks PowerShell
            // module: fall back to schtasks, then to the Run key.
            let task = manka_core::util::hidden_command("schtasks")
                .args([
                    "/Create",
                    "/SC",
                    "ONLOGON",
                    "/TN",
                    "Manka",
                    "/TR",
                    &format!("\"{exe}\""),
                    "/RL",
                    "HIGHEST",
                    "/F",
                ])
                .status();
            let task_ok = task.map(|s| s.success()).unwrap_or(false);
            if !task_ok {
                // Run key via the native registry API — no console helper.
                manka_core::util::reg_set_hkcu_sz(RUN_KEY, "Manka", &exe)?;
            }
        }
    } else {
        let _ = manka_core::util::hidden_command("schtasks")
            .args(["/Delete", "/TN", "Manka", "/F"])
            .status();
        manka_core::util::reg_delete_hkcu(RUN_KEY, "Manka");
    }
    let mut settings = settings_of(state);
    settings.autostart = enabled;
    persist_settings(state, &settings)?;
    Ok(())
}

/// Kill winws/tg-ws-proxy processes left over from a previous run (crashes,
/// exits without cleanup). Requires elevation: the orphans are elevated too.
#[tauri::command]
pub fn kill_orphans(state: State<'_, CoreState>) -> Result<usize, String> {
    if !manka_core::util::is_elevated() {
        return Err("Нужны права администратора, чтобы завершить процессы".into());
    }
    let killed = manka_core::util::kill_stale_components(&state.paths.components());
    app_log(&state, &format!("killed {killed} orphan process(es)"));
    Ok(killed)
}

/// One-click "give me back a clean network": stop the engine and the proxy,
/// then kill any leftover processes. Settings are preserved (enabled flags
/// are reset by stop_everything, so nothing restarts behind the user's back).
#[tauri::command]
pub async fn emergency_stop(
    app: tauri::AppHandle,
    state: State<'_, CoreState>,
) -> Result<String, String> {
    crate::engine::stop_everything(&state).await;
    let mut killed = 0usize;
    if manka_core::util::is_elevated() {
        killed = manka_core::util::kill_stale_components(&state.paths.components());
    }
    app_log(
        &state,
        &format!("emergency stop (killed {killed} leftover process(es))"),
    );
    crate::tray::refresh_tray(&app).await;
    let _ = app.emit("status-changed", ());
    Ok(if killed > 0 {
        format!("Всё остановлено, завершено оставшихся процессов: {killed}")
    } else {
        "Всё остановлено".to_string()
    })
}

/// Remove Manka without a trace and launch the system uninstaller:
/// processes → autostart (task + Run key) → system PAC → WinDivert driver →
/// the whole data directory (components, lists, settings, logs) → NSIS
/// uninstaller for the program files. Every system change Manka ever made is
/// reverted to the pre-install state.
#[tauri::command]
pub async fn full_uninstall(
    app: tauri::AppHandle,
    state: State<'_, CoreState>,
) -> Result<(), String> {
    app_log(&state, "full uninstall requested");

    // 1. stop engine/proxy and kill leftovers
    crate::engine::stop_everything(&state).await;
    if manka_core::util::is_elevated() {
        manka_core::util::kill_stale_components(&state.paths.components());
    }

    // 2. autostart: scheduled task + Run key (apply_autostart removes both)
    let _ = apply_autostart(&state, false);

    // 3. system proxy (WhatsApp PAC) — only if it is ours
    crate::whatsapp_media::revert_system_pac(&state);

    // 4. WinDivert driver: winws registers it on demand; stop and delete the
    // service entries so no kernel driver remains after uninstall (native SCM)
    if manka_core::util::is_elevated() {
        for svc in ["windivert", "windivert2"] {
            manka_core::util::service_stop_delete(svc);
        }
    }

    // 5. the whole data directory (components, lists, settings, logs) plus the
    // pre-0.4 legacy location. Errors are ignored: a locked log must not
    // abort the uninstall.
    let root = state.paths.root().to_path_buf();
    let legacy = root
        .parent()
        .map(|p| p.join("Manka"))
        .filter(|p| p != &root);
    let _ = std::fs::remove_dir_all(&root);
    if let Some(legacy) = legacy {
        let _ = std::fs::remove_dir_all(legacy);
    }

    // 6. system uninstaller removes the program files and shortcuts
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            if let Some(uninstaller) = find_uninstaller(dir) {
                let _ = std::process::Command::new(uninstaller).spawn();
            }
        }
    }
    app.exit(0);
    #[allow(unreachable_code)]
    Ok(())
}

/// The NSIS uninstaller name varies between Tauri versions; find it by glob.
fn find_uninstaller(dir: &std::path::Path) -> Option<std::path::PathBuf> {
    let entries = std::fs::read_dir(dir).ok()?;
    entries.flatten().map(|e| e.path()).find(|p| {
        p.file_name()
            .and_then(|n| n.to_str())
            .map(|n| n.to_lowercase().starts_with("uninstall") && n.ends_with(".exe"))
            .unwrap_or(false)
    })
}

// ---------------------------------------------------------------- environment scan (wizard)

/// Scan for other DPI tools, leftovers and the antivirus that would fight
/// Manka. Read-only; the wizard offers per-item actions based on the result.
#[tauri::command]
pub async fn scan_environment(
    state: State<'_, CoreState>,
) -> Result<manka_core::conflicts::ScanResult, String> {
    let paths = state.paths.clone();
    let settings = settings_of(&state);
    let engine_running = state.processes.engine_running().await;
    tokio::task::spawn_blocking(move || {
        manka_core::conflicts::scan(&paths, &settings, engine_running)
    })
    .await
    .map_err(|e| e.to_string())
}

/// Open the detected antivirus UI (avpui.exe for Kaspersky) so the user can
/// add exclusions *before* the components are installed and deleted again.
#[tauri::command]
pub fn open_antivirus(state: State<'_, CoreState>) -> Result<(), String> {
    let procs = manka_core::util::find_processes(&["avpui.exe", "avp.exe"]);
    let target = procs
        .iter()
        .find(|(_, n, p)| n.eq_ignore_ascii_case("avpui.exe") && !p.is_empty())
        .or_else(|| procs.iter().find(|(_, _, p)| !p.is_empty()));
    let Some((_, name, path)) = target else {
        return Err("Не удалось найти окно антивируса — откройте его вручную".into());
    };
    std::process::Command::new(path)
        .spawn()
        .map_err(|e| format!("{name}: {e}"))?;
    app_log(&state, &format!("opened antivirus UI: {name}"));
    Ok(())
}

/// Kill a conflicting process found by the scan. Input is validated against
/// the known-tools list and must not be one of Manka's own components.
#[tauri::command]
pub fn kill_conflicting(state: State<'_, CoreState>, pid: u32) -> Result<(), String> {
    if !manka_core::util::is_elevated() {
        return Err("Нужны права администратора, чтобы завершить процесс".into());
    }
    let target = manka_core::util::find_processes(manka_core::conflicts::CONFLICTING)
        .into_iter()
        .find(|(p, _, _)| *p == pid)
        .ok_or_else(|| "Процесс не найден — возможно, он уже завершён".to_string())?;
    let root = state.paths.components().to_string_lossy().to_lowercase();
    if !target.2.is_empty() && target.2.to_lowercase().starts_with(&root) {
        return Err("Это процесс самой Manka — им управляет главное окно".into());
    }
    if !manka_core::util::terminate_pid(pid) {
        return Err(format!("Не удалось завершить {} (PID {pid})", target.1));
    }
    app_log(
        &state,
        &format!("killed conflicting process {} (PID {pid})", target.1),
    );
    Ok(())
}

// ---------------------------------------------------------------- P2: lists / doctor / watchdog

#[tauri::command]
pub async fn lists_update_now(
    app: tauri::AppHandle,
    state: State<'_, CoreState>,
) -> Result<manka_core::lists::ListsReport, String> {
    let settings = settings_of(&state);
    let report = manka_core::lists::update(&state.paths, &settings).await;
    if report.sources_ok == 0 {
        return Err(if report.errors.is_empty() {
            "Нет источников списков".to_string()
        } else {
            report.errors.join("; ")
        });
    }
    let mut s = settings_of(&state);
    s.last_lists_update = report.updated_at;
    let _ = persist_settings(&state, &s);
    app_log(
        &state,
        &format!(
            "lists updated: {} domains, {} source(s) ok, {} failed",
            report.domains, report.sources_ok, report.sources_failed
        ),
    );
    let _ = app.emit("lists-updated", &report);
    Ok(report)
}

#[tauri::command]
pub async fn doctor_run(
    state: State<'_, CoreState>,
) -> Result<manka_core::doctor::DoctorReport, String> {
    // The report probes adapters and DNS; keep it off the main thread so the
    // window does not freeze for a few seconds while the Doctor runs.
    let paths = state.paths.clone();
    let settings = settings_of(&state);
    tauri::async_runtime::spawn_blocking(move || manka_core::doctor::run(&paths, &settings))
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn doctor_export(state: State<'_, CoreState>) -> Result<String, String> {
    let paths = state.paths.clone();
    let settings = settings_of(&state);
    let log_paths = paths.clone();
    let path =
        tauri::async_runtime::spawn_blocking(move || manka_core::doctor::export(&paths, &settings))
            .await
            .map_err(|e| e.to_string())??;
    manka_core::util::append_log(
        &log_paths.logs().join("app.log"),
        &format!("diagnostics exported: {}", path.display()),
    );
    Ok(path.to_string_lossy().to_string())
}

#[tauri::command]
pub async fn watchdog_check_now(
    app: tauri::AppHandle,
    state: State<'_, CoreState>,
) -> Result<manka_core::watchdog::WatchdogReport, String> {
    let settings = settings_of(&state);
    let report = manka_core::watchdog::check(&settings).await;
    let mut s = settings_of(&state);
    s.last_watchdog_check = report.checked_at;
    if report.checked {
        s.last_check = report.checked_at;
        s.last_check_rate = report.percent as i64;
        if report.healthy {
            s.watchdog_fail_streak = 0;
            if let Some(active) = s.active_strategy(s.engine).cloned() {
                s.last_known_good = active;
            }
        }
    }
    let _ = persist_settings(&state, &s);
    app_log(
        &state,
        &format!(
            "watchdog (manual): healthy={} {}",
            report.healthy, report.detail
        ),
    );
    let _ = app.emit("watchdog", &report);
    Ok(report)
}
