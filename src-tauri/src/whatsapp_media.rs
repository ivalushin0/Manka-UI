//! Local PAC + CONNECT proxy for Meta endpoints that are blackholed by IP.
//!
//! Some providers answer DNS for `web.whatsapp.com`, `*.whatsapp.net` and
//! `www.instagram.com` with a null-routed address: TCP connects, but the TLS
//! handshake never completes. Other Meta edges answer normally, so DPI cannot
//! fix this — it is an IP block, not a protocol block. Security suites also
//! block hosts-file edits, so Manka publishes a tiny PAC that sends
//! WhatsApp/Instagram traffic through a local CONNECT proxy. The proxy dials a
//! **verified reachable** Meta edge while keeping the original SNI/Host, which
//! the wildcard certificate accepts.
//!
//! The edge is chosen by a real TLS handshake, not by the first DNS answer:
//! on affected networks the first answer is exactly the blackholed address.

use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::OnceLock;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use crate::state::CoreState;

const REG_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings";

/// Hosts whose DNS answers are used as edge candidates. Their addresses are
/// normal Meta frontends; at least one is reachable on most networks and is
/// verified with a real TLS handshake before use.
const EDGE_HOSTS: &[&str] = &[
    "www.facebook.com",
    "graph.whatsapp.net",
    "www.instagram.com",
    "web.whatsapp.com",
    "mmx-ds.cdn.whatsapp.net",
    "static.whatsapp.net",
];

/// Static fallbacks in case DNS itself is broken or filtered. The WhatsApp
/// graph edge is first: a Facebook frontend serves WhatsApp HTML but breaks
/// its static CDN and WebSocket (see `probe_whatsapp`).
const STATIC_EDGES: &[Ipv4Addr] = &[
    Ipv4Addr::new(57, 144, 245, 32),
    Ipv4Addr::new(31, 13, 72, 36),
];

static PAC_URL: OnceLock<String> = OnceLock::new();

/// Chrome caches the PAC URL aggressively. An ephemeral port changed on every
/// app start, so after a restart Chrome kept asking the old, dead port and
/// silently fell back to DIRECT — the page loaded, feed images did not.
/// Reusing a small set of stable local ports keeps the cached PAC valid.
const PAC_PORTS: &[u16] = &[51013, 51014, 51015];

#[cfg(windows)]
fn notify_proxy_change() {
    use windows_sys::Win32::Networking::WinInet::{
        InternetSetOptionW, INTERNET_OPTION_REFRESH, INTERNET_OPTION_SETTINGS_CHANGED,
    };
    unsafe {
        let _ = InternetSetOptionW(
            std::ptr::null_mut(),
            INTERNET_OPTION_SETTINGS_CHANGED,
            std::ptr::null_mut(),
            0,
        );
        let _ = InternetSetOptionW(
            std::ptr::null_mut(),
            INTERNET_OPTION_REFRESH,
            std::ptr::null_mut(),
            0,
        );
    }
}

#[cfg(not(windows))]
fn notify_proxy_change() {}

fn pac_body(port: u16) -> String {
    format!(
        r#"function FindProxyForURL(url, host) {{
  host = host.toLowerCase();
  // Media hosts on this subdomain use their own certificate and are reachable
  // directly; routing them through a shared edge breaks TLS verification.
  if (dnsDomainIs(host, ".fna.whatsapp.net")) {{ return "DIRECT"; }}
  if (host === "whatsapp.com" || dnsDomainIs(host, ".whatsapp.com") ||
      host === "whatsapp.net" || dnsDomainIs(host, ".whatsapp.net") ||
      host === "instagram.com" || dnsDomainIs(host, ".instagram.com")) {{
    return "PROXY 127.0.0.1:{port}; DIRECT";
  }}
  // Instagram photo/video CDNs are reachable directly with the DPI bypass.
  // Proxying a signed `scontent*.cdninstagram.com` URL through a shared Meta
  // edge returned 404/ERR_FAILED: the signature belongs to a concrete CDN
  // node, not to the frontend that serves instagram.com. Leave media DIRECT.
  if (host === "cdninstagram.com" || dnsDomainIs(host, ".cdninstagram.com") ||
      host === "fbcdn.net" || dnsDomainIs(host, ".fbcdn.net")) {{
    return "DIRECT";
  }}
  return "DIRECT";
}}
"#
    )
}

