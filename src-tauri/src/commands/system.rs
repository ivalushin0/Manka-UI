use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_opener::OpenerExt;

use crate::engine::stop_everything;
use crate::state::{app_log, persist_settings, settings_of, CoreState};

fn log_path(state: &CoreState, name: &str) -> std::path::PathBuf {
    match name {
        "engine" => state.paths.logs().join("engine.log"),
        "tgws" | "proxy" => state.paths.logs().join("tgws.log"),
        "hubd" => state.paths.logs().join("hubd.log"),
        "dns" | "aidns" => state.paths.logs().join("dns-host.log"),
        _ => state.paths.logs().join("app.log"),
    }
}

#[derive(Serialize, ts_rs::TS)]
#[ts(export, rename = "LogInfo", export_to = "../../app/src/lib/generated/")]
pub struct LogInfoDto {
    pub exists: bool,
    #[ts(type = "number")]
    pub size: u64,
    #[ts(type = "number")]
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

/// Components, presets, lists and the installer live in the admin-only part of
/// `data/`. The unprivileged GUI can still control the engine through the
/// service, but these mutations must be explicit: return an actionable error
/// instead of a raw access-denied from the filesystem.
pub(crate) fn require_admin(action: &str) -> Result<(), String> {
    if manka_core::util::is_elevated() {
        Ok(())
    } else {
        Err(format!(
            "{action} требует прав администратора. Нажмите «Запустить от администратора» в настройках."
        ))
    }
}

#[tauri::command]
pub async fn relaunch_elevated(state: State<'_, CoreState>) -> Result<(), String> {
    relaunch_elevated_impl(&state).await
}

/// Shared with the startup path: a non-elevated launch with bypass enabled
/// must not sit there doing nothing until the user notices.
pub(crate) async fn relaunch_elevated_impl(state: &CoreState) -> Result<(), String> {
    // Stop our children first: the process used to exit immediately, leaving
    // an orphaned winws intercepting traffic with no manager around. Settings
    // stay untouched, so the elevated instance starts the engine again.
    crate::engine::stop_children(state).await;
    // Launch the elevated copy natively via ShellExecuteW("runas") instead of
    // hidden PowerShell (which triggers behavioral antivirus heuristics). The
    // `--relaunch-wait` flag makes the new instance wait briefly for us to
    // release the single-instance lock before initialising Tauri.
    manka_core::util::relaunch_elevated_with_args("--relaunch-wait")?;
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
            "services",
            "apps",
            "auto",
            "components",
            "telegram",
            "ai",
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
    require_admin("Автозапуск")?;
    apply_autostart(state.inner(), enabled)
}

fn escape_xml(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// `schtasks /Create /XML` only accepts the task XML as UTF-16LE with a BOM.
/// Writing plain UTF-8 (even with an XML declaration) fails with
/// "XML-файл пуст или поврежден".
fn autostart_xml_bytes(xml: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(2 + xml.len() * 2);
    out.extend_from_slice(&[0xFF, 0xFE]);
    for unit in xml.encode_utf16() {
        out.extend_from_slice(&unit.to_le_bytes());
    }
    out
}

/// `schtasks /Query /XML` returns UTF-16LE on Windows; accept UTF-8 too for
/// older builds/forwarders.
fn decode_schtasks_xml(bytes: &[u8]) -> String {
    if bytes.starts_with(&[0xFF, 0xFE]) {
        let mut units: Vec<u16> = Vec::with_capacity((bytes.len() - 2) / 2);
        for chunk in bytes[2..].chunks(2) {
            if chunk.len() == 2 {
                units.push(u16::from_le_bytes([chunk[0], chunk[1]]));
            }
        }
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(bytes).into_owned()
    }
}

fn autostart_xml(exe: &str, user_id: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <Triggers>
    <LogonTrigger>
      <Enabled>true</Enabled>
    </LogonTrigger>
  </Triggers>
  <Principals>
    <Principal id="Author">
      {user_id}
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>HighestAvailable</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <AllowHardTerminate>true</AllowHardTerminate>
    <StartWhenAvailable>true</StartWhenAvailable>
    <RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>
    <AllowStartOnDemand>true</AllowStartOnDemand>
    <Enabled>true</Enabled>
    <Hidden>false</Hidden>
    <RunOnlyIfIdle>false</RunOnlyIfIdle>
    <IdleSettings>
      <StopOnIdleEnd>false</StopOnIdleEnd>
      <RestartOnIdle>false</RestartOnIdle>
    </IdleSettings>
    <WakeToRun>false</WakeToRun>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>7</Priority>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>{exe_xml}</Command>
    </Exec>
  </Actions>
</Task>"#,
        exe_xml = escape_xml(exe)
    )
}

/// Also called at startup to migrate an existing task created by an older
/// build (AC-power-only, stop-on-idle) to the current settings.
pub(crate) fn apply_autostart(state: &CoreState, enabled: bool) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe = exe.to_string_lossy().to_string();
    if enabled {
        // Avoid re-writing the task on every startup when it is already
        // configured with the current exe path and battery/idle settings.
        let already_current = manka_core::util::hidden_command("schtasks")
            .args(["/Query", "/TN", "Manka", "/XML"])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| {
                let xml = decode_schtasks_xml(&o.stdout);
                xml.contains(&exe)
                    && xml
                        .contains("<DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>")
                    && xml.contains("<StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>")
                    && xml.contains("<ExecutionTimeLimit>PT0S</ExecutionTimeLimit>")
                    && xml.contains("<StopOnIdleEnd>false</StopOnIdleEnd>")
                    && xml.contains("<RunLevel>HighestAvailable</RunLevel>")
            })
            .unwrap_or(false);
        if already_current {
            let mut settings = settings_of(state);
            if !settings.autostart {
                settings.autostart = true;
                persist_settings(state, &settings)?;
            }
            return Ok(());
        }

