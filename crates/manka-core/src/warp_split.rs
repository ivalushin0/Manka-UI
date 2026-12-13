//! WARP split tunnel: route only selected sites/apps through Cloudflare WARP.
//!
//! The WARP client owns the TUN interface and the routes. Manka only manages the
//! split-tunnel **include** lists through `warp-cli`:
//!
//! - `x` / `discord_voice` service presets;
//! - custom hostnames;
//! - Discord voice media IPs, which are discovered from the client log and
//!   change from call to call.
//!
//! Include mode itself is a one-time choice in the WARP app; `warp-cli` can add
//! entries but cannot switch the mode. In exclude mode adding a host would do
//! the opposite of what the user wants, so every sync refuses to run and the UI
//! explains how to switch the mode.

use serde::Serialize;

use crate::warp;

pub const SERVICES: &[&str] = &["x", "discord_voice"];
/// X/Twitter currently lives on these roots; WARP matches the host suffix, so
/// the CDN roots cover `abs/pbs/video`.
pub const X_HOSTS: &[&str] = &[
    "x.com",
    "twitter.com",
    "t.co",
    "twimg.com",
    "abs.twimg.com",
    "pbs.twimg.com",
    "video.twimg.com",
];
pub const DISCORD_MEDIA_HOST: &str = "discord.media";
/// Keep a few recent media servers: a new call may pick a different one, and
/// the previous call can still be shutting down when the log is updated.
const MAX_VOICE_IPS: usize = 4;

/// Result of one list reconciliation. `managed_*` is what Manka owns and may
/// remove later; user-owned entries are never in these lists.
#[derive(Serialize, Clone, Debug, Default)]
pub struct SplitSync {
    pub managed_hosts: Vec<String>,
    pub managed_ips: Vec<String>,
    pub added_hosts: Vec<String>,
    pub added_ips: Vec<String>,
    pub removed_hosts: Vec<String>,
    pub removed_ips: Vec<String>,
    pub errors: Vec<String>,
}

fn canonical_ip(value: &str) -> Option<String> {
    value
        .trim()
        .parse::<std::net::IpAddr>()
        .ok()
        .map(|ip| ip.to_string())
}

/// `104.29.136.184:19341` -> `104.29.136.184`; hostnames and malformed values
/// are ignored because WARP's IP list only accepts literals.
pub fn parse_endpoint_ip(endpoint: &str) -> Option<String> {
    endpoint
        .trim()
        .parse::<std::net::SocketAddr>()
        .ok()
        .map(|addr| addr.ip().to_string())
}

/// `c-arn09-1c619aff.discord.media:8443` -> the host. IP endpoints are handled
/// by [`parse_endpoint_ip`], not here.
pub fn parse_endpoint_host(endpoint: &str) -> Option<String> {
    let value = endpoint.trim();
    let host = if let Some(rest) = value.strip_prefix('[') {
        rest.split(']').next()?
    } else {
        value.split(':').next()?
    };
    if host.is_empty() || host.parse::<std::net::IpAddr>().is_ok() {
        return None;
    }
    warp::normalize_host(host).ok()
}

/// The exact hosts a service selection should put into the WARP include list.
pub fn desired_hosts(
    services: &[String],
    custom: &[String],
    rtc_host: Option<&str>,
) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = Vec::new();
    for service in services {
        match service.as_str() {
            "x" => {
                for host in X_HOSTS {
                    out.push((*host).to_string());
                }
            }
            "discord_voice" => {
                out.push(DISCORD_MEDIA_HOST.to_string());
                if let Some(host) = rtc_host.and_then(parse_endpoint_host) {
                    out.push(host);
                }
            }
            other => return Err(format!("Неизвестный сервис WARP split: {other}")),
        }
    }
    for host in custom {
        out.push(warp::normalize_host(host)?);
    }
    out.sort();
    out.dedup();
    Ok(out)
}

/// Recent voice media IPs, newest last. Kept bounded so the WARP list does not
/// grow forever; a stale entry for an ended call is harmless for a while.
pub fn voice_ips(previous: &[String], current_endpoint: Option<&str>) -> Vec<String> {
    let mut out: Vec<String> = previous.iter().filter_map(|ip| canonical_ip(ip)).collect();
    out.dedup();
    if let Some(ip) = current_endpoint.and_then(parse_endpoint_ip) {
        if !out.contains(&ip) {
            out.push(ip);
        }
    }
    while out.len() > MAX_VOICE_IPS {
        out.remove(0);
    }
    out
}

fn contains_ip(list: &[String], ip: &str) -> bool {
    list.iter()
        .any(|value| canonical_ip(value).as_deref() == Some(ip))
}

