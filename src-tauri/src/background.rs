use std::sync::atomic::Ordering;
use std::time::Duration;

use manka_core::autoselect::{self, AutoRequest, AutoState};
use manka_core::network::{self, NetworkProfile};
use manka_core::repository;
use manka_core::watchdog;
use tauri::{Emitter, Manager};

use crate::engine::{bring_engine_up, start_proxy_impl};
use crate::state::{app_log, persist_settings, settings_of, CoreState};
use crate::tray::refresh_tray;

/// Pure matching core, split out so app-rule automation is testable without
/// inspecting the live process table.
fn rules_running_in(
    rules: &[manka_core::settings::AppRule],
    procs: &[(u32, String, String)],
) -> bool {
    rules.iter().filter(|r| r.enabled).any(|rule| {
        let path = rule.path.trim();
        if path.is_empty() {
            return false;
        }
        procs.iter().any(|(_, name, proc_path)| {
            proc_path.eq_ignore_ascii_case(path)
                || (proc_path.is_empty() && name.eq_ignore_ascii_case(&rule.name))
        })
    })
}

fn rules_running(rules: &[manka_core::settings::AppRule]) -> bool {
    rules_running_in(rules, &manka_core::util::list_processes())
}

/// Application rules: while at least one selected program is running, keep the
/// bypass on; when the last one exits, restore the state it had before. This is
/// deliberately an automation, not per-process packet filtering: stock winws
/// cannot select packets by process, and Manka does not ship a modified
/// WinDivert engine. The UI says so.
fn spawn_app_rule_watcher(app: tauri::AppHandle) {
    tauri::async_runtime::spawn(async move {
        let mut was_running = false;
        let mut auto_enabled = false;
        let mut previous_enabled = false;
        loop {
            tokio::time::sleep(Duration::from_secs(5)).await;
            let state = app.state::<CoreState>();
            let settings = settings_of(&state);
            if !settings.app_rules_enabled || settings.app_rules.is_empty() {
                was_running = false;
                if auto_enabled {
                    auto_enabled = false;
                    let mut next = settings_of(&state);
                    next.enabled = previous_enabled;
                    let _ = persist_settings(&state, &next);
                    if previous_enabled {
                        if manka_core::util::is_elevated() || crate::hub_client::is_active().await {
                            let _ = bring_engine_up(&state).await;
                        }
                    } else {
                        let _ = crate::engine::bring_engine_down(&state).await;
                    }
                    let _ = app.emit("status-changed", ());
                }
                continue;
            }
            let Ok(_guard) = state.auto_lock.try_lock() else {
                continue;
            };
            let running = rules_running(&settings.app_rules);
            if running && !was_running {
                was_running = true;
                if !settings.enabled {
                    previous_enabled = settings.enabled;
                    if manka_core::util::is_elevated() || crate::hub_client::is_active().await {
                        app_log(&state, "app rules: matched process, enabling bypass");
                        match bring_engine_up(&state).await {
                            Ok(_) => auto_enabled = true,
                            Err(e) => {
                                app_log(&state, &format!("app rules: engine start failed: {e}"))
                            }
                        }
                        let _ = app.emit("status-changed", ());
                    }
                }
            } else if !running && was_running {
                was_running = false;
                if auto_enabled {
                    auto_enabled = false;
                    let mut next = settings_of(&state);
                    next.enabled = previous_enabled;
                    let _ = persist_settings(&state, &next);
                    if previous_enabled {
                        if manka_core::util::is_elevated() || crate::hub_client::is_active().await {
                            let _ = bring_engine_up(&state).await;
                        }
                    } else {
                        let _ = crate::engine::bring_engine_down(&state).await;
                    }
                    app_log(&state, "app rules: process exited, restoring bypass state");
                    let _ = app.emit("status-changed", ());
                }
            }
        }
    });
}

