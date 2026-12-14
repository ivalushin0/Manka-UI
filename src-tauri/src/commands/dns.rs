use manka_core::dns::{self, DnsBackup, DohTemplate};
use manka_core::dns_server::ResolverStatus;
use manka_core::settings::Settings;
use serde::Serialize;
use tauri::State;

use crate::state::{app_log, persist_settings, settings_of, CoreState};

#[derive(Serialize, ts_rs::TS)]
#[ts(
    export,
    rename = "DnsStatus",
    export_to = "../../app/src/lib/generated/"
)]
pub struct DnsStatusDto {
    pub adapter: String,
    pub guid: String,
    pub servers_v4: Vec<String>,
    pub servers_v6: Vec<String>,
    pub static_v4: bool,
    pub static_v6: bool,
    pub provider: String,
    pub custom_v4: String,
    pub custom_v6: String,
    pub custom_doh: String,
    pub doh_templates: Vec<DohTemplate>,
    pub applied: bool,
    pub backup: Option<DnsBackup>,
    /// default | prefer_ipv4 | disable_ipv6, read from the registry.
    pub ipv6_mode: String,
    pub ipv6_managed: bool,
    pub disabled_components: Option<u32>,
    /// Local resolver configured in MankaHubd (DoH + hosts + AAAA filter).
    pub local_provider: String,
    pub local_doh_url: String,
    pub local_upstream: String,
    pub local_block_aaaa: bool,
    pub resolver: Option<ResolverStatus>,
}

async fn build_status(state: &CoreState) -> Result<DnsStatusDto, String> {
    let adapter = dns::current()?;
    let settings = settings_of(state);
    let provider = if settings.dns_provider.trim().is_empty() {
        "system".to_string()
    } else {
        settings.dns_provider.clone()
    };
    let resolver = match crate::hub_client::dns_local_status().await {
        Some(Ok(status)) => Some(status),
        _ => None,
    };
    Ok(DnsStatusDto {
        adapter: adapter.adapter,
        guid: adapter.guid,
        servers_v4: adapter.servers_v4,
        servers_v6: adapter.servers_v6,
        static_v4: adapter.static_v4,
        static_v6: adapter.static_v6,
        applied: settings.dns_backup.is_some(),
        provider,
        custom_v4: settings.dns_custom_v4,
        custom_v6: settings.dns_custom_v6,
        custom_doh: settings.dns_custom_doh,
        doh_templates: dns::doh_templates().await,
        backup: settings.dns_backup,
        ipv6_mode: dns::ipv6_mode(),
        ipv6_managed: settings.ipv6_mode != "default",
        disabled_components: dns::disabled_components(),
        local_provider: settings.dns_local_provider,
        local_doh_url: settings.dns_local_doh_url,
        local_upstream: settings.dns_local_upstream,
        local_block_aaaa: settings.dns_local_block_aaaa,
        resolver,
    })
}

async fn ensure_backup(
    state: &CoreState,
    settings: &mut Settings,
    adapter: &dns::AdapterDns,
) -> Result<(), String> {
    // If the active adapter changed since the last apply, restore the old
    // adapter first; otherwise its static DNS would stay behind forever.
    if let Some(old) = settings.dns_backup.clone() {
        if old.guid != adapter.guid {
            let _ = dns::restore_dns(&old).await;
            settings.dns_backup = None;
        }
    }
    if settings.dns_backup.is_none() {
        settings.dns_backup = Some(DnsBackup {
            adapter: adapter.adapter.clone(),
            guid: adapter.guid.clone(),
            v4_static: if adapter.static_v4 {
                adapter.servers_v4.clone()
            } else {
                Vec::new()
            },
            v6_static: if adapter.static_v6 {
                adapter.servers_v6.clone()
            } else {
                Vec::new()
            },
            saved_at: manka_core::util::now_ms(),
        });
        // Persist the backup before touching netsh so a crash mid-apply still
        // leaves the user a way back.
        persist_settings(state, settings)?;
    }
    Ok(())
}

#[tauri::command]
pub async fn dns_status(state: State<'_, CoreState>) -> Result<DnsStatusDto, String> {
    build_status(&state).await
}

