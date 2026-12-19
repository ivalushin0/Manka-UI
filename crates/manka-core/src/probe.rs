//! HTTPS probes: the same idea as the mobile app — a full TLS handshake and
//! the first 64 KiB of the body, which catches the "freeze after 16–20 KB"
//! kind of blocking.

use std::net::{IpAddr, SocketAddr};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use futures_util::{stream, StreamExt};
use rand::RngExt;
use regex::Regex;
use reqwest::redirect::Policy;
use reqwest::{Client, ClientBuilder};

use crate::model::{IpBlockInfo, SiteResult};

const LIMIT: u64 = 64 * 1024;
const YOUTUBE_WATCH: &str = "https://www.youtube.com/watch?v=dQw4w9WgXcQ";
const VIDEO_CACHE_MS: i64 = 3_600_000;
const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 \
(KHTML, like Gecko) Chrome/130.0.0.0 Safari/537.36";

/// URL of the shell's local Meta-edge proxy (`whatsapp_media.rs`). The PAC it
/// installs governs the browser, but reqwest never evaluates PAC — without an
/// explicit proxy here, autoselect measured Instagram DIRECT, saw 0% for every
/// strategy and refused to build an Instagram profile even though the browser
/// worked through the edge. The shell sets this when the proxy starts.
static META_PROXY: Mutex<Option<String>> = Mutex::new(None);

/// SOCKS5 endpoint of the active ByeDPI (`ciadpi.exe`) process. When set,
/// every probe goes through `socks5h://127.0.0.1:<port>` so autoselect and the
/// watchdog measure the traffic the user's browser would actually send.
static SOCKS_PROXY: Mutex<Option<String>> = Mutex::new(None);

pub fn set_meta_proxy(url: Option<String>) {
    if let Ok(mut slot) = META_PROXY.lock() {
        *slot = url;
    }
}

fn meta_proxy_url() -> Option<String> {
    META_PROXY.lock().ok().and_then(|slot| slot.clone())
}

pub fn set_socks_proxy(url: Option<String>) {
    if let Ok(mut slot) = SOCKS_PROXY.lock() {
        *slot = url;
    }
}

pub fn socks_proxy_url() -> Option<String> {
    SOCKS_PROXY.lock().ok().and_then(|slot| slot.clone())
}

fn socks_endpoint() -> Option<(String, u16)> {
    let url = socks_proxy_url()?;
    let rest = url
        .strip_prefix("socks5h://")
        .or_else(|| url.strip_prefix("socks5://"))?;
    let authority = rest.trim_end_matches('/');
    let (host, port) = authority.rsplit_once(':')?;
    let host = host.trim_matches(['[', ']']).to_string();
    let port: u16 = port.parse().ok()?;
    Some((host, port))
}

/// Minimal blocking SOCKS5 CONNECT handshake used by raw-TCP probes (Discord
/// gateway/RTC). Domain names are sent as-is (socks5h) so DNS stays on the
/// proxy side, matching a browser using socks5h.
fn socks5_connect(host: &str, port: u16, timeout: Duration) -> Result<std::net::TcpStream, String> {
    use std::io::{Read, Write};
    use std::net::{Ipv4Addr, Ipv6Addr, TcpStream, ToSocketAddrs};

    let (proxy_host, proxy_port) = socks_endpoint().ok_or("SOCKS5 прокси не настроен")?;
    let proxy_addr = format!("{proxy_host}:{proxy_port}");
    let mut stream = TcpStream::connect_timeout(
        &proxy_addr
            .to_socket_addrs()
            .map_err(|e| format!("SOCKS DNS: {e}"))?
            .next()
            .ok_or("SOCKS адрес не разрешён")?,
        timeout.min(Duration::from_secs(4)),
    )
    .map_err(|e| format!("SOCKS connect: {e}"))?;
    stream.set_read_timeout(Some(timeout)).ok();
    stream.set_write_timeout(Some(timeout)).ok();
    stream
        .write_all(&[0x05, 0x01, 0x00])
        .map_err(|e| format!("SOCKS greet: {e}"))?;
    let mut greet = [0u8; 2];
    stream
        .read_exact(&mut greet)
        .map_err(|e| format!("SOCKS greet reply: {e}"))?;
    if greet != [0x05, 0x00] {
        return Err("SOCKS5: сервер не принял метод без авторизации".into());
    }
    let mut req = vec![0x05, 0x01, 0x00];
    if let Ok(ip) = host.parse::<Ipv4Addr>() {
        req.push(0x01);
        req.extend_from_slice(&ip.octets());
    } else if let Ok(ip) = host.parse::<Ipv6Addr>() {
        req.push(0x04);
        req.extend_from_slice(&ip.octets());
    } else {
        let bytes = host.as_bytes();
        if bytes.is_empty() || bytes.len() > 255 {
            return Err("SOCKS5: некорректное имя хоста".into());
        }
        req.push(0x03);
        req.push(bytes.len() as u8);
        req.extend_from_slice(bytes);
    }
    req.extend_from_slice(&port.to_be_bytes());
    stream
        .write_all(&req)
        .map_err(|e| format!("SOCKS connect request: {e}"))?;
    let mut head = [0u8; 4];
    stream
        .read_exact(&mut head)
        .map_err(|e| format!("SOCKS connect reply: {e}"))?;
    if head[0] != 0x05 || head[1] != 0x00 {
        return Err(format!("SOCKS5: отказ подключения (код {})", head[1]));
    }
    let addr_len = match head[3] {
        0x01 => 4,
        0x04 => 16,
        0x03 => {
            let mut len = [0u8; 1];
            stream
                .read_exact(&mut len)
                .map_err(|e| format!("SOCKS bind addr: {e}"))?;
            len[0] as usize
        }
        _ => return Err("SOCKS5: неизвестный тип адреса".into()),
    };
    let mut skip = vec![0u8; addr_len + 2];
    stream
        .read_exact(&mut skip)
        .map_err(|e| format!("SOCKS bind port: {e}"))?;
    Ok(stream)
}