/// Background loop: scheduled list refresh, process supervision (restart of
/// dead engine/proxy) and the conservative self-healing watchdog.
pub(crate) fn spawn_background_tasks(app: tauri::AppHandle) {
    crate::network_watch::spawn(app.clone());
    // Periodic AI Smart DNS re-check: runs in the GUI process, never in the
    // LocalSystem service (Kaspersky PDM flagged the service for the probe burst).
    crate::ai_auto::spawn(app.clone());
    spawn_app_rule_watcher(app.clone());
    tauri::async_runtime::spawn(async move {
        let mut last_cf_refresh = manka_core::util::now_ms();
        // Supervisor backoff state. Kept in memory on purpose: an app restart
        // is a natural reset, and persistence would only survive crashes into
        // a state that no longer matches reality.
        let mut engine_failures = 0u32;
        let mut engine_retry_at = 0i64;
        let mut proxy_failures = 0u32;
        let mut proxy_retry_at = 0i64;
        let mut last_net_check = 0i64;
        let mut warp_split_error = String::new();

        loop {
            let state = app.state::<CoreState>();
            let sleep_started = tokio::time::Instant::now();
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(60)) => {}
                _ = state.network_changed.notified() => {
                    // Address change event: force the 5-minute network check
                    // immediately, re-check Meta edges, and verify Smart DNS.
                    last_net_check = 0;
                    crate::whatsapp_media::request_reprobe();
                    state.ai_network_changed.notify_one();
                }
            }
            // A normal sleep is 60 s. A larger gap means the machine was
            // suspended; the network key and PAC can both be stale.
            if sleep_started.elapsed() > Duration::from_secs(90) {
                last_net_check = 0;
                crate::whatsapp_media::request_reprobe();
                state.ai_network_changed.notify_one();
                app_log(&state, "network watcher: resume from sleep detected");
            }
            let mut settings = settings_of(&state);
            let now = manka_core::util::now_ms();

            // WARP split tunnel: the Discord media IP changes per call, and the
            // user can switch WARP back to exclude mode in its own GUI. Repair
            // our include list and disable the feature if the mode is wrong.
            maintain_warp_split(&state, &mut warp_split_error).await;

            // ---- network identity (every 5 minutes): strategies are not
            // portable between ISPs, so a switch must load that network's
            // verified strategy instead of silently reusing the home one.
            if now - last_net_check >= 5 * 60_000 || last_net_check == 0 {
                last_net_check = now;
                let detected = network::current_key();
                if network::is_usable(&detected) && detected != settings.network_key {
                    let label = network::label(&detected);
                    app_log(
                        &state,
                        &format!(
                            "network changed: {} → {}",
                            network::label(&settings.network_key),
                            label
                        ),
                    );
                    let mut s = settings_of(&state);
                    s.network_key = detected;
                    s.last_watchdog_check = 0;
                    // Check immediately, but require two degraded readings
                    // before replacing a strategy. One noisy probe should not
                    // start a full autoselect.
                    s.watchdog_fail_streak = 0;
                    s.last_watchdog_fix = 0;
                    let _ = persist_settings(&state, &s);
                    let applied = crate::engine::apply_saved_network_profile(&state).is_some();
                    settings = settings_of(&state);
                    if applied
                        && settings.enabled
                        && (manka_core::util::is_elevated() || crate::hub_client::is_active().await)
                    {
                        let _ = bring_engine_up(&state).await;
                    }
                    // Drop stale Telegram proxy sockets bound to the previous interface.
                    if settings.tgws_enabled {
                        let _ = crate::engine::tgws_restart_impl(&state).await;
                    }
                    state.ai_network_changed.notify_one();
                }
            }

            // ---- Cloudflare proxy domains rotate upstream; refresh them twice
            // a day so the Telegram proxy keeps a desynced route.
            if now - last_cf_refresh >= 12 * 3_600_000 {
                last_cf_refresh = now;
                if manka_core::lists::refresh_tgws_domains(&state.paths).await {
                    app_log(&state, "telegram proxy domain list updated");
                    if crate::engine::engine_running(&state).await {
                        let _ = bring_engine_up(&state).await;
                    }
                    if settings_of(&state).tgws_enabled {
                        let _ = crate::engine::tgws_restart_impl(&state).await;
                    }
                    let _ = app.emit("lists-updated", ());
                }
            }

            // ---- scheduled list refresh
            let list_settings = settings_of(&state);
            if list_settings.lists_auto_update
                && now - list_settings.last_lists_update
                    >= (list_settings.lists_update_interval_hours.max(1) as i64) * 3_600_000
            {
                let report = manka_core::lists::update(&state.paths, &list_settings).await;
                let mut s = settings_of(&state);
                s.last_lists_update = now;
                let _ = persist_settings(&state, &s);
                if report.sources_ok > 0 {
                    app_log(
                        &state,
                        &format!(
                            "lists auto-update: {} domains, {} failed source(s)",
                            report.domains, report.sources_failed
                        ),
                    );
                    if s.enabled
                        && s.bypass_scope != "all"
                        && crate::engine::engine_running(&state).await
                        && (manka_core::util::is_elevated() || crate::hub_client::is_active().await)
                    {
                        let _ = bring_engine_up(&state).await;
                    }
                    let _ = app.emit("lists-updated", &report);
                }
            }

            // Never race with a user-driven autoselection: while it holds the
            // lock the engine is intentionally stopped and restarted, and any
            // supervision would fight it.
            let Ok(_guard) = state.auto_lock.try_lock() else {
                continue;
            };

            // Re-read after long network operations so UI changes made while
            // lists were updating are never overwritten by a stale snapshot.
            let settings = settings_of(&state);

            // ---- supervisor: an enabled engine/proxy must actually run.
            // Previously a dead winws (antivirus, crash) stayed dead until the
            // user noticed — now it is restarted with exponential backoff.
            supervise_engine(
                &app,
                &state,
                &settings,
                now,
                &mut engine_failures,
                &mut engine_retry_at,
            )
            .await;
            supervise_proxy(
                &app,
                &state,
                &settings,
                now,
                &mut proxy_failures,
                &mut proxy_retry_at,
            )
            .await;

            // ---- post-fix verification: an applied auto-fix is only trusted
            // after it survives a re-check; otherwise roll back.
            if settings.watchdog_recheck_at > 0 {
                run_post_fix_recheck(&app, &state, &settings, now).await;
                // The recheck updated last_watchdog_check in the shared state;
                // do not immediately run a second regular check in the same
                // tick using the stale snapshot. That double-check was one of
                // the ways auto-fix turned into a loop.
                continue;
            }

            // ---- watchdog schedule
            if !settings.watchdog_enabled || !settings.enabled {
                continue;
            }
            // After a first degraded reading, re-check in 45s instead of waiting
            // another 15 minutes — otherwise a morning ISP/strategy shift leaves
            // the user without YouTube for 16+ minutes.
            let min_gap = if settings.watchdog_fail_streak > 0 {
                watchdog::RECHECK_ON_FAIL_MS
            } else {
                (settings.watchdog_interval_min.max(5) as i64) * 60_000
            };
            if now - settings.last_watchdog_check < min_gap {
                continue;
            }
            if !crate::engine::engine_running(&state).await {
                continue; // the supervisor is already trying to bring it back
            }
            let mut report = watchdog::check(&settings).await;

            // Control sites failed too: either the provider link is down or
            // the bypass is intercepting and breaking otherwise working
            // traffic. Stop the engine once and ask the line directly.
            if !report.healthy && !report.control_ok {
                app_log(
                    &state,
                    "watchdog: control sites unreachable — stopping the engine to test the line",
                );
                let _ = crate::engine::stop_engine_keep_settings(&state).await;
                tokio::time::sleep(Duration::from_millis(1500)).await;
                let line_ok = watchdog::control_reachable().await;
                if !line_ok {
                    report.healthy = true;
                    // Not a verified strategy check: do not record it as
                    // known-good or as the network's profile during an outage.
                    report.checked = false;
                    report.detail =
                        "интернет недоступен даже без обхода — похоже, пропала сеть".into();
                    app_log(
                        &state,
                        "watchdog: the line itself is down, not the strategy",
                    );
                } else {
                    report.detail =
                        "обход сломал обычный интернет: без него контрольные сайты отвечают".into();
                    app_log(
                        &state,
                        "watchdog: bypass broke normal traffic, re-picking strategy",
                    );
                    // A bypass that kills the whole line must be replaced now,
                    // not after the cooldown meant for noisy re-picks.
                    let mut s = settings_of(&state);
                    s.last_watchdog_fix = 0;
                    s.watchdog_fail_streak = watchdog::AUTOFIX_STREAK.saturating_sub(1);
                    let _ = persist_settings(&state, &s);
                }
                // Restore the engine; autoselect stops it again if needed.
                let _ = bring_engine_up(&state).await;
            }

            // Streak + known-good bookkeeping. A healthy check confirms the
            // active strategy; a degraded one counts towards the auto-fix
            // threshold (a single network flap must not trigger a re-pick).
            let mut s = settings_of(&state);
            s.last_watchdog_check = report.checked_at;
            if report.checked {
                // The last measured availability belongs to the active
                // strategy, whichever component measured it. Home and Doctor
                // then show the same number as the watchdog toast.
                s.last_check = report.checked_at;
                s.last_check_rate = report.percent as i64;
                if report.healthy {
                    s.watchdog_fail_streak = 0;
                    if let Some(active) = s.active_strategy(s.engine).cloned() {
                        if s.last_known_good != active {
                            s.last_known_good = active.clone();
                        }
                        // Remember this strategy as verified for this network.
                        if network::is_usable(&s.network_key) {
                            let name = repository::by_id(&state.paths, &active)
                                .map(|x| x.name)
                                .unwrap_or_else(|| active.clone());
                            s.network_profiles.insert(
                                s.network_key.clone(),
                                NetworkProfile {
                                    label: network::label(&s.network_key),
                                    engine: s.engine.id().to_string(),
                                    strategy_id: active,
                                    strategy_name: name,
                                    percent: report.percent,
                                    updated_at: now,
                                },
                            );
                        }
                    }
                } else {
                    s.watchdog_fail_streak = s.watchdog_fail_streak.saturating_add(1);
                }
            }
            let streak = s.watchdog_fail_streak;
            let _ = persist_settings(&state, &s);

            app_log(
                &state,
                &format!(
                    "watchdog: healthy={} percent={} streak={} — {}",
                    report.healthy, report.percent, streak, report.detail
                ),
            );
            let _ = app.emit("watchdog", &report);

            let live_settings = settings_of(&state);
            let service_active = crate::hub_client::is_active().await;
            if report.healthy
                || !live_settings.watchdog_auto_fix
                || (!manka_core::util::is_elevated() && !service_active)
            {
                continue;
            }
            if !watchdog::autofix_allowed(streak, live_settings.last_watchdog_fix, now) {
                app_log(
                    &state,
                    "watchdog: degraded but auto-fix not allowed yet (streak/cooldown)",
                );
                continue;
            }

            // Mark the attempt before the long run so a crash mid-fix does not
            // restart it on the next tick.
            let mut s = settings_of(&state);
            s.last_watchdog_fix = now;
            s.watchdog_fail_streak = 0;
            let _ = persist_settings(&state, &s);

            app_log(&state, "watchdog: starting auto-fix (autoselect)");
            state.cancel.store(false, Ordering::Relaxed);
            let prev_active = repository::active(&state.paths, &s, s.engine);
            // Match the watchdog's own targets (including real YouTube video
            // edges) so auto-fix never picks a strategy that fails video CDN.
            let mut auto_targets = manka_core::target_urls(&s, s.autoselect_full);
            if auto_targets.iter().any(|u| u.contains("youtube.com")) {
                auto_targets.extend(
                    manka_core::probe::youtube_video_targets(s.autoselect_timeout.max(2)).await,
                );
            }
            let request = AutoRequest {
                engines: vec![s.engine],
                targets: auto_targets,
                full: false,
                include_store: s.autoselect_include_store,
                requests: s.autoselect_requests,
                timeout_sec: s.autoselect_timeout,
                stop_after_perfect: s.autoselect_stop_after_perfect,
                service_id: None,
            };
            let strategies = repository::all(&state.paths);
            let app_progress = app.clone();
            let progress = move |st: &AutoState| {
                let _ = app_progress.emit("auto-progress", st);
            };
            let result = if service_active {
                autoselect::run_with_runner(
                    &state.paths,
                    &s,
                    &strategies,
                    &crate::commands::HubCandidateRunner,
                    &request,
                    &state.cancel,
                    progress,
                )
                .await
            } else {
                autoselect::run(
                    &state.paths,
                    &s,
                    &strategies,
                    &state.processes,
                    &request,
                    &state.cancel,
                    progress,
                )
                .await
            };

            // Compute timestamps AFTER the long autoselect run so the post-fix
            // verification window is a real 5 minutes, not shortened by run time.
            let finished_at = manka_core::util::now_ms();
            let post_settings = settings_of(&state);
            let rollback_id = {
                let kg = &post_settings.last_known_good;
                if !kg.is_empty() && repository::by_id(&state.paths, kg).is_some() {
                    kg.clone()
                } else {
                    prev_active
                        .as_ref()
                        .map(|a| a.id.clone())
                        .unwrap_or_default()
                }
            };

            // The active strategy is always a candidate: compare the winner
            // against it and switch only on a clear improvement. Otherwise a
            // noisy run would replace a working strategy with a random one.
            let current = prev_active.as_ref().and_then(|a| {
                result
                    .results
                    .iter()
                    .find(|r| r.template == a.template && r.start_error.is_none())
            });
            let current_percent = current.map(|r| r.percent);
            let current_critical = current.map(|r| r.critical_ok).unwrap_or(true);
            let applied = result
                .best()
                // A strategy that breaks ordinary sites is never a fix.
                .filter(|b| b.control_ok)
                .filter(|b| {
                    watchdog::is_worth_applying_ranked(
                        b.percent,
                        b.critical_ok,
                        current_percent,
                        current_critical,
                    )
                })
                .cloned();

            // If autoselect recommends dedicated per-service splits on Zapret 2,
            // keep service splitting intact instead of degrading to a single rule.
            let dedicated: Vec<crate::commands::autoselect::CompositeService> = result
                .services
                .iter()
                .filter(|svc| svc.dedicated && svc.percent > 0)
                .map(|svc| crate::commands::autoselect::CompositeService {
                    id: svc.id.clone(),
                    name: svc.name.clone(),
                    template: svc.template.clone(),
                    percent: svc.percent,
                    domains: svc.domains.clone(),
                })
                .collect();
            let can_composite = post_settings.engine == manka_core::Engine::Zapret2
                && !dedicated.is_empty()
                && result.common.as_ref().is_some_and(|common| {
                    let common_cand = result
                        .results
                        .iter()
                        .find(|r| r.template == common.template && r.start_error.is_none());
                    let common_control = common_cand.is_none_or(|c| c.control_ok);
                    let common_critical = common_cand.is_none_or(|c| c.critical_ok);
                    // Estimate the split result as the common score plus the
                    // services that actually get a dedicated profile. Counting
                    // every group would dilute a good split with groups that
                    // deliberately stay on the common strategy.
                    let mut sum = common.percent as u64;
                    let mut count = 1u64;
                    for svc in &dedicated {
                        sum += svc.percent as u64;
                        count += 1;
                    }
                    let split_percent = (sum / count) as u32;
                    common_control
                        && watchdog::is_worth_applying_ranked(
                            split_percent,
                            common_critical,
                            current_percent,
                            current_critical,
                        )
                });

            if can_composite {
                if let Some(common) = result.common.as_ref() {
                    let selection = crate::commands::autoselect::CompositeSelection {
                        base_template: common.template.clone(),
                        base_percent: common.percent,
                        services: dedicated,
                    };
                    match crate::commands::autoselect::apply_composite_impl(&app, &state, selection)
                        .await
                    {
                        Ok(saved) => {
                            let mut s = settings_of(&state);
                            s.watchdog_prev_strategy = rollback_id;
                            s.watchdog_applied_strategy = saved.id.clone();
                            s.watchdog_recheck_at = finished_at + watchdog::RECHECK_DELAY_MS;
                            let _ = persist_settings(&state, &s);
                            app_log(
                                &state,
                                &format!(
                                    "watchdog: applied composite «{}» ({}%), recheck scheduled",
                                    saved.name, common.percent
                                ),
                            );
                            let _ = app.emit(
                                "watchdog-fixed",
                                serde_json::json!({ "name": saved.name, "percent": common.percent }),
                            );
                            refresh_tray(&app).await;
                            let _ = app.emit("status-changed", ());
                            continue;
                        }
                        Err(e) => {
                            app_log(
                                &state,
                                &format!("watchdog: composite apply failed ({e}), falling back to single"),
                            );
                        }
                    }
                }
            }

            match applied {
                Some(best) => {
                    if let Ok(saved) = repository::save_auto(
                        &state.paths,
                        &best.name,
                        best.engine,
                        &best.template,
                        best.percent,
                    ) {
                        let mut s = settings_of(&state);
                        s.set_active(saved.engine, &saved.id);
                        s.engine = saved.engine;
                        // Single strategy replaces any previous composite split.
                        s.service_profiles
                            .retain(|_, profile| profile.strategy_id == saved.id);
                        s.last_check = finished_at;
                        s.last_check_rate = best.percent as i64;
                        // The scheduled recheck below is the next health
                        // check. Do not let the regular watchdog run first.
                        s.last_watchdog_check = finished_at;
                        s.watchdog_fail_streak = 0;
                        s.watchdog_prev_strategy = rollback_id;
                        s.watchdog_applied_strategy = saved.id.clone();
                        s.watchdog_recheck_at = finished_at + watchdog::RECHECK_DELAY_MS;
                        if network::is_usable(&s.network_key) {
                            s.network_profiles.insert(
                                s.network_key.clone(),
                                NetworkProfile {
                                    label: network::label(&s.network_key),
                                    engine: saved.engine.id().to_string(),
                                    strategy_id: saved.id.clone(),
                                    strategy_name: saved.name.clone(),
                                    percent: best.percent,
                                    updated_at: finished_at,
                                },
                            );
                        }
                        let _ = persist_settings(&state, &s);
                        match bring_engine_up(&state).await {
                            Ok(_) => {
                                app_log(
                                    &state,
                                    &format!(
                                        "watchdog: applied «{}» ({}%), recheck scheduled",
                                        saved.name, best.percent
                                    ),
                                );
                                let _ = app.emit(
                                    "watchdog-fixed",
                                    serde_json::json!({ "name": saved.name, "percent": best.percent }),
                                );
                            }
                            Err(e) => {
                                app_log(
                                    &state,
                                    &format!("watchdog: applied strategy failed to start: {e}"),
                                );
                                rollback_strategy(&app, &state).await;
                            }
                        }
                    }
                }
                None => {
                    // nothing better found: restore the previous strategy
                    let _ = bring_engine_up(&state).await;
                    app_log(&state, "watchdog: auto-fix found nothing better");
                    let _ = app.emit("watchdog-failed", ());
                }
            }
            refresh_tray(&app).await;
            let _ = app.emit("status-changed", ());
        }
    });
}

