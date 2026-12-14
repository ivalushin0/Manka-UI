use std::time::Duration;

use manka_core::model::{Engine, ProcessStatus};
use manka_core::{args, network, repository};

use crate::state::{app_log, persist_settings, settings_of, CoreState};

/// Apply the strategy remembered for the current network (if any) and store
/// the network key. Called at startup and when the loop notices a network
/// switch, so a home strategy is not carried to a different ISP.
pub(crate) fn apply_saved_network_profile(state: &CoreState) -> Option<String> {
    let key = network::current_key();
    if !network::is_usable(&key) {
        return None;
    }
    let mut settings = settings_of(state);
    let mut changed = settings.network_key != key;
    if changed {
        settings.network_key = key.clone();
        // A network switch is strong evidence that the old strategy is stale:
        // check on the next background tick. Two consecutive degraded checks
        // are still required, so one failed probe does not start a re-pick.
        settings.last_watchdog_check = 0;
        settings.watchdog_fail_streak = 0;
        settings.last_watchdog_fix = 0;
    }

    let mut applied = None;
    if let Some(profile) = settings.profile_for(&key).cloned() {
        if let Some(engine) = Engine::from_id(&profile.engine) {
            if repository::by_id(&state.paths, &profile.strategy_id).is_some() {
                settings.engine = engine;
                settings.set_active(engine, &profile.strategy_id);
                applied = Some(format!(
                    "{} ({})",
                    profile.strategy_name,
                    network::label(&key)
                ));
                changed = true;
            }
        }
    }
    if changed {
        let _ = persist_settings(state, &settings);
    }
    if let Some(label) = &applied {
        app_log(state, &format!("network profile applied: {label}"));
    } else if changed {
        app_log(
            state,
            &format!(
                "network detected: {} — no saved strategy yet",
                network::label(&key)
            ),
        );
    }
    applied
}

/// A fresh app start gets one immediate health check. Without this, a stale
/// strategy from yesterday was only re-picked after two 15-minute watchdog
/// ticks — the user spent the first half hour every morning without YouTube.
pub(crate) fn prepare_startup_check(state: &CoreState) {
    let mut settings = settings_of(state);
    if !settings.enabled {
        return;
    }
    settings.last_watchdog_check = 0;
    // Check right away, but do not treat one failed probe as a verdict: two
    // consecutive degraded checks are required before a full autoselect.
    settings.watchdog_fail_streak = 0;
    let _ = persist_settings(state, &settings);
}

/// The command line the engine would run with these settings, or None when
/// there is no usable strategy. Comparing two renderings is the reliable way
/// to know whether a settings change requires an engine restart: it catches
/// bypass_scope/block_quic/fake_sni and strategy option changes alike.
pub(crate) fn active_command_line(
    state: &CoreState,
    settings: &manka_core::Settings,
) -> Option<String> {
    let strategy = repository::active(&state.paths, settings, settings.engine)?;
    let kit = state.paths.strategy_kit_dir(&strategy);
    let engine_dir = state.paths.engine_dir();
    args::render(
        &strategy,
        settings,
        &state.paths,
        engine_dir.as_deref(),
        kit.as_deref(),
    )
    .ok()
    .map(|r| r.command_line)
}

// ---------------------------------------------------------------------------
// Child-process transitions
//
// These functions own only the processes. Persisting the user's intent
// (`enabled` / `tgws_enabled`) happens in the GUI wrappers below: the service
// runs as LocalSystem and must never race the GUI for settings.json, otherwise
// a service restart could resurrect an engine the user switched off.
// ---------------------------------------------------------------------------

pub(crate) async fn start_engine_process(state: &CoreState) -> Result<ProcessStatus, String> {
    let _guard = state.engine_lock.lock().await;
    start_engine_process_locked(state).await
}

