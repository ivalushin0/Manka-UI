//! Cloudflare WARP control through the official `warp-cli.exe`.
//!
//! WARP is an external program with its own service and driver. Manka never
//! bundles it: this module only detects the installed client, reads its status
//! and sends connect/disconnect/mode commands. Every console call goes through
//! `hidden_tokio_command`, so no CMD window appears (AGENTS.md §6).

use serde::Serialize;

#[derive(Serialize, Clone, Debug, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../app/src/lib/generated/")]
pub struct WarpStatus {
    pub installed: bool,
    pub connected: bool,
    pub mode: String,
    pub proxy_port: Option<u16>,
    pub version: Option<String>,
    pub detail: Option<String>,
    /// `include` means only the listed hosts/IPs go through WARP. Manka cannot
    /// switch this through warp-cli; the user sets it once in the WARP app.
    pub split_mode: String,
    pub split_hosts: Vec<String>,
    pub split_ips: Vec<String>,
    /// Per-sync problems (a host was rejected by WARP, the daemon was down).
    pub split_errors: Vec<String>,
}

/// The split-tunnel configuration as read from `warp-cli --json settings`.
#[derive(Clone, Debug, Default)]
pub struct WarpSplitConfig {
    pub mode: String,
    pub hosts: Vec<String>,
    pub ips: Vec<String>,
}

fn cli() -> Option<std::path::PathBuf> {
    crate::detect::warp_cli()
}

