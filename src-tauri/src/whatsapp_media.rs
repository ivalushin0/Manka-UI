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
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::OnceLock;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

use crate::state::CoreState;

const REG_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Internet Settings";

/// WinINET switch that actually turns proxy configuration on. Writing only
/// `AutoConfigURL` left the PAC inert: with `ProxyEnable=0` Chrome and every
/// WinINET app go DIRECT, which is exactly how "Instagram loads nothing at
/// work" happened even though the local proxy was running.
const PROXY_ENABLE: &str = "ProxyEnable";
const PROXY_SERVER: &str = "ProxyServer";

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

/// Static fallbacks aligned with Android's `net/manka-net.json` Meta edge pool
/// in case DNS itself is filtered. Healthy `57.144.*` edges come first because
/// `57.144.245.32` can return 404 for Instagram on some ISPs.
const STATIC_EDGES: &[Ipv4Addr] = &[
    Ipv4Addr::new(57, 144, 248, 34),
    Ipv4Addr::new(57, 144, 244, 34),
    Ipv4Addr::new(57, 144, 172, 34),
    Ipv4Addr::new(57, 144, 249, 32),
    Ipv4Addr::new(57, 144, 249, 33),
    Ipv4Addr::new(57, 144, 173, 32),
    Ipv4Addr::new(57, 144, 245, 33),
    Ipv4Addr::new(57, 144, 245, 32),
    Ipv4Addr::new(31, 13, 72, 36),
];

static PAC_URL: OnceLock<String> = OnceLock::new();
/// User setting: may Manka publish its PAC into Windows? The local proxy is
/// allowed to stay alive in standby; only the system proxy switch is gated.
static PAC_ENABLED: AtomicBool = AtomicBool::new(true);
static WHATSAPP_ENABLED: AtomicBool = AtomicBool::new(true);
static INSTAGRAM_ENABLED: AtomicBool = AtomicBool::new(true);
/// Wakes the maintenance loop when the user toggles PAC or a network change
/// makes the current edge stale.
static REPROBE: OnceLock<std::sync::Arc<tokio::sync::Notify>> = OnceLock::new();

pub fn enabled() -> bool {
    PAC_ENABLED.load(Ordering::Relaxed)
}

/// Apply the UI toggle. Called before the first `start` and from save_settings.
pub fn set_enabled(enabled: bool) {
    PAC_ENABLED.store(enabled, Ordering::Relaxed);
    if !enabled {
        // Only remove our exact PAC. Before `start` there is no PAC_URL and
        // there is nothing Manka can safely clean up.
        if let Some(url) = PAC_URL.get() {
            if read_autoconfig() == *url {
                clear_own_pac();
            }
        }
    } else if let Some(reprobe) = REPROBE.get() {
        reprobe.notify_one();
    }
}

/// Select which Meta services the PAC sends through the local proxy. The
/// master `set_enabled` still decides whether the PAC is published at all.
pub fn set_services(whatsapp: bool, instagram: bool) {
    WHATSAPP_ENABLED.store(whatsapp, Ordering::Relaxed);
    INSTAGRAM_ENABLED.store(instagram, Ordering::Relaxed);
    if enabled() {
        // The PAC body is built per request, so only the browser cache needs
        // a nudge. Re-publishing the same URL also refreshes WinINET.
        if let Some(url) = PAC_URL.get() {
            let _ = write_autoconfig(url);
            notify_proxy_change();
        }
    }
}

/// Ask the maintenance loop to re-check Meta edges immediately (network change,
/// resume from sleep, or a PAC toggle).
pub fn request_reprobe() {
    if let Some(reprobe) = REPROBE.get() {
        reprobe.notify_one();
    }
}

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