pub(crate) async fn start_engine_process_locked(
    state: &CoreState,
) -> Result<ProcessStatus, String> {
    let settings = settings_of(state);
    settings.validate_for_service()?;
    let strategy = repository::active(&state.paths, &settings, settings.engine)
        .ok_or("Нет активной стратегии для этого движка")?;
    let kit = state.paths.strategy_kit_dir(&strategy);
    let engine_dir = state.paths.engine_dir();
    let rendered = args::render(
        &strategy,
        &settings,
        &state.paths,
        engine_dir.as_deref(),
        kit.as_deref(),
    )?;
    let exe = rendered.exe.ok_or_else(|| match strategy.engine {
        Engine::Byedpi => {
            "ByeDPI не установлен. Откройте «Компоненты» и установите ByeDPI.".to_string()
        }
        _ => "Zapret не установлен. Откройте «Компоненты» и установите Zapret 2.".to_string(),
    })?;
    manka_core::probe::set_socks_proxy(None);
    let log = state.paths.logs().join("engine.log");
    if strategy.engine == Engine::Byedpi {
        state.processes.stop_engine(&log).await;
        let _ = manka_core::util::kill_orphan_engines(&state.paths.components());
        tokio::time::sleep(Duration::from_millis(300)).await;
        if let Some((pid, name)) = manka_core::util::port_owner(settings.byedpi_port) {
            return Err(format!(
                "Порт SOCKS5 {} занят: {name} (PID {pid}). Смените порт ByeDPI в настройках.",
                settings.byedpi_port
            ));
        }
    }
    // A stale engine from a crashed/non-elevated run would attach WinDivert
    // alongside the new one and break the whole network. One engine only.
    let _ = manka_core::util::kill_orphan_engines(&state.paths.components());
    state
        .processes
        .start_engine(&exe, &rendered.args, rendered.working_dir.as_deref(), &log)
        .await?;
    tokio::time::sleep(Duration::from_millis(900)).await;
    let status = state.processes.engine_status(&log).await;
    if !status.running {
        let tail = manka_core::util::tail_lines(&log, 10).join(" | ");
        return Err(if tail.is_empty() {
            "Движок завершился сразу после запуска. Запустите Manka от имени администратора.".into()
        } else {
            format!("Движок завершился: {tail}")
        });
    }
    if strategy.engine == Engine::Byedpi {
        manka_core::probe::set_socks_proxy(Some(settings.byedpi_socks_url()));
    }
    app_log(
        state,
        &format!(
            "engine started: {} ({})",
            strategy.name, rendered.command_line
        ),
    );
    Ok(status)
}

pub(crate) async fn stop_engine_process(state: &CoreState) -> Result<ProcessStatus, String> {
    let _guard = state.engine_lock.lock().await;
    stop_engine_process_locked(state).await
}

async fn stop_engine_process_locked(state: &CoreState) -> Result<ProcessStatus, String> {
    let log = state.paths.logs().join("engine.log");
    state.processes.stop_engine(&log).await;
    let _ = manka_core::util::kill_orphan_engines(&state.paths.components());
    manka_core::probe::set_socks_proxy(None);
    app_log(state, "engine stopped");
    Ok(ProcessStatus::default())
}

pub(crate) async fn start_proxy_process(state: &CoreState) -> Result<ProcessStatus, String> {
    let _guard = state.engine_lock.lock().await;
    start_proxy_process_locked(state).await
}

pub(crate) async fn start_proxy_process_locked(state: &CoreState) -> Result<ProcessStatus, String> {
    let settings = settings_of(state);
    settings.validate_for_service()?;
    let exe = state
        .paths
        .tgws_exe()
        .ok_or_else(|| "TG WS Proxy не установлен".to_string())?;
    let log = state.paths.logs().join("tgws.log");
    // our own proxy may be running on the same port: stop it before the check
    state.processes.stop_proxy(&log).await;
    let _ = manka_core::util::kill_orphan_proxies(&state.paths.components());
    let mut owner = manka_core::util::port_owner(settings.tgws_port);
    if owner.is_some() {
        // TerminateProcess returns before the socket leaves the TCP table.
        // Without this retry the first proxy start after an upgrade fails with
        // "port 1443 busy" even though the process was already killed.
        tokio::time::sleep(Duration::from_millis(700)).await;
        owner = manka_core::util::port_owner(settings.tgws_port);
    }
    if let Some((pid, name)) = owner {
        return Err(format!(
            "Порт {} занят: {name} (PID {pid}). Остановите его на экране Telegram или смените порт.",
            settings.tgws_port
        ));
    }
    let args = args::tgws_args(&settings);
    state
        .processes
        .start_proxy(&exe, &args, exe.parent(), &log)
        .await?;
    tokio::time::sleep(Duration::from_millis(500)).await;
    let status = state.processes.proxy_status(&log).await;
    if !status.running {
        let tail = manka_core::util::tail_lines(&log, 10).join(" | ");
        return Err(format!("Прокси завершился: {tail}"));
    }
    app_log(state, "tgws started");
    Ok(status)
}

