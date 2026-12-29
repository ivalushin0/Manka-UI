use manka_core::model::{ComponentStatus, Engine, ProcessStatus, Strategy};
use manka_core::settings::Settings;
use manka_core::{builtin, components, repository, store};
use serde::Serialize;
use tauri::{Emitter, State};

use crate::engine::{bring_engine_down, bring_engine_up, start_proxy_impl};
use crate::state::{app_log, persist_settings, settings_of, CoreState};
use crate::tray::refresh_tray;

#[derive(Serialize, ts_rs::TS)]
#[ts(
    export,
    rename = "TargetGroup",
    export_to = "../../app/src/lib/generated/"
)]
pub struct TargetGroupDto {
    pub id: String,
    pub title: String,
    pub urls: Vec<String>,
    /// Hosts used when the group is saved as a per-service profile.
    pub domains: Vec<String>,
}

#[derive(Serialize, ts_rs::TS)]
#[ts(export, rename = "KitInfo", export_to = "../../app/src/lib/generated/")]
pub struct KitDto {
    pub id: String,
    pub name: String,
    pub version: String,
}

/// A winws/tg-ws-proxy process that is not managed by this Manka instance:
/// leftovers of a crash or of an exit without cleanup. While it lives, it
/// keeps altering traffic with a stale config and the UI shows "bypass off" —
/// the most confusing state possible, so it is surfaced as a banner.
#[derive(Serialize, ts_rs::TS)]
#[ts(
    export,
    rename = "OrphanProcess",
    export_to = "../../app/src/lib/generated/"
)]
pub struct OrphanDto {
    pub pid: u32,
    pub name: String,
    pub path: String,
}

#[derive(Serialize, ts_rs::TS)]
#[ts(export, rename = "AppData", export_to = "../../app/src/lib/generated/")]
pub struct AppDto {
    pub version: String,
    pub data_dir: String,
    pub elevated: bool,
    pub settings: Settings,
    pub strategies: Vec<Strategy>,
    pub engine: ProcessStatus,
    pub proxy: ProcessStatus,
    pub components: Vec<ComponentStatus>,
    pub target_groups: Vec<TargetGroupDto>,
    pub kits: Vec<KitDto>,
    pub history: Vec<manka_core::history::HistoryRun>,
    pub orphans: Vec<OrphanDto>,
    /// Why the engine failed to start last time (None when it runs or was
    /// never started). Shown on the Home screen next to "движок остановлен".
    pub engine_error: Option<String>,
    /// Hide Telegram entirely when Telegram Desktop is not installed: a proxy
    /// button for an app the user does not have is only confusing.
    pub telegram_installed: bool,
    /// Cloudflare WARP is optional; its card and navigation entry appear only
    /// when the official client is installed.
    pub warp_installed: bool,
    /// The LocalSystem service is running and answers the pipe. Lets the UI
    /// keep bypass controls enabled in an unprivileged GUI.
    pub service_active: bool,
    /// Corrupt settings awaiting restore/reset. Normal saves are blocked until
    /// the user decides, so defaults can never overwrite the original.
    pub settings_recovery: Option<manka_core::settings::SettingsRecovery>,
}

fn detect_orphans(
    state: &CoreState,
    engine: &ProcessStatus,
    proxy: &ProcessStatus,
) -> Vec<OrphanDto> {
    const NAMES: &[&str] = &["winws.exe", "winws2.exe", "ciadpi.exe", "tg-ws-proxy.exe"];
    let root = state.paths.components().to_string_lossy().to_lowercase();
    let mut out = Vec::new();
    for (pid, name, path) in manka_core::util::find_processes(NAMES) {
        // our own children are managed, everything else is an orphan
        if Some(pid) == engine.pid || Some(pid) == proxy.pid {
            continue;
        }
        let lower = path.to_lowercase();
        let ours = !lower.is_empty() && lower.starts_with(&root);
        // An elevated orphan's path is invisible to a non-elevated query —
        // exactly the case we must surface (Manka not elevated, winws running).
        let hidden = lower.is_empty();
        if ours || hidden {
            out.push(OrphanDto { pid, name, path });
        }
    }
    out
}

