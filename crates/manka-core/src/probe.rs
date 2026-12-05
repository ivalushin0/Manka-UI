//! HTTPS probes: the same idea as the mobile app — a full TLS handshake and
//! the first 64 KiB of the body, which catches the "freeze after 16–20 KB"
//! kind of blocking.

use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use futures_util::{stream, StreamExt};
use regex::Regex;
use reqwest::redirect::Policy;
use reqwest::Client;

use crate::model::SiteResult;

const LIMIT: u64 = 64 * 1024;
const YOUTUBE_WATCH: &str = "https://www.youtube.com/watch?v=dQw4w9WgXcQ";
const VIDEO_CACHE_MS: i64 = 3_600_000;
const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 \
(KHTML, like Gecko) Chrome/130.0.0.0 Safari/537.36";

pub fn client(timeout_sec: u32) -> Client {
    let timeout = Duration::from_secs(timeout_sec.max(1) as u64);
    Client::builder()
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
        .build()
        .expect("probe client")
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

    let client = Client::builder()
        .user_agent(UA)
        .timeout(Duration::from_secs(timeout_sec.max(1) as u64))
        .redirect(Policy::limited(5))
        .use_native_tls()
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
    if text.len() > 160 {
        text.truncate(160);
    }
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
