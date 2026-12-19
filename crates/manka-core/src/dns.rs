//! System DNS / DNS-over-HTTPS management for the default adapter.
//!
//! Manka does not run its own resolver: Windows 11 already encrypts DNS when a
//! DoH template is registered for the resolver and the adapter points at it.
//! This module reads the adapter's current configuration from the registry,
//! changes only the default-route adapter through `netsh` (hidden, no console)
//! and stores a backup so the previous resolver can be restored exactly,
//! including DHCP.

use serde::{Deserialize, Serialize};

use crate::util;

const TCPIP6_PARAMS: &str = r"SYSTEM\CurrentControlSet\Services\Tcpip6\Parameters";
const DISABLED_COMPONENTS: &str = "DisabledComponents";
/// `DisabledComponents = 0x20` prefers IPv4 over IPv6 without disabling IPv6;
/// `0xFF` disables IPv6 on all interfaces except loopback. Windows applies both
/// after a reboot.
pub const PREFER_IPV4_VALUE: u32 = 0x20;
pub const DISABLE_IPV6_VALUE: u32 = 0xFF;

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

#[derive(Serialize, Clone, Debug, Default, PartialEq, Eq, ts_rs::TS)]
#[ts(export, export_to = "../../../app/src/lib/generated/")]
pub struct DohTemplate {
    pub server: String,
    pub template: String,
}

#[derive(Clone, Debug, Default)]
pub struct AdapterDns {
    pub adapter: String,
    pub guid: String,
    pub servers_v4: Vec<String>,
    pub servers_v6: Vec<String>,
    pub static_v4: bool,
    pub static_v6: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ResolvedProvider {
    pub v4: Vec<String>,
    pub v6: Vec<String>,
    pub doh: Option<String>,
}

fn format_guid(guid: &windows_sys::core::GUID) -> String {
    let d = guid.data4;
    format!(
        "{{{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}}}",
        guid.data1, guid.data2, guid.data3, d[0], d[1], d[2], d[3], d[4], d[5], d[6], d[7]
    )
}

fn parse_server_list(text: Option<&str>, ipv6: bool) -> Vec<String> {
    let Some(text) = text else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for token in text.split(|c: char| c == ',' || c.is_whitespace()) {
        let token = token.trim();
        if token.is_empty() {
            continue;
        }
        match token.parse::<std::net::IpAddr>() {
            Ok(ip) if ip.is_ipv6() == ipv6 => {
                let value = ip.to_string();
                if !out.contains(&value) {
                    out.push(value);
                }
            }
            _ => {}
        }
    }
    out
}

fn family_dns(guid: &str, service: &str, prefix: &str, ipv6: bool) -> (Vec<String>, bool) {
    let key = format!(r"SYSTEM\CurrentControlSet\Services\{service}\Parameters\Interfaces\{guid}");
    let static_value = util::reg_get_hklm(&key, &format!("{prefix}NameServer"));
    let dhcp_value = util::reg_get_hklm(&key, "DhcpNameServer");
    let static_servers = parse_server_list(static_value.as_deref(), ipv6);
    let is_static = !static_servers.is_empty();
    let servers = if is_static {
        static_servers
    } else {
        parse_server_list(dhcp_value.as_deref(), ipv6)
    };
    (servers, is_static)
}

/// Current resolver of the default-route adapter, read from the registry so
/// the result is independent of the Windows display language.
pub fn current() -> Result<AdapterDns, String> {
    let (alias, guid) =
        util::default_route_guid().ok_or("Не удалось определить активный сетевой адаптер")?;
    let guid = format_guid(&guid);
    let (servers_v4, static_v4) = family_dns(&guid, "Tcpip", "", false);
    let (servers_v6, static_v6) = family_dns(&guid, "Tcpip6", "", true);
    Ok(AdapterDns {
        adapter: alias,
        guid,
        servers_v4,
        servers_v6,
        static_v4,
        static_v6,
    })
}

fn valid_ip(value: &str, ipv6: bool) -> Option<String> {
    let ip = value
        .trim()
        .trim_matches(',')
        .parse::<std::net::IpAddr>()
        .ok()?;
    (ip.is_ipv6() == ipv6).then(|| ip.to_string())
}

fn parse_custom(text: &str, ipv6: bool) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for token in text.split(|c: char| c == ',' || c.is_whitespace()) {
        let token = token.trim();
        if token.is_empty() {
            continue;
        }
        let ip = valid_ip(token, ipv6).ok_or_else(|| {
            format!(
                "Некорректный {} адрес: {token}",
                if ipv6 { "IPv6" } else { "IPv4" }
            )
        })?;
        if !out.contains(&ip) {
            out.push(ip);
        }
    }
    Ok(out)
}