#[tauri::command]
pub async fn get_state(state: State<'_, CoreState>) -> Result<AppDto, String> {
    let settings = settings_of(&state);
    let (engine, proxy) = crate::engine::statuses(&state).await;
    let components = components::status(&state.paths);
    let target_groups = manka_core::TARGET_GROUPS
        .iter()
        .map(|(id, title, urls)| TargetGroupDto {
            id: (*id).to_string(),
            title: (*title).to_string(),
            urls: urls.iter().map(|u| (*u).to_string()).collect(),
            domains: manka_core::group_domains(id),
        })
        .collect();
    let kits = store::installed_kits_list(&state.paths)
        .into_iter()
        .map(|(id, name, version)| KitDto { id, name, version })
        .collect();
    let strategies = repository::all(&state.paths);
    let history = manka_core::history::load(&state.paths);
    let orphans = detect_orphans(&state, &engine, &proxy);
    let engine_error = if engine.running {
        None
    } else {
        state
            .last_engine_error
            .lock()
            .ok()
            .and_then(|slot| slot.clone())
    };
    Ok(AppDto {
        version: manka_core::VERSION.to_string(),
        data_dir: state.paths.root().to_string_lossy().to_string(),
        elevated: manka_core::util::is_elevated(),
        settings,
        strategies,
        engine,
        proxy,
        components,
        target_groups,
        kits,
        history,
        orphans,
        engine_error,
        telegram_installed: manka_core::detect::telegram_installed(),
        warp_installed: manka_core::detect::warp_cli().is_some(),
        service_active: crate::hub_client::is_active().await,
        settings_recovery: state.settings_recovery.lock().ok().and_then(|s| s.clone()),
    })
}

#[derive(Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../app/src/lib/generated/")]
pub struct StatusDto {
    pub engine: ProcessStatus,
    pub proxy: ProcessStatus,
}

#[tauri::command]
pub async fn get_status(state: State<'_, CoreState>) -> Result<StatusDto, String> {
    let (engine, proxy) = crate::engine::statuses(&state).await;
    Ok(StatusDto { engine, proxy })
}

#[derive(Serialize, ts_rs::TS)]
#[ts(
    export,
    rename = "PortOwner",
    export_to = "../../app/src/lib/generated/"
)]
pub struct PortOwnerDto {
    pub pid: u32,
    pub name: String,
}

#[tauri::command]
pub fn port_owner(port: u16) -> Option<PortOwnerDto> {
    manka_core::util::port_owner(port).map(|(pid, name)| PortOwnerDto { pid, name })
}

#[tauri::command]
pub fn stop_port_owner(port: u16) -> Result<String, String> {
    manka_core::util::stop_port_owner(port)
}

#[tauri::command]
pub async fn save_settings(
    app: tauri::AppHandle,
    state: State<'_, CoreState>,
    mut settings: Settings,
) -> Result<Settings, String> {
    if settings.tgws_secret.trim().is_empty() {
        settings.tgws_secret = Settings::default().tgws_secret;
    }
    settings.tgws_port = settings.tgws_port.clamp(1024, 65535);
    settings.byedpi_port = settings.byedpi_port.clamp(1024, 65535);
    // Keep the deprecated autoselect target list in sync and stamp the schema
    // so a later downgrade/upgrade does not re-run the one-time migration.
    settings.migrate();
    let old = settings_of(&state);
    // Restart the engine when the *rendered command line* changes, not just
    // on engine switch: bypass_scope, block_quic, fake_sni and strategy
    // options all alter the winws arguments, and previously they silently
    // applied only at the next unrelated restart ("вчера нажал — сегодня
    // сломалось").
    let engine_changed = old.engine != settings.engine
        || crate::engine::active_command_line(&state, &old)
            != crate::engine::active_command_line(&state, &settings);
    let proxy_changed = old.tgws_port != settings.tgws_port
        || old.tgws_secret != settings.tgws_secret
        || old.tgws_pool_size != settings.tgws_pool_size
        || old.tgws_buf_kb != settings.tgws_buf_kb
        || old.tgws_cloudflare != settings.tgws_cloudflare
        || old.tgws_dc_ips != settings.tgws_dc_ips
        || old.tgws_extra != settings.tgws_extra
        || old.debug_logs != settings.debug_logs;
    let pac_changed = old.meta_pac_enabled != settings.meta_pac_enabled;
    let meta_dns_changed = old.meta_horizon_dns != settings.meta_horizon_dns;
    let meta_services_changed = old.meta_pac_whatsapp != settings.meta_pac_whatsapp
        || old.meta_pac_instagram != settings.meta_pac_instagram;
    persist_settings(&state, &settings)?;
    if pac_changed {
        crate::whatsapp_media::set_enabled(settings.meta_pac_enabled);
        app_log(
            &state,
            if settings.meta_pac_enabled {
                "Meta PAC enabled by user"
            } else {
                "Meta PAC disabled by user"
            },
        );
    }
    if meta_services_changed {
        crate::whatsapp_media::set_services(
            settings.meta_pac_whatsapp,
            settings.meta_pac_instagram,
        );
        app_log(
            &state,
            &format!(
                "Meta PAC services: whatsapp={} instagram={}",
                settings.meta_pac_whatsapp, settings.meta_pac_instagram
            ),
        );
    }
    if meta_dns_changed {
        let _ = crate::hub_client::meta_dns_apply().await;
    }
    if engine_changed && settings.enabled {
        bring_engine_up(&state).await?;
    }
    if proxy_changed {
        let proxy = crate::engine::proxy_status(&state).await;
        if proxy.running {
            start_proxy_impl(&state).await?;
        }
    }
    refresh_tray(&app).await;
    Ok(settings)
}

