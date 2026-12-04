use manka_core::warp::{self, WarpStatus};

#[tauri::command]
pub async fn warp_status() -> WarpStatus {
    warp::status().await
}

#[tauri::command]
pub async fn warp_connect() -> Result<WarpStatus, String> {
    warp::connect().await
}

#[tauri::command]
pub async fn warp_disconnect() -> Result<WarpStatus, String> {
    warp::disconnect().await
}

#[tauri::command]
pub async fn warp_set_mode(mode: String) -> Result<WarpStatus, String> {
    warp::set_mode(&mode).await
}