/// The host set of `pac_body` in `src-tauri/src/whatsapp_media.rs`, kept in
/// sync deliberately: what the probe measures must be what the browser does.
/// `.fna.whatsapp.net` and the photo CDNs stay DIRECT — signed CDN URLs break
/// through a shared edge.
pub fn needs_meta_proxy(host: &str) -> bool {
    let host = host.to_ascii_lowercase();
    if host.ends_with(".fna.whatsapp.net") {
        return false;
    }
    for direct_suffix in ["cdninstagram.com", "fbcdn.net"] {
        if host == direct_suffix || host.ends_with(&format!(".{direct_suffix}")) {
            return false;
        }
    }
    for proxied_suffix in ["whatsapp.com", "whatsapp.net", "instagram.com"] {
        if host == proxied_suffix || host.ends_with(&format!(".{proxied_suffix}")) {
            return true;
        }
    }
    false
}

/// Shared builder: native TLS and no ambient proxies. The system/registry
/// proxy must not hijack measurements (a corporate `ProxyServer` would make
/// every probe measure the proxy instead of the DPI engine), so only the
/// explicit Meta edge is ever applied.
pub fn client_builder(timeout: Duration) -> ClientBuilder {
    let mut builder = Client::builder()
        .user_agent(UA)
        .connect_timeout(timeout)
        .timeout(timeout)
        .redirect(Policy::none())
        .pool_max_idle_per_host(0)
        .danger_accept_invalid_certs(false)
        // Schannel, not rustls: DPI filters key on the TLS client fingerprint,
        // and a rustls handshake is not what the user's browser sends. Probing
        // with the wrong fingerprint made the watchdog "see" dead strategies
        // on a working connection (and vice versa).
        .use_native_tls()
        .no_proxy();
    if let Some(url) = socks_proxy_url() {
        if let Ok(proxy) = reqwest::Proxy::all(url) {
            return builder.proxy(proxy);
        }
    }
    if let Some(url) = meta_proxy_url() {
        builder = builder.proxy(reqwest::Proxy::custom(move |u: &reqwest::Url| {
            needs_meta_proxy(u.host_str().unwrap_or_default()).then(|| url.clone())
        }));
    }
    builder
}

pub fn client(timeout_sec: u32) -> Client {
    let timeout = Duration::from_secs(timeout_sec.max(1) as u64);
    client_builder(timeout).build().expect("probe client")
}

/// `rr*.googlevideo.com` hosts are the actual video CDN. They are not in the
/// static target list because YouTube rotates them, and a strategy can pass
/// youtube.com while every video edge is blackholed. Fetch one watch page and
/// reuse the discovered hosts for an hour.
static VIDEO_CACHE: OnceLock<Mutex<(i64, Vec<String>)>> = OnceLock::new();

