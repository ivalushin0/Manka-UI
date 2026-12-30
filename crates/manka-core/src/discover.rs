//! Discover the hosts a site actually needs for its page and sign-in flow.
//!
//! A blocked landing page cannot be fetched from the user's ISP, yet the user
//! still needs the full domain set before a service profile can bypass it.
//! Discovery therefore combines several sources:
//!
//! 1. the live page (and same-site login/signup pages) when reachable;
//! 2. the latest Internet Archive snapshot of the page when the live request
//!    is blocked, timed out or returns a challenge;
//! 3. scripts/styles/forms of those pages, plus passive DNS/CT names when no
//!    page HTML can be obtained at all.
//!
//! Only resource-bearing URLs are treated as required hosts. Plain navigation
//! links, ad networks and trackers are ignored so one adult/tube page cannot
//! pull dozens of unrelated brands or ad CDNs into a service profile.

use std::collections::{BTreeMap, BTreeSet};
use std::net::IpAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::{stream, StreamExt};
use regex::Regex;
use reqwest::redirect::Policy;
use reqwest::{Client, Url};
use serde::Serialize;
use serde_json::Value;

const HTML_LIMIT: usize = 2_500_000;
const SCRIPT_LIMIT: usize = 512 * 1024;
const API_LIMIT: usize = 512 * 1024;
const MAX_TARGETS: usize = 40;
const MAX_DOMAINS: usize = 80;
const MAX_HOSTS: usize = 80;
const MAX_SCRIPTS: usize = 6;
const MAX_LOGIN_PAGES: usize = 2;
const MAX_LOGIN_TARGETS: usize = 8;
const DISCOVERY_MIN_TIMEOUT: u32 = 4;

#[derive(Serialize, Clone, Debug, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../app/src/lib/generated/")]
pub struct DiscoveredSite {
    pub url: String,
    pub title: String,
    pub hosts: Vec<String>,
    pub targets: Vec<String>,
    pub domains: Vec<String>,
    /// No live/archive HTML could be read. The result still carries at least
    /// the apex and seed host, plus any passive DNS/CT names that were found.
    pub partial: bool,
    /// Content sources actually used: direct, archive, login, scripts, dns, ct.
    #[serde(default)]
    pub sources: Vec<String>,
    /// Same-site login/signup/account URLs found on the page (without query).
    #[serde(default)]
    pub login_urls: Vec<String>,
}

fn normalize(raw: &str) -> Result<Url, String> {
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
    url.set_fragment(None);
    Ok(url)
}

fn discovery_client(timeout_sec: u32) -> Result<Client, String> {
    discovery_client_with_hops(timeout_sec, None)
}

fn discovery_client_with_hops(
    timeout_sec: u32,
    redirect_hosts: Option<Arc<Mutex<BTreeSet<String>>>>,
) -> Result<Client, String> {
    let secs = timeout_sec.clamp(2, 20) as u64;
    let policy = match redirect_hosts {
        Some(hops) => Policy::custom(move |attempt| {
            if attempt.previous().len() >= 8 {
                attempt.stop()
            } else {
                if let Some(h) = attempt.url().host_str() {
                    let clean = h.to_ascii_lowercase();
                    if !ignored_host(&clean) {
                        if let Ok(mut set) = hops.lock() {
                            set.insert(clean);
                        }
                    }
                }
                attempt.follow()
            }
        }),
        None => Policy::limited(8),
    };
    crate::probe::client_builder(Duration::from_secs(secs))
        .timeout(Duration::from_secs(secs))
        .redirect(policy)
        .build()
        .map_err(|e| e.to_string())
}

struct CompanionBundle {
    hosts: &'static [&'static str],
    targets: &'static [&'static str],
}

/// Known cross-TLD mirrors and CDN hosts for sites that redirect across TLDs
/// (e.g. `.com` -> `.org`) or serve media from sibling domains that cannot be
/// observed while blocked. Only applied when the user explicitly adds that site.
fn companion_bundle(seed_host: &str, apex: &str) -> Option<CompanionBundle> {
    if matches!(
        apex,
        "pornhub.com" | "pornhub.org" | "phncdn.com" | "phprcdn.com"
    ) {
        return Some(CompanionBundle {
            hosts: &[
                "pornhub.com",
                "www.pornhub.com",
                "pornhub.org",
                "rt.pornhub.org",
                "di.phncdn.com",
                "phncdn.com",
                "phprcdn.com",
            ],
            targets: &[
                "https://www.pornhub.com/",
                "https://rt.pornhub.org/",
                "https://di.phncdn.com/",
            ],
        });
    }
    if seed_host == "play.google.com" || apex == "gvt1.com" {
        return Some(CompanionBundle {
            hosts: &[
                "gvt1.com",
                "redirector.gvt1.com",
                "play.googleapis.com",
                "android.clients.google.com",
            ],
            targets: &[
                "https://redirector.gvt1.com/",
                "https://play.googleapis.com/",
            ],
        });
    }
    if seed_host == "photos.google.com" {
        return Some(CompanionBundle {
            hosts: &[
                "photos.google.com",
                "photos.fife.usercontent.google.com",
                "lh3.googleusercontent.com",
                "video-downloads.googleusercontent.com",
            ],
            targets: &[
                "https://photos.fife.usercontent.google.com/",
                "https://lh3.googleusercontent.com/",
                "https://video-downloads.googleusercontent.com/",
            ],
        });
    }
    None
}

async fn read_limited(resp: reqwest::Response, limit: usize) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut body = resp.bytes_stream();
    while let Some(chunk) = body.next().await {
        let bytes = chunk.map_err(|e| e.to_string())?;
        let left = limit.saturating_sub(out.len());
        if left == 0 {
            break;
        }
        if bytes.len() > left {
            out.extend_from_slice(&bytes[..left]);
        } else {
            out.extend_from_slice(&bytes);
        }
    }
    Ok(out)
}

async fn fetch_text(client: &Client, url: &Url, limit: usize) -> Option<(Url, String)> {
    let resp = client.get(url.clone()).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let final_url = resp.url().clone();
    let bytes = read_limited(resp, limit).await.ok()?;
    if bytes.is_empty() {
        return None;
    }
    Some((final_url, String::from_utf8_lossy(&bytes).into_owned()))
}

fn decode_entities(value: &str) -> String {
    value
        .replace("&amp;", "&")
        .replace("&#x2F;", "/")
        .replace("&#47;", "/")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&#124;", "|")
        .replace("&nbsp;", " ")
        .replace("&laquo;", "«")
        .replace("&raquo;", "»")
        .replace("&ndash;", "–")
        .replace("&mdash;", "—")
        .replace("\\/", "/")
}

