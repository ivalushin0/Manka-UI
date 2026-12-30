//! Manka core library.
//!
//! Everything that is not UI lives here: models, settings, component providers,
//! the strategy catalogue (built-in + CDPI kits), process runner, probes and
//! autoselection. The Tauri shell only wires commands and events to this crate.

pub mod ai;
pub mod apps;
pub mod args;
pub mod autoselect;
pub mod builtin;
pub mod components;
pub mod compose;
pub mod conflicts;
pub mod detect;
pub mod discover;
pub mod dns;
pub mod doctor;
pub mod flowseal;
pub mod history;
pub mod http;
pub mod ipset;
pub mod lists;
pub mod manifest;
pub mod model;
pub mod monitor;
pub mod network;
pub mod nrpt;
pub mod paths;
pub mod probe;
pub mod repository;
pub mod runner;
pub mod settings;
pub mod store;
pub mod util;
pub mod warp;
pub mod warp_split;
pub mod watchdog;
pub mod zapretgui;

pub use model::{Engine, Source, Strategy};
pub use paths::Paths;
pub use settings::Settings;

pub const APP_NAME: &str = "Manka";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Default Telegram proxy port.
pub const DEFAULT_TGWS_PORT: u16 = 1443;

/// Target groups used by autoselection and diagnostics (same set as the
/// mobile app, plus a few desktop-friendly extras).
pub const TARGET_GROUPS: &[(&str, &str, &[&str])] = &[
    (
        "youtube",
        "YouTube",
        &[
            "https://www.youtube.com/",
            "https://i.ytimg.com/vi/dQw4w9WgXcQ/hqdefault.jpg",
            "https://yt3.ggpht.com/",
            "https://redirector.googlevideo.com/report_mapping",
            "https://youtubei.googleapis.com/",
            "https://m.youtube.com/",
        ],
    ),
    (
        "discord",
        "Discord",
        &[
            "https://discord.com/",
            "https://gateway.discord.gg/",
            "https://cdn.discordapp.com/",
            "https://discordapp.com/",
            "https://media.discordapp.net/",
        ],
    ),
    (
        "general",
        "Общие сайты",
        // No Instagram/Facebook here: they are measured by their own groups.
        // An overlap made the common-strategy score contradictory and could
        // create two profiles fighting for the same host.
        &[
            "https://rutracker.org/",
            "https://x.com/",
            "https://www.linkedin.com/",
            "https://proton.me/",
            "https://open-design.ai/",
        ],
    ),
    (
        "instagram",
        "Instagram",
        &[
            "https://www.instagram.com/",
            "https://i.instagram.com/",
            "https://static.cdninstagram.com/",
            // Real image bytes, not just the host root: a 404 on `/` used to
            // count as success and hid a broken media path.
            "https://static.cdninstagram.com/rsrc.php/yO/r/Ny6hrBVLYjl.webp",
            "https://static.cdninstagram.com/rsrc.php/yR/r/92ZsVHNkyvf.webp",
        ],
    ),
    (
        "facebook",
        "Facebook",
        &[
            "https://www.facebook.com/",
            "https://m.facebook.com/",
            "https://graph.facebook.com/",
            "https://b-graph.facebook.com/",
            "https://static.xx.fbcdn.net/",
        ],
    ),
    (
        "tiktok",
        "TikTok",
        &[
            "https://www.tiktok.com/",
            "https://m.tiktok.com/",
            "https://www.tiktokv.com/",
            "https://api16-normal-c-useast1a.tiktokv.com/",
            "https://p16-sign-va.tiktokcdn.com/",
        ],
    ),
    (
        "cdn",
        "Cloudflare CDN",
        &[
            "https://cdnjs.cloudflare.com/ajax/libs/jquery/3.7.1/jquery.min.js",
            "https://speed.cloudflare.com/__down?bytes=65536",
            "https://www.cloudflare.com/",
        ],
    ),
    (
        "telegram",
        "Telegram (web)",
        &[
            "https://web.telegram.org/",
            "https://telegram.org/",
            "https://t.me/",
        ],
    ),
    (
        "gphotos",
        "Google Photos",
        &[
            "https://photos.google.com/",
            "https://photos.fife.usercontent.google.com/",
            "https://lh3.googleusercontent.com/",
            "https://video-downloads.googleusercontent.com/",
        ],
    ),
];

pub fn group_urls(ids: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for (id, _, urls) in TARGET_GROUPS {
        if ids.iter().any(|x| x == id) {
            out.extend(urls.iter().map(|u| u.to_string()));
        }
    }
    out.dedup();
    out
}