/// Keep WARP split tunnel in sync with the selected services.
///
/// WARP owns the TUN and the routes; Manka only maintains the include lists.
/// The Discord voice IP changes from call to call, and the user may switch WARP
/// back to exclude mode in its own app, so this runs on the regular 60 s tick.
async fn maintain_warp_split(state: &CoreState, last_error: &mut String) {
    let mut settings = settings_of(state);
    if !settings.warp_split_enabled {
        last_error.clear();
        return;
    }
    if manka_core::detect::warp_cli().is_none() {
        settings.warp_split_enabled = false;
        let _ = persist_settings(state, &settings);
        app_log(
            state,
            "warp split: client is gone, feature disabled (managed routes left as-is)",
        );
        last_error.clear();
        return;
    }

    let current = match manka_core::warp::split_config().await {
        Ok(current) => current,
        Err(e) => {
            if *last_error != e {
                app_log(state, &format!("warp split: {e}"));
                *last_error = e;
            }
            return;
        }
    };
    if current.mode != "include" {
        let sync = manka_core::warp_split::disable(
            &settings.warp_split_managed_hosts,
            &settings.warp_split_managed_ips,
        )
        .await;
        settings.warp_split_enabled = false;
        settings.warp_split_managed_hosts = sync.managed_hosts.clone();
        settings.warp_split_managed_ips = sync.managed_ips.clone();
        settings.warp_split_voice_ips.clear();
        let _ = persist_settings(state, &settings);
        app_log(
            state,
            &format!(
                "warp split: WARP is in exclude mode, feature disabled \
                 ({} route(s) left, {} error(s))",
                sync.managed_hosts.len() + sync.managed_ips.len(),
                sync.errors.len()
            ),
        );
        last_error.clear();
        return;
    }

    let rtc = manka_core::probe::discord_rtc_endpoint();
    let desired_hosts = match manka_core::warp_split::desired_hosts(
        &settings.warp_split_services,
        &settings.warp_split_custom_hosts,
        rtc.as_deref(),
    ) {
        Ok(hosts) => hosts,
        Err(e) => {
            if *last_error != e {
                app_log(state, &format!("warp split: {e}"));
                *last_error = e;
            }
            return;
        }
    };
    let voice_endpoint = manka_core::probe::discord_voice_endpoint();
    let voice_ips = if settings
        .warp_split_services
        .iter()
        .any(|service| service == "discord_voice")
    {
        manka_core::warp_split::voice_ips(&settings.warp_split_voice_ips, voice_endpoint.as_deref())
    } else {
        Vec::new()
    };

    let sync = manka_core::warp_split::sync(
        &desired_hosts,
        &voice_ips,
        &settings.warp_split_managed_hosts,
        &settings.warp_split_managed_ips,
        &current,
    )
    .await;

    let changed = sync.managed_hosts != settings.warp_split_managed_hosts
        || sync.managed_ips != settings.warp_split_managed_ips
        || voice_ips != settings.warp_split_voice_ips;
    if changed {
        settings.warp_split_managed_hosts = sync.managed_hosts.clone();
        settings.warp_split_managed_ips = sync.managed_ips.clone();
        settings.warp_split_voice_ips = voice_ips;
        let _ = persist_settings(state, &settings);
    }
    if !sync.added_hosts.is_empty() || !sync.added_ips.is_empty() {
        app_log(
            state,
            &format!(
                "warp split: added {} host(s), {} ip(s)",
                sync.added_hosts.len(),
                sync.added_ips.len()
            ),
        );
    }
    if !sync.removed_hosts.is_empty() || !sync.removed_ips.is_empty() {
        app_log(
            state,
            &format!(
                "warp split: removed {} host(s), {} ip(s)",
                sync.removed_hosts.len(),
                sync.removed_ips.len()
            ),
        );
    }
    if sync.errors.is_empty() {
        last_error.clear();
    } else {
        let joined = sync.errors.join("; ");
        if *last_error != joined {
            app_log(state, &format!("warp split: {joined}"));
            *last_error = joined;
        }
    }
}