fn clean_candidate(value: &str) -> Option<String> {
    let mut text = decode_entities(value.trim()).trim().to_string();
    while matches!(text.chars().next(), Some('"' | '\'' | '\\')) {
        text.remove(0);
    }
    while matches!(
        text.chars().last(),
        Some(')' | ']' | ',' | ';' | '"' | '\'' | '\\')
    ) {
        text.pop();
    }
    let text = text.trim().to_string();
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
        // analytics / error reporting
        "google-analytics.com",
        "googletagmanager.com",
        "doubleclick.net",
        "googlesyndication.com",
        "googleadservices.com",
        "adservice.google.com",
        "hotjar.com",
        "sentry.io",
        "segment.io",
        "cloudflareinsights.com",
        "newrelic.com",
        "bugsnag.com",
        "scorecardresearch.com",
        "quantserve.com",
        "moatads.com",
        "adsafeprotected.com",
        // ad networks / popunders
        "trafficjunky.net",
        "trafficjunky.com",
        "exoclick.com",
        "exosrv.com",
        "juicyads.com",
        "adsterra.com",
        "popads.net",
        "propellerads.com",
        "onclickads.net",
        "mgid.com",
        "taboola.com",
        "outbrain.com",
        "criteo.com",
        "criteo.net",
        "adnxs.com",
        "pubmatic.com",
        "rubiconproject.com",
        "openx.net",
        "smartadserver.com",
        "amazon-adsystem.com",
        "flffetre.net",
        "stickyadstv.com",
        "yieldmo.com",
        // rating labels and schema URLs are not network dependencies
        "rtalabel.org",
        "w3.org",
        "schema.org",
    ];
    IGNORED
        .iter()
        .any(|suffix| host == *suffix || host.ends_with(&format!(".{suffix}")))
}

/// Hosts that are login/captcha/SSO dependencies even when a third-party URL
/// appears only once (for example a single Google/Discord sign-in SDK script).
fn auth_or_challenge_host(host: &str) -> bool {
    const SUFFIXES: &[&str] = &[
        "accounts.google.com",
        "accounts.youtube.com",
        "apis.google.com",
        "challenges.cloudflare.com",
        "turnstile.cloudflare.com",
        "hcaptcha.com",
        "recaptcha.net",
        "arkoselabs.com",
        "funcaptcha.com",
        "auth0.com",
        "okta.com",
        "onelogin.com",
        "microsoftonline.com",
        "login.microsoftonline.com",
        "login.live.com",
        "appleid.apple.com",
        "discord.com",
        "discordapp.com",
        "x.com",
        "twitter.com",
        "facebook.com",
        "github.com",
        "gitlab.com",
        "id.twitch.tv",
        "passport.twitch.tv",
        "oauth.telegram.org",
        "telegram.org",
        "steamcommunity.com",
        "accounts.spotify.com",
        "linkedin.com",
        "oauth.vk.com",
        "oauth.yandex.ru",
        "auth.services.adobe.com",
        "adobelogin.com",
    ];
    SUFFIXES
        .iter()
        .any(|suffix| host == *suffix || host.ends_with(&format!(".{suffix}")))
}

fn common_two_part_suffix(host: &str) -> bool {
    const TWO_PART_SUFFIXES: &[&str] = &[
        "co.uk", "org.uk", "ac.uk", "com.au", "net.au", "co.jp", "co.kr", "com.br", "com.cn",
        "com.tw", "com.tr", "com.mx", "com.ar", "com.sg", "com.hk", "co.in", "co.nz", "co.za",
        "com.ua", "co.il",
    ];
    TWO_PART_SUFFIXES.contains(&host)
}

fn shared_hosting_suffix(host: &str) -> Option<&'static str> {
    const SUFFIXES: &[&str] = &[
        "github.io",
        "gitlab.io",
        "pages.dev",
        "workers.dev",
        "vercel.app",
        "netlify.app",
        "herokuapp.com",
        "appspot.com",
        "blogspot.com",
        "wordpress.com",
        "wixsite.com",
        "myshopify.com",
        "webflow.io",
        "squarespace.com",
        "cloudfront.net",
        "s3.amazonaws.com",
    ];
    SUFFIXES.iter().copied().find(|suffix| {
        let with_dot = format!(".{suffix}");
        host.len() > with_dot.len() && host.ends_with(&with_dot)
    })
}

/// The registrable domain (eTLD+1 approximation). Shared hosting/CDN suffixes
/// keep the tenant label so `foo.github.io` never widens to all of github.io.
fn registrable_domain(host: &str) -> String {
    let host = host.trim_end_matches('.').to_ascii_lowercase();
    if host.is_empty() {
        return host;
    }
    if host.parse::<IpAddr>().is_ok() {
        return host;
    }
    if let Some(suffix) = shared_hosting_suffix(&host) {
        let prefix = &host[..host.len() - suffix.len() - 1];
        if let Some(label) = prefix.rsplit('.').next().filter(|l| !l.is_empty()) {
            return format!("{label}.{suffix}");
        }
        return suffix.to_string();
    }
    let labels: Vec<&str> = host.split('.').filter(|s| !s.is_empty()).collect();
    if labels.len() < 3 {
        return host;
    }
    let tail2 = format!("{}.{}", labels[labels.len() - 2], labels[labels.len() - 1]);
    let take = if common_two_part_suffix(&tail2) { 3 } else { 2 };
    if labels.len() <= take {
        return host;
    }
    labels[labels.len() - take..].join(".")
}

/// External platforms where broadening to the whole registrable domain would
/// swallow unrelated services (for example all of Google). Keep exact hosts.
fn broad_external_domain(host: &str) -> String {
    let base = registrable_domain(host);
    const PLATFORMS: &[&str] = &[
        "google.com",
        "googleapis.com",
        "gstatic.com",
        "youtube.com",
        "googlevideo.com",
        "googleusercontent.com",
        "facebook.com",
        "fbcdn.net",
        "instagram.com",
        "x.com",
        "twitter.com",
        "discord.com",
        "discordapp.com",
        "discord.gg",
        "microsoft.com",
        "live.com",
        "office.com",
        "apple.com",
        "icloud.com",
        "amazon.com",
        "amazonaws.com",
        "cloudflare.com",
        "akamai.net",
        "akamaized.net",
        "fastly.net",
        "github.com",
        "githubusercontent.com",
        "gitlab.com",
        "jsdelivr.net",
        "unpkg.com",
    ];
    if PLATFORMS.contains(&base.as_str()) || shared_hosting_suffix(host).is_some() {
        host.to_string()
    } else {
        base
    }
}

fn normalize_host(raw: &str) -> Option<String> {
    let host = raw.trim().trim_end_matches('.').to_ascii_lowercase();
    if host.is_empty() || host.len() > 253 || !host.contains('.') {
        return None;
    }
    if host.parse::<IpAddr>().is_ok() {
        return None;
    }
    if !host
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
    {
        return None;
    }
    let labels: Vec<&str> = host.split('.').collect();
    if labels
        .iter()
        .any(|l| l.is_empty() || l.len() > 63 || l.starts_with('-') || l.ends_with('-'))
    {
        return None;
    }
    Some(host)
}

fn same_site(host: &str, apex: &str) -> bool {
    host == apex || host.ends_with(&format!(".{apex}"))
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
    if host.is_empty() {
        return None;
    }
    url.set_fragment(None);
    Some(url)
}

fn strip_query(url: &Url) -> Url {
    let mut clean = url.clone();
    clean.set_query(None);
    clean.set_fragment(None);
    clean
}