fn pac_body(port: u16, whatsapp: bool, instagram: bool) -> String {
    let whatsapp_rules = if whatsapp {
        r#"  // Media hosts on this subdomain use their own certificate and are reachable
  // directly; routing them through a shared edge breaks TLS verification.
  if (dnsDomainIs(host, ".fna.whatsapp.net")) { return "DIRECT"; }
  if (host === "whatsapp.com" || dnsDomainIs(host, ".whatsapp.com") ||
      host === "whatsapp.net" || dnsDomainIs(host, ".whatsapp.net")) {
    return "PROXY 127.0.0.1:PORT; DIRECT";
  }
"#
        .replace("PORT", &port.to_string())
    } else {
        String::new()
    };
    let instagram_rules = if instagram {
        r#"  if (host === "instagram.com" || dnsDomainIs(host, ".instagram.com")) {
    return "PROXY 127.0.0.1:PORT; DIRECT";
  }
  // Instagram photo/video CDNs are reachable directly with the DPI bypass.
  // Proxying a signed `scontent*.cdninstagram.com` URL through a shared Meta
  // edge returned 404/ERR_FAILED: the signature belongs to a concrete CDN
  // node, not to the frontend that serves instagram.com. Leave media DIRECT.
  if (host === "cdninstagram.com" || dnsDomainIs(host, ".cdninstagram.com") ||
      host === "fbcdn.net" || dnsDomainIs(host, ".fbcdn.net")) {
    return "DIRECT";
  }
"#
        .replace("PORT", &port.to_string())
    } else {
        String::new()
    };
    format!(
        r#"function FindProxyForURL(url, host) {{
  host = host.toLowerCase();
{whatsapp_rules}{instagram_rules}  return "DIRECT";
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

#[derive(Clone, Copy, Default)]
struct Edges {
    whatsapp: Option<IpAddr>,
    instagram: Option<IpAddr>,
}

impl Edges {
    fn any(&self) -> bool {
        self.whatsapp.is_some() || self.instagram.is_some()
    }

    /// Where a CONNECT for this host should be dialled. Roles prefer their own
    /// edge; the other verified role is a fallback, an unverified IP never is:
    /// on blocked networks every Meta answer looks "open" for a moment, and a
    /// dead fallback silently blackholes the browser instead of letting it go
    /// DIRECT.
    fn route(&self, host: &str) -> Option<IpAddr> {
        if host.contains("instagram") || host.contains("fbcdn") {
            self.instagram.or(self.whatsapp)
        } else {
            self.whatsapp.or(self.instagram)
        }
    }

    fn alternate(&self, host: &str, primary: IpAddr) -> Option<IpAddr> {
        let other = if host.contains("instagram") || host.contains("fbcdn") {
            self.whatsapp
        } else {
            self.instagram
        };
        other.filter(|ip| *ip != primary)
    }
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
    if whatsapp.is_some() || instagram.is_some() {
        return Edges {
            whatsapp,
            instagram,
        };
    }
    if candidates.is_empty() {
        return Edges::default();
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
    // Preserve candidate order instead of completion order: a DNS answer can be
    // the blackholed address that only intermittently answers a probe. No
    // fallback to an unverified IP: a dead edge behind an enabled PAC is worse
    // than no PAC at all, because the browser then waits for the proxy first.
    let whatsapp = candidates
        .iter()
        .find(|ip| results.get(ip).map(|(wa, _)| *wa).unwrap_or(false))
        .copied();
    let instagram = candidates
        .iter()
        .find(|ip| results.get(ip).map(|(_, ig)| *ig).unwrap_or(false))
        .copied();
    Edges {
        whatsapp,
        instagram,
    }
}

/// Read HTTP request headers up to `\r\n\r\n` with a short timeout so
/// fragmented headers never spill into the upstream TLS stream.
async fn read_http_head(client: &mut TcpStream) -> Option<(String, Vec<u8>)> {
    let mut buf = Vec::with_capacity(1024);
    let mut tmp = [0u8; 1024];
    let deadline = Duration::from_secs(5);
    loop {
        let n = tokio::time::timeout(deadline, client.read(&mut tmp))
            .await
            .ok()?
            .ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&tmp[..n]);
        if let Some((head, rest)) = take_http_head(&buf) {
            return Some((head, rest));
        }
        if buf.len() >= 8192 {
            return None;
        }
    }
}

async fn connect_edge_fast(edge: IpAddr) -> Option<TcpStream> {
    tokio::time::timeout(Duration::from_secs(3), TcpStream::connect((edge, 443)))
        .await
        .ok()?
        .ok()
}

async fn serve(
    mut client: TcpStream,
    edges: std::sync::Arc<tokio::sync::RwLock<Edges>>,
    pac_port: u16,
    reprobe: std::sync::Arc<tokio::sync::Notify>,
) {
    let Some((head, rest)) = read_http_head(&mut client).await else {
        return;
    };
    if head.starts_with("GET /proxy.pac") {
        let pac = pac_body(
            pac_port,
            WHATSAPP_ENABLED.load(Ordering::Relaxed),
            INSTAGRAM_ENABLED.load(Ordering::Relaxed),
        );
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
    let (primary, alt) = {
        let current = edges.read().await;
        let Some(p) = current.route(&host) else {
            // Standby: no verified edge for this role. Fail fast so the browser
            // falls back to DIRECT (PAC lists `; DIRECT`) instead of hanging.
            drop(current);
            let _ = client
                .write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n")
                .await;
            return;
        };
        (p, current.alternate(&host, p))
    };
    let mut upstream = match connect_edge_fast(primary).await {
        Some(s) => s,
        None => {
            // Primary edge stalled/blocked: trigger background re-probe and try
            // the alternate role edge right away instead of hanging 21s.
            reprobe.notify_one();
            match alt {
                Some(alt_ip) => match connect_edge_fast(alt_ip).await {
                    Some(s) => s,
                    None => {
                        let _ = client
                            .write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n")
                            .await;
                        return;
                    }
                },
                None => {
                    let _ = client
                        .write_all(b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n")
                        .await;
                    return;
                }
            }
        }
    };
    if client
        .write_all(b"HTTP/1.1 200 Connection Established\r\n\r\n")
        .await
        .is_err()
    {
        return;
    }
    if !rest.is_empty() && upstream.write_all(&rest).await.is_err() {
        return;
    }
    let _ = tokio::io::copy_bidirectional(&mut client, &mut upstream).await;
}

/// Write the PAC + `ProxyEnable` so the browser actually uses the proxy, and
/// point strategy probes at it. Refuses to clobber a foreign PAC or a system
/// static proxy.
fn activate(port: u16) -> Result<(), String> {
    if !enabled() {
        return Err("Meta PAC disabled by setting".into());
    }
    let subkey = REG_KEY.trim_start_matches(r"HKCU\");
    let existing = read_autoconfig();
    if !existing.is_empty() && !existing.starts_with("http://127.0.0.1:") {
        return Err(format!(
            "уже настроен другой PAC ({existing}); не перезаписываю"
        ));
    }
    // Never turn on ProxyEnable while a static ProxyServer is present in the
    // registry (even if currently disabled): enabling ProxyEnable=1 would
    // activate that stale manual proxy for all Windows traffic.
    let enable = manka_core::util::reg_get_dword_hkcu(subkey, PROXY_ENABLE).unwrap_or(0);
    let server = manka_core::util::reg_get_hkcu(subkey, PROXY_SERVER).unwrap_or_default();
    if !server.trim().is_empty() {
        return Err(format!(
            "в системе уже задан прокси ({server}); не перезаписываю настройки браузера"
        ));
    }
    let url = format!("http://127.0.0.1:{port}/proxy.pac");
    write_autoconfig(&url)?;
    // AutoConfigURL is only consulted while ProxyEnable=1 — without this the
    // PAC existed but every browser still went DIRECT.
    if enable != 1 {
        manka_core::util::reg_set_dword_hkcu(subkey, PROXY_ENABLE, 1)?;
    }
    notify_proxy_change();
    // Strategy probes must measure what the browser experiences: Instagram and
    // WhatsApp hosts go through this same edge in autoselect/watchdog too.
    manka_core::probe::set_meta_proxy(Some(url));
    Ok(())
}

/// Start the local PAC/proxy. Returns the bound port and the chosen edges.
/// With no verified edge the proxy stays in standby: it serves `/proxy.pac`
/// but does not touch the system proxy settings; a background re-probe flips
/// it on as soon as an edge appears (and off when all edges disappear), so a
/// dynamically blocked network recovers without restarting Manka.
pub async fn start(
    log: std::path::PathBuf,
) -> Result<(u16, Option<IpAddr>, Option<IpAddr>), String> {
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
    let _ = PAC_URL.set(format!("http://127.0.0.1:{port}/proxy.pac"));
    let allowed = enabled();
    let mut active = match (allowed, initial.any()) {
        (true, true) => activate(port).is_ok(),
        _ => {
            // Disabled by the user, or no verified edge. Clean only our own
            // PAC left by an earlier crash; never touch a foreign local PAC.
            let current_pac = read_autoconfig();
            let ours = PAC_URL
                .get()
                .map(|url| current_pac == *url)
                .unwrap_or(false);
            if ours {
                clear_own_pac();
            }
            false
        }
    };
    if !active {
        manka_core::util::append_log(
            &log,
            if !allowed {
                "whatsapp/instagram proxy disabled by setting; system proxy untouched"
            } else if initial.any() {
                "whatsapp/instagram proxy: edge found but system proxy settings are owned by another tool"
            } else {
                "whatsapp/instagram proxy standby: no verified Meta edge on this network; system proxy untouched"
            },
        );
    }
    let edges = std::sync::Arc::new(tokio::sync::RwLock::new(initial));
    let reprobe = std::sync::Arc::new(tokio::sync::Notify::new());
    let _ = REPROBE.set(reprobe.clone());
    let shared = edges.clone();
    let shared_reprobe = reprobe.clone();
    tokio::spawn(async move {
        loop {
            let Ok((client, _)) = listener.accept().await else {
                break;
            };
            let pac_port = port;
            let edges = shared.clone();
            let reprobe = shared_reprobe.clone();
            tokio::spawn(async move { serve(client, edges, pac_port, reprobe).await });
        }
    });
    // Meta blocks individual IPs dynamically. Re-probe in the background (or
    // immediately when a CONNECT fails), switch edges and (de)activate the
    // system proxy without a restart.
    let maintenance = edges.clone();
    let maintenance_log = log.clone();
    tokio::spawn(async move {
        let mut last_probe = tokio::time::Instant::now();
        let mut empty_streak = 0u32;
        let mut last_allowed = enabled();
        loop {
            tokio::select! {
                _ = tokio::time::sleep(Duration::from_secs(120)) => {}
                _ = reprobe.notified() => {
                    // Debounce bursts of concurrent CONNECT failures.
                    if last_probe.elapsed() < Duration::from_secs(10) {
                        continue;
                    }
                }
            }
            if !enabled() {
                if active {
                    clear_own_pac();
                    active = false;
                    manka_core::util::append_log(
                        &maintenance_log,
                        "whatsapp/instagram proxy disabled by setting",
                    );
                }
                last_allowed = false;
                continue;
            }
            if !last_allowed {
                last_allowed = true;
                empty_streak = 0;
                manka_core::util::append_log(
                    &maintenance_log,
                    "whatsapp/instagram proxy enabled by setting",
                );
            }
            last_probe = tokio::time::Instant::now();
            let candidates = edge_candidates().await;
            let next = resolve_edges(&candidates).await;
            let any = next.any();
            *maintenance.write().await = next;
            if any {
                empty_streak = 0;
                if !active {
                    match activate(port) {
                        Ok(()) => {
                            active = true;
                            manka_core::util::append_log(
                                &maintenance_log,
                                "whatsapp/instagram proxy enabled: Meta edge became reachable",
                            );
                        }
                        Err(e) => manka_core::util::append_log(
                            &maintenance_log,
                            &format!("whatsapp/instagram proxy could not enable: {e}"),
                        ),
                    }
                }
            } else if active {
                // Require two consecutive misses before tearing down the PAC
                // so a brief Wi-Fi reconnect after sleep does not drop Chrome
                // into cached DIRECT mode.
                empty_streak += 1;
                if empty_streak >= 2 {
                    clear_own_pac();
                    active = false;
                    manka_core::util::append_log(
                        &maintenance_log,
                        "whatsapp/instagram proxy disabled: every Meta edge became unreachable",
                    );
                }
            }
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
        clear_own_pac();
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
        clear_own_pac();
        manka_core::util::append_log(
            &state.paths.logs().join("app.log"),
            "system PAC reverted (uninstall)",
        );
    }
}

/// Delete our PAC and — if nothing else needs it — `ProxyEnable`. A configured
/// `ProxyServer` keeps the switch on: the user had a manual proxy before us.
/// Pure registry decision for cleanup: only clear `ProxyEnable` when no manual
/// `ProxyServer` would still need it. An unrelated manual proxy keeps the
/// switch on after removing Manka's PAC URL.
fn should_disable_proxy_enable(proxy_server: Option<&str>) -> bool {
    proxy_server.unwrap_or_default().trim().is_empty()
}

fn take_http_head(buf: &[u8]) -> Option<(String, Vec<u8>)> {
    let end = buf.windows(4).position(|w| w == b"\r\n\r\n")?;
    let head = String::from_utf8_lossy(&buf[..end + 4]).to_string();
    let rest = buf[end + 4..].to_vec();
    Some((head, rest))
}

fn clear_own_pac() {
    let subkey = REG_KEY.trim_start_matches(r"HKCU\");
    delete_autoconfig();
    let server = manka_core::util::reg_get_hkcu(subkey, PROXY_SERVER);
    if should_disable_proxy_enable(server.as_deref()) {
        let _ = manka_core::util::reg_set_dword_hkcu(subkey, PROXY_ENABLE, 0);
    }
    notify_proxy_change();
    manka_core::probe::set_meta_proxy(None);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pac_body_routes_only_selected_meta_frontends_through_local_proxy() {
        let both = pac_body(51013, true, true);
        assert!(both.contains("PROXY 127.0.0.1:51013; DIRECT"));
        assert!(!both.contains("PORT"));
        assert!(both.contains(".whatsapp.com"));
        assert!(both.contains(".whatsapp.net"));
        assert!(both.contains(".instagram.com"));
        assert!(both.contains("dnsDomainIs(host, \".fna.whatsapp.net\")"));
        assert!(both.contains("dnsDomainIs(host, \".cdninstagram.com\")"));
        assert!(both.contains("dnsDomainIs(host, \".fbcdn.net\")"));

        let whatsapp_only = pac_body(51014, true, false);
        assert!(whatsapp_only.contains("PROXY 127.0.0.1:51014; DIRECT"));
        assert!(whatsapp_only.contains(".whatsapp.com"));
        assert!(!whatsapp_only.contains("instagram.com"));

        let instagram_only = pac_body(51015, false, true);
        assert!(instagram_only.contains("PROXY 127.0.0.1:51015; DIRECT"));
        assert!(!instagram_only.contains("whatsapp.com"));
        assert!(instagram_only.contains(".instagram.com"));

        let none = pac_body(51013, false, false);
        assert!(!none.contains("PROXY 127.0.0.1"));
        assert!(!none.contains("PORT"));
        assert!(none.contains("return \"DIRECT\";"));
    }

    #[test]
    fn header_parser_splits_only_complete_http_head() {
        assert!(take_http_head(b"GET / HTTP/1.1\r\nHost: x").is_none());
        let (head, rest) =
            take_http_head(b"CONNECT x:443 HTTP/1.1\r\nHost: x\r\n\r\nPAYLOAD").unwrap();
        assert!(head.starts_with("CONNECT x:443"));
        assert!(head.ends_with("\r\n\r\n"));
        assert_eq!(rest, b"PAYLOAD");
    }

    #[test]
    fn cleanup_keeps_proxy_enable_for_a_manual_server_only() {
        assert!(should_disable_proxy_enable(None));
        assert!(should_disable_proxy_enable(Some("   ")));
        assert!(!should_disable_proxy_enable(Some("127.0.0.1:8080")));
        assert!(!should_disable_proxy_enable(Some("corp-proxy:3128")));
    }
}