fn sorted_unique(items: impl IntoIterator<Item = String>) -> Vec<String> {
    let mut out: Vec<String> = items.into_iter().collect();
    out.sort();
    out.dedup();
    out
}

/// Reconcile the WARP include lists with the desired entries.
///
/// Adds every desired entry that is missing and removes only entries that are
/// in `managed_*` and no longer desired. Entries the user added by hand are
/// never removed, even when a preset happens to include the same host.
pub async fn sync(
    desired_hosts: &[String],
    desired_ips: &[String],
    managed_hosts: &[String],
    managed_ips: &[String],
    current: &warp::WarpSplitConfig,
) -> SplitSync {
    let mut out = SplitSync {
        managed_hosts: sorted_unique(managed_hosts.iter().map(|h| h.to_ascii_lowercase())),
        managed_ips: sorted_unique(
            managed_ips
                .iter()
                .filter_map(|ip| canonical_ip(ip))
                .collect::<Vec<_>>(),
        ),
        ..Default::default()
    };
    if current.mode != "include" {
        out.errors.push(
            "WARP split tunnel is in exclude mode. Open Cloudflare WARP → Settings → \
             Split Tunnel and switch it to Include mode."
                .into(),
        );
        return out;
    }

    let mut wanted_hosts: Vec<String> = Vec::new();
    for host in desired_hosts {
        match warp::normalize_host(host) {
            Ok(host) => wanted_hosts.push(host),
            Err(e) => out.errors.push(e),
        }
    }
    let wanted_hosts = sorted_unique(wanted_hosts);
    let wanted_ips = sorted_unique(
        desired_ips
            .iter()
            .filter_map(|ip| canonical_ip(ip))
            .collect::<Vec<_>>(),
    );

    for host in &wanted_hosts {
        if current.hosts.iter().any(|h| h.eq_ignore_ascii_case(host)) {
            continue;
        }
        match warp::tunnel_host_add(host).await {
            Ok(()) => {
                out.added_hosts.push(host.clone());
                out.managed_hosts.push(host.clone());
            }
            Err(e) => out.errors.push(format!("домен {host}: {e}")),
        }
    }
    for ip in &wanted_ips {
        if contains_ip(&current.ips, ip) {
            continue;
        }
        match warp::tunnel_ip_add(ip).await {
            Ok(()) => {
                out.added_ips.push(ip.clone());
                out.managed_ips.push(ip.clone());
            }
            Err(e) => out.errors.push(format!("IP {ip}: {e}")),
        }
    }

    for host in &out.managed_hosts.clone() {
        if wanted_hosts.contains(host) {
            continue;
        }
        if !current.hosts.iter().any(|h| h.eq_ignore_ascii_case(host)) {
            out.managed_hosts.retain(|h| h != host);
            continue;
        }
        match warp::tunnel_host_remove(host).await {
            Ok(()) => {
                out.removed_hosts.push(host.clone());
                out.managed_hosts.retain(|h| h != host);
            }
            Err(e) => out.errors.push(format!("удаление {host}: {e}")),
        }
    }
    for ip in &out.managed_ips.clone() {
        if wanted_ips.contains(ip) {
            continue;
        }
        if !contains_ip(&current.ips, ip) {
            out.managed_ips.retain(|v| v != ip);
            continue;
        }
        match warp::tunnel_ip_remove(ip).await {
            Ok(()) => {
                out.removed_ips.push(ip.clone());
                out.managed_ips.retain(|v| v != ip);
            }
            Err(e) => out.errors.push(format!("удаление {ip}: {e}")),
        }
    }

    out.managed_hosts = sorted_unique(out.managed_hosts);
    out.managed_ips = sorted_unique(out.managed_ips);
    out.added_hosts = sorted_unique(out.added_hosts);
    out.added_ips = sorted_unique(out.added_ips);
    out.removed_hosts = sorted_unique(out.removed_hosts);
    out.removed_ips = sorted_unique(out.removed_ips);
    out
}