pub async fn youtube_video_targets(timeout_sec: u32) -> Vec<String> {
    let now = crate::util::now_ms();
    let cache = VIDEO_CACHE.get_or_init(|| Mutex::new((0, Vec::new())));
    let cached = cache.lock().ok().map(|c| c.1.clone()).unwrap_or_default();
    if let Ok(c) = cache.lock() {
        if now - c.0 < VIDEO_CACHE_MS && !c.1.is_empty() {
            return c.1.clone();
        }
    }

    let client = client_builder(Duration::from_secs(timeout_sec.max(1) as u64))
        .redirect(Policy::limited(5))
        .build()
        .expect("youtube page client");
    let html = match client.get(YOUTUBE_WATCH).send().await {
        Ok(resp) if resp.status().is_success() => resp.text().await.ok(),
        _ => None,
    };
    let Some(html) = html else {
        // Keep the last known hosts: a transient page failure must not remove
        // the only video check from autoselect/watchdog.
        return cached;
    };

    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r"(?i)rr[0-9]+---sn-[a-z0-9-]+\.googlevideo\.com").expect("video host regex")
    });
    let mut hosts: Vec<String> = Vec::new();
    for m in re.find_iter(&html) {
        let host = m.as_str().to_ascii_lowercase();
        if !hosts.iter().any(|h| h == &host) {
            hosts.push(host);
        }
        if hosts.len() >= 2 {
            break;
        }
    }
    let urls: Vec<String> = hosts
        .into_iter()
        .map(|h| format!("https://{h}/generate_204"))
        .collect();
    if urls.is_empty() {
        return cached;
    }
    if let Ok(mut c) = cache.lock() {
        *c = (now, urls.clone());
    }
    urls
}

pub const DISCORD_GATEWAY_URL: &str = "wss://gateway.discord.gg/?v=10&encoding=json";

/// Connect TCP preferring IPv4 addresses first with a short per-address
/// timeout so a blackholed IPv6 route never consumes the whole probe budget.
fn connect_tcp_v4_first(
    host: &str,
    port: u16,
    total_timeout: Duration,
) -> Result<std::net::TcpStream, String> {
    use std::net::{TcpStream, ToSocketAddrs};

    if socks_endpoint().is_some() {
        return socks5_connect(host, port, total_timeout);
    }
    let mut addrs: Vec<std::net::SocketAddr> = (host, port)
        .to_socket_addrs()
        .map_err(|e| format!("DNS: {e}"))?
        .collect();
    addrs.sort_by_key(|a| if a.is_ipv4() { 0 } else { 1 });
    let per_addr = total_timeout.min(Duration::from_secs(3));
    let mut last_error = "не удалось подключиться".to_string();
    for addr in addrs.into_iter().take(4) {
        match TcpStream::connect_timeout(&addr, per_addr) {
            Ok(stream) => return Ok(stream),
            Err(e) => last_error = e.to_string(),
        }
    }
    Err(last_error)
}

/// Discord is not its web page. The desktop client lives on a WebSocket
/// gateway: a strategy can return 200/404 for `discord.com` and still be
/// useless because the gateway never upgrades to 101. The check is a real
/// Schannel TLS handshake plus `Upgrade: websocket`, so it sees the same path
/// the client uses.
fn discord_gateway_blocking(timeout_sec: u64) -> Result<(), String> {
    use std::io::{Read, Write};

    let timeout = Duration::from_secs(timeout_sec.clamp(2, 15));
    let tcp = connect_tcp_v4_first("gateway.discord.gg", 443, timeout)?;
    tcp.set_read_timeout(Some(timeout)).ok();
    tcp.set_write_timeout(Some(timeout)).ok();

    let connector = native_tls::TlsConnector::builder()
        .build()
        .map_err(|e| format!("TLS: {e}"))?;
    let mut tls = connector
        .connect("gateway.discord.gg", tcp)
        .map_err(|e| format!("TLS: {e}"))?;

    let mut key = [0u8; 16];
    rand::rng().fill(&mut key);
    let key = {
        use base64::Engine;
        base64::engine::general_purpose::STANDARD.encode(key)
    };
    let request = format!(
        "GET /?v=10&encoding=json HTTP/1.1\r\n\
         Host: gateway.discord.gg\r\n\
         Upgrade: websocket\r\n\
         Connection: Upgrade\r\n\
         Sec-WebSocket-Key: {key}\r\n\
         Sec-WebSocket-Version: 13\r\n\
         User-Agent: Manka/0.6\r\n\r\n"
    );
    tls.write_all(request.as_bytes())
        .map_err(|e| format!("send: {e}"))?;
    tls.flush().ok();

    let mut response = Vec::new();
    let mut buf = [0u8; 1024];
    loop {
        let n = tls.read(&mut buf).map_err(|e| format!("read: {e}"))?;
        if n == 0 {
            break;
        }
        response.extend_from_slice(&buf[..n]);
        if response.windows(4).any(|w| w == b"\r\n\r\n") || response.len() >= 8192 {
            break;
        }
    }
    let text = String::from_utf8_lossy(&response);
    let first = text.lines().next().unwrap_or_default();
    if !first.contains(" 101 ") {
        return Err(format!("gateway: {first}"));
    }
    if !text.to_ascii_lowercase().contains("upgrade: websocket") {
        return Err("gateway: no Upgrade: websocket".into());
    }
    Ok(())
}