/// Restart the engine when it is enabled but dead. Backoff doubles on every
/// consecutive failure (1m → 2m → … → 30m cap) so a permanently broken setup
/// does not spin.
async fn supervise_engine(
    app: &tauri::AppHandle,
    state: &CoreState,
    settings: &manka_core::Settings,
    now: i64,
    failures: &mut u32,
    retry_at: &mut i64,
) {
    if !settings.enabled || !manka_core::util::is_elevated() {
        *failures = 0;
        return;
    }
    if crate::engine::engine_running(state).await {
        *failures = 0;
        return;
    }
    if now < *retry_at {
        return;
    }
    app_log(
        state,
        "supervisor: engine is enabled but not running — restarting",
    );
    match bring_engine_up(state).await {
        Ok(_) => {
            *failures = 0;
            app_log(state, "supervisor: engine restarted");
        }
        Err(e) => {
            *failures = failures.saturating_add(1);
            let backoff_sec = (60i64 * 2i64.pow((*failures).min(5))).min(1800);
            *retry_at = now + backoff_sec * 1000;
            app_log(
                state,
                &format!("supervisor: engine restart failed: {e}; retry in {backoff_sec}s"),
            );
        }
    }
    refresh_tray(app).await;
    let _ = app.emit("status-changed", ());
}