pub fn valid_doh_url(value: &str) -> bool {
    let value = value.trim();
    value.starts_with("https://")
        && value.len() > 8
        && !value
            .chars()
            .any(|c| c.is_whitespace() || c == '"' || c == '\'')
}

/// Resolve a provider preset (or the custom fields) into servers and an
/// optional DoH template URL. `system` is not appliable.
pub fn resolve_provider(
    provider: &str,
    custom_v4: &str,
    custom_v6: &str,
    custom_doh: &str,
) -> Result<ResolvedProvider, String> {
    let (v4, v6, doh): (&[&str], &[&str], &str) = match provider {
        "cloudflare" => (
            &["1.1.1.1", "1.0.0.1"],
            &["2606:4700:4700::1111", "2606:4700:4700::1001"],
            "https://cloudflare-dns.com/dns-query",
        ),
        "google" => (
            &["8.8.8.8", "8.8.4.4"],
            &["2001:4860:4860::8888", "2001:4860:4860::8844"],
            "https://dns.google/dns-query",
        ),
        "quad9" => (
            &["9.9.9.9", "149.112.112.112"],
            &["2620:fe::fe", "2620:fe::9"],
            "https://dns.quad9.net/dns-query",
        ),
        "local" => {
            return Ok(ResolvedProvider {
                v4: vec!["127.0.0.1".into()],
                v6: vec!["::1".into()],
                doh: None,
            });
        }
        "custom" => {
            let v4 = parse_custom(custom_v4, false)?;
            if v4.is_empty() {
                return Err("Укажите хотя бы один IPv4 DNS-сервер".into());
            }
            let v6 = parse_custom(custom_v6, true)?;
            let doh = custom_doh.trim();
            let doh = if doh.is_empty() {
                None
            } else if valid_doh_url(doh) {
                Some(doh.to_string())
            } else {
                return Err(
                    "DoH-шаблон должен начинаться с https:// и не содержать пробелов".into(),
                );
            };
            return Ok(ResolvedProvider { v4, v6, doh });
        }
        other => return Err(format!("Неизвестный DNS-провайдер: {other}")),
    };
    Ok(ResolvedProvider {
        v4: v4.iter().map(|s| s.to_string()).collect(),
        v6: v6.iter().map(|s| s.to_string()).collect(),
        doh: Some(doh.to_string()),
    })
}

/// Parse `netsh dns show encryption` without depending on localized labels:
/// an IP token starts a block, the next `https://...` line is its template.
pub fn parse_doh_templates(text: &str) -> Vec<DohTemplate> {
    let mut out: Vec<DohTemplate> = Vec::new();
    let mut server = String::new();
    for line in text.lines() {
        if let Some(idx) = line.find("https://") {
            let template = line[idx..].trim().trim_end_matches(',').to_string();
            if !server.is_empty() && !template.is_empty() {
                let item = DohTemplate {
                    server: server.clone(),
                    template,
                };
                if !out.contains(&item) {
                    out.push(item);
                }
            }
            continue;
        }
        if line.trim().is_empty() {
            server.clear();
            continue;
        }
        if let Some(ip) = line
            .split_whitespace()
            .find_map(|token| token.trim_end_matches(':').parse::<std::net::IpAddr>().ok())
        {
            server = ip.to_string();
        }
    }
    out.sort_by(|a, b| a.server.cmp(&b.server).then(a.template.cmp(&b.template)));
    out
}

pub async fn doh_templates() -> Vec<DohTemplate> {
    let Ok(output) = util::hidden_tokio_command("netsh")
        .args(["dns", "show", "encryption"])
        .output()
        .await
    else {
        return Vec::new();
    };
    let text = String::from_utf8_lossy(&output.stdout);
    parse_doh_templates(&text)
}