#[tauri::command]
pub async fn dns_apply(
    state: State<'_, CoreState>,
    provider: String,
    custom_v4: String,
    custom_v6: String,
    custom_doh: String,
) -> Result<DnsStatusDto, String> {
    crate::commands::require_admin("Изменение системного DNS")?;
    let provider = provider.trim().to_ascii_lowercase();
    if provider.is_empty() || provider == "system" {
        return Err("Выберите DNS-провайдера или нажмите «Вернуть системный DNS»".into());
    }
    if provider == "local" {
        return Err("Для локального DNS используйте отдельную настройку".into());
    }
    let resolved = dns::resolve_provider(&provider, &custom_v4, &custom_v6, &custom_doh)?;
    let adapter = dns::current()?;
    let mut settings = settings_of(&state);
    ensure_backup(&state, &mut settings, &adapter).await?;

    if let Err(e) = dns::apply_dns(&adapter, &resolved).await {
        app_log(&state, &format!("dns apply ({provider}) failed: {e}"));
        return Err(e);
    }

    settings.dns_provider = provider.clone();
    settings.dns_custom_v4 = custom_v4;
    settings.dns_custom_v6 = custom_v6;
    settings.dns_custom_doh = custom_doh;
    // The adapter no longer points at 127.0.0.1; stop the local resolver.
    if settings.dns_local_enabled {
        settings.dns_local_enabled = false;
    }
    persist_settings(&state, &settings)?;
    crate::hub_client::dns_reload().await;
    app_log(
        &state,
        &format!(
            "dns applied: {provider} on {} ({} v4, {} v6, doh={})",
            adapter.adapter,
            resolved.v4.join(","),
            resolved.v6.join(","),
            resolved.doh.is_some()
        ),
    );
    build_status(&state).await
}

/// Start Manka's local resolver (DoH + hosts + optional AAAA filter) and point
/// the adapter at 127.0.0.1/::1. The resolver binds before the adapter changes,
/// so a failed port bind never leaves the machine without DNS.
#[tauri::command]
pub async fn dns_apply_local(
    state: State<'_, CoreState>,
    local_provider: String,
    local_doh: String,
    local_upstream: String,
    block_aaaa: bool,
) -> Result<DnsStatusDto, String> {
    crate::commands::require_admin("Изменение системного DNS")?;
    let local_provider = local_provider.trim().to_ascii_lowercase();
    if !matches!(
        local_provider.as_str(),
        "cloudflare" | "google" | "quad9" | "custom"
    ) {
        return Err(format!("Неизвестный DoH-провайдер: {local_provider}"));
    }
    let local_doh = local_doh.trim().to_string();
    if !local_doh.is_empty() && !dns::valid_doh_url(&local_doh) {
        return Err("DoH-шаблон должен начинаться с https:// и не содержать пробелов".into());
    }
    let local_upstream = local_upstream.trim().to_string();
    if !local_upstream.is_empty()
        && local_upstream.parse::<std::net::SocketAddr>().is_err()
        && local_upstream.parse::<std::net::IpAddr>().is_err()
    {
        return Err(format!(
            "Некорректный upstream: {local_upstream} (ожидается IP или IP:port)"
        ));
    }
    if local_provider == "custom" && local_doh.is_empty() && local_upstream.is_empty() {
        return Err("Для своего сервера укажите DoH-шаблон или upstream IP".into());
    }
    let resolved = dns::resolve_provider("local", "", "", "")?;
    let adapter = dns::current()?;
    let mut settings = settings_of(&state);
    settings.dns_local_provider = local_provider.clone();
    settings.dns_local_doh_url = local_doh;
    settings.dns_local_upstream = local_upstream;
    settings.dns_local_block_aaaa = block_aaaa;
    settings.dns_local_enabled = true;
    let backup_was_new = settings.dns_backup.is_none();
    ensure_backup(&state, &mut settings, &adapter).await?;
    persist_settings(&state, &settings)?;

    let start = crate::hub_client::dns_ensure_local().await;
    let start_error = match start {
        Some(Ok(status)) if status.running => None,
        Some(Ok(status)) => Some(
            status
                .error
                .unwrap_or_else(|| "локальный DNS не запустился".into()),
        ),
        Some(Err(e)) => Some(e),
        None => Some("Локальный DNS требует установленной службы MankaHubd".into()),
    };
    if let Some(error) = start_error {
        settings.dns_local_enabled = false;
        if backup_was_new {
            settings.dns_backup = None;
        }
        let _ = persist_settings(&state, &settings);
        crate::hub_client::dns_reload().await;
        return Err(error);
    }

    if let Err(e) = dns::apply_dns(&adapter, &resolved).await {
        settings.dns_local_enabled = false;
        let _ = persist_settings(&state, &settings);
        crate::hub_client::dns_reload().await;
        return Err(e);
    }
    settings.dns_provider = "local".into();
    persist_settings(&state, &settings)?;
    app_log(
        &state,
        &format!(
            "local DNS applied on {} (provider={local_provider}, block_aaaa={block_aaaa})",
            adapter.adapter
        ),
    );
    build_status(&state).await
}