/// Same supervision for the Telegram proxy.
async fn supervise_proxy(
    app: &tauri::AppHandle,
    state: &CoreState,
    settings: &manka_core::Settings,
    now: i64,
    failures: &mut u32,
    retry_at: &mut i64,
) {
    if !settings.tgws_enabled {
        *failures = 0;
        return;
    }
    if crate::engine::proxy_status(state).await.running {
        *failures = 0;
        return;
    }
    if now < *retry_at {
        return;
    }
    app_log(
        state,
        "supervisor: telegram proxy is enabled but not running — restarting",
    );
    match start_proxy_impl(state).await {
        Ok(_) => {
            *failures = 0;
            app_log(state, "supervisor: telegram proxy restarted");
        }
        Err(e) => {
            *failures = failures.saturating_add(1);
            let backoff_sec = (60i64 * 2i64.pow((*failures).min(5))).min(1800);
            *retry_at = now + backoff_sec * 1000;
            app_log(
                state,
                &format!("supervisor: proxy restart failed: {e}; retry in {backoff_sec}s"),
            );
        }
    }
    refresh_tray(app).await;
    let _ = app.emit("status-changed", ());
}

/// Re-check the strategy applied by the auto-fix. Healthy → it becomes the
/// new known-good. Degraded (or engine down) → roll back to the snapshot.
async fn run_post_fix_recheck(
    app: &tauri::AppHandle,
    state: &CoreState,
    settings: &manka_core::Settings,
    now: i64,
) {
    if now < settings.watchdog_recheck_at {
        return;
    }
    let applied = settings.watchdog_applied_strategy.clone();
    let current = settings
        .active_strategy(settings.engine)
        .cloned()
        .unwrap_or_default();
    // The user changed the strategy (or stopped the bypass) after the fix:
    // their choice wins, there is nothing to verify or roll back.
    if applied.is_empty() || current != applied || !settings.enabled {
        let mut s = settings_of(state);
        s.watchdog_recheck_at = 0;
        s.watchdog_prev_strategy.clear();
        s.watchdog_applied_strategy.clear();
        let _ = persist_settings(state, &s);
        return;
    }
    // Clear the timer first so a crash cannot loop the recheck forever.
    {
        let mut s = settings_of(state);
        s.watchdog_recheck_at = 0;
        let _ = persist_settings(state, &s);
    }
    let (healthy, percent) = if crate::engine::engine_running(state).await {
        let report = watchdog::check(settings).await;
        let _ = app.emit("watchdog", &report);
        app_log(
            state,
            &format!(
                "watchdog: post-fix recheck healthy={} percent={}",
                report.healthy, report.percent
            ),
        );
        (report.healthy, Some(report.percent))
    } else {
        app_log(state, "watchdog: post-fix recheck — engine is down");
        (false, None)
    };
    if healthy {
        let mut s = settings_of(state);
        s.last_known_good = applied.clone();
        s.last_watchdog_check = now;
        s.last_check = now;
        if let Some(percent) = percent {
            s.last_check_rate = percent as i64;
        }
        if !s.network_key.is_empty() && s.network_key != network::UNKNOWN {
            let name = repository::by_id(&state.paths, &applied)
                .map(|x| x.name)
                .unwrap_or_else(|| applied.clone());
            let profile_percent = percent.unwrap_or(s.last_check_rate.max(0) as u32);
            s.network_profiles.insert(
                s.network_key.clone(),
                NetworkProfile {
                    label: network::label(&s.network_key),
                    engine: s.engine.id().to_string(),
                    strategy_id: applied,
                    strategy_name: name,
                    percent: profile_percent,
                    updated_at: now,
                },
            );
        }
        s.watchdog_prev_strategy.clear();
        s.watchdog_applied_strategy.clear();
        let _ = persist_settings(state, &s);
        app_log(state, "watchdog: new strategy verified and kept");
    } else {
        rollback_strategy(app, state).await;
    }
}