/// Resolve a pending corrupt-settings state explicitly: either restore the
/// user's backed-up file after parse validation, or write clean defaults.
#[tauri::command]
pub async fn settings_recover(
    app: tauri::AppHandle,
    state: State<'_, CoreState>,
    restore_backup: bool,
) -> Result<Settings, String> {
    let recovery = state
        .settings_recovery
        .lock()
        .ok()
        .and_then(|slot| slot.clone())
        .ok_or("Нет сохранённой копии настроек для восстановления")?;
    let mut restored = if restore_backup {
        let path = recovery
            .backup_path
            .as_deref()
            .ok_or("Копия settings.json недоступна")?;
        let text = std::fs::read_to_string(path).map_err(|e| format!("Копия настроек: {e}"))?;
        let mut parsed: Settings =
            serde_json::from_str(&text).map_err(|e| format!("Копия настроек не разобрана: {e}"))?;
        parsed.migrate();
        parsed
    } else {
        Settings::default()
    };
    if restored.tgws_secret.trim().is_empty() {
        restored.tgws_secret = Settings::default().tgws_secret;
    }
    restored.save(&state.paths).map_err(|e| e.to_string())?;
    if let Ok(mut slot) = state.settings.lock() {
        *slot = restored.clone();
    }
    if let Ok(mut slot) = state.settings_recovery.lock() {
        *slot = None;
    }
    // Apply restored preferences to the running system instead of waiting for
    // the next manual toggle: PAC services and bypass power state.
    crate::whatsapp_media::set_enabled(restored.meta_pac_enabled);
    crate::whatsapp_media::set_services(restored.meta_pac_whatsapp, restored.meta_pac_instagram);
    let engine_result = if restored.enabled {
        bring_engine_up(&state).await
    } else {
        bring_engine_down(&state).await
    };
    if let Err(e) = engine_result {
        app_log(
            &state,
            &format!("settings recovered but applying bypass power failed: {e}"),
        );
    }
    if restored.tgws_enabled {
        if let Err(e) = start_proxy_impl(&state).await {
            app_log(
                &state,
                &format!("settings recovered but applying Telegram proxy failed: {e}"),
            );
        }
    }
    app_log(
        &state,
        if restore_backup {
            "settings.json restored from backup after confirmation"
        } else {
            "settings.json reset to defaults after confirmation"
        },
    );
    refresh_tray(&app).await;
    let _ = app.emit("status-changed", ());
    Ok(restored)
}

#[tauri::command]
pub async fn set_enabled(
    app: tauri::AppHandle,
    state: State<'_, CoreState>,
    enabled: bool,
) -> Result<ProcessStatus, String> {
    let result = if enabled {
        bring_engine_up(&state).await
    } else {
        bring_engine_down(&state).await
    };
    refresh_tray(&app).await;
    result
}

#[tauri::command]
pub async fn engine_start(
    app: tauri::AppHandle,
    state: State<'_, CoreState>,
) -> Result<ProcessStatus, String> {
    let result = bring_engine_up(&state).await;
    refresh_tray(&app).await;
    result
}

#[tauri::command]
pub async fn engine_stop(
    app: tauri::AppHandle,
    state: State<'_, CoreState>,
) -> Result<ProcessStatus, String> {
    let result = bring_engine_down(&state).await;
    refresh_tray(&app).await;
    result
}

