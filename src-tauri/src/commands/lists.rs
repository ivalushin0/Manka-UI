use std::sync::atomic::Ordering;

use manka_core::lists::{self, HostlistCheckProgress, HostlistCheckReport, ListsStatus};
use tauri::{Emitter, State};

use crate::state::{app_log, settings_of, CoreState};

#[tauri::command]
pub fn lists_status(state: State<'_, CoreState>) -> ListsStatus {
    lists::status(&state.paths, &settings_of(&state))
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
