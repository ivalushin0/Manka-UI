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
    /// Woken when network changes or resumes so AI Smart DNS runs an immediate
    /// liveness check / failover instead of waiting for the 30-minute sweep.
    pub ai_network_changed: tokio::sync::Notify,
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
    /// Corrupt settings awaiting an explicit restore/reset decision. While this
    /// is set, normal persistence refuses to overwrite the user's file.
    pub settings_recovery: Mutex<Option<manka_core::settings::SettingsRecovery>>,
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
    if state
        .settings_recovery
        .lock()
        .map(|slot| slot.is_some())
        .unwrap_or(true)
    {
        return Err(
            "settings.json повреждён: сначала восстановите копию или сбросьте настройки".into(),
        );
    }
    settings.save(&state.paths).map_err(|e| e.to_string())?;
    if let Ok(mut slot) = state.settings.lock() {
        *slot = settings.clone();
    }
    Ok(())
}

pub(crate) fn app_log(state: &CoreState, line: &str) {
    manka_core::util::append_log(&state.paths.logs().join("app.log"), line);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state_with_paths(root: &std::path::Path) -> CoreState {
        let paths = Paths::new(root);
        paths.ensure().unwrap();
        CoreState {
            paths,
            settings: Mutex::new(Settings::default()),
            processes: ProcessManager::default(),
            cancel: AtomicBool::new(false),
            auto_lock: tokio::sync::Mutex::new(()),
            engine_lock: tokio::sync::Mutex::new(()),
            network_changed: tokio::sync::Notify::new(),
            ai_network_changed: tokio::sync::Notify::new(),
            list_check_cancel: AtomicBool::new(false),
            list_check_lock: tokio::sync::Mutex::new(()),
            monitor: Mutex::new(MonitorState::default()),
            tray: Mutex::new(None),
            last_engine_error: Mutex::new(None),
            settings_recovery: Mutex::new(None),
        }
    }

    #[test]
    fn pending_recovery_blocks_all_normal_settings_writes() {
        let root = std::env::temp_dir().join(format!(
            "manka-state-test-{}-{}",
            std::process::id(),
            manka_core::util::now_ms()
        ));
        let state = state_with_paths(&root);
        let next = Settings {
            enabled: true,
            ..Settings::default()
        };
        *state.settings_recovery.lock().unwrap() = Some(manka_core::settings::SettingsRecovery {
            backup_path: None,
            error: "test".into(),
        });
        let error = persist_settings(&state, &next).unwrap_err();
        assert!(error.contains("settings.json"));
        assert!(!state.paths.settings_file().exists());
        assert!(!settings_of(&state).enabled);
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn normal_persist_updates_memory_and_file() {
        let root = std::env::temp_dir().join(format!(
            "manka-state-test-ok-{}-{}",
            std::process::id(),
            manka_core::util::now_ms()
        ));
        let state = state_with_paths(&root);
        let next = Settings {
            enabled: true,
            ..Settings::default()
        };
        persist_settings(&state, &next).unwrap();
        assert!(settings_of(&state).enabled);
        assert!(state.paths.settings_file().exists());
        let _ = std::fs::remove_dir_all(&root);
    }
}
