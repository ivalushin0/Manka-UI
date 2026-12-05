//! Discover the hosts a site actually needs.
//!
//! A page can look fine while its images, scripts or API calls are blocked.
//! The "add your own site" flow fetches the page, follows its resources and
//! returns a small target set plus the host list used for a per-service
//! profile. This is deliberately a best-effort HTML/JS scan, not a crawler:
//! capped by time, bytes and target count so a huge site cannot stall the UI.

use std::collections::BTreeSet;
use std::time::Duration;

use futures_util::{stream, StreamExt};
use regex::Regex;
use reqwest::redirect::Policy;
use reqwest::{Client, Url};
use serde::Serialize;

const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 \
(KHTML, like Gecko) Chrome/130.0.0.0 Safari/537.36";
const HTML_LIMIT: usize = 768 * 1024;
const SCRIPT_LIMIT: usize = 384 * 1024;
const MAX_TARGETS: usize = 40;
const MAX_DOMAINS: usize = 80;
const MAX_SCRIPTS: usize = 5;

#[derive(Serialize, Clone, Debug, Default)]
pub struct DiscoveredSite {
    pub url: String,
    pub title: String,
    pub hosts: Vec<String>,
    pub targets: Vec<String>,
    pub domains: Vec<String>,
    /// The page itself could not be read (blocked or offline); the result only
    /// contains the main host. The UI keeps the service saveable so autoselect
    /// can still try to restore that host.
    pub partial: bool,
}

fn normalize(raw: &str, timeout_sec: u32) -> Result<Url, String> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err("Введите адрес сайта".into());
    }
    let with_scheme = if raw.starts_with("http://") || raw.starts_with("https://") {
        raw.to_string()
    } else {
        format!("https://{raw}")
    };
    let mut url = Url::parse(&with_scheme).map_err(|e| format!("Некорректный адрес: {e}"))?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err("Поддерживаются только http и https".into());
    }
    if url.host_str().map(|h| h.is_empty()).unwrap_or(true) {
        return Err("В адресе нет домена".into());
    }
    // A pasted deep link is a valid starting point; the fragment does not
    // reach the server and only makes deduplication noisier.
    url.set_fragment(None);
    let _ = timeout_sec;
    Ok(url)
}

fn client(timeout_sec: u32) -> Result<Client, String> {
    Client::builder()
        .user_agent(UA)
        .connect_timeout(Duration::from_secs(timeout_sec.clamp(2, 20) as u64))
        .timeout(Duration::from_secs(timeout_sec.clamp(3, 30) as u64))
        .redirect(Policy::limited(8))
        .pool_max_idle_per_host(0)
        .use_native_tls()
        .build()
        .map_err(|e| e.to_string())
}

async fn fetch_text(client: &Client, url: &Url, limit: usize) -> Option<(Url, String)> {
    let resp = client.get(url.clone()).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let final_url = resp.url().clone();
    let bytes = resp.bytes().await.ok()?;
    let slice = &bytes[..bytes.len().min(limit)];
    Some((final_url, String::from_utf8_lossy(slice).into_owned()))
}

fn decode_entities(value: &str) -> String {
    value
        .replace("&amp;", "&")
        .replace("&#x2F;", "/")
        .replace("&#47;", "/")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("\\/", "/")
}

fn clean_candidate(value: &str) -> Option<String> {
    let mut text = decode_entities(value.trim()).trim().to_string();
    // HTML attributes often carry quotes/trailing punctuation; scripts carry
    // escaped quotes. Strip only characters that cannot end a URL.
    while matches!(
        text.chars().last(),
        Some(')' | ']' | ',' | ';' | '"' | '\'')
    ) {
        text.pop();
    }
    if text.is_empty()
        || text.starts_with('#')
        || text.starts_with("data:")
        || text.starts_with("blob:")
        || text.starts_with("javascript:")
        || text.starts_with("mailto:")
        || text.starts_with("tel:")
        || text.starts_with("about:")
    {
        return None;
    }
    Some(text)
}

fn ignored_host(host: &str) -> bool {
    const IGNORED: &[&str] = &[
        "google-analytics.com",
        "googletagmanager.com",
        "doubleclick.net",
        "facebook.net",
        "hotjar.com",
        "sentry.io",
        "segment.io",
        "cloudflareinsights.com",
        "newrelic.com",
        "bugsnag.com",
    ];
    IGNORED
        .iter()
        .any(|suffix| host == *suffix || host.ends_with(&format!(".{suffix}")))
}

fn resolve(base: &Url, raw: &str) -> Option<Url> {
    let candidate = clean_candidate(raw)?;
    let mut url = if candidate.starts_with("http://") || candidate.starts_with("https://") {
        Url::parse(&candidate).ok()?
    } else {
        base.join(&candidate).ok()?
    };
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    let host = url.host_str()?.to_ascii_lowercase();
    if host.is_empty() || ignored_host(&host) {
        return None;
    }
    url.set_fragment(None);
    Some(url)
}