/// Restore the strategy snapshot taken before the auto-fix and restart the
/// engine with it.
async fn rollback_strategy(app: &tauri::AppHandle, state: &CoreState) {
    let mut s = settings_of(state);
    let prev = s.watchdog_prev_strategy.clone();
    if !prev.is_empty() {
        s.set_active(s.engine, &prev);
    }
    s.watchdog_prev_strategy.clear();
    s.watchdog_applied_strategy.clear();
    s.watchdog_recheck_at = 0;
    s.last_watchdog_check = manka_core::util::now_ms();
    s.watchdog_fail_streak = 0;
    let _ = persist_settings(state, &s);
    let name = repository::by_id(&state.paths, &prev)
        .map(|x| x.name)
        .unwrap_or_else(|| prev.clone());
    if let Err(e) = bring_engine_up(state).await {
        app_log(state, &format!("watchdog: rollback start failed: {e}"));
    }
    app_log(state, &format!("watchdog: rolled back to «{name}»"));
    let _ = app.emit("watchdog-rollback", serde_json::json!({ "name": name }));
    refresh_tray(app).await;
    let _ = app.emit("status-changed", ());
}

#[cfg(test)]
mod tests {
    use super::*;
    use manka_core::settings::AppRule;

    fn rule(name: &str, path: &str, enabled: bool) -> AppRule {
        AppRule {
            name: name.into(),
            path: path.into(),
            enabled,
        }
    }

