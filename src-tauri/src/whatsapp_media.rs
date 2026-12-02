//! Local PAC + CONNECT proxy for WhatsApp media CDN addresses that are
//! blackholed by IP.
//!
//! The provider null-routes `media-*.cdn.whatsapp.net` (for example
//! `31.13.72.52`) while another edge of the same CDN answers fine. DPI cannot
//! fix an IP blackhole, and security suites block hosts-file edits, so Manka
//! publishes a tiny PAC that sends only `*.cdn.whatsapp.net` through a local
//! CONNECT proxy. The proxy dials a reachable WhatsApp edge while keeping the
//! original SNI/Host, which the wildcard certificate accepts.

use std::net::{IpAddr, Ipv4Addr};
use std::sync::OnceLock;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use crate::state::CoreState;

const REG_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings";
const EDGE_HOST: &str = "mmx-ds.cdn.whatsapp.net";
const FALLBACK_EDGE: Ipv4Addr = Ipv4Addr::new(57, 144, 249, 32);

static PAC_URL: OnceLock<String> = OnceLock::new();

fn pac_body(port: u16) -> String {
    format!(
        "function FindProxyForURL(url, host) {{\n  if (host === \"cdn.whatsapp.net\" || dnsDomainIs(host, \".cdn.whatsapp.net\")) {{\n    return \"PROXY 127.0.0.1:{port}; DIRECT\";\n  }}\n  return \"DIRECT\";\n}}\n"
    )
}

fn read_autoconfig() -> String {
    let out = manka_core::util::hidden_command("reg")
        .args(["query", REG_KEY, "/v", "AutoConfigURL"])
        .output();
    let Ok(out) = out else { return String::new() };
    let text = String::from_utf8_lossy(&out.stdout);
    text.lines()
        .find(|l| l.contains("AutoConfigURL"))
        .and_then(|l| l.split("REG_SZ").nth(1))
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

fn write_autoconfig(url: &str) -> Result<(), String> {
    let out = manka_core::util::hidden_command("reg")
        .args([
            "add",
            REG_KEY,
            "/v",
            "AutoConfigURL",
            "/t",
            "REG_SZ",
            "/d",
            url,
            "/f",
        ])
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&out.stderr).trim().to_string())
    }
}

fn delete_autoconfig() {
    let _ = manka_core::util::hidden_command("reg")
        .args(["delete", REG_KEY, "/v", "AutoConfigURL", "/f"])
        .output();
}

async fn resolve_edge() -> Result<IpAddr, String> {
    let addrs = tokio::net::lookup_host((EDGE_HOST, 443))
        .await
        .map_err(|e| format!("{EDGE_HOST}: {e}"))?;
    Ok(addrs
        .filter_map(|a| match a.ip() {
            IpAddr::V4(v4) => Some(IpAddr::V4(v4)),
            IpAddr::V6(_) => None,
        })
        .next()
        .unwrap_or(IpAddr::V4(FALLBACK_EDGE)))
}

async fn serve(mut client: TcpStream, edge: IpAddr, pac: String) {
    let mut buf = [0u8; 2048];
    let Ok(n) = client.read(&mut buf).await else {
        return;
    };
    let head = String::from_utf8_lossy(&buf[..n]);
    if head.starts_with("GET /proxy.pac") {
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/x-ns-proxy-autoconfig\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            pac.len(),
            pac
        );
        let _ = client.write_all(response.as_bytes()).await;
        return;
    }
    if !head.starts_with("CONNECT ") {
        let _ = client
            .write_all(b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\n\r\n")
            .await;
        return;
    }
    let Ok(mut upstream) = TcpStream::connect((edge, 443)).await else {
        let _ = client
            .write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n")
            .await;
        return;
    };
    if client
        .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
        .await
        .is_err()
    {
        return;
    }
    let _ = tokio::io::copy_bidirectional(&mut client, &mut upstream).await;
}

/// Start the local PAC/proxy. Returns the bound port.
pub async fn start() -> Result<u16, String> {
    let existing = read_autoconfig();
    if !existing.is_empty() && !existing.starts_with("http://127.0.0.1:") {
        return Err(format!(
            "уже настроен другой PAC ({existing}); не перезаписываю"
        ));
    }
    let edge = resolve_edge().await?;
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .map_err(|e| format!("listen: {e}"))?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let url = format!("http://127.0.0.1:{port}/proxy.pac");
    write_autoconfig(&url)?;
    let _ = PAC_URL.set(url);
    let pac = pac_body(port);
    tokio::spawn(async move {
        loop {
            let Ok((client, _)) = listener.accept().await else {
                break;
            };
            let pac = pac.clone();
            tokio::spawn(async move { serve(client, edge, pac).await });
        }
    });
    Ok(port)
}

/// Remove our PAC on exit, but never touch a PAC that belongs to someone else.
pub fn stop(state: &CoreState) {
    let Some(url) = PAC_URL.get() else {
        return;
    };
    if read_autoconfig() == *url {
        delete_autoconfig();
        manka_core::util::append_log(
            &state.paths.logs().join("app.log"),
            "whatsapp media proxy stopped",
        );
    }
}
