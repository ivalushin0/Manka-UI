use serde::Serialize;
use tauri::{Emitter, State};
use tauri_plugin_opener::OpenerExt;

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
                let key = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
                let reg = manka_core::util::hidden_command("reg")
                    .args(["add", key, "/v", "Manka", "/t", "REG_SZ", "/d", &exe, "/f"])
                    .status()
                    .map_err(|e| e.to_string())?;
                if !reg.success() {
                    return Err("Не удалось создать автозапуск".into());
                }
            }
        }
    } else {
        let _ = manka_core::util::hidden_command("schtasks")
            .args(["/Delete", "/TN", "Manka", "/F"])
            .status();
        let _ = manka_core::util::hidden_command("reg")
            .args([
                "delete",
                r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run",
                "/v",
                "Manka",
                "/f",
            ])
            .status();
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
pub fn doctor_run(state: State<'_, CoreState>) -> manka_core::doctor::DoctorReport {
    manka_core::doctor::run(&state.paths, &settings_of(&state))
}

#[tauri::command]
pub fn doctor_export(state: State<'_, CoreState>) -> Result<String, String> {
    let path = manka_core::doctor::export(&state.paths, &settings_of(&state))?;
    app_log(&state, &format!("diagnostics exported: {}", path.display()));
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
