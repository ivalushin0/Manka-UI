use std::sync::atomic::Ordering;

use manka_core::autoselect::{self, AutoRequest, AutoState};
use manka_core::model::{Engine, SiteResult, Strategy};
use manka_core::paths::Paths;
use manka_core::{builtin, repository};
use tauri::{Emitter, State};

use crate::engine::bring_engine_up;
use crate::state::{app_log, persist_settings, settings_of, CoreState};
use crate::tray::refresh_tray;

/// Append the real video edges to a YouTube target set. The page, thumbnail
/// and redirector can all answer while every `rr*.googlevideo.com` edge is
/// blackholed; without this, autoselect reports 100% for a strategy that never
/// plays a video.
async fn extend_with_video(mut targets: Vec<String>, timeout_sec: u32) -> Vec<String> {
    if targets.iter().any(|u| u.contains("youtube.com")) {
        targets.extend(manka_core::probe::youtube_video_targets(timeout_sec).await);
    }
    targets
}

#[tauri::command]
pub async fn probe_targets(
    state: State<'_, CoreState>,
    targets: Vec<String>,
    requests: u32,
    timeout_sec: u32,
) -> Result<Vec<SiteResult>, String> {
    let targets = if targets.is_empty() {
        settings_of(&state).all_targets()
    } else {
        targets
    };
    let timeout = timeout_sec.max(2);
    let targets = extend_with_video(targets, timeout).await;
    Ok(manka_core::probe::check_sites(&targets, requests.max(1), timeout, 8).await)
}

#[tauri::command]
pub async fn auto_start(
    app: tauri::AppHandle,
    state: State<'_, CoreState>,
    mut request: AutoRequest,
) -> Result<AutoState, String> {
    let _guard = state
        .auto_lock
        .try_lock()
        .map_err(|_| "Автоподбор уже выполняется".to_string())?;
    if !manka_core::util::is_elevated() {
        return Err(
            "Автоподбор требует прав администратора: перезапустите Manka от имени администратора."
                .into(),
        );
    }
    state.cancel.store(false, Ordering::Relaxed);
    let settings = settings_of(&state);
    // One target list for autoselect and the watchdog. The UI only selects
    // groups; quick/full decides how many URLs of each selected group are
    // probed. This cannot be left to two independent lists of URLs, or the
    // same strategy gets two different scores.
    request.targets = manka_core::target_urls(&settings, request.full);
    // The watchdog uses these same values. Taking them from settings (not
    // from the request) keeps a stale open page from measuring differently.
    request.requests = settings.autoselect_requests.max(1);
    request.timeout_sec = settings.autoselect_timeout.max(2);
    request.stop_after_perfect = settings.autoselect_stop_after_perfect;
    // A video edge is the difference between "YouTube opens" and "YouTube
    // plays". Fetch it once per run; the helper caches hosts for an hour.
    request.targets = extend_with_video(request.targets, request.timeout_sec).await;
    // candidates come from the repository (builtin+store+user) plus the
    // machine catalogue that `autoselect::candidates` adds per engine
    let strategies = repository::all(&state.paths);
    let app_progress = app.clone();
    let progress = move |s: &AutoState| {
        let _ = app_progress.emit("auto-progress", s);
    };
    let result = autoselect::run(
        &state.paths,
        &settings,
        &strategies,
        &state.processes,
        &request,
        &state.cancel,
        progress,
    )
    .await;
    if settings.enabled {
        let _ = bring_engine_up(&state).await;
    }
    refresh_tray(&app).await;
    let _ = app.emit("auto-finished", &result);
    Ok(result)
}

#[tauri::command]
pub fn auto_cancel(state: State<'_, CoreState>) {
    state.cancel.store(true, Ordering::Relaxed);
    app_log(&state, "autoselect cancel requested");
}

#[derive(serde::Deserialize)]
pub struct ApplyCandidate {
    pub engine: Engine,
    pub name: String,
    pub template: String,
    pub percent: u32,
}

/// `auto_apply` runs winws with administrator rights, and winws can execute
/// arbitrary Lua (`--lua-init=@file`). So the template must come from a known
/// source: the built-in catalogue, installed strategies, or a recorded
/// autoselection history entry — never arbitrary IPC input.
fn template_allowed(paths: &Paths, engine: Engine, template: &str) -> bool {
    let t = template.trim();
    if t.is_empty() {
        return false;
    }
    builtin::catalog(engine, true)
        .iter()
        .any(|s| s.template.trim() == t)
        || repository::all(paths)
            .iter()
            .any(|s| s.engine == engine && s.template.trim() == t)
        || manka_core::history::load(paths).iter().any(|run| {
            run.results
                .iter()
                .any(|r| r.engine == engine.id() && r.template.trim() == t)
        })
}

#[tauri::command]
pub async fn auto_apply(
    app: tauri::AppHandle,
    state: State<'_, CoreState>,
    candidate: ApplyCandidate,
) -> Result<Strategy, String> {
    if !template_allowed(&state.paths, candidate.engine, &candidate.template) {
        return Err("Шаблон стратегии не найден в каталоге — применение отклонено".into());
    }
    let saved = repository::save_auto(
        &state.paths,
        &candidate.name,
        candidate.engine,
        &candidate.template,
        candidate.percent,
    )?;
    let mut settings = settings_of(&state);
    settings.set_active(candidate.engine, &saved.id);
    settings.engine = candidate.engine;
    settings.enabled = true;
    let now = manka_core::util::now_ms();
    settings.last_check = now;
    settings.last_check_rate = candidate.percent as i64;
    // A user-chosen autoselect winner must not be re-judged by the watchdog
    // on the very next background tick. Give it one full interval; otherwise
    // "autoselect says 100%, watchdog says 85% and replaces it" happens again.
    settings.last_watchdog_check = now;
    settings.watchdog_fail_streak = 0;
    settings.watchdog_recheck_at = 0;
    settings.watchdog_prev_strategy.clear();
    settings.watchdog_applied_strategy.clear();
    if manka_core::network::is_usable(&settings.network_key) {
        settings.network_profiles.insert(
            settings.network_key.clone(),
            manka_core::network::NetworkProfile {
                label: manka_core::network::label(&settings.network_key),
                engine: candidate.engine.id().to_string(),
                strategy_id: saved.id.clone(),
                strategy_name: saved.name.clone(),
                percent: candidate.percent,
                updated_at: manka_core::util::now_ms(),
            },
        );
    }
    persist_settings(&state, &settings)?;
    bring_engine_up(&state).await?;
    refresh_tray(&app).await;
    Ok(saved)
}

#[tauri::command]
pub fn get_history(state: State<'_, CoreState>) -> Vec<manka_core::history::HistoryRun> {
    manka_core::history::load(&state.paths)
}