/// Last Discord voice media endpoint from the client log. The endpoint only
/// exists during/after a call, so autoselect can check voice only when Discord
/// has recently been used; otherwise the voice profile is left untested.
pub fn parse_voice_endpoint(text: &str) -> Option<String> {
    // Discord writes "RTC connected to media server: ..." (lowercase c), while
    // older builds used "Connected to media server:". Match case-insensitively
    // so both formats are understood; the offset is the same byte length.
    const NEEDLE: &str = "connected to media server: ";
    let mut out = None;
    for line in text.lines() {
        let lower = line.to_ascii_lowercase();
        let Some(idx) = lower.find(NEEDLE) else {
            continue;
        };
        let rest = &line[idx + NEEDLE.len()..];
        let Some(hostport) = rest.split_whitespace().next() else {
            continue;
        };
        let Some((ip, port)) = hostport.rsplit_once(':') else {
            continue;
        };
        if ip.parse::<std::net::Ipv4Addr>().is_ok() && port.parse::<u16>().is_ok() {
            out = Some(format!("{ip}:{port}"));
        }
    }
    out
}

/// RTC control socket from the last call, e.g.
/// `[RTCControlSocket(default)] [CONNECT] wss://c-arn09-....discord.media:8443/`.
/// Discord opens this TCP/TLS WebSocket before the UDP media flow. Flowseal
/// #18993 showed it hanging on 2053/2083/2087/8443 while 443 connected, so a
/// voice score that only pings UDP misses the actual failure.
pub fn parse_rtc_endpoint(text: &str) -> Option<String> {
    let mut out = None;
    for line in text.lines() {
        let Some(idx) = line.find("[RTCControlSocket") else {
            continue;
        };
        let Some(start) = line[idx..].find("wss://") else {
            continue;
        };
        let rest = &line[idx + start + "wss://".len()..];
        let Some(authority) = rest.split(['/', '?', ' ']).next() else {
            continue;
        };
        let Some((host, port)) = authority.rsplit_once(':') else {
            continue;
        };
        if !host.contains('.') || !host.contains("discord.media") {
            continue;
        }
        if port.parse::<u16>().is_err() {
            continue;
        }
        out = Some(format!("{host}:{port}"));
    }
    out
}

/// The newest webrtc log is the best source: Discord rotates it per session and
/// the current call may not have reached `discord-last-webrtc_0` yet. Older
/// than a day means the user has not joined voice since yesterday; probing a
/// stale server would measure a decommissioned endpoint. Each log is tried in
/// order because the fresh one may not contain the line yet (e.g. a call that
/// just started), while the previous session still has a usable endpoint.
fn recent_parse(parse: impl Fn(&str) -> Option<String>) -> Option<String> {
    let appdata = std::env::var_os("APPDATA")?;
    let dir = std::path::PathBuf::from(appdata)
        .join("discord")
        .join("logs");
    for name in ["discord-webrtc_0", "discord-last-webrtc_0"] {
        let path = dir.join(name);
        let Ok(meta) = std::fs::metadata(&path) else {
            continue;
        };
        let fresh = meta
            .modified()
            .ok()
            .and_then(|t| t.elapsed().ok())
            .map(|age| age < Duration::from_secs(24 * 3600))
            .unwrap_or(false);
        if !fresh {
            continue;
        }
        if let Ok(text) = std::fs::read_to_string(&path) {
            if let Some(found) = parse(&text) {
                return Some(found);
            }
        }
    }
    None
}

pub fn discord_voice_endpoint() -> Option<String> {
    recent_parse(parse_voice_endpoint)
}