pub(crate) async fn stop_proxy_process(state: &CoreState) -> Result<ProcessStatus, String> {
    let _guard = state.engine_lock.lock().await;
    stop_proxy_process_locked(state).await
}

async fn stop_proxy_process_locked(state: &CoreState) -> Result<ProcessStatus, String> {
    let log = state.paths.logs().join("tgws.log");
    state.processes.stop_proxy(&log).await;
    let _ = manka_core::util::kill_orphan_proxies(&state.paths.components());
    app_log(state, "tgws stopped");
    Ok(ProcessStatus::default())
}

pub(crate) async fn stop_all_processes(state: &CoreState) {
    let _guard = state.engine_lock.lock().await;
    stop_all_processes_locked(state).await;
}

async fn stop_all_processes_locked(state: &CoreState) {
    let engine_log = state.paths.logs().join("engine.log");
    let proxy_log = state.paths.logs().join("tgws.log");
    state.processes.stop_all(&engine_log, &proxy_log).await;
    let _ = manka_core::util::kill_orphan_engines(&state.paths.components());
    let _ = manka_core::util::kill_orphan_proxies(&state.paths.components());
    manka_core::probe::set_socks_proxy(None);
    app_log(state, "engine and proxy stopped");
}

// ---------------------------------------------------------------------------
// Status
// ---------------------------------------------------------------------------

/// Status straight from this process' child handles. The service answers its
/// own clients with this; the GUI asks the service first (`statuses`).
pub(crate) async fn statuses_local(state: &CoreState) -> (ProcessStatus, ProcessStatus) {
    let engine = state
        .processes
        .engine_status(&state.paths.logs().join("engine.log"))
        .await;
    let proxy = state
        .processes
        .proxy_status(&state.paths.logs().join("tgws.log"))
        .await;
    (engine, proxy)
}

/// Status from the service when it runs, otherwise from local child handles.
/// One pipe round-trip returns both processes, so tray/UI polling is cheap.
pub(crate) async fn statuses(state: &CoreState) -> (ProcessStatus, ProcessStatus) {
    if let Some(Ok(pair)) = crate::hub_client::status().await {
        return pair;
    }
    statuses_local(state).await
}

pub(crate) async fn engine_status(state: &CoreState) -> ProcessStatus {
    statuses(state).await.0
}

pub(crate) async fn proxy_status(state: &CoreState) -> ProcessStatus {
    statuses(state).await.1
}

pub(crate) async fn engine_running(state: &CoreState) -> bool {
    engine_status(state).await.running
}

pub(crate) async fn proxy_running(state: &CoreState) -> bool {
    proxy_status(state).await.running
}

// ---------------------------------------------------------------------------
// User-intent wrappers (GUI)
// ---------------------------------------------------------------------------

fn set_engine_enabled(state: &CoreState, enabled: bool) -> Result<(), String> {
    let mut settings = settings_of(state);
    settings.enabled = enabled;
    persist_settings(state, &settings)
}

fn set_proxy_enabled(state: &CoreState, enabled: bool) -> Result<(), String> {
    let mut settings = settings_of(state);
    settings.tgws_enabled = enabled;
    persist_settings(state, &settings)
}

fn note_engine_result(state: &CoreState, result: &Result<ProcessStatus, String>) {
    if let Ok(mut slot) = state.last_engine_error.lock() {
        *slot = result.as_ref().err().cloned();
    }
}