fn extract_urls(base: &Url, text: &str) -> Vec<Url> {
    let attr =
        Regex::new(r#"(?is)(?:href|src|action|poster|data-src|data-href)\s*=\s*["']([^"']+)["']"#)
            .expect("attribute regex");
    let srcset = Regex::new(r#"(?is)srcset\s*=\s*["']([^"']+)["']"#).expect("srcset regex");
    let css = Regex::new(r#"(?is)url\(\s*['"]?([^'")]+)"#).expect("css url regex");
    let absolute = Regex::new(r#"(?i)https?://[^\s"'<>]+"#).expect("absolute url regex");
    let escaped = Regex::new(r#"(?i)https?:\\/\\/[^\s"'<>]+"#).expect("escaped url regex");

    let mut out: Vec<Url> = Vec::new();
    let mut push = |raw: &str| {
        if let Some(url) = resolve(base, raw) {
            if !out.iter().any(|u| u.as_str() == url.as_str()) {
                out.push(url);
            }
        }
    };

    for caps in attr.captures_iter(text) {
        push(&caps[1]);
    }
    for caps in srcset.captures_iter(text) {
        for part in caps[1].split(',') {
            if let Some(url) = part.split_whitespace().next() {
                push(url);
            }
        }
    }
    for caps in css.captures_iter(text) {
        push(&caps[1]);
    }
    for m in absolute.find_iter(text) {
        push(m.as_str());
    }
    for m in escaped.find_iter(text) {
        push(&m.as_str().replace("\\/", "/"));
    }
    out
}

fn script_sources(base: &Url, html: &str) -> Vec<Url> {
    let re =
        Regex::new(r#"(?is)<script[^>]+src\s*=\s*["']([^"']+)["']"#).expect("script src regex");
    let mut out: Vec<Url> = Vec::new();
    for caps in re.captures_iter(html) {
        if let Some(url) = resolve(base, &caps[1]) {
            if !out.iter().any(|u| u.as_str() == url.as_str()) {
                out.push(url);
            }
        }
    }
    // Same-origin bundles usually carry the API endpoints; external scripts
    // are more often widgets/analytics, so they go last and are capped.
    out.sort_by_key(|u| u.host_str() != base.host_str());
    out.truncate(MAX_SCRIPTS);
    out
}

fn title_of(html: &str) -> String {
    let re = Regex::new(r"(?is)<title[^>]*>(.*?)</title>").expect("title regex");
    re.captures(html)
        .map(|c| {
            decode_entities(&c[1])
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
        })
        .filter(|s| !s.is_empty())
        .map(|s| s.chars().take(120).collect())
        .unwrap_or_default()
}

fn broaden(host: &str) -> Option<String> {
    let labels: Vec<&str> = host.split('.').filter(|s| !s.is_empty()).collect();
    if labels.len() < 3 {
        return None;
    }
    const TWO_PART_SUFFIXES: &[&str] = &[
        "co.uk", "org.uk", "ac.uk", "com.au", "net.au", "co.jp", "co.kr", "com.br", "com.cn",
        "com.tw", "com.tr", "com.mx", "com.ar", "com.sg", "com.hk", "co.in", "co.nz", "co.za",
        "com.ua", "co.il",
    ];
    let tail2 = format!("{}.{}", labels[labels.len() - 2], labels[labels.len() - 1]);
    let take = if TWO_PART_SUFFIXES.contains(&tail2.as_str()) {
        3
    } else {
        2
    };
    if labels.len() <= take {
        return None;
    }
    Some(labels[labels.len() - take..].join("."))
}

/// Fetch a site and return the URLs worth probing plus the domains a service
/// profile should cover.
pub async fn discover(raw: &str, timeout_sec: u32) -> Result<DiscoveredSite, String> {
    let start = normalize(raw, timeout_sec)?;
    let client = client(timeout_sec)?;
    let fetched = fetch_text(&client, &start, HTML_LIMIT).await;
    let (final_url, html) = match fetched {
        Some(v) => v,
        None => {
            // A blocked page is exactly the case this feature exists for. Try
            // the same host with/without `www` once; if that also fails, keep
            // the main host so the user can still run a scoped autoselect.
            let host = start.host_str().unwrap_or_default().to_ascii_lowercase();
            let alternative = if let Some(stripped) = host.strip_prefix("www.") {
                Url::parse(&format!("https://{stripped}/")).ok()
            } else {
                Url::parse(&format!("https://www.{host}/")).ok()
            };
            match alternative {
                Some(alt) => match fetch_text(&client, &alt, HTML_LIMIT).await {
                    Some(v) => v,
                    None => {
                        return Ok(DiscoveredSite {
                            url: start.to_string(),
                            title: String::new(),
                            hosts: vec![host.clone()],
                            targets: vec![start.to_string()],
                            domains: vec![host],
                            partial: true,
                        })
                    }
                },
                None => {
                    return Ok(DiscoveredSite {
                        url: start.to_string(),
                        title: String::new(),
                        hosts: vec![host.clone()],
                        targets: vec![start.to_string()],
                        domains: vec![host],
                        partial: true,
                    })
                }
            }
        }
    };

    let title = title_of(&html);
    let mut primary: Vec<Url> = Vec::new();
    let mut assets: Vec<Url> = Vec::new();
    let mut push_asset = |url: Url| {
        if !assets.iter().any(|u| u.as_str() == url.as_str()) {
            assets.push(url);
        }
    };
    for url in extract_urls(&final_url, &html) {
        if url.as_str() == final_url.as_str() {
            continue;
        }
        push_asset(url);
    }

    let scripts = script_sources(&final_url, &html);
    let fetched = stream::iter(scripts.into_iter().map(|url| {
        let client = client.clone();
        async move {
            let host = url.host_str().unwrap_or_default().to_string();
            fetch_text(&client, &url, SCRIPT_LIMIT)
                .await
                .map(|(_, text)| (host, text))
        }
    }))
    .buffer_unordered(4)
    .collect::<Vec<_>>()
    .await;
    for item in fetched.into_iter().flatten() {
        let (_, text) = item;
        for url in extract_urls(&final_url, &text) {
            if url.as_str() == final_url.as_str() {
                continue;
            }
            push_asset(url);
        }
    }

    let main_host = final_url
        .host_str()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let mut hosts: BTreeSet<String> = BTreeSet::new();
    hosts.insert(main_host.clone());
    for url in &assets {
        if let Some(host) = url.host_str() {
            hosts.insert(host.to_ascii_lowercase());
        }
    }

    // The page itself first, then same-host resources (real bytes behind the
    // UI), then roots of every discovered host. Roots alone are enough to
    // tell whether a strategy restores the host at all.
    primary.push(final_url.clone());
    let mut same_host: Vec<&Url> = assets
        .iter()
        .filter(|u| {
            u.host_str()
                .map(|h| h.eq_ignore_ascii_case(&main_host))
                .unwrap_or(false)
        })
        .collect();
    same_host.truncate(12);
    primary.extend(same_host.into_iter().cloned());
    for host in &hosts {
        if host == &main_host {
            continue;
        }
        if primary.len() >= MAX_TARGETS {
            break;
        }
        if let Ok(url) = Url::parse(&format!("https://{host}/")) {
            if !primary.iter().any(|u| u.as_str() == url.as_str()) {
                primary.push(url);
            }
        }
    }
    for url in &assets {
        if primary.len() >= MAX_TARGETS {
            break;
        }
        if !primary.iter().any(|u| u.as_str() == url.as_str()) {
            primary.push(url.clone());
        }
    }
    primary.truncate(MAX_TARGETS);

    let mut domains: Vec<String> = Vec::new();
    for host in &hosts {
        for candidate in std::iter::once(host.clone()).chain(broaden(host)) {
            if domains.len() >= MAX_DOMAINS {
                break;
            }
            if !domains.iter().any(|d| d == &candidate) {
                domains.push(candidate);
            }
        }
    }

    Ok(DiscoveredSite {
        url: final_url.to_string(),
        title,
        hosts: hosts.into_iter().collect(),
        targets: primary.into_iter().map(|u| u.to_string()).collect(),
        domains,
        partial: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host_of;

    #[test]
    fn resolves_relative_and_skips_scripts() {
        let base = Url::parse("https://example.com/page").unwrap();
        let urls = extract_urls(
            &base,
            r#"<a href="/about">a</a><img src="//cdn.example.com/a.png">
               <script>javascript:void(0)</script><div data-src="/x.webp"></div>
               <script>fetch("https:\/\/api.example.com\/v1")</script>"#,
        );
        let list: Vec<String> = urls.iter().map(|u| u.to_string()).collect();
        assert!(list.iter().any(|u| u == "https://example.com/about"));
        assert!(list.iter().any(|u| u == "https://cdn.example.com/a.png"));
        assert!(list.iter().any(|u| u == "https://api.example.com/v1"));
        assert!(!list.iter().any(|u| u.starts_with("javascript:")));
    }

    #[test]
    fn broadens_only_real_subdomains() {
        assert_eq!(broaden("api.example.com").as_deref(), Some("example.com"));
        assert_eq!(broaden("example.com"), None);
        assert_eq!(
            broaden("cdn.example.co.uk").as_deref(),
            Some("example.co.uk")
        );
    }

    #[test]
    fn host_of_url() {
        assert_eq!(
            host_of("https://user:pass@Example.COM:443/a?b=1").as_deref(),
            Some("example.com")
        );
        assert_eq!(host_of("not a url"), None);
    }
}