        // Register via `schtasks /Create /XML` with no PowerShell spawn:
        // PowerShell `-ExecutionPolicy Bypass` on every boot is a behavioral AV
        // trigger. The XML task runs elevated at logon, on battery, with no
        // idle/time limits.
        let user_id = match (std::env::var("USERDOMAIN"), std::env::var("USERNAME")) {
            (Ok(d), Ok(u)) if !d.is_empty() && !u.is_empty() => {
                format!("<UserId>{}\\{}</UserId>", escape_xml(&d), escape_xml(&u))
            }
            (_, Ok(u)) if !u.is_empty() => format!("<UserId>{}</UserId>", escape_xml(&u)),
            _ => String::new(),
        };
        let xml = autostart_xml(&exe, &user_id);
        let xml_path = state.paths.temp().join("manka-autostart.xml");
        let xml_ok = std::fs::create_dir_all(state.paths.temp())
            .and_then(|_| std::fs::write(&xml_path, autostart_xml_bytes(&xml)))
            .is_ok()
            && manka_core::util::hidden_command("schtasks")
                .args([
                    "/Create",
                    "/TN",
                    "Manka",
                    "/XML",
                    &xml_path.to_string_lossy(),
                    "/F",
                ])
                .status()
                .map(|s| s.success())
                .unwrap_or(false);
        let _ = std::fs::remove_file(&xml_path);
        if !xml_ok {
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
pub async fn kill_orphans(state: State<'_, CoreState>) -> Result<usize, String> {
    if !manka_core::util::is_elevated() {
        return Err("Нужны права администратора, чтобы завершить процессы".into());
    }
    if crate::hub_client::is_active().await {
        return Err(
            "Движок управляется службой MankaHubd: остановите обход на главном экране".into(),
        );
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

/// One-time upgrade migration for installations that had system adapter DNS
/// or IPv6 policy applied by Manka ≤0.15. The LocalSystem service performs
/// the privileged restore; the GUI only clears the persisted backup after a
/// successful restore. Failures stay logged and are retried on the next launch.
pub(crate) async fn migrate_legacy_dns(state: &CoreState, service_active: bool) {
    let settings = settings_of(state);
    if !manka_core::dns::legacy_active(&settings) {
        return;
    }
    let result = if service_active {
        match crate::hub_client::restore_legacy_dns().await {
            Some(result) => result,
            None if manka_core::util::is_elevated() => {
                manka_core::dns::restore_legacy(&settings).await
            }
            None => {
                app_log(
                    state,
                    "legacy DNS restore deferred: service and elevation unavailable",
                );
                return;
            }
        }
    } else if manka_core::util::is_elevated() {
        manka_core::dns::restore_legacy(&settings).await
    } else {
        app_log(
            state,
            "legacy DNS restore deferred: administrator rights required",
        );
        return;
    };
    match result {
        Ok(()) => {
            let mut next = settings_of(state);
            next.dns_backup = None;
            next.ipv6_mode = "default".into();
            next.ipv6_backup = None;
            match persist_settings(state, &next) {
                Ok(()) => app_log(
                    state,
                    "legacy adapter DNS / IPv6 state restored; backup cleared",
                ),
                Err(e) => app_log(
                    state,
                    &format!("legacy DNS restored but clearing backup failed: {e}"),
                ),
            }
        }
        Err(e) => app_log(
            state,
            &format!("legacy DNS restore failed (will retry): {e}"),
        ),
    }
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
    require_admin("Полное удаление Manka")?;
    app_log(&state, "full uninstall requested");

    // 1. stop engine/proxy and kill leftovers
    crate::engine::stop_everything(&state).await;
    if manka_core::util::is_elevated() {
        manka_core::util::kill_stale_components(&state.paths.components());
    }

    // 2. autostart: scheduled task + Run key (apply_autostart removes both)
    let _ = apply_autostart(&state, false);

    // 3. system proxy (WhatsApp PAC) and all service-owned NRPT rules (Meta + AI)
    // — clean both explicitly so even a crashed service never leaves stale rules.
    crate::whatsapp_media::revert_system_pac(&state);
    if let Err(e) = manka_core::nrpt::clear_owned(&state.paths, manka_core::nrpt::META_OWNER).await
    {
        app_log(
            &state,
            &format!("Meta DNS NRPT cleanup on uninstall failed: {e}"),
        );
    }
    if let Err(e) = manka_core::nrpt::clear_owned(&state.paths, manka_core::nrpt::AI_OWNER).await {
        app_log(
            &state,
            &format!("AI DNS NRPT cleanup on uninstall failed: {e}"),
        );
    }

    // 3b. restore the previous resolver and IPv6 preference before deleting
    // settings. System DNS management was removed in 0.16; this only undoes
    // state written by older builds.
    let dns_settings = settings_of(&state);
    if manka_core::dns::legacy_active(&dns_settings) {
        match manka_core::dns::restore_legacy(&dns_settings).await {
            Ok(()) => app_log(
                &state,
                "legacy adapter DNS / IPv6 state restored on uninstall",
            ),
            Err(e) => app_log(
                &state,
                &format!("legacy DNS restore on uninstall failed: {e}"),
            ),
        }
    }

    // 3c. WARP split routes are a system-wide side effect too. Remove only the
    // entries Manka added to the include list; the user's own entries stay.
    let warp_settings = settings_of(&state);
    if !warp_settings.warp_split_managed_hosts.is_empty()
        || !warp_settings.warp_split_managed_ips.is_empty()
    {
        let sync = manka_core::warp_split::disable(
            &warp_settings.warp_split_managed_hosts,
            &warp_settings.warp_split_managed_ips,
        )
        .await;
        app_log(
            &state,
            &format!(
                "warp split cleanup: removed {} host(s), {} ip(s), {} error(s)",
                sync.removed_hosts.len(),
                sync.removed_ips.len(),
                sync.errors.len()
            ),
        );
    }

    // 4. MankaHubd service & WinDivert drivers: stop and delete them before
    // removing `data/` so locked service logs do not survive uninstall.
    if manka_core::util::is_elevated() {
        for svc in [crate::hub_client::SERVICE_NAME, "windivert", "windivert2"] {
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
    let engine_running = crate::engine::engine_running(&state).await;
    tokio::task::spawn_blocking(move || {
        manka_core::conflicts::scan(&paths, &settings, engine_running)
    })
    .await
    .map_err(|e| e.to_string())
}

/// Open Windows Security without scanning or launching third-party AV binaries
/// (`avpui.exe` / `avp.exe`), which triggers Endpoint Security Self-Defense.
#[tauri::command]
pub fn open_antivirus(app: tauri::AppHandle, state: State<'_, CoreState>) -> Result<(), String> {
    app.opener()
        .open_url("windowsdefender://", None::<&str>)
        .map_err(|e| format!("Не удалось открыть центр безопасности Windows: {e}"))?;
    app_log(&state, "opened Windows Security UI");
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
    require_admin("Обновление списков")?;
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
    // winws/winws2 reads hostlist files at startup; restart when active in
    // list scope so newly downloaded domains apply right away.
    if s.enabled
        && s.bypass_scope != "all"
        && crate::engine::engine_running(&state).await
        && (manka_core::util::is_elevated() || crate::hub_client::is_active().await)
    {
        let _ = crate::engine::bring_engine_up(&state).await;
    }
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
    let service_active = crate::hub_client::is_active().await;
    tauri::async_runtime::spawn_blocking(move || {
        manka_core::doctor::run_with_service(&paths, &settings, service_active)
    })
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn autostart_xml_is_utf16_and_escaped() {
        let xml = autostart_xml(
            r"C:\Program Files\Manka & Co\manka.exe",
            r"<UserId>TEST\user</UserId>",
        );
        assert!(xml.contains(r#"encoding="UTF-16""#));
        assert!(xml.contains(r"<Command>C:\Program Files\Manka &amp; Co\manka.exe</Command>"));
        assert!(xml.contains("<StopOnIdleEnd>false</StopOnIdleEnd>"));
        assert!(xml.contains("<RunLevel>HighestAvailable</RunLevel>"));

        let bytes = autostart_xml_bytes(&xml);
        assert_eq!(&bytes[..2], &[0xFF, 0xFE]);
        let decoded = decode_schtasks_xml(&bytes);
        assert!(decoded.contains(r"Manka &amp; Co"));

        // Older schtasks builds may print UTF-8; the decoder must not panic.
        let utf8 = br#"<?xml version="1.0"?><Task/>"#;
        assert!(decode_schtasks_xml(utf8).contains("<Task/>"));
    }
}
