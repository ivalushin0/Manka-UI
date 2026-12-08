//! HTTPS probes: the same idea as the mobile app — a full TLS handshake and
//! the first 64 KiB of the body, which catches the "freeze after 16–20 KB"
//! kind of blocking.

use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use futures_util::{stream, StreamExt};
use rand::RngExt;
use regex::Regex;
use reqwest::redirect::Policy;
use reqwest::{Client, ClientBuilder};

use crate::model::SiteResult;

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

pub fn set_meta_proxy(url: Option<String>) {
    if let Ok(mut slot) = META_PROXY.lock() {
        *slot = url;
    }
}

fn meta_proxy_url() -> Option<String> {
    META_PROXY.lock().ok().and_then(|slot| slot.clone())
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

    let re =
        Regex::new(r"(?i)rr[0-9]+---sn-[a-z0-9-]+\.googlevideo\.com").expect("video host regex");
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

/// Discord is not its web page. The desktop client lives on a WebSocket
/// gateway: a strategy can return 200/404 for `discord.com` and still be
/// useless because the gateway never upgrades to 101. The check is a real
/// Schannel TLS handshake plus `Upgrade: websocket`, so it sees the same path
/// the client uses.
fn discord_gateway_blocking(timeout_sec: u64) -> Result<(), String> {
    use std::io::{Read, Write};
    use std::net::{TcpStream, ToSocketAddrs};

    let timeout = Duration::from_secs(timeout_sec.clamp(2, 15));
    let addrs = ("gateway.discord.gg", 443)
        .to_socket_addrs()
        .map_err(|e| format!("DNS: {e}"))?;
    let mut last_error = "не удалось подключиться".to_string();
    let tcp = addrs
        .filter_map(|addr| TcpStream::connect_timeout(&addr, timeout).ok())
        .next()
        .ok_or(last_error.clone())?;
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
        last_error = format!("gateway: {first}");
        return Err(last_error);
    }
    if !text.to_ascii_lowercase().contains("upgrade: websocket") {
        return Err("gateway: no Upgrade: websocket".into());
    }
    Ok(())
}

pub async fn check_discord_gateway(timeout_sec: u32) -> SiteResult {
    let started = Instant::now();
    let timeout = timeout_sec.clamp(2, 15) as u64;
    let result = tokio::task::spawn_blocking(move || discord_gateway_blocking(timeout)).await;
    match result {
        Ok(Ok(())) => SiteResult {
            url: DISCORD_GATEWAY_URL.to_string(),
            ok: 1,
            total: 1,
            avg_ms: started.elapsed().as_millis() as u64,
            status: Some(101),
            bytes: 0,
            error: None,
        },
        Ok(Err(e)) => SiteResult {
            url: DISCORD_GATEWAY_URL.to_string(),
            ok: 0,
            total: 1,
            avg_ms: 0,
            status: None,
            bytes: 0,
            error: Some(e),
        },
        Err(e) => SiteResult {
            url: DISCORD_GATEWAY_URL.to_string(),
            ok: 0,
            total: 1,
            avg_ms: 0,
            status: None,
            bytes: 0,
            error: Some(format!("gateway task: {e}")),
        },
    }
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
    // working video path.
    if url.ends_with("/generate_204") && status != 204 {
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

    #[test]
    fn truncation_keeps_utf8_boundary() {
        let mut text = "ошибка".repeat(100);
        truncate_utf8(&mut text, 20);
        assert!(text.len() <= 20);
        assert!(text.chars().all(|c| c.is_alphabetic()));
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