pub(crate) async fn bring_engine_up(state: &CoreState) -> Result<ProcessStatus, String> {
    // The same lock serialises a hub command and a direct start: a user
    // "stop" must never race a background "start" into a second engine.
    let _guard = state.engine_lock.lock().await;
    let result = if let Some(result) = crate::hub_client::engine_up().await {
        result.and_then(|status| {
            set_engine_enabled(state, true)?;
            Ok(status)
        })
    } else {
        start_engine_process_locked(state).await.and_then(|status| {
            set_engine_enabled(state, true)?;
            Ok(status)
        })
    };
    note_engine_result(state, &result);
    result
}

pub(crate) async fn bring_engine_down(state: &CoreState) -> Result<ProcessStatus, String> {
    let _guard = state.engine_lock.lock().await;
    let result = if let Some(result) = crate::hub_client::engine_down().await {
        result.and_then(|status| {
            set_engine_enabled(state, false)?;
            Ok(status)
        })
    } else {
        stop_engine_process_locked(state).await.and_then(|status| {
            set_engine_enabled(state, false)?;
            Ok(status)
        })
    };
    note_engine_result(state, &result);
    result
}

/// Stop the engine but keep `enabled` as-is: component reinstall, update
/// restart and the watchdog's "is the line itself down" probe. Through the
/// service this sets its hold flag, so the supervisor does not undo it.
pub(crate) async fn stop_engine_keep_settings(state: &CoreState) -> Result<ProcessStatus, String> {
    let _guard = state.engine_lock.lock().await;
    if let Some(result) = crate::hub_client::engine_down().await {
        return result;
    }
    stop_engine_process_locked(state).await
}

pub(crate) async fn stop_proxy_keep_settings(state: &CoreState) -> Result<ProcessStatus, String> {
    let _guard = state.engine_lock.lock().await;
    if let Some(result) = crate::hub_client::proxy_down().await {
        return result;
    }
    stop_proxy_process_locked(state).await
}

pub(crate) async fn start_proxy_impl(state: &CoreState) -> Result<ProcessStatus, String> {
    let _guard = state.engine_lock.lock().await;
    if let Some(result) = crate::hub_client::proxy_up().await {
        return result.and_then(|status| {
            set_proxy_enabled(state, true)?;
            Ok(status)
        });
    }
    start_proxy_process_locked(state).await.and_then(|status| {
        set_proxy_enabled(state, true)?;
        Ok(status)
    })
}

pub(crate) async fn stop_proxy_impl(state: &CoreState) -> Result<ProcessStatus, String> {
    let _guard = state.engine_lock.lock().await;
    if let Some(result) = crate::hub_client::proxy_down().await {
        return result.and_then(|status| {
            set_proxy_enabled(state, false)?;
            Ok(status)
        });
    }
    stop_proxy_process_locked(state).await.and_then(|status| {
        set_proxy_enabled(state, false)?;
        Ok(status)
    })
}

pub(crate) async fn tgws_restart_impl(state: &CoreState) -> Result<(), String> {
    // start_proxy_impl stops our own proxy, verifies the port is free and
    // marks tgws_enabled — everything a restart needs
    start_proxy_impl(state).await.map(|_| ())
}

/// Stop both children without touching `enabled`/`tgws_enabled`: the app is
/// about to exit or restart, and the next launch must start them again.
pub(crate) async fn stop_children(state: &CoreState) {
    let _guard = state.engine_lock.lock().await;
    if let Some(result) = crate::hub_client::stop_all().await {
        if let Err(e) = result {
            app_log(state, &format!("hubd stop_all failed: {e}"));
        }
        return;
    }
    stop_all_processes_locked(state).await;
}

pub(crate) async fn stop_everything(state: &CoreState) {
    stop_children(state).await;
    let mut settings = settings_of(state);
    settings.enabled = false;
    settings.tgws_enabled = false;
    let _ = persist_settings(state, &settings);
    crate::whatsapp_media::stop(state);
}
