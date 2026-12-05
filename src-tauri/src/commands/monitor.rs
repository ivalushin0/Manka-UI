use manka_core::monitor::TrafficSnapshot;
use tauri::State;

use crate::state::CoreState;

#[tauri::command]
pub fn traffic_snapshot(state: State<'_, CoreState>) -> TrafficSnapshot {
    match state.monitor.lock() {
        Ok(mut monitor) => monitor.snapshot(),
        Err(_) => TrafficSnapshot::default(),
    }
}
