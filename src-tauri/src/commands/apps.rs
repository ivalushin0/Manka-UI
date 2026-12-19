use serde::Serialize;
use std::collections::BTreeMap;

#[derive(Serialize, Clone, ts_rs::TS)]
#[ts(export, export_to = "../../app/src/lib/generated/")]
pub struct RunningApp {
    pub name: String,
    pub path: String,
}

/// Processes with a readable image path, one entry per executable. The UI uses
/// this instead of a file picker for application rules: picking the already
/// running Discord/game is less error-prone than typing a path.
#[tauri::command]
pub fn running_apps() -> Vec<RunningApp> {
    let mut seen: BTreeMap<String, RunningApp> = BTreeMap::new();
    for (pid, name, path) in manka_core::util::list_processes() {
        if pid <= 4 || path.trim().is_empty() {
            continue;
        }
        let key = path.to_lowercase();
        seen.entry(key).or_insert(RunningApp { name, path });
    }
    let mut list: Vec<RunningApp> = seen.into_values().collect();
    list.sort_by_key(|a| a.name.to_lowercase());
    list
}

/// Inventory installed desktop programs and attach known network profiles.
/// Runs in the daemon/GUI without showing a console and never launches apps.
#[tauri::command]
pub async fn scan_installed_apps() -> Result<Vec<manka_core::apps::InstalledApp>, String> {
    manka_core::apps::scan_installed().await
}