pub fn discord_rtc_endpoint() -> Option<String> {
    recent_parse(parse_rtc_endpoint)
}

/// Send the 8-byte Discord voice ping (`13 37 ca fe` + sequence) and wait for
/// a reply. This is the same packet the client uses; a fresh socket answers in
/// ~30 ms on a working path. Used both as a liveness pre-check and as the
/// per-candidate voice probe while the test engine is running.
pub async fn check_discord_voice(endpoint: &str, timeout_sec: u32) -> SiteResult {
    if socks_endpoint().is_some() {
        // ciadpi's SOCKS mode only carries TCP; checking UDP directly from
        // Manka would describe direct traffic, not the active ByeDPI path.
        return SiteResult {
            url: format!("voice://{endpoint}"),
            ok: 0,
            total: 1,
            avg_ms: 0,
            status: None,
            bytes: 0,
            error: Some("SOCKS5 не проксирует UDP".into()),
        };
    }
    let started = Instant::now();
    let timeout = Duration::from_secs(timeout_sec.clamp(2, 10) as u64);
    let addr = endpoint.parse::<std::net::SocketAddr>().ok();
    let socket = tokio::net::UdpSocket::bind("0.0.0.0:0").await;
    let (Some(addr), Ok(socket)) = (addr, socket) else {
        return SiteResult {
            url: format!("voice://{endpoint}"),
            ok: 0,
            total: 1,
            avg_ms: 0,
            status: None,
            bytes: 0,
            error: Some("bad endpoint".into()),
        };
    };
    let mut ok = 0;
    let mut total = 0;
    let mut total_ms = 0u64;
    let mut last_error = None;
    for seq in 0..2u32 {
        total += 1;
        let mut ping = [0u8; 8];
        ping[..4].copy_from_slice(&[0x13, 0x37, 0xCA, 0xFE]);
        ping[4..].copy_from_slice(&seq.to_le_bytes());
        let t0 = Instant::now();
        if let Err(e) = socket.send_to(&ping, addr).await {
            last_error = Some(e.to_string());
            continue;
        }
        let mut reply = [0u8; 64];
        match tokio::time::timeout(timeout, socket.recv_from(&mut reply)).await {
            Ok(Ok((n, _))) if n >= 8 && reply[..2] == [0x13, 0x37] => {
                ok += 1;
                total_ms += t0.elapsed().as_millis() as u64;
            }
            Ok(Ok(_)) => last_error = Some("unexpected voice reply".into()),
            Ok(Err(e)) => last_error = Some(e.to_string()),
            Err(_) => last_error = Some("timeout".into()),
        }
    }
    let _ = started;
    SiteResult {
        url: format!("voice://{endpoint}"),
        ok,
        total,
        avg_ms: if ok > 0 { total_ms / ok as u64 } else { 0 },
        status: None,
        bytes: 0,
        error: if ok < total { last_error } else { None },
    }
}

/// TLS handshake with the Discord RTC control host. This is the TCP half of
/// voice: the WSS socket must open before Discord starts media, and Flowseal
/// #18993 proved the same server can refuse 8443 while accepting 443. The
/// handshake (not a plain TCP connect) is what the provider's DPI breaks.
fn rtc_handshake_blocking(endpoint: &str, timeout: Duration) -> Result<(), String> {
    let (host, port) = endpoint
        .rsplit_once(':')
        .ok_or_else(|| "bad endpoint".to_string())?;
    let port: u16 = port.parse().map_err(|_| "bad port".to_string())?;
    let tcp = connect_tcp_v4_first(host, port, timeout)?;
    tcp.set_read_timeout(Some(timeout)).ok();
    tcp.set_write_timeout(Some(timeout)).ok();
    let connector = native_tls::TlsConnector::builder()
        .build()
        .map_err(|e| format!("TLS: {e}"))?;
    connector
        .connect(host, tcp)
        .map_err(|e| format!("TLS: {e}"))?;
    Ok(())
}

