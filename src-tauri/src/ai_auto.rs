//! Automatic health monitoring, fast failover and periodic refresh for AI Smart
//! DNS, run by the GUI process.
//!
//! Between 30-minute full sweeps, a lightweight liveness check probes only the
//! currently active provider(s) every 2 minutes (and immediately on network
//! change / wake from sleep). If a provider drops, Manka switches to a verified
//! backup within seconds instead of waiting 30 minutes. Stickiness in
//! `choose_provider_sticky` prevents healthy providers from churning on jitter.

use std::time::Duration;

use tauri::Manager;

use crate::state::{app_log, settings_of, CoreState};

/// Full catalog sweep interval while active providers remain healthy.
const AUTO_INTERVAL_MS: i64 = 30 * 60 * 1000;
/// Base tick of the background loop.
const TICK: Duration = Duration::from_secs(60);
/// Run the lightweight active-provider liveness probe every 2 minutes.
const HEALTH_EVERY_TICKS: u32 = 2;

pub(crate) fn spawn(app: tauri::AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut ticks: u32 = 0;
        loop {
            let state = app.state::<CoreState>();
            let network_event = tokio::select! {
                _ = tokio::time::sleep(TICK) => false,
                _ = state.ai_network_changed.notified() => true,
            };
            if network_event {
                // Give the new interface and DPI engine a moment to settle.
                tokio::time::sleep(Duration::from_secs(3)).await;
            }
            let settings = settings_of(&state);
            if !settings.enabled || !settings.ai_enabled || !settings.ai_auto_check {
                continue;
            }
            if settings.ai_services.is_empty() {
                continue;
            }
            if !crate::engine::engine_running(&state).await {
                continue;
            }
            if !crate::hub_client::is_active().await {
                continue;
            }
            if network_event {
                ticks = 0;
                crate::commands::ai::run_ai_health_failover(&app, &state, "network").await;
                continue;
            }
            let effective = manka_core::ai::effective_state(&state.paths, &settings);
            let due = manka_core::util::now_ms().saturating_sub(effective.checked_at)
                >= AUTO_INTERVAL_MS
                || !manka_core::ai::state_is_current(&effective);
            if due {
                ticks = 0;
                if let Err(e) = crate::commands::ai::run_ai_check(&app, &state, "auto").await {
                    app_log(&state, &format!("ai_auto_check: skipped: {e}"));
                }
                continue;
            }
            ticks = ticks.wrapping_add(1);
            if ticks >= HEALTH_EVERY_TICKS {
                ticks = 0;
                crate::commands::ai::run_ai_health_failover(&app, &state, "watchdog").await;
            }
        }
    });
}
