//! Cloudflare WARP control through the official `warp-cli.exe`.
//!
//! WARP is an external program with its own service and driver. Manka never
//! bundles it: this module only detects the installed client, reads its status
//! and sends connect/disconnect/mode commands. Every console call goes through
//! `hidden_tokio_command`, so no CMD window appears (AGENTS.md §6).

use serde::Serialize;

#[derive(Serialize, Clone, Debug, Default)]
pub struct WarpStatus {
    pub installed: bool,
    pub connected: bool,
    pub mode: String,
    pub proxy_port: Option<u16>,
    pub version: Option<String>,
    pub detail: Option<String>,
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
}