pub async fn check_discord_rtc(endpoint: &str, timeout_sec: u32) -> SiteResult {
    let started = Instant::now();
    let timeout = Duration::from_secs(timeout_sec.clamp(2, 10) as u64);
    let endpoint = endpoint.to_string();
    let probe_endpoint = endpoint.clone();
    let result = tokio::time::timeout(
        timeout + Duration::from_secs(2),
        tokio::task::spawn_blocking(move || rtc_handshake_blocking(&probe_endpoint, timeout)),
    )
    .await;
    let (ok, error) = match result {
        Ok(Ok(Ok(()))) => (1, None),
        Ok(Ok(Err(e))) => (0, Some(e)),
        Ok(Err(e)) => (0, Some(format!("rtc task: {e}"))),
        Err(_) => (0, Some("timeout".into())),
    };
    SiteResult {
        url: format!("voice-rtc://{endpoint}"),
        ok,
        total: 1,
        avg_ms: if ok > 0 {
            started.elapsed().as_millis() as u64
        } else {
            0
        },
        status: None,
        bytes: 0,
        error,
    }
}

pub async fn check_discord_gateway(timeout_sec: u32) -> SiteResult {
    let started = Instant::now();
    let timeout = timeout_sec.clamp(2, 15) as u64;
    let result = tokio::time::timeout(
        Duration::from_secs(timeout + 2),
        tokio::task::spawn_blocking(move || discord_gateway_blocking(timeout)),
    )
    .await;
    match result {
        Ok(Ok(Ok(()))) => SiteResult {
            url: DISCORD_GATEWAY_URL.to_string(),
            ok: 1,
            total: 1,
            avg_ms: started.elapsed().as_millis() as u64,
            status: Some(101),
            bytes: 0,
            error: None,
        },
        Ok(Ok(Err(e))) => SiteResult {
            url: DISCORD_GATEWAY_URL.to_string(),
            ok: 0,
            total: 1,
            avg_ms: 0,
            status: None,
            bytes: 0,
            error: Some(e),
        },
        Ok(Err(e)) => SiteResult {
            url: DISCORD_GATEWAY_URL.to_string(),
            ok: 0,
            total: 1,
            avg_ms: 0,
            status: None,
            bytes: 0,
            error: Some(format!("gateway task: {e}")),
        },
        Err(_) => SiteResult {
            url: DISCORD_GATEWAY_URL.to_string(),
            ok: 0,
            total: 1,
            avg_ms: 0,
            status: None,
            bytes: 0,
            error: Some("timeout".into()),
        },
    }
}

/// Diagnose a site that is unreachable before TLS/HTTP starts. The same URL
/// can fail because DPI drops a ClientHello (fixable by WinDivert) or because
/// every resolved IP drops/refuses the TCP connection itself (only a tunnel
/// fixes that). Resolve the host, then try a raw TCP connect to every address.
///
/// Returns `None` when DNS fails, no address is returned, or at least one
/// address accepts TCP. A positive result lists all failed addresses so the
/// UI can explain why no strategy can help.
pub async fn diagnose_ip_block(url: &str, timeout_sec: u32) -> Option<IpBlockInfo> {
    let normalized = if url.starts_with("http://") || url.starts_with("https://") {
        url.to_string()
    } else {
        format!("https://{url}")
    };
    let parsed = reqwest::Url::parse(&normalized).ok()?;
    let host = parsed
        .host_str()?
        .trim_matches(['[', ']'])
        .to_ascii_lowercase();
    if host.is_empty() {
        return None;
    }
    let port = parsed.port_or_known_default().unwrap_or_else(|| {
        if parsed.scheme() == "http" {
            80
        } else {
            443
        }
    });
    let lookup = tokio::time::timeout(
        Duration::from_secs(4),
        tokio::net::lookup_host((host.as_str(), port)),
    )
    .await
    .ok()?
    .ok()?;
    let mut ips: Vec<IpAddr> = Vec::new();
    for addr in lookup {
        if !ips.contains(&addr.ip()) {
            ips.push(addr.ip());
        }
    }
    if ips.is_empty() {
        return None;
    }
    let per_addr = Duration::from_secs(timeout_sec.clamp(2, 4) as u64);
    let reachable = futures_util::future::join_all(ips.iter().copied().map(|ip| async move {
        matches!(
            tokio::time::timeout(
                per_addr,
                tokio::net::TcpStream::connect(SocketAddr::new(ip, port)),
            )
            .await,
            Ok(Ok(_))
        )
    }))
    .await;
    if reachable.into_iter().any(|ok| ok) {
        return None;
    }
    Some(IpBlockInfo {
        url: normalized,
        host,
        ips: ips.iter().map(ToString::to_string).collect(),
    })
}