/// Host part of an absolute URL, without scheme, port, path or user info.
pub fn host_of(url: &str) -> Option<String> {
    let rest = url.split_once("://").map(|(_, r)| r).unwrap_or(url);
    let authority = rest.split(['/', '?', '#']).next()?.trim();
    let host = authority.rsplit('@').next()?.split(':').next()?.trim();
    if host.is_empty() || !host.contains('.') {
        return None;
    }
    if !host
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
    {
        return None;
    }
    Some(host.trim_matches('.').to_ascii_lowercase())
}

/// Domains a service profile must match. The URLs give the obvious hosts;
/// the extras cover CDNs/APIs that the page only loads later and wildcard
/// subdomains that a probe URL never mentions.
pub fn group_domains(id: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut push = |host: &str| {
        let host = host.trim().trim_start_matches('.').to_ascii_lowercase();
        if !host.is_empty() && !out.iter().any(|h| h == &host) {
            out.push(host);
        }
    };
    if let Some((_, _, urls)) = TARGET_GROUPS.iter().find(|(gid, _, _)| *gid == id) {
        for url in urls.iter() {
            if let Some(host) = host_of(url) {
                push(&host);
            }
        }
    }
    let extras: &[&str] = match id {
        "youtube" => &[
            "youtube.com",
            "youtu.be",
            "googlevideo.com",
            "ytimg.com",
            "ggpht.com",
            "youtubei.googleapis.com",
        ],
        "discord" => &[
            "discord.com",
            "discord.gg",
            "discordapp.com",
            "discordapp.net",
            "discord.media",
            "discordcdn.com",
        ],
        // fbcdn.net belongs to Facebook's group. Instagram media uses
        // cdninstagram.com; keeping fbcdn.net in both groups would let two
        // dedicated profiles fight for the same host.
        "instagram" => &["instagram.com", "cdninstagram.com"],
        "facebook" => &["facebook.com", "fbcdn.net", "fb.com"],
        "tiktok" => &[
            "tiktok.com",
            "tiktokv.com",
            "tiktokcdn.com",
            "tiktokcdn-us.com",
        ],
        "telegram" => &["telegram.org", "t.me", "telegram.me", "tdesktop.com"],
        "gphotos" => &[
            "photos.google.com",
            "photos.fife.usercontent.google.com",
            "lh3.googleusercontent.com",
            "video-downloads.googleusercontent.com",
            "googleusercontent.com",
        ],
        "cdn" => &["cloudflare.com", "cdnjs.cloudflare.com"],
        _ => &[],
    };
    for host in extras {
        push(host);
    }
    out
}

fn push_unique(out: &mut Vec<String>, url: &str) {
    if !out.iter().any(|u| u == url) {
        out.push(url.to_string());
    }
}

/// The single source of truth for probe targets. Autoselect, the watchdog and
/// the UI must measure the same URLs, otherwise the same strategy legitimately
/// scores 76% in one place and 85% in another. `full` probes every URL of the
/// selected group; quick mode uses the two most representative URLs, except
/// YouTube where the main page, a thumbnail and the API are all required for
/// playback.
///
/// Telegram Web is skipped while the MTProto proxy is enabled: those endpoints
/// are blocked at the IP level and no DPI strategy can fix them.
pub fn target_urls(settings: &Settings, full: bool) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (id, _, urls) in TARGET_GROUPS {
        if !settings.targets.iter().any(|x| x == id) {
            continue;
        }
        if *id == "telegram" && settings.tgws_enabled {
            continue;
        }
        if full {
            for &url in urls.iter() {
                push_unique(&mut out, url);
            }
        } else if *id == "youtube" {
            // main page + thumbnail + API: the full playback path
            for idx in [0usize, 1, 4] {
                if let Some(url) = urls.get(idx) {
                    push_unique(&mut out, url);
                }
            }
        } else {
            for &url in urls.iter().take(2) {
                push_unique(&mut out, url);
            }
        }
    }
    let custom_limit = if full { usize::MAX } else { 2 };
    for url in settings.custom_target_urls().into_iter().take(custom_limit) {
        push_unique(&mut out, &url);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn target_groups_do_not_share_urls() {
        let mut seen = std::collections::BTreeMap::new();
        for (id, _, urls) in TARGET_GROUPS {
            for url in urls.iter() {
                if let Some(previous) = seen.insert(*url, *id) {
                    panic!("{url} is in both {previous} and {id}");
                }
            }
        }
    }

    #[test]
    fn service_domains_do_not_overlap() {
        let groups = [
            "youtube",
            "discord",
            "instagram",
            "facebook",
            "tiktok",
            "cdn",
            "telegram",
            "gphotos",
            "general",
        ];
        let mut seen = std::collections::BTreeMap::new();
        for group in groups {
            for domain in group_domains(group) {
                if let Some(previous) = seen.insert(domain.clone(), group) {
                    panic!("{domain} is in both {previous} and {group}");
                }
            }
        }
    }
}