/// Remove every entry Manka added. Used when the feature is turned off, when
/// the user switches WARP back to exclude mode, and on uninstall.
pub async fn disable(managed_hosts: &[String], managed_ips: &[String]) -> SplitSync {
    let mut out = SplitSync {
        managed_hosts: managed_hosts.to_vec(),
        managed_ips: managed_ips.to_vec(),
        ..Default::default()
    };
    let current = match warp::split_config().await {
        Ok(current) => current,
        Err(e) => {
            out.errors.push(format!("WARP settings: {e}"));
            return out;
        }
    };
    for host in managed_hosts {
        if !current.hosts.iter().any(|h| h.eq_ignore_ascii_case(host)) {
            out.managed_hosts.retain(|h| !h.eq_ignore_ascii_case(host));
            continue;
        }
        match warp::tunnel_host_remove(host).await {
            Ok(()) => {
                out.removed_hosts.push(host.clone());
                out.managed_hosts.retain(|h| !h.eq_ignore_ascii_case(host));
            }
            Err(e) => out.errors.push(format!("удаление {host}: {e}")),
        }
    }
    for ip in managed_ips {
        if !contains_ip(&current.ips, ip) {
            out.managed_ips.retain(|v| v != ip);
            continue;
        }
        match warp::tunnel_ip_remove(ip).await {
            Ok(()) => {
                out.removed_ips.push(ip.clone());
                out.managed_ips.retain(|v| v != ip);
            }
            Err(e) => out.errors.push(format!("удаление {ip}: {e}")),
        }
    }
    out.managed_hosts = sorted_unique(out.managed_hosts);
    out.managed_ips = sorted_unique(out.managed_ips);
    out.removed_hosts = sorted_unique(out.removed_hosts);
    out.removed_ips = sorted_unique(out.removed_ips);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_voice_and_rtc_endpoints() {
        assert_eq!(
            parse_endpoint_ip("104.29.136.184:19341").as_deref(),
            Some("104.29.136.184")
        );
        assert_eq!(
            parse_endpoint_ip("[2606:4700:110::1]:19341").as_deref(),
            Some("2606:4700:110::1")
        );
        assert_eq!(parse_endpoint_ip("discord.media:443"), None);
        assert_eq!(
            parse_endpoint_host("c-arn09-1c619aff.discord.media:8443").as_deref(),
            Some("c-arn09-1c619aff.discord.media")
        );
        assert_eq!(parse_endpoint_host("104.29.136.184:19341"), None);
    }

    #[test]
    fn service_presets_are_valid_hosts() {
        let hosts = desired_hosts(
            &["x".into(), "discord_voice".into()],
            &["Example.COM.".into(), "x.com".into()],
            Some("c-arn09-1c619aff.discord.media:8443"),
        )
        .unwrap();
        assert!(hosts.iter().any(|h| h == "x.com"));
        assert!(hosts.iter().any(|h| h == "discord.media"));
        assert!(hosts.iter().any(|h| h == "c-arn09-1c619aff.discord.media"));
        assert_eq!(hosts.iter().filter(|h| *h == "x.com").count(), 1);
        assert!(desired_hosts(&["unknown".into()], &[], None).is_err());
        assert!(desired_hosts(&[], &["bad same".into()], None).is_err());
    }

    #[test]
    fn voice_ips_stay_deduplicated_and_bounded() {
        let ips = voice_ips(
            &["104.29.136.184".into(), "35.217.15.68".into()],
            Some("104.29.136.184:19341"),
        );
        assert_eq!(ips, vec!["104.29.136.184", "35.217.15.68"]);
        let ips = voice_ips(
            &[
                "1.1.1.1".into(),
                "8.8.8.8".into(),
                "9.9.9.9".into(),
                "2.2.2.2".into(),
            ],
            Some("3.3.3.3:19341"),
        );
        assert_eq!(ips.len(), MAX_VOICE_IPS);
        assert_eq!(ips.last().map(String::as_str), Some("3.3.3.3"));
    }

    #[tokio::test]
    async fn exclude_mode_is_refused_before_touching_warp() {
        let current = warp::WarpSplitConfig {
            mode: "exclude".into(),
            hosts: Vec::new(),
            ips: Vec::new(),
        };
        let sync = sync(&["x.com".into()], &[], &[], &[], &current).await;
        assert!(sync.errors.iter().any(|e| e.contains("exclude")));
        assert!(sync.added_hosts.is_empty());
        assert!(sync.managed_hosts.is_empty());
    }

    /// Manual test against the installed WARP client. It pretends the mode is
    /// include, adds a unique throwaway host, then removes it through the real
    /// CLI. `#[ignore]` keeps CI from changing the developer's WARP config.
    #[tokio::test]
    #[ignore = "mutates the real WARP split list; run manually"]
    async fn live_add_and_remove_managed_host() {
        let current = warp::split_config().await.expect("WARP settings");
        let fake = warp::WarpSplitConfig {
            mode: "include".into(),
            hosts: current.hosts.clone(),
            ips: current.ips.clone(),
        };
        let host = format!("manka-warp-test-{}.example.com", std::process::id());
        let sync = sync(std::slice::from_ref(&host), &[], &[], &[], &fake).await;
        assert!(sync.errors.is_empty(), "{:?}", sync.errors);
        assert!(
            sync.managed_hosts.contains(&host),
            "{:?}",
            sync.managed_hosts
        );
        let removed = disable(&sync.managed_hosts, &sync.managed_ips).await;
        assert!(removed.errors.is_empty(), "{:?}", removed.errors);
        assert!(!removed.managed_hosts.contains(&host));
    }
}
