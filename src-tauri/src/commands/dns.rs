use manka_core::dns::{self, DnsBackup, DohTemplate};
use serde::Serialize;
use tauri::State;

use crate::state::{app_log, persist_settings, settings_of, CoreState};

#[derive(Serialize)]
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
}

async fn build_status(state: &CoreState) -> Result<DnsStatusDto, String> {
    let adapter = dns::current()?;
    let settings = settings_of(state);
    let provider = if settings.dns_provider.trim().is_empty() {
        "system".to_string()
    } else {
        settings.dns_provider.clone()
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
    })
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
    let provider = provider.trim().to_ascii_lowercase();
    if provider.is_empty() || provider == "system" {
        return Err("Выберите DNS-провайдера или нажмите «Вернуть системный DNS»".into());
    }
    let resolved = dns::resolve_provider(&provider, &custom_v4, &custom_v6, &custom_doh)?;
    let adapter = dns::current()?;
    let mut settings = settings_of(&state);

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
        persist_settings(&state, &settings)?;
    }

    if let Err(e) = dns::apply_dns(&adapter, &resolved).await {
        app_log(&state, &format!("dns apply ({provider}) failed: {e}"));
        return Err(e);
    }

    settings.dns_provider = provider.clone();
    settings.dns_custom_v4 = custom_v4;
    settings.dns_custom_v6 = custom_v6;
    settings.dns_custom_doh = custom_doh;
    persist_settings(&state, &settings)?;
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

#[tauri::command]
pub async fn dns_revert(state: State<'_, CoreState>) -> Result<DnsStatusDto, String> {
    let mut settings = settings_of(&state);
    let backup = settings
        .dns_backup
        .clone()
        .ok_or("DNS не изменялся Manka — возвращать нечего")?;
    dns::restore_dns(&backup).await?;
    settings.dns_backup = None;
    settings.dns_provider = "system".into();
    persist_settings(&state, &settings)?;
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