/// Probe every URL `requests` times with at most `concurrency` URLs at once.
pub async fn check_sites(
    urls: &[String],
    requests: u32,
    timeout_sec: u32,
    concurrency: usize,
) -> Vec<SiteResult> {
    let requests = requests.max(1);
    let client = client(timeout_sec);
    let mut indexed = stream::iter(urls.iter().cloned().enumerate())
        .map(|(idx, url)| {
            let client = client.clone();
            async move {
                let url = if url.starts_with("http://") || url.starts_with("https://") {
                    url.clone()
                } else {
                    format!("https://{url}")
                };
                let mut ok = 0u32;
                let mut total_ms = 0u64;
                let mut last_error = None;
                let mut last_status = None;
                let mut bytes = 0u64;
                for _ in 0..requests {
                    let started = Instant::now();
                    match once(&client, &url).await {
                        Ok((status, read)) => {
                            ok += 1;
                            total_ms += started.elapsed().as_millis() as u64;
                            last_status = Some(status);
                            bytes = read;
                        }
                        Err(e) => last_error = Some(e),
                    }
                }
                (
                    idx,
                    SiteResult {
                        url,
                        ok,
                        total: requests,
                        avg_ms: if ok > 0 { total_ms / ok as u64 } else { 0 },
                        status: last_status,
                        bytes,
                        error: if ok < requests { last_error } else { None },
                    },
                )
            }
        })
        .buffer_unordered(concurrency.max(1))
        .collect::<Vec<_>>()
        .await;
    indexed.sort_by_key(|(idx, _)| *idx);
    indexed.into_iter().map(|(_, r)| r).collect()
}

#[derive(Clone, Debug)]
pub struct ReachError {
    pub message: String,
    pub kind: String,
}

fn truncate_utf8(text: &mut String, max: usize) {
    if text.len() <= max {
        return;
    }
    let mut end = max;
    while end > 0 && !text.is_char_boundary(end) {
        end -= 1;
    }
    text.truncate(end);
}

fn error_text(e: &reqwest::Error) -> String {
    use std::error::Error;
    let mut text = e.to_string();
    let mut source = e.source();
    // Some reqwest/hyper error chains contain a loop. Walking them without a
    // depth limit froze the whole hostlist check on the first failed domain.
    for _ in 0..6 {
        let Some(cause) = source else { break };
        text.push_str(": ");
        text.push_str(&cause.to_string());
        source = cause.source();
        if text.len() > 240 {
            break;
        }
    }
    truncate_utf8(&mut text, 240);
    text
}

fn reach_error(e: reqwest::Error) -> ReachError {
    let message = error_text(&e);
    let low = message.to_ascii_lowercase();
    let kind = if low.contains("dns")
        || low.contains("resolve")
        || low.contains("lookup")
        || low.contains("no such host")
    {
        "dns"
    } else if e.is_timeout() {
        "timeout"
    } else if low.contains("tls")
        || low.contains("certificate")
        || low.contains("handshake")
        || low.contains("schannel")
    {
        "tls"
    } else if e.is_connect() {
        "connect"
    } else {
        "network"
    };
    ReachError {
        message,
        kind: kind.to_string(),
    }
}

/// Lightweight reachability probe for the full hostlist check: TLS plus an
/// HTTP response. The body is deliberately not read: a single peer that sends
/// headers and then stalls would freeze the whole 81k-domain run. Deep media
/// checks stay in autoselect, where the target set is small.
pub async fn check_reachable(client: &Client, domain: &str) -> Result<(), ReachError> {
    let url = format!("https://{domain}/");
    let resp = client
        .get(&url)
        .header("Connection", "close")
        .header("Accept-Encoding", "identity")
        .send()
        .await
        .map_err(reach_error)?;
    let _ = resp.status();
    drop(resp);
    Ok(())
}

async fn once(client: &Client, url: &str) -> Result<(u16, u64), String> {
    let mut resp = client
        .get(url)
        .header("Connection", "close")
        .header("Accept-Encoding", "identity")
        .send()
        .await
        .map_err(short_err)?;
    let status = resp.status().as_u16();
    // `generate_204` is used for the real YouTube video edge. A 400/404 from
    // an edge that accepts TCP but cannot serve video must not count as a
    // working video path. Likewise 5xx (502 from local PAC, 520-524 from CF)
    // means the origin/edge failed, not that the bypass worked.
    if url.ends_with("/generate_204") && status != 204 {
        return Err(format!("HTTP {status}"));
    }
    if status >= 500 {
        return Err(format!("HTTP {status}"));
    }
    let declared = resp.content_length();
    let mut read = 0u64;
    while read < LIMIT {
        match resp.chunk().await {
            Ok(Some(chunk)) => read += chunk.len() as u64,
            Ok(None) => break,
            Err(e) => return Err(short_err(e)),
        }
    }
    if let Some(len) = declared {
        if len > 0 && read < len.min(LIMIT) {
            return Err(format!("обрезано ({read}/{len})"));
        }
    }
    Ok((status, read))
}

