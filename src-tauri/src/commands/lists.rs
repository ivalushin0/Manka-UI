use std::sync::atomic::Ordering;

use manka_core::lists::{self, HostlistCheckProgress, HostlistCheckReport, ListsStatus};
use tauri::{Emitter, State};

use crate::state::{app_log, persist_settings, settings_of, CoreState};

#[tauri::command]
pub fn lists_status(state: State<'_, CoreState>) -> ListsStatus {
    lists::status(&state.paths, &settings_of(&state))
}

/// One-shot "download everything" used by the first-run wizard after the
/// components step: external domain lists (Re:filter + user sources) plus the
/// CDPI store index with every strategy kit and list subscription. Progress
/// arrives on the existing `store-progress` channel, per kit id.
#[derive(serde::Serialize, ts_rs::TS)]
#[ts(export, export_to = "../../app/src/lib/generated/")]
pub struct SetupFetchReport {
    pub domains: u32,
    pub lists_ok: bool,
    pub lists_errors: Vec<String>,
    pub store_index_ok: bool,
    pub store_error: Option<String>,
    pub kits_ok: u32,
    pub kits_failed: u32,
    pub kits: Vec<manka_core::store::KitOutcome>,
}

#[tauri::command]
pub async fn setup_fetch_all(
    app: tauri::AppHandle,
    state: State<'_, CoreState>,
) -> Result<SetupFetchReport, String> {
    crate::commands::require_admin("Первичная загрузка списков")?;
    let settings = settings_of(&state);
    let lists_report = lists::update(&state.paths, &settings).await;
    if lists_report.sources_ok > 0 {
        let mut s = settings_of(&state);
        s.last_lists_update = lists_report.updated_at;
        let _ = persist_settings(&state, &s);
    }
    let _ = app.emit("lists-updated", &lists_report);

    let app_progress = app.clone();
    let progress = move |p: manka_core::components::Progress| {
        let _ = app_progress.emit("store-progress", &p);
    };
    let store_report = manka_core::store::install_all(&state.paths, &progress).await;

    let kits_ok = store_report.kits.iter().filter(|k| k.ok).count() as u32;
    let kits_failed = store_report.kits.len() as u32 - kits_ok;
    app_log(
        &state,
        &format!(
            "setup fetch: {} domains, store_index={}, kits ok={kits_ok} failed={kits_failed}",
            lists_report.domains, store_report.store_index_ok
        ),
    );
    let _ = app.emit("store-changed", ());
    Ok(SetupFetchReport {
        domains: lists_report.domains,
        lists_ok: lists_report.sources_ok > 0,
        lists_errors: lists_report.errors,
        store_index_ok: store_report.store_index_ok,
        store_error: store_report.store_error,
        kits_ok,
        kits_failed,
        kits: store_report.kits,
    })
}

#[derive(serde::Deserialize)]
pub struct HostlistCheckRequest {
    /// None = every domain; Some(n) = an evenly spread quick sample.
    pub limit: Option<u32>,
    pub timeout_sec: u32,
    pub include_excluded: bool,
}

#[tauri::command]
pub async fn hostlist_check_start(
    app: tauri::AppHandle,
    state: State<'_, CoreState>,
    request: HostlistCheckRequest,
) -> Result<HostlistCheckReport, String> {
    let _guard = state
        .list_check_lock
        .try_lock()
        .map_err(|_| "Проверка списка уже выполняется".to_string())?;
    state.list_check_cancel.store(false, Ordering::Relaxed);
    let timeout = request.timeout_sec.clamp(2, 15);
    let app_progress = app.clone();
    let progress = move |p: &HostlistCheckProgress| {
        let _ = app_progress.emit("list-check-progress", p);
    };
    app_log(
        &state,
        &format!(
            "hostlist check: limit={:?} timeout={}s include_excluded={}",
            request.limit, timeout, request.include_excluded
        ),
    );
    let report = lists::check_effective(
        &state.paths,
        request.limit,
        timeout,
        request.include_excluded,
        &state.list_check_cancel,
        progress,
    )
    .await?;
    app_log(
        &state,
        &format!(
            "hostlist check done: {}/{} checked, {} failed, {} excluded skipped, cancelled={}",
            report.checked, report.total, report.failed, report.skipped_excluded, report.cancelled
        ),
    );
    let _ = app.emit("list-check-done", &report);
    Ok(report)
}

#[tauri::command]
pub fn hostlist_check_cancel(state: State<'_, CoreState>) {
    state.list_check_cancel.store(true, Ordering::Relaxed);
    app_log(&state, "hostlist check cancel requested");
}

#[tauri::command]
pub fn hostlist_check_load(state: State<'_, CoreState>) -> Result<HostlistCheckReport, String> {
    let file = state.paths.results().join("hostlist-check.json");
    manka_core::util::read_json(&file).ok_or_else(|| "Отчёт проверки списка не найден".to_string())
}