fn login_path(path: &str) -> bool {
    let p = path.to_ascii_lowercase();
    let mut segments = p.split('/').filter(|s| !s.is_empty()).peekable();
    if segments.peek().is_none() {
        return false;
    }
    let segments: Vec<&str> = segments.collect();
    if segments
        .iter()
        .any(|s| s.contains("logout") || s.contains("signout") || s.contains("sign-out"))
    {
        return false;
    }
    const EXACT: &[&str] = &[
        "login",
        "signin",
        "sign-in",
        "sign_in",
        "signup",
        "sign-up",
        "sign_up",
        "register",
        "registration",
        "account",
        "accounts",
        "authenticate",
        "authentication",
        "oauth",
        "oauth2",
        "authorize",
        "sso",
        "auth",
        "session",
        "sessions",
        "forgot",
        "reset-password",
        "reset_password",
    ];
    const PREFIXES: &[&str] = &[
        "login.",
        "login_",
        "login-",
        "signin.",
        "signin_",
        "signin-",
        "signup.",
        "signup_",
        "signup-",
        "sign_up",
        "wp-login",
        "oauth2",
        "authorize",
    ];
    segments
        .iter()
        .any(|seg| EXACT.contains(seg) || PREFIXES.iter().any(|prefix| seg.starts_with(prefix)))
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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ResourceKind {
    Script,
    High,
    Low,
}

#[derive(Default)]
struct PageScan {
    resources: Vec<(ResourceKind, Url)>,
    scripts: Vec<Url>,
    login_candidates: Vec<Url>,
    host_hits: BTreeMap<String, usize>,
    high_hosts: BTreeSet<String>,
}

impl PageScan {
    fn add_resource(&mut self, kind: ResourceKind, url: Url, apex: &str) {
        let Some(host) = url.host_str().map(|h| h.to_ascii_lowercase()) else {
            return;
        };
        if ignored_host(&host) {
            return;
        }
        if host.parse::<IpAddr>().is_err() {
            *self.host_hits.entry(host.clone()).or_insert(0) += 1;
            if kind != ResourceKind::Low || same_site(&host, apex) || auth_or_challenge_host(&host)
            {
                self.high_hosts.insert(host.clone());
            }
        }
        if kind == ResourceKind::Script {
            self.scripts.push(url.clone());
        }
        self.resources.push((kind, url));
    }

    fn add_inline_host(&mut self, url: &Url, apex: &str) {
        let Some(host) = url.host_str().map(|h| h.to_ascii_lowercase()) else {
            return;
        };
        if ignored_host(&host) {
            return;
        }
        if same_site(&host, apex) {
            // Inline JS often contains locale/share links. Keep the hit count
            // (for a login-related subdomain name), but do not mark every
            // regional alias as a high-signal target host.
            *self.host_hits.entry(host).or_insert(0) += 1;
        } else if auth_or_challenge_host(&host) {
            *self.host_hits.entry(host.clone()).or_insert(0) += 1;
            self.high_hosts.insert(host);
        }
    }

    fn merge(&mut self, other: PageScan) {
        self.resources.extend(other.resources);
        self.scripts.extend(other.scripts);
        for url in other.login_candidates {
            if !self
                .login_candidates
                .iter()
                .any(|u| u.as_str() == url.as_str())
            {
                self.login_candidates.push(url);
            }
        }
        for (host, n) in other.host_hits {
            *self.host_hits.entry(host).or_insert(0) += n;
        }
        self.high_hosts.extend(other.high_hosts);
    }
}

fn detect_sso_hosts(html_lower: &str, scan: &mut PageScan) {
    let mut push = |host: &str| {
        if let Some(host) = normalize_host(host) {
            if !ignored_host(&host) {
                scan.host_hits.entry(host.clone()).or_insert(1);
                scan.high_hosts.insert(host);
            }
        }
    };
    if html_lower.contains("accounts.google.com")
        || html_lower.contains("ssogoogle")
        || html_lower.contains("google_signin")
        || html_lower.contains("google signin")
        || html_lower.contains("gsi/client")
    {
        push("accounts.google.com");
        push("apis.google.com");
    }
    if html_lower.contains("ssodiscord")
        || html_lower.contains("discord.com/oauth")
        || html_lower.contains("discord.com/api/oauth")
        || html_lower.contains("discordapp.com/oauth")
    {
        push("discord.com");
    }
    if html_lower.contains("ssoxsignin")
        || html_lower.contains("x.com/i/oauth")
        || html_lower.contains("twitter.com/i/oauth")
        || html_lower.contains("api.twitter.com/oauth")
    {
        push("x.com");
    }
    if html_lower.contains("ssofacebook")
        || html_lower.contains("connect.facebook.net")
        || html_lower.contains("facebook.com/v")
    {
        push("facebook.com");
    }
    if html_lower.contains("appleid.apple.com") || html_lower.contains("apple_signin") {
        push("appleid.apple.com");
    }
    // Third-party identity SDKs/widgets often never appear as a plain <a href>:
    // MSAL, Azure AD, Telegram Login and Twitch/Steam OAuth load from scripts.
    if html_lower.contains("login.microsoftonline.com")
        || html_lower.contains("login.live.com")
        || html_lower.contains("msal-browser")
        || html_lower.contains("msal.min.js")
        || html_lower.contains("msal.js")
        || html_lower.contains("msauth")
    {
        push("login.microsoftonline.com");
        push("login.live.com");
    }
    if html_lower.contains("github.com/login/oauth") || html_lower.contains("github.com/apps/") {
        push("github.com");
    }
    if html_lower.contains("gitlab.com/oauth") {
        push("gitlab.com");
    }
    if html_lower.contains("oauth.telegram.org")
        || html_lower.contains("telegram-widget.js")
        || html_lower.contains("telegram-login")
    {
        push("oauth.telegram.org");
        push("telegram.org");
    }
    if html_lower.contains("steamcommunity.com/openid")
        || html_lower.contains("steampowered.com/openid")
    {
        push("steamcommunity.com");
    }
    if html_lower.contains("id.twitch.tv/oauth2") || html_lower.contains("passport.twitch.tv") {
        push("id.twitch.tv");
        push("passport.twitch.tv");
    }
    if html_lower.contains("accounts.spotify.com") {
        push("accounts.spotify.com");
    }
    if html_lower.contains("patreon.com/oauth") {
        push("patreon.com");
    }
    if html_lower.contains("linkedin.com/oauth") {
        push("linkedin.com");
    }
    if html_lower.contains("oauth.vk.com") {
        push("oauth.vk.com");
    }
    if html_lower.contains("oauth.yandex.ru") {
        push("oauth.yandex.ru");
    }
    for marker in [
        ("challenges.cloudflare.com", "challenges.cloudflare.com"),
        ("hcaptcha.com", "hcaptcha.com"),
        ("recaptcha.net", "recaptcha.net"),
        ("google.com/recaptcha", "www.google.com"),
        ("arkoselabs.com", "arkoselabs.com"),
        ("funcaptcha.com", "funcaptcha.com"),
    ] {
        if html_lower.contains(marker.0) {
            push(marker.1);
        }
    }
}

fn scan_html(base: &Url, html: &str, apex: &str, collect_logins: bool) -> PageScan {
    let mut scan = PageScan::default();
    let tag_re = Regex::new(
        r"(?is)<(script|link|img|source|video|audio|iframe|embed|object|form|input)\b[^>]*>",
    )
    .expect("tag regex");
    let attr_re = Regex::new(
        r#"(?is)\b(src|href|poster|data-src|data-url|data-original|action|srcset)\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]+))"#,
    )
    .expect("attr regex");
    let anchor_re =
        Regex::new(r#"(?is)<a\b[^>]*\bhref\s*=\s*(?:"([^"]*)"|'([^']*)'|([^\s>]+))[^>]*>"#)
            .expect("anchor regex");
    let css_re = Regex::new(r#"(?is)url\(\s*['"]?([^'")\s]+)"#).expect("css url regex");

    for caps in tag_re.captures_iter(html) {
        let full = &caps[0];
        let tag = caps[1].to_ascii_lowercase();
        if tag == "link" {
            let lower = full.to_ascii_lowercase();
            if [
                "canonical",
                "alternate",
                "dns-prefetch",
                "preconnect",
                "author",
                "publisher",
                "amphtml",
            ]
            .iter()
            .any(|rel| {
                lower.contains(&format!("rel=\"{rel}\""))
                    || lower.contains(&format!("rel='{rel}'"))
                    || lower.contains(&format!("rel={rel}"))
            }) {
                continue;
            }
        }
        for attr in attr_re.captures_iter(full) {
            let name = attr[1].to_ascii_lowercase();
            let raw = attr
                .get(2)
                .or_else(|| attr.get(3))
                .or_else(|| attr.get(4))
                .map(|m| m.as_str())
                .unwrap_or_default();
            let candidates: Vec<&str> = if name == "srcset" {
                raw.split(',')
                    .filter_map(|p| p.split_whitespace().next())
                    .collect()
            } else {
                vec![raw]
            };
            for raw in candidates {
                let Some(url) = resolve(base, raw) else {
                    continue;
                };
                if collect_logins
                    && tag == "form"
                    && name == "action"
                    && login_path(url.path())
                    && url
                        .host_str()
                        .map(|h| same_site(&h.to_ascii_lowercase(), apex))
                        .unwrap_or(false)
                {
                    let clean = strip_query(&url);
                    if !scan
                        .login_candidates
                        .iter()
                        .any(|u| u.as_str() == clean.as_str())
                    {
                        scan.login_candidates.push(clean);
                    }
                }
                let kind = match (tag.as_str(), name.as_str()) {
                    ("script", "src") => ResourceKind::Script,
                    ("script", _) => ResourceKind::Low,
                    ("form", "action")
                    | ("iframe", "src")
                    | ("embed", "src")
                    | ("object", "data") => ResourceKind::High,
                    ("link", _) => ResourceKind::High,
                    ("img", "src" | "srcset" | "data-src") => ResourceKind::Low,
                    _ => ResourceKind::Low,
                };
                scan.add_resource(kind, url, apex);
            }
        }
    }

    for caps in css_re.captures_iter(html) {
        if let Some(url) = resolve(base, &caps[1]) {
            scan.add_resource(ResourceKind::Low, url, apex);
        }
    }

    let script_body_re =
        Regex::new(r"(?is)<script\b[^>]*>(.*?)</script>").expect("script body regex");
    let abs_re = Regex::new(r#"(?i)https?://[^\s"'<>\\]+"#).expect("absolute url regex");
    let escaped_re = Regex::new(r#"(?i)https?:\\/\\/[^\s"'<>]+"#).expect("escaped url regex");
    for caps in script_body_re.captures_iter(html) {
        let body = &caps[1];
        for m in abs_re.find_iter(body).chain(escaped_re.find_iter(body)) {
            let raw = m.as_str().replace("\\/", "/");
            if let Some(url) = resolve(base, &raw) {
                scan.add_inline_host(&url, apex);
            }
        }
    }

    if collect_logins {
        for caps in anchor_re.captures_iter(html) {
            let raw = caps
                .get(1)
                .or_else(|| caps.get(2))
                .or_else(|| caps.get(3))
                .map(|m| m.as_str())
                .unwrap_or_default();
            if let Some(url) = resolve(base, raw) {
                let login = login_path(url.path());
                if !login {
                    continue;
                }
                let Some(host) = url.host_str().map(|h| h.to_ascii_lowercase()) else {
                    continue;
                };
                if same_site(&host, apex) {
                    let clean = strip_query(&url);
                    if !scan
                        .login_candidates
                        .iter()
                        .any(|u| u.as_str() == clean.as_str())
                    {
                        scan.login_candidates.push(clean);
                    }
                } else if auth_or_challenge_host(&host) || !ignored_host(&host) {
                    // External OAuth link: remember the provider host, never probe
                    // it as a login page (its URL carries one-time query params).
                    scan.host_hits.entry(host.clone()).or_insert(1);
                    scan.high_hosts.insert(host);
                }
            }
        }
    }

    detect_sso_hosts(&html.to_ascii_lowercase(), &mut scan);
    scan
}

fn scan_script_text(text: &str, apex: &str, scan: &mut PageScan) {
    let abs_re = Regex::new(r#"(?i)https?://[^\s"'<>\\]+"#).expect("absolute url regex");
    let escaped_re = Regex::new(r#"(?i)https?:\\/\\/[^\s"'<>]+"#).expect("escaped url regex");
    for m in abs_re.find_iter(text).chain(escaped_re.find_iter(text)) {
        let raw = m.as_str().replace("\\/", "/");
        let Ok(url) = Url::parse(&raw) else {
            continue;
        };
        let Some(host) = url.host_str().map(|h| h.to_ascii_lowercase()) else {
            continue;
        };
        if ignored_host(&host) {
            continue;
        }
        if same_site(&host, apex) {
            *scan.host_hits.entry(host).or_insert(0) += 1;
        } else if auth_or_challenge_host(&host) {
            *scan.host_hits.entry(host.clone()).or_insert(0) += 1;
            scan.high_hosts.insert(host);
        }
    }
}

fn candidate_urls(start: &Url) -> Vec<Url> {
    let host = start.host_str().unwrap_or_default().to_ascii_lowercase();
    let apex = registrable_domain(&host);
    let mut out = vec![start.clone()];
    let mut push = |url: Url| {
        if !out.iter().any(|u| u.as_str() == url.as_str()) {
            out.push(url);
        }
    };
    let alt_host = if let Some(stripped) = host.strip_prefix("www.") {
        stripped.to_string()
    } else if host != format!("www.{host}") {
        format!("www.{host}")
    } else {
        String::new()
    };
    if !alt_host.is_empty() {
        if let Ok(u) = Url::parse(&format!("https://{alt_host}/")) {
            push(u);
        }
    }
    if apex != host {
        if let Ok(u) = Url::parse(&format!("https://{apex}/")) {
            push(u);
        }
    }
    if apex != format!("www.{apex}") {
        if let Ok(u) = Url::parse(&format!("https://www.{apex}/")) {
            push(u);
        }
    }
    out.truncate(4);
    out
}

async fn fetch_first_direct(
    client: &Client,
    candidates: &[Url],
    limit: usize,
) -> Option<(Url, String)> {
    let futs = candidates.iter().cloned().map(|url| {
        let client = client.clone();
        async move {
            let (final_url, text) = fetch_text(&client, &url, limit).await?;
            Some((url, final_url, text))
        }
    });
    let mut stream = stream::iter(futs).buffer_unordered(candidates.len().max(1));
    while let Some(item) = stream.next().await {
        if let Some((_requested, final_url, text)) = item {
            return Some((final_url, text));
        }
    }
    None
}

async fn archive_snapshot_meta(client: &Client, url: &Url) -> Option<String> {
    let mut api = Url::parse("https://archive.org/wayback/available").ok()?;
    api.query_pairs_mut().append_pair("url", url.as_str());
    let resp = tokio::time::timeout(Duration::from_secs(5), client.get(api).send())
        .await
        .ok()?
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let value: Value = tokio::time::timeout(Duration::from_secs(4), resp.json())
        .await
        .ok()?
        .ok()?;
    let closest = &value["archived_snapshots"]["closest"];
    if closest["available"].as_bool() != Some(true) || closest["status"].as_str() != Some("200") {
        return None;
    }
    let ts = closest["timestamp"].as_str()?;
    if ts.len() < 4 || !ts.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    Some(ts.to_string())
}

/// Fetch the newest raw Wayback snapshot for one URL. Returns the original URL
/// as the base (not web.archive.org) so relative links resolve to the site.
async fn fetch_archive_one(client: &Client, url: &Url, limit: usize) -> Option<(Url, String)> {
    let ts = archive_snapshot_meta(client, url).await?;
    let raw = format!("https://web.archive.org/web/{ts}id_/{}", url.as_str());
    let raw_url = Url::parse(&raw).ok()?;
    let resp = client.get(raw_url).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let bytes = read_limited(resp, limit).await.ok()?;
    if bytes.is_empty() {
        return None;
    }
    Some((url.clone(), String::from_utf8_lossy(&bytes).into_owned()))
}

async fn fetch_first_archive(
    client: &Client,
    candidates: &[Url],
    limit: usize,
) -> Option<(Url, String)> {
    let futs = candidates.iter().cloned().map(|url| {
        let client = client.clone();
        async move { fetch_archive_one(&client, &url, limit).await }
    });
    let mut stream = stream::iter(futs).buffer_unordered(2);
    while let Some(item) = stream.next().await {
        if item.is_some() {
            return item;
        }
    }
    None
}

async fn fetch_secondary(
    quick_direct: &Client,
    archive: &Client,
    url: &Url,
    limit: usize,
    prefer_archive: bool,
) -> Option<(Url, String)> {
    if prefer_archive {
        if let Some(item) = fetch_archive_one(archive, url, limit).await {
            return Some(item);
        }
        return fetch_text(quick_direct, url, limit).await;
    }
    if let Some(item) = fetch_text(quick_direct, url, limit).await {
        return Some(item);
    }
    fetch_archive_one(archive, url, limit).await
}

async fn passive_name_api(client: &Client, apex: &str) -> (Vec<String>, bool, bool) {
    let mut hackertarget = Vec::new();
    let mut certspotter = Vec::new();
    let mut got_dns = false;
    let mut got_ct = false;

    let mut ht_url = match Url::parse("https://api.hackertarget.com/hostsearch/") {
        Ok(u) => u,
        Err(_) => return (hackertarget, false, false),
    };
    ht_url.query_pairs_mut().append_pair("q", apex);
    let ht_fut = async {
        let resp = client.get(ht_url).send().await.ok()?;
        if !resp.status().is_success() {
            return None;
        }
        let bytes = read_limited(resp, API_LIMIT).await.ok()?;
        Some(String::from_utf8_lossy(&bytes).into_owned())
    };

    let mut cs_url = match Url::parse("https://api.certspotter.com/v1/issuances") {
        Ok(u) => u,
        Err(_) => return (hackertarget, false, false),
    };
    cs_url
        .query_pairs_mut()
        .append_pair("domain", apex)
        .append_pair("include_subdomains", "true")
        .append_pair("expand", "dns_names");
    let cs_fut = async {
        let resp = client.get(cs_url).send().await.ok()?;
        if !resp.status().is_success() {
            return None;
        }
        let bytes = read_limited(resp, API_LIMIT).await.ok()?;
        serde_json::from_slice::<Value>(&bytes).ok()
    };
    let (ht, cs) = tokio::join!(ht_fut, cs_fut);

    if let Some(text) = ht {
        if !text.trim_start().starts_with('<') && !text.to_ascii_lowercase().contains("error") {
            for line in text.lines() {
                let Some(host) = line.split(',').next().and_then(normalize_host) else {
                    continue;
                };
                if same_site(&host, apex) && !hackertarget.contains(&host) {
                    hackertarget.push(host);
                }
            }
            if !hackertarget.is_empty() {
                got_dns = true;
            }
        }
    }
    if let Some(value) = cs {
        if let Some(items) = value.as_array() {
            for item in items {
                let Some(names) = item.get("dns_names").and_then(|v| v.as_array()) else {
                    continue;
                };
                for name in names {
                    let Some(raw) = name.as_str() else {
                        continue;
                    };
                    let raw = raw.trim().trim_start_matches("*.");
                    let Some(host) = normalize_host(raw) else {
                        continue;
                    };
                    if same_site(&host, apex) && !certspotter.contains(&host) {
                        certspotter.push(host);
                    }
                }
            }
            if !certspotter.is_empty() {
                got_ct = true;
            }
        }
    }
    hackertarget.sort();
    hackertarget.truncate(MAX_HOSTS);
    certspotter.sort();
    certspotter.truncate(MAX_HOSTS);
    (
        certspotter.into_iter().chain(hackertarget).collect(),
        got_dns,
        got_ct,
    )
}

fn host_priority(host: &str, seed_host: &str, apex: &str) -> u8 {
    if host == seed_host {
        0
    } else if host == apex {
        1
    } else if host == format!("www.{apex}") {
        2
    } else if auth_or_challenge_host(host) {
        3
    } else if [
        "login", "signin", "sign-in", "signup", "account", "auth", "sso", "oauth", "passport",
        "identity", "secure", "checkout", "pay",
    ]
    .iter()
    .any(|k| host.contains(k))
    {
        4
    } else if same_site(host, apex) {
        5
    } else {
        6
    }
}

/// Fetch a site and return the URLs worth probing plus the domains a service
/// profile should cover.
pub async fn discover(raw: &str, timeout_sec: u32) -> Result<DiscoveredSite, String> {
    let start = normalize(raw)?;
    let seed_host = start.host_str().unwrap_or_default().to_ascii_lowercase();
    let apex = registrable_domain(&seed_host);
    let timeout = timeout_sec.max(DISCOVERY_MIN_TIMEOUT);

    let redirect_hosts: Arc<Mutex<BTreeSet<String>>> = Arc::new(Mutex::new(BTreeSet::new()));
    let direct = discovery_client_with_hops(timeout, Some(redirect_hosts.clone()))?;
    let quick = discovery_client_with_hops(4, Some(redirect_hosts.clone()))?;
    let archive = discovery_client(18)?;
    let candidates = candidate_urls(&start);

    // Direct and archive run concurrently. A reachable direct page wins
    // immediately; if the ISP blocks it, the Wayback snapshot can finish
    // before the direct timeout (or while other candidates are still trying).
    let direct_fut = fetch_first_direct(&direct, &candidates, HTML_LIMIT);
    tokio::pin!(direct_fut);
    let archive_fut = fetch_first_archive(&archive, &candidates, HTML_LIMIT);
    tokio::pin!(archive_fut);
    let primary: Option<(Url, String, &'static str)> = tokio::select! {
        direct_res = &mut direct_fut => {
            match direct_res {
                Some((final_url, html)) => Some((final_url, html, "direct")),
                None => archive_fut.await.map(|(u, h)| (u, h, "archive")),
            }
        }
        archive_res = &mut archive_fut => {
            match direct_fut.await {
                Some((final_url, html)) => Some((final_url, html, "direct")),
                None => archive_res.map(|(u, h)| (u, h, "archive")),
            }
        }
    };

    let mut sources: Vec<String> = Vec::new();
    let mut hosts_extra: BTreeSet<String> = BTreeSet::new();
    let mut all_login_urls: Vec<String> = Vec::new();
    let mut scan = PageScan::default();
    let mut title = String::new();
    let mut result_url = start.to_string();
    let mut partial = true;
    let has_primary = primary.is_some();
    let mut login_urls: Vec<String> = Vec::new();

    if let Some((final_url, html, source)) = primary {
        partial = false;
        sources.push(source.to_string());
        let base = if source == "archive" {
            start.clone()
        } else {
            result_url = final_url.to_string();
            // Cross-TLD landing host (e.g. www.pornhub.com -> rt.pornhub.org) must
            // enter the discovered domains even if all links inside the HTML are relative.
            if let Some(h) = final_url.host_str().map(|s| s.to_ascii_lowercase()) {
                if !same_site(&h, &apex) && !ignored_host(&h) {
                    *scan.host_hits.entry(h.clone()).or_insert(0) += 1;
                    scan.high_hosts.insert(h);
                }
            }
            final_url.clone()
        };
        title = title_of(&html);
        let root_scan = scan_html(&base, &html, &apex, true);
        login_urls = root_scan
            .login_candidates
            .iter()
            .take(MAX_LOGIN_TARGETS)
            .map(|u| u.to_string())
            .collect();
        scan.merge(root_scan);

        // Follow same-site login/signup pages to catch SSO/captcha hosts that
        // only appear there. They are fetched from archive first if the root
        // itself was blocked; direct quick requests are still tried otherwise.
        let login_fetch_urls: Vec<Url> = scan
            .login_candidates
            .iter()
            .take(MAX_LOGIN_PAGES)
            .cloned()
            .collect();
        let prefer_archive = source == "archive";
        let login_results: Vec<Option<(Url, String)>> =
            stream::iter(login_fetch_urls)
                .map(|url| {
                    let quick = quick.clone();
                    let archive = archive.clone();
                    async move {
                        fetch_secondary(&quick, &archive, &url, HTML_LIMIT, prefer_archive).await
                    }
                })
                .buffer_unordered(MAX_LOGIN_PAGES.max(1))
                .collect()
                .await;
        let mut got_login = false;
        for (login_base, login_html) in login_results.into_iter().flatten() {
            got_login = true;
            let page_scan = scan_html(&login_base, &login_html, &apex, false);
            scan.merge(page_scan);
        }
        if got_login {
            sources.push("login".to_string());
        }

        // Fetch scripts referenced by the root/login HTML. Same-origin/CDN
        // scripts often contain API and auth endpoint hostnames.
        let mut scripts: Vec<Url> = Vec::new();
        for url in &scan.scripts {
            if !scripts.iter().any(|u| u.as_str() == url.as_str()) {
                scripts.push(url.clone());
            }
        }
        // Prefer same-site and same-CDN scripts over third-party widgets.
        scripts.sort_by_key(|u| {
            let host = u.host_str().unwrap_or_default().to_ascii_lowercase();
            if same_site(&host, &apex) {
                0
            } else if registrable_domain(&host) == apex {
                1
            } else if ignored_host(&host) {
                3
            } else {
                2
            }
        });
        scripts.truncate(MAX_SCRIPTS);
        // For an archived (blocked) page, resource-tag domains, SSO markers
        // and login-page resources already carry the cross-domain signal. Do
        // not spend more timeout seconds trying blocked CDN scripts; a live
        // page still fetches its scripts to catch API/auth endpoints in JS.
        let scripts: Vec<Url> = if source == "archive" {
            Vec::new()
        } else {
            scripts
        };
        let script_results: Vec<Option<String>> = stream::iter(scripts)
            .map(|url| {
                let quick = quick.clone();
                let archive = archive.clone();
                async move {
                    fetch_secondary(&quick, &archive, &url, SCRIPT_LIMIT, false)
                        .await
                        .map(|(_, text)| text)
                }
            })
            .buffer_unordered(4)
            .collect()
            .await;
        let mut got_scripts = false;
        for text in script_results.into_iter().flatten() {
            got_scripts = true;
            scan_script_text(&text, &apex, &mut scan);
        }
        if got_scripts {
            sources.push("scripts".to_string());
        }
    }

    // Passive DNS/CT enrichment when the page could not be read, or when the
    // readable page yielded almost nothing beyond its own host (JS-only app).
    let content_hosts = scan
        .host_hits
        .keys()
        .filter(|h| !same_site(h, &apex))
        .count();
    if !has_primary || content_hosts == 0 {
        let passive_client = discovery_client(8)?;
        let (names, got_dns, got_ct) = passive_name_api(&passive_client, &apex).await;
        for host in names {
            hosts_extra.insert(host);
        }
        if got_dns {
            sources.push("dns".to_string());
        }
        if got_ct {
            sources.push("ct".to_string());
        }
    }
    // Always include the site itself plus any login pages found.
    hosts_extra.insert(seed_host.clone());
    hosts_extra.insert(apex.clone());
    if apex != seed_host {
        hosts_extra.insert(seed_host.clone());
    }

    // Include hosts seen in 3xx Location headers even when the redirected host
    // itself timed out (common when only the landing domain is bypassed).
    if let Ok(hops) = redirect_hosts.lock() {
        for h in hops.iter() {
            if let Some(clean) = normalize_host(h) {
                if !ignored_host(&clean) {
                    hosts_extra.insert(clean.clone());
                    if !same_site(&clean, &apex) {
                        *scan.host_hits.entry(clean.clone()).or_insert(0) += 1;
                        scan.high_hosts.insert(clean);
                    }
                }
            }
        }
    }

    // Enrich sites with known cross-TLD mirrors/CDNs when the user explicitly adds them.
    let companion = companion_bundle(&seed_host, &apex);
    if let Some(ref bundle) = companion {
        for h in bundle.hosts {
            if let Some(clean) = normalize_host(h) {
                hosts_extra.insert(clean.clone());
                if !same_site(&clean, &apex) {
                    *scan.host_hits.entry(clean.clone()).or_insert(0) += 1;
                    scan.high_hosts.insert(clean);
                }
            }
        }
    }

    let mut hosts: Vec<String> = Vec::new();
    let mut push_host = |host: String| {
        if hosts.len() < MAX_HOSTS
            && normalize_host(&host).is_some()
            && !hosts.iter().any(|h| h == &host)
        {
            hosts.push(host);
        }
    };

    // Own-site hosts first: seed, apex, www, login-related own hosts.
    let mut own_candidates: Vec<String> = hosts_extra
        .iter()
        .filter(|h| same_site(h, &apex))
        .cloned()
        .collect();
    for host in scan.host_hits.keys() {
        if same_site(host, &apex)
            && (scan.high_hosts.contains(host) || host_priority(host, &seed_host, &apex) <= 4)
        {
            own_candidates.push(host.clone());
        }
    }
    own_candidates.sort_by_key(|h| (host_priority(h, &seed_host, &apex), h.clone()));
    for host in own_candidates {
        push_host(host);
    }

    // External hosts: high-signal resources (scripts/styles/iframes/forms and
    // auth/captcha), then repeated image/CDN hosts. Single tracking images and
    // navigation-only domains never enter this list.
    let mut external: Vec<(usize, String)> = scan
        .host_hits
        .iter()
        .filter(|(h, _)| !same_site(h, &apex) && !ignored_host(h))
        .filter(|(h, hits)| {
            scan.high_hosts.contains(*h) || auth_or_challenge_host(h) || **hits >= 2
        })
        .map(|(h, hits)| (*hits, h.clone()))
        .collect();
    external.sort_by(|a, b| {
        let pa = host_priority(&a.1, &seed_host, &apex);
        let pb = host_priority(&b.1, &seed_host, &apex);
        pa.cmp(&pb)
            .then_with(|| b.0.cmp(&a.0))
            .then_with(|| a.1.cmp(&b.1))
    });
    for (_, host) in external {
        push_host(host);
    }
    // Ensure www/apex are present even for archive or passive-only results.
    if !hosts.iter().any(|h| h == &apex) {
        hosts.push(apex.clone());
    }
    if host_priority(&format!("www.{apex}"), &seed_host, &apex) <= 3
        && !hosts.iter().any(|h| h == &format!("www.{apex}"))
    {
        hosts.push(format!("www.{apex}"));
    }

    let mut domain_set: BTreeSet<String> = BTreeSet::new();
    for host in &hosts {
        if same_site(host, &apex) {
            domain_set.insert(apex.clone());
        } else if !ignored_host(host) {
            domain_set.insert(broad_external_domain(host));
        }
    }
    domain_set.insert(apex.clone());
    let mut domains: Vec<String> = domain_set.into_iter().collect();
    domains.sort_by_key(|d| {
        if d == &apex {
            0
        } else if d == &seed_host {
            1
        } else {
            2
        }
    });
    domains.truncate(MAX_DOMAINS);

    // Login URLs: include root-discovered ones plus any same-site login URLs
    // reached from the login pages. Strip historical redirect/query tokens.
    for url in &scan.login_candidates {
        let Some(host) = url.host_str().map(|h| h.to_ascii_lowercase()) else {
            continue;
        };
        if !same_site(&host, &apex) {
            continue;
        }
        let clean = strip_query(url).to_string();
        if !all_login_urls.iter().any(|u| u == &clean) {
            all_login_urls.push(clean);
        }
    }
    all_login_urls.truncate(MAX_LOGIN_TARGETS);
    let _ = &mut login_urls;

    // Probe targets: main page, login pages, own roots and resources, then the
    // most useful external resources (not every image).
    let mut targets: Vec<String> = Vec::new();
    let mut push_target = |raw: String| {
        if targets.len() >= MAX_TARGETS {
            return;
        }
        let Ok(url) = Url::parse(&raw) else {
            return;
        };
        if !matches!(url.scheme(), "http" | "https") {
            return;
        }
        if ignored_host(url.host_str().unwrap_or_default()) {
            return;
        }
        let clean = url.to_string();
        if !targets.iter().any(|t| t == &clean) {
            targets.push(clean);
        }
    };
    if let Some(ref bundle) = companion {
        for url in bundle.targets {
            push_target((*url).to_string());
        }
    }
    push_target(result_url.clone());
    push_target(start.to_string());
    for login in &all_login_urls {
        push_target(login.clone());
    }
    // Same-site roots (seed, apex, www, login subdomains).
    for host in &hosts {
        if !same_site(host, &apex) {
            continue;
        }
        if let Ok(url) = Url::parse(&format!("https://{host}/")) {
            push_target(url.to_string());
        }
    }
    // Same-site/high-signal resource URLs (scripts/styles/forms and CDN assets)
    // in discovery order, capped by the global target limit.
    for (kind, url) in &scan.resources {
        if *kind == ResourceKind::Low && !same_site(url.host_str().unwrap_or_default(), &apex) {
            continue;
        }
        push_target(url.to_string());
    }
    // Roots/representative resources of external dependency hosts.
    for host in &hosts {
        if same_site(host, &apex) {
            continue;
        }
        let first = scan
            .resources
            .iter()
            .find(|(_, u)| {
                u.host_str()
                    .map(|h| h.eq_ignore_ascii_case(host))
                    .unwrap_or(false)
            })
            .map(|(_, u)| u.to_string());
        if let Some(url) = first {
            push_target(url);
        } else {
            push_target(format!("https://{host}/"));
        }
    }
    // Passive-only discovered names get root targets in priority order.
    if partial {
        for host in &hosts {
            push_target(format!("https://{host}/"));
        }
    }
    targets.truncate(MAX_TARGETS);

    // If login pages were found in root HTML, result login_urls carry them;
    // otherwise scan candidates already normalized above.
    let login_urls = all_login_urls;

    // Dedup sources in stable order.
    let mut seen_sources = BTreeSet::new();
    sources.retain(|s| seen_sources.insert(s.clone()));

    Ok(DiscoveredSite {
        url: result_url,
        title,
        hosts,
        targets,
        domains,
        partial,
        sources,
        login_urls,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host_of;

    #[test]
    fn resolves_relative_resources_and_skips_navigation_ads() {
        let base = Url::parse("https://example.com/page").unwrap();
        let html = r#"
          <link rel="stylesheet" href="/app.css">
          <link rel="alternate" hreflang="de" href="https://de.example.com/">
          <link rel="preconnect" href="https://ads.trafficjunky.net">
          <script src="https://cdn.example.net/sdk.js"></script>
          <img src="https://pixel.google-analytics.com/x.gif">
          <a href="/pricing">Pricing</a>
          <a href="https://other.example.org/partners">partner</a>
          <iframe src="https://challenges.cloudflare.com/turnstile"></iframe>
          <form action="/front/authenticate?x=1"><input name="a"></form>
          <img srcset="https://img.example.net/a.png 1x, https://img.example.net/b.png 2x">
          <script>var api="https://api.example.com/v1"; var ad="https://flffetre.net/_x/";</script>
        "#;
        let scan = scan_html(&base, html, "example.com", true);
        let hosts: Vec<&str> = scan.host_hits.keys().map(String::as_str).collect();
        assert!(hosts.contains(&"cdn.example.net"));
        assert!(hosts.contains(&"challenges.cloudflare.com"));
        assert!(hosts.contains(&"api.example.com"));
        assert!(hosts.contains(&"img.example.net"));
        assert!(!hosts.contains(&"pixel.google-analytics.com"));
        assert!(!hosts.contains(&"ads.trafficjunky.net"));
        assert!(!hosts.contains(&"other.example.org"));
        assert!(!hosts.contains(&"flffetre.net"));
        assert!(scan
            .login_candidates
            .iter()
            .any(|u| u.path() == "/front/authenticate"));
        assert!(scan.login_candidates.iter().all(|u| u.query().is_none()));
    }

    #[test]
    fn detects_login_links_and_oauth_providers() {
        let base = Url::parse("https://rt.pornhub.com/").unwrap();
        let html = r#"
          <a href="/login?redirect=abc">Вход</a>
          <a href="/signup?redirect=def">Регистрация</a>
          <a href="/logout">Выход</a>
          <button id="ssoGoogleSigninButton"></button>
          <button id="ssoDiscordSigninButton"></button>
          <button id="ssoXSigninButton"></button>
        "#;
        let scan = scan_html(&base, html, "pornhub.com", true);
        let logins: Vec<String> = scan.login_candidates.iter().map(Url::to_string).collect();
        assert!(logins.contains(&"https://rt.pornhub.com/login".to_string()));
        assert!(logins.contains(&"https://rt.pornhub.com/signup".to_string()));
        assert!(!logins.iter().any(|u| u.contains("logout")));
        assert!(scan.high_hosts.contains("accounts.google.com"));
        assert!(scan.high_hosts.contains("discord.com"));
        assert!(scan.high_hosts.contains("x.com"));
    }

    #[test]
    fn detects_additional_identity_sdks_and_captcha_hosts() {
        let base = Url::parse("https://example.com/").unwrap();
        let html = r#"
          <script src="https://telegram.org/js/telegram-widget.js"></script>
          <script src="https://login.microsoftonline.com/common/oauth2/v2.0/authorize"></script>
          <script src="https://id.twitch.tv/oauth2/authorize"></script>
          <a href="https://steamcommunity.com/openid/login?openid.return_to=x">Steam</a>
          <form action="https://github.com/login/oauth/authorize"></form>
          <div class="funcaptcha" data-host="funcaptcha.com"></div>
        "#;
        let scan = scan_html(&base, html, "example.com", true);
        for host in [
            "telegram.org",
            "login.microsoftonline.com",
            "login.live.com",
            "id.twitch.tv",
            "steamcommunity.com",
            "github.com",
            "funcaptcha.com",
        ] {
            assert!(scan.high_hosts.contains(host), "missing auth host {host}");
        }
        assert!(
            scan.login_candidates.is_empty(),
            "external login pages must not be fetched as probe targets"
        );
    }

    #[test]
    fn registrable_domain_and_shared_platforms() {
        assert_eq!(registrable_domain("rt.pornhub.com"), "pornhub.com");
        assert_eq!(registrable_domain("api.example.co.uk"), "example.co.uk");
        assert_eq!(registrable_domain("foo.github.io"), "foo.github.io");
        assert_eq!(registrable_domain("www.foo.github.io"), "foo.github.io");
        assert_eq!(
            registrable_domain("d123.cloudfront.net"),
            "d123.cloudfront.net"
        );
        assert_eq!(broad_external_domain("ei.phncdn.com"), "phncdn.com");
        assert_eq!(
            broad_external_domain("accounts.google.com"),
            "accounts.google.com"
        );
        assert_eq!(
            broad_external_domain("fonts.gstatic.com"),
            "fonts.gstatic.com"
        );
        assert_eq!(broad_external_domain("foo.github.io"), "foo.github.io");
    }

    #[test]
    fn host_of_url() {
        assert_eq!(
            host_of("https://user:pass@Example.COM:443/a?b=1").as_deref(),
            Some("example.com")
        );
        assert_eq!(host_of("not a url"), None);
    }

    #[test]
    fn script_text_keeps_same_site_and_auth_only() {
        let mut scan = PageScan::default();
        scan_script_text(
            r#"fetch("https://api.pornhub.com/v1"); load("https://accounts.google.com/gsi/client"); x("https://flffetre.net/_x/"); y("https://static.trafficjunky.com/a.js");"#,
            "pornhub.com",
            &mut scan,
        );
        assert!(scan.host_hits.contains_key("api.pornhub.com"));
        assert!(scan.host_hits.contains_key("accounts.google.com"));
        assert!(!scan.host_hits.contains_key("flffetre.net"));
        assert!(!scan.host_hits.contains_key("static.trafficjunky.com"));
    }

    #[test]
    fn candidate_urls_include_www_and_apex() {
        let start = normalize("https://rt.pornhub.com/").unwrap();
        let urls: Vec<String> = candidate_urls(&start).iter().map(Url::to_string).collect();
        assert!(urls.contains(&"https://rt.pornhub.com/".to_string()));
        assert!(urls.contains(&"https://pornhub.com/".to_string()));
        assert!(urls.contains(&"https://www.pornhub.com/".to_string()));
    }

    /// Live regression for the blocked-page path used by the screenshot:
    /// direct access times out, Wayback supplies the page and login pages,
    /// domains include the site plus its CDN, while ads stay filtered out.
    #[tokio::test]
    #[ignore = "live network: fetches Wayback snapshots for a blocked site"]
    async fn live_discover_blocked_site_via_archive() {
        let site = discover("https://rt.pornhub.com/", 8)
            .await
            .expect("discover");
        eprintln!(
            "url={} title={:?} partial={} sources={:?} hosts={} domains={:?} login={:?} targets={}",
            site.url,
            site.title,
            site.partial,
            site.sources,
            site.hosts.len(),
            site.domains,
            site.login_urls,
            site.targets.len()
        );
        assert!(!site.partial, "archive should provide page HTML");
        assert!(site.sources.iter().any(|s| s == "archive"));
        assert!(site.domains.iter().any(|d| d == "pornhub.com"));
        assert!(
            site.domains.iter().any(|d| d == "phncdn.com"),
            "CDN domain should be discovered from archived page resources"
        );
        assert!(!site.domains.iter().any(|d| d == "trafficjunky.net"));
        assert!(!site.domains.iter().any(|d| d == "trafficjunky.com"));
        assert!(
            !site.login_urls.is_empty(),
            "login/signup pages should be found"
        );
        assert!(site.login_urls.iter().any(|u| u.contains("/login")));
        assert!(site.login_urls.iter().any(|u| u.contains("/signup")));
        assert!(site.targets.iter().any(|u| u == "https://rt.pornhub.com/"));
        assert!(!site.targets.iter().any(|u| u.contains("web.archive.org")));
        assert!(!site
            .targets
            .iter()
            .any(|u| u.contains("%22") || u.contains('\\')));
        assert!(!site.hosts.iter().any(|h| h == "de.pornhub.com"));
    }
}