fn short_err(e: reqwest::Error) -> String {
    let mut text = e.to_string();
    truncate_utf8(&mut text, 160);
    text
}

/// Aggregated score of a probe set: success rate first, then average latency.
pub fn score(results: &[SiteResult]) -> (u32, u64) {
    let ok: u32 = results.iter().map(|r| r.ok).sum();
    let total: u32 = results.iter().map(|r| r.total).sum();
    let percent = ok.saturating_mul(100).checked_div(total).unwrap_or(0);
    let ms: Vec<u64> = results
        .iter()
        .filter(|r| r.ok > 0)
        .map(|r| r.avg_ms)
        .collect();
    let avg = if ms.is_empty() {
        0
    } else {
        ms.iter().sum::<u64>() / ms.len() as u64
    };
    (percent, avg)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn meta_proxy_host_rules_mirror_the_pac() {
        // Instagram/WhatsApp main hosts must be measured through the edge.
        assert!(needs_meta_proxy("www.instagram.com"));
        assert!(needs_meta_proxy("instagram.com"));
        assert!(needs_meta_proxy("i.instagram.com"));
        assert!(needs_meta_proxy("graph.whatsapp.net"));
        assert!(needs_meta_proxy("web.whatsapp.com"));
        // Signed CDN media and fna hosts stay DIRECT (see pac_body).
        assert!(!needs_meta_proxy("scontent.cdninstagram.com"));
        assert!(!needs_meta_proxy("cdninstagram.com"));
        assert!(!needs_meta_proxy("static.xx.fbcdn.net"));
        assert!(!needs_meta_proxy("media01.fna.whatsapp.net"));
        // Everything else is not Meta at all.
        assert!(!needs_meta_proxy("www.youtube.com"));
        assert!(!needs_meta_proxy("fakeinstagram.com"));
    }

    #[tokio::test]
    async fn ip_block_diagnosis_distinguishes_open_and_closed_tcp() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let open_url = format!("http://{addr}/");
        assert!(diagnose_ip_block(&open_url, 2).await.is_none());

        drop(listener);
        let closed_url = format!("http://{addr}/");
        let info = diagnose_ip_block(&closed_url, 2)
            .await
            .expect("closed port must be diagnosed as unreachable");
        assert_eq!(info.host, "127.0.0.1");
        assert_eq!(info.ips, vec!["127.0.0.1".to_string()]);
        assert_eq!(info.url, closed_url);
    }

    #[test]
    fn truncation_keeps_utf8_boundary() {
        let mut text = "ошибка".repeat(100);
        truncate_utf8(&mut text, 20);
        assert!(text.len() <= 20);
        assert!(text.chars().all(|c| c.is_alphabetic()));
    }

    #[test]
    fn voice_and_rtc_endpoints_are_parsed() {
        let log = "[2026-12-10 23:14:19.986] [23484] JS console: \
                   [RTCControlSocket(default)] [CONNECT] wss://c-arn09-1c619aff.discord.media:8443/\n\
                   [2026-12-10 23:14:20.448] [23484] JS console: \
                   [RTCConnection(1, default)] RTC connected to media server: 104.29.136.184:19341\n";
        assert_eq!(
            parse_rtc_endpoint(log).as_deref(),
            Some("c-arn09-1c619aff.discord.media:8443")
        );
        assert_eq!(
            parse_voice_endpoint(log).as_deref(),
            Some("104.29.136.184:19341")
        );
        // The gateway line is not a voice endpoint.
        let gateway = "[GatewaySocket] [CONNECTED] wss://gateway.discord.gg/?v=9";
        assert_eq!(parse_rtc_endpoint(gateway), None);
    }

    #[test]
    fn score_aggregates() {
        let r = vec![
            SiteResult {
                url: "a".into(),
                ok: 1,
                total: 2,
                avg_ms: 100,
                status: Some(200),
                bytes: 10,
                error: None,
            },
            SiteResult {
                url: "b".into(),
                ok: 2,
                total: 2,
                avg_ms: 300,
                status: Some(200),
                bytes: 10,
                error: None,
            },
        ];
        assert_eq!(score(&r), (75, 200));
    }
}
