use std::sync::atomic::AtomicBool;
use std::sync::Mutex;

use manka_core::monitor::MonitorState;
use manka_core::paths::Paths;
use manka_core::runner::ProcessManager;
use manka_core::settings::Settings;

pub struct CoreState {
    pub paths: Paths,
    pub settings: Mutex<Settings>,
    pub processes: ProcessManager,
    pub cancel: AtomicBool,
    pub auto_lock: tokio::sync::Mutex<()>,
    /// Serialises start/stop transitions of the DPI engine across UI commands,
    /// the supervisor and app rules so concurrent callers cannot kill each other.
    pub engine_lock: tokio::sync::Mutex<()>,
    /// Woken by the Windows address-change watcher and by resume detection.
    /// The background loop reacts immediately instead of waiting a full minute.
    pub network_changed: tokio::sync::Notify,
    /// Full hostlist health check: separate from autoselect so it can run
    /// while the engine is up and be cancelled independently.
    pub list_check_cancel: AtomicBool,
    pub list_check_lock: tokio::sync::Mutex<()>,
    pub monitor: Mutex<MonitorState>,
    /// Last picture painted into the tray, so the polling watcher only redraws
    /// the icon/menu when something actually changed.
    pub(crate) tray: Mutex<Option<TraySnapshot>>,
    /// Why the engine failed to start last time (autostart, supervisor, UI).
    /// Surfaced on the Home screen: "остановлен" without a reason is useless.
    pub last_engine_error: Mutex<Option<String>>,
}

#[derive(Clone, PartialEq)]
pub(crate) struct TraySnapshot {
    pub(crate) healthy: bool,
    pub(crate) tooltip: String,
}

pub(crate) fn settings_of(state: &CoreState) -> Settings {
    state.settings.lock().map(|s| s.clone()).unwrap_or_default()
}

pub(crate) fn persist_settings(state: &CoreState, settings: &Settings) -> Result<(), String> {
    settings.save(&state.paths).map_err(|e| e.to_string())?;
    if let Ok(mut slot) = state.settings.lock() {
        *slot = settings.clone();
    }
    Ok(())
}

pub(crate) fn app_log(state: &CoreState, line: &str) {
    manka_core::util::append_log(&state.paths.logs().join("app.log"), line);
}
