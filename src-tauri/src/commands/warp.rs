use manka_core::warp::{self, WarpStatus};
use manka_core::warp_split;
use tauri::State;

use crate::state::{app_log, persist_settings, settings_of, CoreState};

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

/// Open the official WARP app: include mode can only be switched in its GUI,
/// warp-cli exposes the split lists but not the mode.
#[tauri::command]
pub fn warp_open_app() -> Result<(), String> {
    let cli = manka_core::detect::warp_cli().ok_or("Cloudflare WARP не установлен")?;
    let exe = cli
        .parent()
        .map(|dir| dir.join("Cloudflare WARP.exe"))
        .filter(|path| path.exists())
        .ok_or("Не найден Cloudflare WARP.exe рядом с warp-cli")?;
    std::process::Command::new(exe)
        .spawn()
        .map_err(|e| format!("Cloudflare WARP: {e}"))?;
    Ok(())
}

/// Enable WARP split tunnel for the selected services/custom hosts.
///
/// Only entries Manka adds are recorded as managed; hosts the user already had
/// in the WARP list stay untouched when the feature is disabled.
#[tauri::command]
pub async fn warp_split_apply(
    state: State<'_, CoreState>,
    services: Vec<String>,
    custom_hosts: Vec<String>,
) -> Result<WarpStatus, String> {
    let mut settings = settings_of(&state);
    let services: Vec<String> = services
        .into_iter()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    let custom_hosts: Vec<String> = custom_hosts
        .into_iter()
        .map(|h| h.trim().to_string())
        .filter(|h| !h.is_empty())
        .collect();

    let rtc = manka_core::probe::discord_rtc_endpoint();
    let desired_hosts = warp_split::desired_hosts(&services, &custom_hosts, rtc.as_deref())?;
    let current = warp::split_config().await?;
    if current.mode != "include" {
        return Err(
            "WARP split tunnel сейчас в режиме Exclude. Откройте Cloudflare WARP → \
             Settings → Split Tunnel и переключите на Include, затем повторите."
                .into(),
        );
    }

    let voice_endpoint = manka_core::probe::discord_voice_endpoint();
    let voice_ips = if services.iter().any(|s| s == "discord_voice") {
        warp_split::voice_ips(&settings.warp_split_voice_ips, voice_endpoint.as_deref())
    } else {
        Vec::new()
    };
    let sync = warp_split::sync(
        &desired_hosts,
        &voice_ips,
        &settings.warp_split_managed_hosts,
        &settings.warp_split_managed_ips,
        &current,
    )
    .await;

    settings.warp_split_enabled = true;
    settings.warp_split_services = services;
    settings.warp_split_custom_hosts = custom_hosts;
    settings.warp_split_managed_hosts = sync.managed_hosts.clone();
    settings.warp_split_managed_ips = sync.managed_ips.clone();
    settings.warp_split_voice_ips = voice_ips;
    persist_settings(&state, &settings)?;
    app_log(
        &state,
        &format!(
            "warp split applied: +{} hosts, +{} ips, -{} hosts, -{} ips, {} error(s)",
            sync.added_hosts.len(),
            sync.added_ips.len(),
            sync.removed_hosts.len(),
            sync.removed_ips.len(),
            sync.errors.len()
        ),
    );
    let mut status = warp::status().await;
    status.split_errors = sync.errors;
    Ok(status)
}

/// Disable the feature and remove only the entries Manka added.
#[tauri::command]
pub async fn warp_split_disable(state: State<'_, CoreState>) -> Result<WarpStatus, String> {
    let mut settings = settings_of(&state);
    let sync = warp_split::disable(
        &settings.warp_split_managed_hosts,
        &settings.warp_split_managed_ips,
    )
    .await;
    settings.warp_split_enabled = false;
    settings.warp_split_managed_hosts = sync.managed_hosts.clone();
    settings.warp_split_managed_ips = sync.managed_ips.clone();
    settings.warp_split_voice_ips.clear();
    persist_settings(&state, &settings)?;
    app_log(
        &state,
        &format!(
            "warp split disabled: removed {} hosts and {} ips, {} left, {} error(s)",
            sync.removed_hosts.len(),
            sync.removed_ips.len(),
            sync.managed_hosts.len() + sync.managed_ips.len(),
            sync.errors.len()
        ),
    );
    let mut status = warp::status().await;
    status.split_errors = sync.errors;
    Ok(status)
}