#[tauri::command]
pub async fn set_active_strategy(
    state: State<'_, CoreState>,
    engine: Engine,
    id: String,
) -> Result<Settings, String> {
    let mut settings = settings_of(&state);
    let strategy =
        repository::by_id(&state.paths, &id).ok_or_else(|| format!("Стратегия {id} не найдена"))?;
    if strategy.engine != engine {
        return Err("Движок стратегии не совпадает с выбранным".into());
    }
    settings.set_active(strategy.engine, &id);
    settings.engine = strategy.engine;
    // A service profile is only meaningful while its composite is active.
    // Switching to a normal strategy invalidates every dedicated profile;
    // switching to the composite itself keeps its own mappings.
    settings
        .service_profiles
        .retain(|_, profile| profile.strategy_id == id);
    settings.remember_network_strategy(&id, &strategy.name, strategy.engine, 0);
    // The user just chose this strategy. Give it a full watchdog interval
    // before the background check can question the choice.
    settings.last_watchdog_check = manka_core::util::now_ms();
    settings.watchdog_fail_streak = 0;
    settings.watchdog_recheck_at = 0;
    settings.watchdog_prev_strategy.clear();
    settings.watchdog_applied_strategy.clear();
    persist_settings(&state, &settings)?;
    if settings.enabled {
        let _ = bring_engine_up(&state).await;
    }
    Ok(settings)
}

#[tauri::command]
pub async fn set_strategy_option(
    state: State<'_, CoreState>,
    strategy_id: String,
    variable: String,
    index: i64,
) -> Result<Settings, String> {
    let mut settings = settings_of(&state);
    settings.set_option(&strategy_id, &variable, index);
    let is_active = repository::by_id(&state.paths, &strategy_id)
        .map(|s| settings.active_strategy(s.engine) == Some(&strategy_id))
        .unwrap_or(false);
    persist_settings(&state, &settings)?;
    if settings.enabled && is_active {
        let _ = bring_engine_up(&state).await;
    }
    Ok(settings)
}

#[tauri::command]
pub async fn set_strategy_flag(
    state: State<'_, CoreState>,
    strategy_id: String,
    key: String,
    value: bool,
) -> Result<Settings, String> {
    let mut settings = settings_of(&state);
    settings.set_flag(&strategy_id, &key, value);
    let is_active = repository::by_id(&state.paths, &strategy_id)
        .map(|s| settings.active_strategy(s.engine) == Some(&strategy_id))
        .unwrap_or(false);
    persist_settings(&state, &settings)?;
    if settings.enabled && is_active {
        let _ = bring_engine_up(&state).await;
    }
    Ok(settings)
}

#[tauri::command]
pub async fn catalog(engine: Engine, full: bool) -> Result<Vec<Strategy>, String> {
    Ok(builtin::catalog(engine, full))
}

#[tauri::command]
pub async fn install_component(
    app: tauri::AppHandle,
    state: State<'_, CoreState>,
    id: String,
    force: bool,
) -> Result<ComponentStatus, String> {
    // With the LocalSystem service running the unprivileged GUI can still
    // install/update fixed components: the service downloads, verifies and
    // unpacks them itself. Without the service keep the UAC path.
    if let Some(result) = crate::hub_client::install_component(&id, force).await {
        let component = result?;
        app_log(&state, &format!("component {id} installed via service"));
        let _ = app.emit("components-changed", ());
        return Ok(component);
    }
    crate::commands::require_admin("Установка компонентов")?;
    let app_progress = app.clone();
    let progress = move |p: components::Progress| {
        let _ = app_progress.emit("component-progress", &p);
    };
    match id.as_str() {
        "zapret" => {
            let was_running = crate::engine::engine_running(&state).await;
            if was_running {
                let _ = crate::engine::stop_engine_keep_settings(&state).await;
            }
            // Files being replaced must be unlocked: kill leftover winws
            // processes (crash/AV) and stop an idle WinDivert driver — the
            // driver keeps its own .sys open, which made reinstalling fail
            // with 'os error 32'. A driver busy with a foreign tool is left
            // alone (that tool would break); prepare_dest_dir then installs
            // into a fresh directory instead of overwriting locked files.
            let root = state.paths.components().to_string_lossy().to_lowercase();
            let _ = manka_core::util::kill_orphan_engines(&state.paths.components());
            let foreign_driver_user =
                manka_core::util::find_processes(manka_core::conflicts::CONFLICTING)
                    .into_iter()
                    .any(|(_, _, p)| !p.is_empty() && !p.to_lowercase().starts_with(&root));
            if !foreign_driver_user {
                manka_core::util::stop_windivert_driver();
                tokio::time::sleep(std::time::Duration::from_millis(600)).await;
            }
            let commit = components::latest_zapret_commit().await?;
            let version =
                components::install_zapret(&state.paths, &commit, &progress, force).await?;
            if was_running && settings_of(&state).enabled {
                let _ = bring_engine_up(&state).await;
            }
            app_log(&state, &format!("component zapret installed: {version}"));
        }
        "tgws" => {
            let was_running = crate::engine::proxy_running(&state).await;
            if was_running {
                let _ = crate::engine::stop_proxy_keep_settings(&state).await;
            }
            let _ = manka_core::util::kill_orphan_proxies(&state.paths.components());
            let release = components::latest_tgws_release().await?;
            components::install_tgws(&state.paths, &release, &progress, force).await?;
            if was_running {
                let _ = start_proxy_impl(&state).await;
            }
            app_log(
                &state,
                &format!("component tgws installed: {}", release.tag),
            );
        }
        "byedpi" => {
            let was_running = crate::engine::engine_running(&state).await;
            if was_running {
                let _ = crate::engine::stop_engine_keep_settings(&state).await;
            }
            let _ = manka_core::util::kill_orphan_engines(&state.paths.components());
            let release = components::latest_byedpi_release().await?;
            components::install_byedpi(&state.paths, &release, &progress, force).await?;
            if was_running && settings_of(&state).enabled {
                let _ = bring_engine_up(&state).await;
            }
            app_log(
                &state,
                &format!("component byedpi installed: {}", release.tag),
            );
        }
        other => return Err(format!("Неизвестный компонент {other}")),
    }
    let _ = app.emit("components-changed", ());
    components::status(&state.paths)
        .into_iter()
        .find(|c| c.id == id)
        .ok_or_else(|| "Компонент не найден".to_string())
}