async fn run(args: &[&str], timeout_sec: u64) -> Result<String, String> {
    let Some(exe) = cli() else {
        return Err("Cloudflare WARP не установлен".into());
    };
    let mut cmd = crate::util::hidden_tokio_command(&exe);
    cmd.args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    let output = tokio::time::timeout(std::time::Duration::from_secs(timeout_sec), cmd.output())
        .await
        .map_err(|_| format!("warp-cli {} не ответил вовремя", args.join(" ")))?
        .map_err(|e| format!("warp-cli: {e}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    if output.status.success() {
        return Ok(if stdout.is_empty() { stderr } else { stdout });
    }
    let detail = if stderr.is_empty() { stdout } else { stderr };
    Err(if detail.is_empty() {
        format!("warp-cli {} завершился с ошибкой", args.join(" "))
    } else {
        detail
    })
}

fn parse_json(text: &str) -> Option<serde_json::Value> {
    serde_json::from_str(text).ok()
}

/// `warp-cli --json settings` returns arrays of plain strings or objects with
/// a `value` field, depending on the client version. Normalise both.
fn parse_value_list(value: Option<&serde_json::Value>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let Some(items) = value.and_then(|v| v.as_array()) else {
        return out;
    };
    for item in items {
        let raw = item.as_str().map(str::to_string).or_else(|| {
            item.get("value")
                .and_then(|v| v.as_str())
                .map(str::to_string)
        });
        let Some(raw) = raw else { continue };
        let raw = raw.trim().trim_end_matches('.').to_ascii_lowercase();
        if !raw.is_empty() && !out.contains(&raw) {
            out.push(raw);
        }
    }
    out.sort();
    out
}

/// The split-tunnel lists currently configured in the WARP client.
pub async fn split_config() -> Result<WarpSplitConfig, String> {
    let text = run(&["--json", "settings"], 10).await?;
    let value = parse_json(&text).ok_or("warp-cli settings: ответ не JSON")?;
    let settings = value
        .get("settings")
        .ok_or("warp-cli settings: нет объекта settings")?;
    Ok(WarpSplitConfig {
        mode: settings
            .get("split_tunnel_mode")
            .and_then(|v| v.as_str())
            .unwrap_or("exclude")
            .to_ascii_lowercase(),
        hosts: parse_value_list(settings.get("split_tunnel_hosts")),
        ips: parse_value_list(settings.get("split_tunnel_ips")),
    })
}

/// A public DNS name accepted by `warp-cli tunnel host add`. Rejects spaces,
/// wildcards and raw IPs (those belong to the IP list) so the value cannot be
/// confused with another CLI argument.
pub fn valid_host(value: &str) -> bool {
    let host = value.trim().trim_end_matches('.');
    if host.is_empty() || host.len() > 253 || !host.contains('.') {
        return false;
    }
    if host.parse::<std::net::IpAddr>().is_ok() {
        return false;
    }
    host.split('.').all(|label| {
        !label.is_empty()
            && label.len() <= 63
            && label
                .chars()
                .next()
                .map(|c| c.is_ascii_alphanumeric())
                .unwrap_or(false)
            && label
                .chars()
                .last()
                .map(|c| c.is_ascii_alphanumeric())
                .unwrap_or(false)
            && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    })
}

pub fn valid_ip(value: &str) -> bool {
    value.trim().parse::<std::net::IpAddr>().is_ok()
}

pub fn normalize_host(value: &str) -> Result<String, String> {
    let host = value.trim().trim_end_matches('.').to_ascii_lowercase();
    if !valid_host(&host) {
        return Err(format!("Некорректный домен: {value}"));
    }
    Ok(host)
}

pub async fn tunnel_host_add(host: &str) -> Result<(), String> {
    let host = normalize_host(host)?;
    run(&["tunnel", "host", "add", &host], 20).await.map(|_| ())
}

pub async fn tunnel_host_remove(host: &str) -> Result<(), String> {
    let host = normalize_host(host)?;
    run(&["tunnel", "host", "remove", &host], 20)
        .await
        .map(|_| ())
}

pub async fn tunnel_ip_add(ip: &str) -> Result<(), String> {
    let ip = ip.trim();
    if !valid_ip(ip) {
        return Err(format!("Некорректный IP: {ip}"));
    }
    run(&["tunnel", "ip", "add", ip], 20).await.map(|_| ())
}

pub async fn tunnel_ip_remove(ip: &str) -> Result<(), String> {
    let ip = ip.trim();
    if !valid_ip(ip) {
        return Err(format!("Некорректный IP: {ip}"));
    }
    run(&["tunnel", "ip", "remove", ip], 20).await.map(|_| ())
}

pub async fn status() -> WarpStatus {
    let Some(_) = cli() else {
        return WarpStatus::default();
    };
    let mut out = WarpStatus {
        installed: true,
        mode: "warp".into(),
        ..Default::default()
    };

    match run(&["--version"], 8).await {
        Ok(text) => {
            out.version = text
                .lines()
                .next()
                .map(|line| line.trim().trim_start_matches("warp-cli ").to_string());
        }
        Err(e) => out.detail = Some(e),
    }

    match run(&["--json", "status"], 8).await {
        Ok(text) => {
            if let Some(value) = parse_json(&text) {
                let status = value
                    .get("status")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Unknown");
                out.connected = status.eq_ignore_ascii_case("connected");
                if !out.connected && !status.eq_ignore_ascii_case("disconnected") {
                    out.detail = Some(status.to_string());
                }
            }
        }
        Err(e) => out.detail = Some(e),
    }

    if let Ok(text) = run(&["--json", "settings"], 8).await {
        if let Some(settings) = parse_json(&text).and_then(|v| v.get("settings").cloned()) {
            if let Some(mode) = settings.get("operation_mode").and_then(|v| v.as_str()) {
                out.mode = mode.to_string();
            }
            out.split_mode = settings
                .get("split_tunnel_mode")
                .and_then(|v| v.as_str())
                .unwrap_or("exclude")
                .to_ascii_lowercase();
            out.split_hosts = parse_value_list(settings.get("split_tunnel_hosts"));
            out.split_ips = parse_value_list(settings.get("split_tunnel_ips"));
            out.proxy_port = settings
                .get("proxy_port")
                .and_then(|v| v.as_u64())
                .and_then(|port| u16::try_from(port).ok())
                .filter(|port| *port > 0);
        }
    }
    out
}

async fn connected_now() -> bool {
    run(&["--json", "status"], 8)
        .await
        .ok()
        .and_then(|text| parse_json(&text))
        .and_then(|value| {
            value
                .get("status")
                .and_then(|v| v.as_str())
                .map(|status| status.eq_ignore_ascii_case("connected"))
        })
        .unwrap_or(false)
}

/// `warp-cli connect` returns before the tunnel is fully up. Poll so the UI
/// does not show "disconnected" immediately after a successful click.
async fn wait_for(connected: bool, attempts: u32) -> WarpStatus {
    for _ in 0..attempts {
        if connected_now().await == connected {
            break;
        }
        tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    }
    status().await
}

pub async fn connect() -> Result<WarpStatus, String> {
    run(&["connect"], 75).await?;
    let state = wait_for(true, 20).await;
    if state.connected {
        return Ok(state);
    }
    // While the client is stuck in "Connecting" it can already take over DNS,
    // which leaves the user without internet. Roll it back instead of waiting
    // forever. The provider may blackhole Cloudflare WARP endpoints entirely.
    let _ = run(&["disconnect"], 20).await;
    Err(format!(
        "WARP не подключился за 20 секунд ({}). Провайдер может блокировать Cloudflare WARP.",
        state.detail.as_deref().unwrap_or("нет ответа")
    ))
}

pub async fn disconnect() -> Result<WarpStatus, String> {
    run(&["disconnect"], 30).await?;
    Ok(wait_for(false, 10).await)
}

pub async fn set_mode(mode: &str) -> Result<WarpStatus, String> {
    // Only modes documented by the installed CLI. Unknown values are rejected
    // in the backend, not passed through as arbitrary arguments.
    const ALLOWED: &[&str] = &[
        "warp",
        "doh",
        "dot",
        "warp+doh",
        "warp+dot",
        "proxy",
        "tunnel_only",
    ];
    if !ALLOWED.contains(&mode) {
        return Err(format!("Неизвестный режим WARP: {mode}"));
    }
    run(&["mode", mode], 30).await?;
    Ok(status().await)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_unknown_modes() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let err = rt.block_on(set_mode("rm -rf")).unwrap_err();
        assert!(err.contains("Неизвестный режим"));
    }

    #[test]
    fn parses_split_lists_from_both_client_formats() {
        let value = serde_json::json!({
            "settings": {
                "split_tunnel_mode": "include",
                "split_tunnel_hosts": [
                    "Example.COM.",
                    {"value": "x.com", "description": "CLI include"},
                    {"value": "x.com"}
                ],
                "split_tunnel_ips": ["1.1.1.1", {"value": "8.8.8.8"}]
            }
        });
        let settings = value.get("settings").unwrap();
        assert_eq!(
            parse_value_list(settings.get("split_tunnel_hosts")),
            vec!["example.com".to_string(), "x.com".to_string()]
        );
        assert_eq!(
            parse_value_list(settings.get("split_tunnel_ips")),
            vec!["1.1.1.1".to_string(), "8.8.8.8".to_string()]
        );
    }

    #[test]
    fn validates_split_entries_before_passing_them_to_the_cli() {
        assert!(valid_host("discord.media"));
        assert!(valid_host("c-arn09-1c619aff.discord.media"));
        assert!(!valid_host("1.1.1.1"));
        assert!(!valid_host("-bad.example"));
        assert!(!valid_host("bad..example"));
        assert!(!valid_host("*.example.com"));
        assert!(!valid_host("host name.example"));
        assert_eq!(normalize_host("Example.COM.").unwrap(), "example.com");
        assert!(valid_ip("104.29.136.184"));
        assert!(valid_ip("2606:4700:110::1"));
        assert!(!valid_ip("104.29.136.184:19341"));
        assert!(!valid_ip("not-an-ip"));
    }
}