    fn procs() -> Vec<(u32, String, String)> {
        vec![
            (
                10,
                "Discord.exe".into(),
                r"C:\Apps\Discord\Discord.exe".into(),
            ),
            (11, "game.exe".into(), String::new()),
            (12, "Steam.exe".into(), r"C:\Games\Steam\steam.exe".into()),
        ]
    }

    #[test]
    fn app_rules_match_path_case_insensitively_and_skip_disabled() {
        let list = procs();
        assert!(rules_running_in(
            &[rule("Discord", r"c:\apps\discord\DISCORD.EXE", true)],
            &list
        ));
        assert!(!rules_running_in(
            &[rule("Discord", r"C:\Apps\Discord\Discord.exe", false)],
            &list
        ));
        assert!(!rules_running_in(
            &[rule("Discord", r"C:\Other\Discord.exe", true)],
            &list
        ));
    }

    #[test]
    fn app_rules_fallback_to_name_only_when_process_path_is_empty() {
        let list = procs();
        assert!(rules_running_in(
            &[rule("GAME.exe", r"C:\Any\game.exe", true)],
            &list
        ));
        assert!(!rules_running_in(
            &[rule("Steam.exe", r"C:\Any\game.exe", true)],
            &list
        ));
        assert!(!rules_running_in(&[rule("game.exe", "", true)], &list));
        assert!(!rules_running_in(&[], &list));
    }
}