#[tauri::command]
pub async fn check_updates(state: State<'_, CoreState>) -> Result<Vec<ComponentStatus>, String> {
    let list = components::check_updates(&state.paths).await;
    let mut settings = settings_of(&state);
    settings.last_update_check = manka_core::util::now_ms();
    let _ = persist_settings(&state, &settings);
    Ok(list)
}

#[tauri::command]
pub async fn rollback_component(
    state: State<'_, CoreState>,
    id: String,
) -> Result<ComponentStatus, String> {
    if let Some(result) = crate::hub_client::rollback_component(&id).await {
        let component = result?;
        app_log(&state, &format!("component {id} rolled back via service"));
        return Ok(component);
    }
    crate::commands::require_admin("Откат компонента")?;
    if !matches!(id.as_str(), "zapret" | "tgws" | "byedpi") {
        return Err(format!("Неизвестный компонент {id}"));
    }
    match id.as_str() {
        "zapret" => {
            components::rollback_zapret(&state.paths)?;
        }
        "byedpi" => {
            components::rollback_byedpi(&state.paths)?;
        }
        _ => {
            components::rollback_tgws(&state.paths)?;
        }
    }
    if id == "zapret" || id == "byedpi" {
        // the engine picks up the restored version on next start
        if settings_of(&state).enabled {
            let _ = bring_engine_up(&state).await;
        }
    } else if settings_of(&state).tgws_enabled {
        let _ = start_proxy_impl(&state).await;
    }
    components::status(&state.paths)
        .into_iter()
        .find(|c| c.id == id)
        .ok_or_else(|| "Компонент не найден".to_string())
}

#[tauri::command]
pub fn delete_strategy(state: State<'_, CoreState>, id: String) -> Result<(), String> {
    repository::delete_user(&state.paths, &id)
}

/// Restore the strategy the watchdog last verified as working ("вчера всё
/// работало" as an actual recoverable state, not a memory).
#[tauri::command]
pub async fn restore_known_good(
    app: tauri::AppHandle,
    state: State<'_, CoreState>,
) -> Result<Settings, String> {
    let mut settings = settings_of(&state);
    let id = settings.last_known_good.clone();
    if id.is_empty() {
        return Err("Пока нет подтверждённой рабочей стратегии".into());
    }
    let strategy = repository::by_id(&state.paths, &id)
        .ok_or("Сохранённая стратегия больше недоступна (удалена)")?;
    settings.set_active(strategy.engine, &id);
    settings.engine = strategy.engine;
    // A service profile is only meaningful while its composite is active.
    // Switching to a normal strategy invalidates every dedicated profile;
    // switching to the composite itself keeps its own mappings.
    settings
        .service_profiles
        .retain(|_, profile| profile.strategy_id == id);
    settings.remember_network_strategy(&id, &strategy.name, strategy.engine, 0);
    settings.last_watchdog_check = manka_core::util::now_ms();
    settings.watchdog_fail_streak = 0;
    settings.watchdog_recheck_at = 0;
    settings.watchdog_prev_strategy.clear();
    settings.watchdog_applied_strategy.clear();
    persist_settings(&state, &settings)?;
    if settings.enabled {
        bring_engine_up(&state).await?;
    }
    app_log(
        &state,
        &format!("restored known-good strategy «{}»", strategy.name),
    );
    refresh_tray(&app).await;
    Ok(settings)
}
