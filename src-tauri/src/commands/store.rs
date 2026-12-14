use manka_core::model::StoreItem;
use manka_core::{components, store, zapretgui};
use tauri::{Emitter, State};

use crate::state::{app_log, CoreState};

#[tauri::command]
pub async fn store_refresh(
    app: tauri::AppHandle,
    state: State<'_, CoreState>,
) -> Result<usize, String> {
    let app2 = app.clone();
    let progress = move |p: components::Progress| {
        let _ = app2.emit("store-progress", &p);
    };
    store::refresh_index(&state.paths, &progress).await?;
    let _ = app.emit("store-changed", ());
    Ok(store::items(&state.paths).len())
}

#[tauri::command]
pub async fn store_items(state: State<'_, CoreState>) -> Result<Vec<StoreItem>, String> {
    Ok(store::items_with_installed(&state.paths))
}

#[tauri::command]
pub async fn store_install(
    app: tauri::AppHandle,
    state: State<'_, CoreState>,
    store_id: String,
) -> Result<String, String> {
    crate::commands::require_admin("Установка наборов из каталога")?;
    let app2 = app.clone();
    let progress = move |p: components::Progress| {
        let _ = app2.emit("store-progress", &p);
    };
    let version = store::install_item(&state.paths, &store_id, &progress).await?;
    app_log(&state, &format!("kit {store_id} installed {version}"));
    let _ = app.emit("store-changed", ());
    Ok(version)
}

#[tauri::command]
pub async fn store_remove(
    app: tauri::AppHandle,
    state: State<'_, CoreState>,
    store_id: String,
) -> Result<(), String> {
    crate::commands::require_admin("Удаление наборов каталога")?;
    store::remove_kit(&state.paths, &store_id)?;
    let _ = app.emit("store-changed", ());
    Ok(())
}

#[tauri::command]
pub async fn zapretgui_import(
    app: tauri::AppHandle,
    state: State<'_, CoreState>,
) -> Result<zapretgui::ZapretguiReport, String> {
    let report = if let Some(result) = crate::hub_client::zapretgui_import().await {
        result?
    } else {
        crate::commands::require_admin("Импорт пресетов zapretgui")?;
        let app2 = app.clone();
        let progress = move |p: components::Progress| {
            let _ = app2.emit("store-progress", &p);
        };
        zapretgui::fetch_and_import(&state.paths, &progress).await?
    };
    app_log(
        &state,
        &format!(
            "zapretgui imported: {} (winws1={}, winws2={}, skipped={})",
            report.imported, report.winws1, report.winws2, report.skipped
        ),
    );
    let _ = app.emit("store-changed", ());
    Ok(report)
}