#[tauri::command]
pub async fn dns_revert(state: State<'_, CoreState>) -> Result<DnsStatusDto, String> {
    crate::commands::require_admin("Возврат системного DNS")?;
    let mut settings = settings_of(&state);
    let backup = settings
        .dns_backup
        .clone()
        .ok_or("DNS не изменялся Manka — возвращать нечего")?;
    dns::restore_dns(&backup).await?;
    settings.dns_backup = None;
    settings.dns_provider = "system".into();
    settings.dns_local_enabled = false;
    persist_settings(&state, &settings)?;
    crate::hub_client::dns_reload().await;
    app_log(
        &state,
        &format!("dns reverted on {} to previous resolver", backup.adapter),
    );
    build_status(&state).await
}

#[tauri::command]
pub async fn dns_set_ipv6_mode(
    state: State<'_, CoreState>,
    mode: String,
) -> Result<DnsStatusDto, String> {
    crate::commands::require_admin("Изменение режима IPv6")?;
    let mode = mode.trim().to_ascii_lowercase();
    if !dns::valid_ipv6_mode(&mode) {
        return Err(format!("Неизвестный режим IPv6: {mode}"));
    }
    let mut settings = settings_of(&state);
    if mode == "default" {
        if settings.ipv6_mode != "default" {
            dns::write_ipv6_mode("default", settings.ipv6_backup).await?;
        } else if dns::ipv6_mode() != "default" {
            // The override was set outside Manka; an explicit choice of
            // Default clears it instead of leaving the select stuck.
            dns::write_ipv6_mode("default", Some(0)).await?;
        }
        settings.ipv6_mode = "default".into();
        settings.ipv6_backup = None;
    } else {
        if settings.ipv6_mode == "default" {
            settings.ipv6_backup = dns::disabled_components();
        }
        dns::write_ipv6_mode(&mode, None).await?;
        settings.ipv6_mode = mode.clone();
    }
    persist_settings(&state, &settings)?;
    app_log(
        &state,
        &format!("IPv6 mode set to {mode} (reboot required)"),
    );
    build_status(&state).await
}

/// Read the hosts overrides served by the local resolver.
#[tauri::command]
pub fn hosts_load(state: State<'_, CoreState>) -> Result<String, String> {
    match std::fs::read_to_string(state.paths.hosts_file()) {
        Ok(text) => Ok(text),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(format!("hosts.txt: {e}")),
    }
}

/// Validate and save `hosts.txt`. Invalid lines are rejected instead of
/// silently ignored; the resolver reloads the file within two seconds.
#[tauri::command]
pub fn hosts_save(state: State<'_, CoreState>, text: String) -> Result<(), String> {
    manka_core::dns_server::parse_hosts(&text)?;
    let path = state.paths.hosts_file();
    manka_core::util::atomic_write(&path, text.as_bytes())
        .map_err(|e| format!("hosts.txt: {e}"))?;
    app_log(&state, "hosts overrides saved");
    Ok(())
}
