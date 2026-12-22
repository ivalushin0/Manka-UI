//! Legacy adapter DNS / IPv6 state restore only.
//!
//! Manka no longer changes the Windows adapter DNS, DHCP settings, hosts file
//! or IPv6 registry policy. Earlier releases (≤0.15.x) could leave an active
//! `dns_backup` / `ipv6_backup` in `settings.json`; those entries are restored
//! explicitly on upgrade, uninstall and at service start. Normal DNS is left
//! to Windows, while AI and Meta use their own loopback/NRPT rules.

use serde::{Deserialize, Serialize};

use crate::settings::Settings;
use crate::util;

const TCPIP6_PARAMS: &str = r"SYSTEM\CurrentControlSet\Services\Tcpip6\Parameters";
const DISABLED_COMPONENTS: &str = "DisabledComponents";

/// Adapter DNS captured by old Manka versions before they applied system DNS.
/// Kept solely so an existing installation can be restored to its prior state.
#[derive(Serialize, Deserialize, Clone, Debug, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../app/src/lib/generated/")]
pub struct DnsBackup {
    pub adapter: String,
    pub guid: String,
    /// Empty means DHCP was in use for that family.
    #[serde(default)]
    pub v4_static: Vec<String>,
    #[serde(default)]
    pub v6_static: Vec<String>,
    #[serde(default)]
    #[ts(type = "number")]
    pub saved_at: i64,
}

async fn run_netsh(args: &[String]) -> Result<(), String> {
    let output = util::hidden_tokio_command("netsh")
        .args(args)
        .output()
        .await
        .map_err(|e| format!("netsh: {e}"))?;
    if output.status.success() {
        return Ok(());
    }
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    let detail = if stderr.is_empty() { stdout } else { stderr };
    Err(if detail.is_empty() {
        format!("netsh {} завершился с ошибкой", args.join(" "))
    } else {
        detail
    })
}

async fn flush_dns() {
    // Native in-process call to dnsapi.dll!DnsFlushResolverCache avoids
    // spawning `ipconfig.exe` from the service or GUI.
    let _ = tokio::task::spawn_blocking(util::flush_dns_resolver_cache).await;
}

/// Drop Windows' resolver cache after Manka changes which resolver owns a
/// namespace, so browsers do not keep an edge IP from the previous provider.
pub async fn flush_dns_cache() {
    flush_dns().await;
}

async fn set_static_family(alias: &str, family: &str, servers: &[String]) -> Result<(), String> {
    let name = format!("name={alias}");
    run_netsh(&[
        "interface".into(),
        family.into(),
        "set".into(),
        "dnsservers".into(),
        name.clone(),
        "static".into(),
        servers[0].clone(),
        "primary".into(),
    ])
    .await?;
    for (i, server) in servers.iter().enumerate().skip(1) {
        let _ = run_netsh(&[
            "interface".into(),
            family.into(),
            "add".into(),
            "dnsservers".into(),
            name.clone(),
            server.clone(),
            format!("index={}", i + 1),
        ])
        .await;
    }
    Ok(())
}

async fn restore_family(
    alias: &str,
    family: &str,
    static_servers: &[String],
) -> Result<(), String> {
    if static_servers.is_empty() {
        let name = format!("name={alias}");
        run_netsh(&[
            "interface".into(),
            family.into(),
            "set".into(),
            "dnsservers".into(),
            name,
            "source=dhcp".into(),
        ])
        .await
    } else {
        set_static_family(alias, family, static_servers).await
    }
}

/// Restore the resolver captured before an old Manka version changed it.
pub async fn restore_dns(backup: &DnsBackup) -> Result<(), String> {
    restore_family(&backup.adapter, "ipv4", &backup.v4_static).await?;
    // IPv6 may have been disabled on the adapter; a v6 failure must not undo a
    // successful IPv4 restore.
    let _ = restore_family(&backup.adapter, "ipv6", &backup.v6_static).await;
    flush_dns().await;
    Ok(())
}

async fn restore_ipv6(previous: Option<u32>) -> Result<(), String> {
    match previous {
        Some(value) => util::reg_set_dword_hklm(TCPIP6_PARAMS, DISABLED_COMPONENTS, value),
        None => {
            util::reg_delete_hklm(TCPIP6_PARAMS, DISABLED_COMPONENTS);
            Ok(())
        }
    }
}

/// True when the settings still carry state written by the removed system-DNS
/// feature and a restore pass is required.
pub fn legacy_active(settings: &Settings) -> bool {
    settings.dns_backup.is_some() || settings.ipv6_mode != "default"
}

/// Restore both the previous adapter resolver and IPv6 preference. Safe to
/// call repeatedly: once the backup is cleared it is a no-op.
pub async fn restore_legacy(settings: &Settings) -> Result<(), String> {
    if let Some(backup) = &settings.dns_backup {
        restore_dns(backup).await?;
    }
    if settings.ipv6_mode != "default" {
        restore_ipv6(settings.ipv6_backup).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn legacy_settings() -> Settings {
        Settings {
            dns_backup: Some(DnsBackup {
                adapter: "Ethernet".into(),
                guid: "{00000000-0000-0000-0000-000000000000}".into(),
                v4_static: vec!["10.0.0.1".into()],
                v6_static: Vec::new(),
                saved_at: 1,
            }),
            ..Settings::default()
        }
    }

    #[test]
    fn detects_legacy_state_without_confusing_fresh_settings() {
        assert!(!legacy_active(&Settings::default()));
        assert!(legacy_active(&legacy_settings()));
        let v6 = Settings {
            ipv6_mode: "disable_ipv6".into(),
            ..Settings::default()
        };
        assert!(legacy_active(&v6));
    }
}