const PAC_VALUE: &str = "AutoConfigURL";

fn read_autoconfig() -> String {
    // REG_KEY without the HKCU prefix: the native helper is rooted at HKCU
    let subkey = REG_KEY.trim_start_matches(r"HKCU\");
    manka_core::util::reg_get_hkcu(subkey, PAC_VALUE).unwrap_or_default()
}

fn write_autoconfig(url: &str) -> Result<(), String> {
    let subkey = REG_KEY.trim_start_matches(r"HKCU\");
    manka_core::util::reg_set_hkcu_sz(subkey, PAC_VALUE, url)
}

fn delete_autoconfig() {
    let subkey = REG_KEY.trim_start_matches(r"HKCU\");
    manka_core::util::reg_delete_hkcu(subkey, PAC_VALUE);
}

async fn edge_candidates() -> Vec<IpAddr> {
    let mut out: Vec<IpAddr> = Vec::new();
    // Verified static edges first: the DNS answer on an affected network is
    // often exactly the blackholed address, so it must not win by order.
    for v4 in STATIC_EDGES {
        let ip = IpAddr::V4(*v4);
        if !out.contains(&ip) {
            out.push(ip);
        }
    }
    for host in EDGE_HOSTS {
        if let Ok(addrs) = tokio::net::lookup_host((*host, 443)).await {
            for addr in addrs {
                if let IpAddr::V4(v4) = addr.ip() {
                    let ip = IpAddr::V4(v4);
                    if !out.contains(&ip) {
                        out.push(ip);
                    }
                }
            }
        }
    }
    out
}

fn tls_connect(
    ip: IpAddr,
    sni: &'static str,
) -> Option<native_tls::TlsStream<std::net::TcpStream>> {
    let addr = SocketAddr::new(ip, 443);
    let stream = std::net::TcpStream::connect_timeout(&addr, Duration::from_secs(3)).ok()?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(4)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(4)));
    let connector = native_tls::TlsConnector::new().ok()?;
    connector.connect(sni, stream).ok()
}

fn read_status(tls: &mut native_tls::TlsStream<std::net::TcpStream>) -> Option<u16> {
    let mut buf = [0u8; 64];
    let n = tls.read(&mut buf).ok()?;
    let head = String::from_utf8_lossy(&buf[..n]);
    head.split_whitespace()
        .nth(1)
        .and_then(|value| value.parse::<u16>().ok())
}

fn probe_http(ip: IpAddr, sni: &'static str, path: &str) -> Option<u16> {
    let mut tls = tls_connect(ip, sni)?;
    let request = format!(
        "HEAD {path} HTTP/1.1\r\nHost: {sni}\r\nUser-Agent: Manka-probe\r\nConnection: close\r\n\r\n"
    );
    tls.write_all(request.as_bytes()).ok()?;
    read_status(&mut tls)
}

/// WhatsApp Web needs three things from the same edge: the HTML vhost, the
/// static CDN vhost (wrong frontends answer 400 and break scripts with CORS),
/// and a real WebSocket upgrade to `/ws/chat`. A plain HTTP 200 is not enough:
/// the Facebook frontend serves the page but redirects the socket to `/#`.
fn probe_whatsapp(ip: IpAddr) -> bool {
    if !matches!(probe_http(ip, "web.whatsapp.com", "/"), Some(200..=399)) {
        return false;
    }
    let Some(mut tls) = tls_connect(ip, "web.whatsapp.com") else {
        return false;
    };
    let request = "GET /ws/chat HTTP/1.1\r\nHost: web.whatsapp.com\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: SGVsbG9Xb3JsZDEyMzQ1Ng==\r\n\r\n";
    if tls.write_all(request.as_bytes()).is_err() || read_status(&mut tls) != Some(101) {
        return false;
    }
    matches!(
        probe_http(ip, "static.whatsapp.net", "/"),
        Some(200) | Some(404)
    )
}

fn probe_instagram(ip: IpAddr) -> bool {
    // Only the HTML/API vhost is proxied; media CDNs stay DIRECT because
    // signed scontent URLs belong to a concrete CDN node (see pac_body).
    matches!(probe_http(ip, "www.instagram.com", "/"), Some(200..=399))
}

fn probe_edge(ip: IpAddr) -> (IpAddr, bool, bool) {
    (ip, probe_whatsapp(ip), probe_instagram(ip))
}

#[derive(Clone, Copy)]
struct Edges {
    whatsapp: IpAddr,
    instagram: IpAddr,
}

async fn all_ips(host: &'static str) -> Vec<IpAddr> {
    let mut out = Vec::new();
    if let Ok(addrs) = tokio::net::lookup_host((host, 443)).await {
        for addr in addrs {
            if let IpAddr::V4(v4) = addr.ip() {
                let ip = IpAddr::V4(v4);
                if !out.contains(&ip) {
                    out.push(ip);
                }
            }
        }
    }
    out
}

async fn preferred_edge(host: &'static str, probe: fn(IpAddr) -> bool) -> Option<IpAddr> {
    // A blocked network may answer with a different A record on every lookup
    // (for example `graph.whatsapp.net` alternates between a healthy edge and
    // the blackholed one). Probe all answers and use the first working one.
    let ips = all_ips(host).await;
    if ips.is_empty() {
        return None;
    }
    let mut set = tokio::task::JoinSet::new();
    for ip in &ips {
        let ip = *ip;
        set.spawn_blocking(move || (ip, probe(ip)));
    }
    let mut results: std::collections::HashMap<IpAddr, bool> = std::collections::HashMap::new();
    while let Some(joined) = set.join_next().await {
        if let Ok((ip, ok)) = joined {
            results.insert(ip, ok);
        }
    }
    ips.into_iter()
        .find(|ip| results.get(ip).copied().unwrap_or(false))
}

async fn resolve_edges(candidates: &[IpAddr]) -> Edges {
    // Role-based edges first. `graph.whatsapp.net` is the WhatsApp graph /
    // static CDN edge and also completes the `/ws/chat` upgrade; the
    // `www.facebook.com` edge serves Instagram but answers 400 for WhatsApp's
    // static CDN (scripts then fail with CORS). They are not interchangeable.
    let whatsapp = preferred_edge("graph.whatsapp.net", probe_whatsapp).await;
    let instagram = preferred_edge("www.facebook.com", probe_instagram).await;
    if let (Some(whatsapp), Some(instagram)) = (whatsapp, instagram) {
        return Edges {
            whatsapp,
            instagram,
        };
    }

    let fallback = candidates
        .first()
        .copied()
        .unwrap_or(IpAddr::V4(STATIC_EDGES[0]));
    if candidates.is_empty() {
        return Edges {
            whatsapp: fallback,
            instagram: fallback,
        };
    }
    let mut set = tokio::task::JoinSet::new();
    for ip in candidates {
        let ip = *ip;
        set.spawn_blocking(move || probe_edge(ip));
    }
    let mut results: std::collections::HashMap<IpAddr, (bool, bool)> =
        std::collections::HashMap::new();
    while let Some(joined) = set.join_next().await {
        if let Ok((ip, wa, ig)) = joined {
            results.insert(ip, (wa, ig));
        }
    }
    // Preserve candidate order instead of completion order: the first static
    // edge is normally reachable on every network, while a DNS answer can be
    // the blackholed address that only intermittently answers a probe.
    let whatsapp = candidates
        .iter()
        .find(|ip| results.get(ip).map(|(wa, _)| *wa).unwrap_or(false))
        .copied();
    let instagram = candidates
        .iter()
        .find(|ip| results.get(ip).map(|(_, ig)| *ig).unwrap_or(false))
        .copied();
    let whatsapp = whatsapp.unwrap_or(fallback);
    Edges {
        whatsapp,
        instagram: instagram.unwrap_or(whatsapp),
    }
}

async fn serve(
    mut client: TcpStream,
    edges: std::sync::Arc<tokio::sync::RwLock<Edges>>,
    pac: String,
) {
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
    let host = head
        .split_whitespace()
        .nth(1)
        .unwrap_or_default()
        .split(':')
        .next()
        .unwrap_or_default()
        .to_lowercase();
    let edge = {
        let current = edges.read().await;
        if host.contains("instagram") || host.contains("fbcdn") {
            current.instagram
        } else {
            current.whatsapp
        }
    };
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

/// Start the local PAC/proxy. Returns the bound port and the chosen edges.
pub async fn start() -> Result<(u16, IpAddr, IpAddr), String> {
    let existing = read_autoconfig();
    if !existing.is_empty() && !existing.starts_with("http://127.0.0.1:") {
        return Err(format!(
            "уже настроен другой PAC ({existing}); не перезаписываю"
        ));
    }
    let candidates = edge_candidates().await;
    let initial = resolve_edges(&candidates).await;
    let mut listener = None;
    for port in PAC_PORTS {
        if let Ok(bound) = TcpListener::bind(("127.0.0.1", *port)).await {
            listener = Some(bound);
            break;
        }
    }
    let listener = match listener {
        Some(listener) => listener,
        None => TcpListener::bind(("127.0.0.1", 0))
            .await
            .map_err(|e| format!("listen: {e}"))?,
    };
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let url = format!("http://127.0.0.1:{port}/proxy.pac");
    write_autoconfig(&url)?;
    notify_proxy_change();
    let _ = PAC_URL.set(url);
    let pac = pac_body(port);
    let edges = std::sync::Arc::new(tokio::sync::RwLock::new(initial));
    let shared = edges.clone();
    tokio::spawn(async move {
        loop {
            let Ok((client, _)) = listener.accept().await else {
                break;
            };
            let pac = pac.clone();
            let edges = shared.clone();
            tokio::spawn(async move { serve(client, edges, pac).await });
        }
    });
    // Meta blocks individual IPs dynamically. Re-probe in the background and
    // switch edges without restarting the app or changing the PAC address.
    let maintenance = edges.clone();
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_secs(120)).await;
            let candidates = edge_candidates().await;
            let next = resolve_edges(&candidates).await;
            *maintenance.write().await = next;
        }
    });
    Ok((port, initial.whatsapp, initial.instagram))
}

/// Remove our PAC on exit, but never touch a PAC that belongs to someone else.
pub fn stop(state: &CoreState) {
    let Some(url) = PAC_URL.get() else {
        return;
    };
    if read_autoconfig() == *url {
        delete_autoconfig();
        notify_proxy_change();
        manka_core::util::append_log(
            &state.paths.logs().join("app.log"),
            "whatsapp/instagram proxy stopped",
        );
    }
}

/// Full-uninstall counterpart of [`stop`]: the OnceLock is empty after a
/// restart, so compare against the shape of our URL instead of the stored one.
/// A foreign PAC (corporate proxy, another tool) is never touched.
pub fn revert_system_pac(state: &CoreState) {
    let current = read_autoconfig();
    if current.starts_with("http://127.0.0.1:") && current.ends_with("/proxy.pac") {
        delete_autoconfig();
        notify_proxy_change();
        manka_core::util::append_log(
            &state.paths.logs().join("app.log"),
            "system PAC reverted (uninstall)",
        );
    }
}