async fn run_netsh(args: &[String]) -> Result<String, String> {
    let output = util::hidden_tokio_command("netsh")
        .args(args)
        .output()
        .await
        .map_err(|e| format!("netsh: {e}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    if output.status.success() {
        return Ok(stdout);
    }
    let detail = if stderr.is_empty() { stdout } else { stderr };
    Err(if detail.is_empty() {
        format!("netsh {} завершился с ошибкой", args.join(" "))
    } else {
        detail
    })
}

async fn flush_dns() {
    let _ = util::hidden_tokio_command("ipconfig")
        .arg("/flushdns")
        .output()
        .await;
}

/// Drop Windows' resolver cache after Manka changes which resolver owns a
/// namespace, so browsers do not keep an edge IP from the previous provider.
pub async fn flush_dns_cache() {
    flush_dns().await;
}

async fn set_family(alias: &str, family: &str, servers: &[String]) -> Result<(), String> {
    if servers.is_empty() {
        return Ok(());
    }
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
    let name = format!("name={alias}");
    if static_servers.is_empty() {
        run_netsh(&[
            "interface".into(),
            family.into(),
            "set".into(),
            "dnsservers".into(),
            name,
            "source=dhcp".into(),
        ])
        .await
        .map(|_| ())
    } else {
        set_family(alias, family, static_servers).await
    }
}

async fn add_doh_template(server: &str, template: &str) {
    let args = |verb: &str| {
        vec![
            "dns".to_string(),
            verb.to_string(),
            "encryption".to_string(),
            format!("server={server}"),
            format!("dohtemplate={template}"),
            "autoupgrade=yes".to_string(),
            "udpfallback=yes".to_string(),
        ]
    };
    // `add` fails when the server already has a template; `set` updates it.
    let _ = run_netsh(&args("add")).await;
    let _ = run_netsh(&args("set")).await;
}

/// Apply a resolver and (when present) a DoH template to the adapter.
pub async fn apply_dns(adapter: &AdapterDns, resolved: &ResolvedProvider) -> Result<(), String> {
    if let Some(template) = &resolved.doh {
        for server in resolved.v4.iter().chain(resolved.v6.iter()) {
            add_doh_template(server, template).await;
        }
    }
    set_family(&adapter.adapter, "ipv4", &resolved.v4).await?;
    // IPv6 may be disabled on the adapter; a v6 failure must not undo a
    // successful IPv4 setup.
    let _ = set_family(&adapter.adapter, "ipv6", &resolved.v6).await;
    flush_dns().await;
    Ok(())
}

/// Restore the resolver captured before Manka changed it.
pub async fn restore_dns(backup: &DnsBackup) -> Result<(), String> {
    restore_family(&backup.adapter, "ipv4", &backup.v4_static).await?;
    let _ = restore_family(&backup.adapter, "ipv6", &backup.v6_static).await;
    flush_dns().await;
    Ok(())
}

/// Current `DisabledComponents` value, if the value exists.
pub fn disabled_components() -> Option<u32> {
    util::reg_get_dword_hklm(TCPIP6_PARAMS, DISABLED_COMPONENTS)
}

pub fn valid_ipv6_mode(mode: &str) -> bool {
    matches!(mode, "default" | "prefer_ipv4" | "disable_ipv6")
}

/// The IPv6 preference currently in effect: `default`, `prefer_ipv4` or
/// `disable_ipv6`.
pub fn ipv6_mode() -> String {
    match disabled_components() {
        Some(value) if value & 0xFF == DISABLE_IPV6_VALUE => "disable_ipv6".into(),
        Some(value) if value & PREFER_IPV4_VALUE != 0 => "prefer_ipv4".into(),
        _ => "default".into(),
    }
}

/// Apply an IPv6 mode. For `default`, `previous` is the raw value captured
/// before Manka first changed it (`None` deletes the value).
pub async fn write_ipv6_mode(mode: &str, previous: Option<u32>) -> Result<(), String> {
    match mode {
        "prefer_ipv4" => {
            util::reg_set_dword_hklm(TCPIP6_PARAMS, DISABLED_COMPONENTS, PREFER_IPV4_VALUE)
        }
        "disable_ipv6" => {
            util::reg_set_dword_hklm(TCPIP6_PARAMS, DISABLED_COMPONENTS, DISABLE_IPV6_VALUE)
        }
        "default" => match previous {
            Some(value) => util::reg_set_dword_hklm(TCPIP6_PARAMS, DISABLED_COMPONENTS, value),
            None => {
                util::reg_delete_hklm(TCPIP6_PARAMS, DISABLED_COMPONENTS);
                Ok(())
            }
        },
        other => Err(format!("Неизвестный режим IPv6: {other}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_server_lists_by_family() {
        assert_eq!(
            parse_server_list(Some("8.8.8.8, 8.8.4.4 1.1.1.1"), false),
            vec!["8.8.8.8", "8.8.4.4", "1.1.1.1"]
        );
        assert_eq!(
            parse_server_list(Some("2001:4860:4860::8888"), true),
            vec!["2001:4860:4860::8888"]
        );
        assert!(parse_server_list(Some("not-an-ip"), false).is_empty());
    }

    #[test]
    fn resolves_provider_presets_and_rejects_bad_input() {
        let cf = resolve_provider("cloudflare", "", "", "").unwrap();
        assert_eq!(cf.v4[0], "1.1.1.1");
        assert_eq!(
            cf.doh.as_deref(),
            Some("https://cloudflare-dns.com/dns-query")
        );
        let custom = resolve_provider(
            "custom",
            "10.0.0.2, 10.0.0.3",
            "",
            "https://dns.example/dns-query",
        )
        .unwrap();
        assert_eq!(custom.v4, vec!["10.0.0.2", "10.0.0.3"]);
        assert!(custom.v6.is_empty());
        assert!(resolve_provider("custom", "", "", "").is_err());
        assert!(resolve_provider("custom", "8.8.8.8", "not-v6", "").is_err());
        assert!(resolve_provider("custom", "8.8.8.8", "", "http://insecure/dns-query").is_err());
        assert!(resolve_provider("system", "", "", "").is_err());
        assert!(resolve_provider("unknown", "", "", "").is_err());
    }

    #[test]
    fn parses_netsh_encryption_blocks() {
        let text = r#"
Параметры шифрования для 149.112.112.112 
----------------------------------------------------------------------
Шаблон DNS по протоколу HTTPS     : https://dns.quad9.net/dns-query
Автоматическое обновление                : no
Резерв UDP                : no

Параметры шифрования для 8.8.8.8 
----------------------------------------------------------------------
Шаблон DNS по протоколу HTTPS     : https://dns.google/dns-query
"#;
        let out = parse_doh_templates(text);
        assert!(out.contains(&DohTemplate {
            server: "149.112.112.112".into(),
            template: "https://dns.quad9.net/dns-query".into()
        }));
        assert!(out.contains(&DohTemplate {
            server: "8.8.8.8".into(),
            template: "https://dns.google/dns-query".into()
        }));
        assert_eq!(out.len(), 2);
    }

    #[test]
    fn formats_registry_guid() {
        let guid = windows_sys::core::GUID {
            data1: 0x12345678,
            data2: 0x9abc,
            data3: 0xdef0,
            data4: [1, 2, 3, 4, 5, 6, 7, 8],
        };
        assert_eq!(format_guid(&guid), "{12345678-9abc-def0-0102-030405060708}");
    }

    /// Manual test on the live adapter: apply Cloudflare DoH, check the
    /// registry and templates, then restore the original resolver.
    #[tokio::test]
    #[ignore = "changes the real adapter DNS; run manually"]
    async fn live_apply_and_revert_cloudflare() {
        let before = current().expect("active adapter");
        let backup = DnsBackup {
            adapter: before.adapter.clone(),
            guid: before.guid.clone(),
            v4_static: if before.static_v4 {
                before.servers_v4.clone()
            } else {
                Vec::new()
            },
            v6_static: if before.static_v6 {
                before.servers_v6.clone()
            } else {
                Vec::new()
            },
            saved_at: 0,
        };
        let resolved = resolve_provider("cloudflare", "", "", "").unwrap();
        apply_dns(&before, &resolved).await.expect("apply");
        let during = current().expect("during");
        assert!(
            during.servers_v4.contains(&"1.1.1.1".to_string()),
            "{:?}",
            during
        );
        let templates = doh_templates().await;
        assert!(
            templates
                .iter()
                .any(|t| t.server == "1.1.1.1" && t.template.contains("cloudflare-dns.com")),
            "{:?}",
            templates
        );
        restore_dns(&backup).await.expect("restore");
        let after = current().expect("after");
        assert_eq!(after.servers_v4, before.servers_v4);
        assert_eq!(after.servers_v6, before.servers_v6);
    }

    #[tokio::test]
    #[ignore = "writes HKLM DisabledComponents; run manually"]
    async fn live_ipv6_mode_roundtrip() {
        let previous = disabled_components();
        write_ipv6_mode("prefer_ipv4", None).await.expect("prefer");
        assert_eq!(ipv6_mode(), "prefer_ipv4");
        write_ipv6_mode("disable_ipv6", None)
            .await
            .expect("disable");
        assert_eq!(ipv6_mode(), "disable_ipv6");
        write_ipv6_mode("default", previous).await.expect("restore");
        assert_eq!(disabled_components(), previous);
    }
}
