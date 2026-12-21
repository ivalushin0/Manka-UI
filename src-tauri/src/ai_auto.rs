//! Automatic re-check of AI Smart DNS providers, run by the GUI process.
//!
//! The periodic probe used to live in the MankaHubd service. Kaspersky
//! Endpoint Security's behavior detection (PDM) saw a LocalSystem process
//! sending a burst of raw DNS/DoH queries to a dozen public resolvers and
//! flagged `manka.exe --hubd` as PDM:Trojan.Win32.Generic — killing it and
//! rolling back the service, the logon task and the shortcut. The very same
//! probe from the user-session GUI process is ordinary application traffic
//! (the manual "Проверить снова" button always worked that way and was never
//! flagged). So the auto-check lives here now: the service only applies the
//! provider chosen by the GUI (`ai_apply` over the pipe).
//!
//! Trade-off: while the GUI is closed (tray-only service) no re-check runs;
//! the already-applied provider keeps working and the check resumes as soon
//! as the GUI starts again.

use std::time::Duration;

use tauri::Manager;

use crate::state::{app_log, settings_of, CoreState};

/// How often the selected AI services are re-probed while everything is on.
/// Matches the interval the service used before the move.
const AUTO_INTERVAL_MS: i64 = 30 * 60 * 1000;
/// Tick of the background loop; the real gate is `checked_at` in settings, so
/// a check happens within a minute of becoming due.
const TICK: Duration = Duration::from_secs(60);

pub(crate) fn spawn(app: tauri::AppHandle) {
    tauri::async_runtime::spawn(async move {
        loop {
            tokio::time::sleep(TICK).await;
            let state = app.state::<CoreState>();
            let settings = settings_of(&state);
            if !settings.enabled || !settings.ai_enabled || !settings.ai_auto_check {
                continue;
            }
            // Nothing to check (and nothing to log-spam) without a selection.
            if settings.ai_services.is_empty() {
                continue;
            }
            // The probe needs a working bypass and the result is applied
            // through the service; without either, the next tick retries.
            if !crate::engine::engine_running(&state).await {
                continue;
            }
            if !crate::hub_client::is_active().await {
                continue;
            }
            let effective = manka_core::ai::effective_state(&state.paths, &settings);
            let due = manka_core::util::now_ms().saturating_sub(effective.checked_at)
                >= AUTO_INTERVAL_MS
                // Stored choices from an older probe version are discarded on
                // purpose; run a fresh auth-aware check right away.
                || !manka_core::ai::state_is_current(&effective);
            if !due {
                continue;
            }
            if let Err(e) = crate::commands::ai::run_ai_check(&app, &state, "auto").await {
                app_log(&state, &format!("ai_auto_check: skipped: {e}"));
            }
        }
    });
}
