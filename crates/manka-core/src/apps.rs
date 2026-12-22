//! Installed desktop applications and their known network profiles.
//!
//! Windows' uninstall registry is the local inventory of classic desktop
//! programs. The scanner reads it directly via Win32 Registry APIs (no PowerShell
//! child process), removes runtimes/drivers/system components and matches the
//! remaining rows against a curated catalogue of real network endpoints.
//!
//! The catalogue is deliberately conservative. Knowing an executable's name
//! does not reveal which domains it contacts; guessing from strings found in a
//! binary would create false "blocked" results and useless profiles. Apps
//! without a known network fingerprint stay visible in the inventory with
//! `kind=unknown`, and Manka does not claim they work or are blocked.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// One installed program prepared for the Applications UI.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq, ts_rs::TS)]
#[ts(export, export_to = "../../../app/src/lib/generated/")]
pub struct InstalledApp {
    pub id: String,
    pub name: String,
    pub publisher: String,
    pub version: String,
    /// Install directory (or executable directory when the registry only
    /// publishes a DisplayIcon).
    pub location: String,
    /// Main executable when it can be recovered from DisplayIcon; otherwise
    /// empty. This is informational: the scanner never launches apps.
    pub executable: String,
    /// Stable catalogue id, e.g. `discord`, `steam`, `meta-horizon`.
    pub profile_id: Option<String>,
    /// Human title from the catalogue, independent of the localized registry name.
    pub profile_title: Option<String>,
    /// Key used in `settings.service_profiles` for a dedicated strategy.
    /// Existing service-backed apps share the service key (`discord`); new app
    /// profiles use `app:<catalogue id>`.
    pub profile_key: Option<String>,
    /// `dpi` = can autoselect a scoped DPI profile; `browser` = traffic belongs
    /// to sites/global strategy; `meta` = Meta DNS/PAC; `telegram` = MTProto
    /// proxy; `ai` = Manka AI Smart DNS; `unknown` = no fingerprint yet.
    pub kind: String,
    /// URLs checked without launching the app. Only network-profile kinds have
    /// targets.
    pub targets: Vec<String>,
    /// Host suffixes that a dedicated profile may match.
    pub domains: Vec<String>,
}

#[derive(Clone, Copy)]
struct AppProfileDef {
    id: &'static str,
    title: &'static str,
    names: &'static [&'static str],
    publishers: &'static [&'static str],
    exes: &'static [&'static str],
    kind: &'static str,
    /// Existing target group reused for both targets and domains.
    service_id: Option<&'static str>,
    targets: &'static [&'static str],
    domains: &'static [&'static str],
}

/// Curated desktop app fingerprints (0.15.0). Keep names/publishers lowercase.
/// Network URLs are public landing/API endpoints, not account-specific URLs.
const APP_PROFILES: &[AppProfileDef] = &[
    AppProfileDef {
        id: "discord",
        title: "Discord",
        names: &["discord"],
        publishers: &["discord"],
        exes: &["discord.exe", "discordptb.exe", "discordcanary.exe"],
        kind: "dpi",
        service_id: Some("discord"),
        targets: &[],
        domains: &[],
    },
    AppProfileDef {
        id: "steam",
        title: "Steam",
        names: &["steam"],
        publishers: &["valve"],
        exes: &["steam.exe"],
        kind: "dpi",
        service_id: None,
        targets: &[
            "https://store.steampowered.com/",
            "https://steamcommunity.com/",
            "https://api.steampowered.com/ISteamWebAPIUtil/GetServerInfo/v1/",
        ],
        domains: &[
            "steampowered.com",
            "steamcommunity.com",
            "steamstatic.com",
            "steamcontent.com",
            "steamcdn-a.akamaihd.net",
        ],
    },
    AppProfileDef {
        id: "spotify",
        title: "Spotify",
        names: &["spotify"],
        publishers: &["spotify"],
        exes: &["spotify.exe"],
        kind: "dpi",
        service_id: None,
        targets: &["https://open.spotify.com/", "https://www.spotify.com/"],
        domains: &["spotify.com", "scdn.co", "spotifycdn.com", "spoti.fi"],
    },
    AppProfileDef {
        id: "epic-games",
        title: "Epic Games Launcher",
        names: &["epic games launcher", "epic games"],
        publishers: &["epic games"],
        exes: &["epicgameslauncher.exe"],
        kind: "dpi",
        service_id: None,
        targets: &["https://store.epicgames.com/", "https://www.epicgames.com/"],
        domains: &["epicgames.com", "epicgames.dev", "unrealengine.com"],
    },
    AppProfileDef {
        id: "roblox",
        title: "Roblox",
        names: &["roblox"],
        publishers: &["roblox"],
        exes: &[
            "robloxplayerbeta.exe",
            "robloxplayerlauncher.exe",
            "robloxstudio.exe",
        ],
        kind: "dpi",
        service_id: None,
        targets: &[
            "https://www.roblox.com/",
            "https://auth.roblox.com/",
            "https://clientsettingscdn.roblox.com/",
        ],
        domains: &["roblox.com", "rbxcdn.com"],
    },
    AppProfileDef {
        id: "slack",
        title: "Slack",
        names: &["slack"],
        publishers: &["slack"],
        exes: &["slack.exe"],
        kind: "dpi",
        service_id: None,
        targets: &[
            "https://slack.com/",
            "https://app.slack.com/",
            "https://a.slack-edge.com/",
        ],
        domains: &[
            "slack.com",
            "slack-edge.com",
            "slack-msgs.com",
            "slackb.com",
            "slack-imgs.com",
        ],
    },
    AppProfileDef {
        id: "zoom",
        title: "Zoom Workplace",
        names: &["zoom workplace", "zoom"],
        publishers: &["zoom"],
        exes: &["zoom.exe"],
        kind: "dpi",
        service_id: None,
        targets: &["https://zoom.us/"],
        domains: &["zoom.us", "zoom.com", "zoomcdn.com"],
    },
    AppProfileDef {
        id: "github-desktop",
        title: "GitHub Desktop",
        names: &["github desktop"],
        publishers: &["github"],
        exes: &["githubdesktop.exe"],
        kind: "dpi",
        service_id: None,
        targets: &["https://github.com/", "https://api.github.com/"],
        domains: &[
            "github.com",
            "api.github.com",
            "githubassets.com",
            "githubusercontent.com",
        ],
    },
    AppProfileDef {
        id: "meta-horizon",
        title: "Meta Horizon Link",
        names: &["meta horizon link", "oculus"],
        publishers: &["meta", "facebook", "oculus"],
        exes: &["client.exe", "oculusclient.exe"],
        kind: "meta",
        service_id: None,
        targets: &[
            "https://secure.oculus.com/",
            "https://www.meta.com/",
            "https://www.facebook.com/",
        ],
        domains: &[],
    },
    AppProfileDef {
        id: "whatsapp",
        title: "WhatsApp",
        names: &["whatsapp"],
        publishers: &["meta", "whatsapp"],
        exes: &["whatsapp.exe", "whatsapproot.exe"],
        kind: "meta",
        service_id: None,
        targets: &[
            "https://www.whatsapp.com/",
            "https://web.whatsapp.com/",
            "https://www.meta.com/",
        ],
        domains: &[],
    },
    AppProfileDef {
        id: "telegram",
        title: "Telegram Desktop",
        names: &["telegram desktop", "telegram"],
        publishers: &["telegram"],
        exes: &["telegram.exe"],
        kind: "telegram",
        service_id: None,
        targets: &["https://telegram.org/", "https://web.telegram.org/"],
        domains: &[],
    },
    AppProfileDef {
        id: "chatgpt",
        title: "ChatGPT",
        names: &["chatgpt"],
        publishers: &["openai"],
        exes: &["chatgpt.exe"],
        kind: "ai",
        service_id: None,
        targets: &["https://chatgpt.com/", "https://auth.openai.com/log-in"],
        domains: &[],
    },
    AppProfileDef {
        id: "claude",
        title: "Claude",
        names: &["claude"],
        publishers: &["anthropic"],
        exes: &["claude.exe"],
        kind: "ai",
        service_id: None,
        targets: &["https://claude.ai/"],
        domains: &[],
    },
    AppProfileDef {
        id: "chrome",
        title: "Google Chrome",
        names: &["google chrome", "chromium"],
        publishers: &["google", "chromium"],
        exes: &["chrome.exe"],
        kind: "browser",
        service_id: None,
        targets: &[],
        domains: &[],
    },
    AppProfileDef {
        id: "edge",
        title: "Microsoft Edge",
        names: &["microsoft edge"],
        publishers: &["microsoft"],
        exes: &["msedge.exe"],
        kind: "browser",
        service_id: None,
        targets: &[],
        domains: &[],
    },
    AppProfileDef {
        id: "firefox",
        title: "Mozilla Firefox",
        names: &["mozilla firefox", "firefox"],
        publishers: &["mozilla"],
        exes: &["firefox.exe"],
        kind: "browser",
        service_id: None,
        targets: &[],
        domains: &[],
    },
    AppProfileDef {
        id: "yandex-browser",
        title: "Yandex Browser",
        names: &["yandex browser", "яндекс браузер"],
        publishers: &["yandex", "яндекс"],
        exes: &["browser.exe"],
        kind: "browser",
        service_id: None,
        targets: &[],
        domains: &[],
    },
    AppProfileDef {
        id: "opera",
        title: "Opera",
        names: &["opera"],
        publishers: &["opera"],
        exes: &["opera.exe"],
        kind: "browser",
        service_id: None,
        targets: &[],
        domains: &[],
    },
    AppProfileDef {
        id: "brave",
        title: "Brave",
        names: &["brave"],
        publishers: &["brave"],
        exes: &["brave.exe"],
        kind: "browser",
        service_id: None,
        targets: &[],
        domains: &[],
    },
    AppProfileDef {
        id: "vivaldi",
        title: "Vivaldi",
        names: &["vivaldi"],
        publishers: &["vivaldi"],
        exes: &["vivaldi.exe"],
        kind: "browser",
        service_id: None,
        targets: &[],
        domains: &[],
    },
];

#[cfg(test)]
const KINDS: &[&str] = &["dpi", "browser", "meta", "telegram", "ai"];

fn clean_text(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for ch in raw.chars() {
        if ch.is_control() {
            out.push(' ');
        } else {
            out.push(ch);
        }
    }
    out.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn clean_install_path(raw: &str) -> String {
    let text = clean_text(raw);
    let trimmed = text.trim().trim_matches('"');
    trimmed.trim_end_matches(['\\', '/']).to_string()
}

/// DisplayIcon is often `"C:\App\app.exe",0`; the suffix is an icon index,
/// not part of the path. Uninstall icons are kept for display but are not
/// treated as the application's main executable by the UI.
fn executable_from_icon(raw: &str) -> String {
    let text = clean_text(raw);
    if text.is_empty() {
        return String::new();
    }
    let without_index = if let Some(rest) = text.strip_prefix('"') {
        rest.split('"').next().unwrap_or(rest).trim().to_string()
    } else if let Some((path, suffix)) = text.rsplit_once(',') {
        let suffix = suffix.trim();
        if !suffix.is_empty() && suffix.chars().all(|c| c.is_ascii_digit()) {
            path.trim().to_string()
        } else {
            text.clone()
        }
    } else {
        text.clone()
    };
    if without_index.to_ascii_lowercase().ends_with(".exe") {
        without_index
    } else {
        String::new()
    }
}

fn basename_lower(path: &str) -> String {
    path.rsplit(['\\', '/'])
        .next()
        .unwrap_or(path)
        .trim_matches('"')
        .to_ascii_lowercase()
}

fn match_profile(name: &str, publisher: &str, executable: &str) -> Option<&'static AppProfileDef> {
    let name = name.to_lowercase();
    let publisher = publisher.to_lowercase();
    let exe = basename_lower(executable);
    for profile in APP_PROFILES {
        let publisher_ok = profile.publishers.is_empty()
            || publisher.is_empty()
            || profile.publishers.iter().any(|p| publisher.contains(p));
        let name_hit = profile.names.iter().any(|n| name.contains(n));
        let exe_hit = !exe.is_empty() && profile.exes.iter().any(|e| exe == *e);
        if (name_hit && publisher_ok) || (exe_hit && publisher_ok) {
            return Some(profile);
        }
    }
    None
}

fn resolved_targets(profile: &AppProfileDef) -> Vec<String> {
    if let Some(service_id) = profile.service_id {
        if let Some((_, _, urls)) = crate::TARGET_GROUPS
            .iter()
            .find(|(id, _, _)| *id == service_id)
        {
            return urls.iter().map(|u| (*u).to_string()).collect();
        }
    }
    profile.targets.iter().map(|u| (*u).to_string()).collect()
}

fn resolved_domains(profile: &AppProfileDef) -> Vec<String> {
    if let Some(service_id) = profile.service_id {
        return crate::group_domains(service_id);
    }
    profile.domains.iter().map(|d| (*d).to_string()).collect()
}

#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawEntry {
    #[serde(default)]
    name: String,
    #[serde(default)]
    publisher: String,
    #[serde(default)]
    version: String,
    #[serde(default)]
    location: String,
    #[serde(default)]
    icon: String,
    #[serde(default)]
    system: bool,
    #[serde(default)]
    parent: String,
    #[serde(default)]
    release: String,
}

#[derive(Clone, Debug, Default, Deserialize)]
struct RawEnvelope {
    #[serde(default)]
    items: Vec<RawEntry>,
}

/// Uninstall entries which are runtimes, drivers, updates or vendor housekeeping
/// rather than programs a person launches. Kept in one place so the inventory
/// does not turn into a list of redistributables.
fn is_non_app(name: &str, publisher: &str) -> bool {
    let n = name.to_lowercase();
    let p = publisher.to_lowercase();
    if n == "manka" {
        return true;
    }
    let junk = [
        "redistributable",
        "asp.net",
        "visual c++",
        "visual basic/c++",
        "webview",
        "directx",
        "xna framework",
        "openal",
        "system clr",
        "language pack",
        "language interface",
        "targeting pack",
        "hotfix",
        "security update",
        "uninstall ",
        "upgrade for",
        "chipset",
        "management engine",
        "realtek",
        "bluetooth",
        "audio driver",
        "graphics driver",
        "system software",
        "presentmon",
        "wptx64",
        "vs_coreeditorfonts",
        "python launcher",
        "eclipse temurin",
        "java 8 update",
        "android sdk platform-tools",
        "composite blur",
        "plugin for",
        "plugin version",
        "visual studio installer",
        "visual studio build tools",
        "windows sdk",
        "software development kit",
        "samsung printer",
        "autodesk genuine service",
        "autodesk access",
        "autodesk app manager",
        "autodesk open in desktop",
    ];
    if junk.iter().any(|part| n.contains(part)) {
        return true;
    }
    if n.starts_with("update for ")
        || n.starts_with("uninstall")
        || n.starts_with("setup")
        || n.starts_with("ffmpeg")
        || n.starts_with("rustup")
        || n.starts_with("node.js")
        || n.starts_with("python 3.")
        || n.starts_with("git ")
        || n == "git"
        || n.starts_with("arduino cli")
    {
        return true;
    }
    // A few words are too short/broad for `contains`, so match them with
    // word boundaries. `Runtime` catches .NET/ASP.NET/VB runtimes in any UI
    // language, while "Arduino CLI" and normal user apps stay.
    let words: Vec<&str> = n
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect();
    if words
        .iter()
        .any(|w| matches!(*w, "runtime" | "driver" | "drivers" | "sdk" | "addon"))
    {
        return true;
    }
    if words
        .windows(2)
        .any(|w| w[0] == "targeting" && w[1] == "pack")
    {
        return true;
    }
    if words.iter().any(|w| *w == "driver" || *w == "drivers") {
        return true;
    }
    // Vendor housekeeping is localized on Russian Windows. Only user-facing
    // products from these vendors remain in the list.
    if p.contains("nvidia") && !n.starts_with("nvidia app") {
        return true;
    }
    if p.contains("intel corporation") {
        return true;
    }
    if p.contains("autodesk") || n.contains("autocad") {
        let keep = n.contains("autocad")
            && !n.contains("open in desktop")
            && !n.contains("комплект")
            && !n.contains("рекоменд");
        if !keep {
            return true;
        }
    }
    n.contains("комплект") && n.contains("autocad")
}

fn finalize_entries(entries: Vec<RawEntry>) -> Vec<InstalledApp> {
    let mut seen: BTreeMap<String, InstalledApp> = BTreeMap::new();
    for raw in entries {
        if raw.system || !raw.parent.trim().is_empty() {
            continue;
        }
        let release = raw.release.to_lowercase();
        if release.contains("update") || release.contains("hotfix") {
            continue;
        }
        let name = clean_text(&raw.name);
        if name.is_empty() {
            continue;
        }
        let publisher = clean_text(&raw.publisher);
        if is_non_app(&name, &publisher) {
            continue;
        }
        let executable = executable_from_icon(&raw.icon);
        let mut location = clean_install_path(&raw.location);
        if location.is_empty() && !executable.is_empty() {
            let path = std::path::Path::new(&executable);
            location = path
                .parent()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_default();
        }
        let dedupe = format!("{}|{}", name.to_lowercase(), publisher.to_lowercase());
        if seen.contains_key(&dedupe) {
            continue;
        }
        let id = format!("app-{}", crate::util::hash_id(&dedupe));
        let matched = match_profile(&name, &publisher, &executable);
        let (profile_id, profile_title, profile_key, kind, targets, domains) =
            if let Some(profile) = matched {
                let key = if profile.kind == "dpi" {
                    Some(
                        profile
                            .service_id
                            .map(str::to_string)
                            .unwrap_or_else(|| format!("app:{}", profile.id)),
                    )
                } else {
                    None
                };
                (
                    Some(profile.id.to_string()),
                    Some(profile.title.to_string()),
                    key,
                    profile.kind.to_string(),
                    resolved_targets(profile),
                    resolved_domains(profile),
                )
            } else {
                (
                    None,
                    None,
                    None,
                    "unknown".to_string(),
                    Vec::new(),
                    Vec::new(),
                )
            };
        let app = InstalledApp {
            id,
            name,
            publisher,
            version: clean_text(&raw.version),
            location,
            executable,
            profile_id,
            profile_title,
            profile_key,
            kind,
            targets,
            domains,
        };
        seen.insert(dedupe, app);
    }
    let mut out: Vec<InstalledApp> = seen.into_values().collect();
    out.sort_by(|a, b| {
        // Recognized network apps first, then the rest alphabetically.
        let a_known = a.kind != "unknown";
        let b_known = b.kind != "unknown";
        b_known
            .cmp(&a_known)
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    out
}

/// Parse the JSON emitted by the fixed inventory script and enrich entries.
pub fn parse_registry_inventory(json: &str) -> Result<Vec<InstalledApp>, String> {
    let text = json.trim().trim_start_matches('\u{feff}');
    if text.is_empty() {
        return Ok(Vec::new());
    }
    let raw: RawEnvelope =
        serde_json::from_str(text).map_err(|e| format!("inventory JSON: {e}"))?;
    Ok(finalize_entries(raw.items))
}

/// Scan classic desktop programs installed for this user and the machine using
/// native Win32 Registry APIs — no PowerShell child process, no AV heuristics.
#[cfg(windows)]
pub async fn scan_installed() -> Result<Vec<InstalledApp>, String> {
    tokio::task::spawn_blocking(|| {
        const HKLM_KEYS: &[&str] = &[
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall",
            r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall",
        ];
        const HKCU_KEY: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall";

        let mut items = Vec::new();
        for base in HKLM_KEYS {
            for sub in crate::util::reg_enum_subkeys_hklm(base) {
                let full = format!("{base}\\{sub}");
                let name = crate::util::reg_get_any_sz_hklm(&full, "DisplayName")
                    .unwrap_or_default();
                if name.trim().is_empty() {
                    continue;
                }
                items.push(RawEntry {
                    name,
                    publisher: crate::util::reg_get_any_sz_hklm(&full, "Publisher")
                        .unwrap_or_default(),
                    version: crate::util::reg_get_any_sz_hklm(&full, "DisplayVersion")
                        .unwrap_or_default(),
                    location: crate::util::reg_get_any_sz_hklm(&full, "InstallLocation")
                        .unwrap_or_default(),
                    icon: crate::util::reg_get_any_sz_hklm(&full, "DisplayIcon")
                        .unwrap_or_default(),
                    system: crate::util::reg_get_dword_hklm(&full, "SystemComponent")
                        .unwrap_or(0)
                        != 0,
                    parent: crate::util::reg_get_any_sz_hklm(&full, "ParentKeyName")
                        .unwrap_or_default(),
                    release: crate::util::reg_get_any_sz_hklm(&full, "ReleaseType")
                        .unwrap_or_default(),
                });
            }
        }
        for sub in crate::util::reg_enum_subkeys_hkcu(HKCU_KEY) {
            let full = format!("{HKCU_KEY}\\{sub}");
            let name =
                crate::util::reg_get_any_sz_hkcu(&full, "DisplayName").unwrap_or_default();
            if name.trim().is_empty() {
                continue;
            }
            items.push(RawEntry {
                name,
                publisher: crate::util::reg_get_any_sz_hkcu(&full, "Publisher")
                    .unwrap_or_default(),
                version: crate::util::reg_get_any_sz_hkcu(&full, "DisplayVersion")
                    .unwrap_or_default(),
                location: crate::util::reg_get_any_sz_hkcu(&full, "InstallLocation")
                    .unwrap_or_default(),
                icon: crate::util::reg_get_any_sz_hkcu(&full, "DisplayIcon")
                    .unwrap_or_default(),
                system: crate::util::reg_get_dword_hkcu(&full, "SystemComponent")
                    .unwrap_or(0)
                    != 0,
                parent: crate::util::reg_get_any_sz_hkcu(&full, "ParentKeyName")
                    .unwrap_or_default(),
                release: crate::util::reg_get_any_sz_hkcu(&full, "ReleaseType")
                    .unwrap_or_default(),
            });
        }
        finalize_entries(items)
    })
    .await
    .map_err(|e| format!("inventory scan: {e}"))
}

#[cfg(not(windows))]
pub async fn scan_installed() -> Result<Vec<InstalledApp>, String> {
    Ok(Vec::new())
}

/// Resolve a scoped autoselect id (`app:<profile>`) to its primary URL.
pub fn primary_url_for_profile_key(key: &str) -> Option<String> {
    let id = key.strip_prefix("app:")?;
    let profile = APP_PROFILES
        .iter()
        .find(|p| p.id == id && p.kind == "dpi")?;
    resolved_targets(profile).into_iter().next()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(name: &str, publisher: &str, location: &str, icon: &str) -> RawEntry {
        RawEntry {
            name: name.into(),
            publisher: publisher.into(),
            version: "1.2.3".into(),
            location: location.into(),
            icon: icon.into(),
            ..Default::default()
        }
    }

    #[test]
    fn catalogue_ids_are_unique_and_kinds_valid() {
        let mut ids = std::collections::BTreeSet::new();
        for profile in APP_PROFILES {
            assert!(ids.insert(profile.id), "duplicate app id {}", profile.id);
            assert!(KINDS.contains(&profile.kind), "bad kind {}", profile.kind);
            if profile.kind == "dpi" {
                assert!(
                    !resolved_targets(profile).is_empty(),
                    "{} targets",
                    profile.id
                );
                assert!(
                    !resolved_domains(profile).is_empty(),
                    "{} domains",
                    profile.id
                );
            }
        }
    }

    #[test]
    fn recognizes_horizon_discord_steam_and_browser() {
        assert_eq!(
            match_profile("Meta Horizon Link", "Facebook Technologies, LLC", "")
                .unwrap()
                .id,
            "meta-horizon"
        );
        assert_eq!(
            match_profile("Discord", "Discord Inc.", "").unwrap().id,
            "discord"
        );
        let steam = match_profile(
            "Steam",
            "Valve Corporation",
            "E:\\Games\\Steam\\uninstall.exe",
        )
        .unwrap();
        assert_eq!(steam.id, "steam");
        assert_eq!(steam.kind, "dpi");
        assert_eq!(
            match_profile("Google Chrome", "Google LLC", "chrome.exe")
                .unwrap()
                .kind,
            "browser"
        );
        assert_eq!(
            match_profile("Telegram Desktop", "Telegram FZ-LLC", "")
                .unwrap()
                .kind,
            "telegram"
        );
        assert!(match_profile("WizTree v4.33", "Antibody Software", "").is_none());
    }

    #[test]
    fn filters_updates_runtimes_drivers_and_system_flags() {
        let mut entries = vec![
            raw("Discord", "Discord Inc.", "C:\\Discord", ""),
            raw(
                "Google Chrome",
                "Google LLC",
                "",
                "\"C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe\",0",
            ),
            raw(
                "WizTree v4.33",
                "Antibody Software",
                "E:\\WizTree\\",
                "E:\\WizTree\\WizTree.exe",
            ),
            raw("Node.js", "OpenJS Foundation", "", "node.exe"),
            raw(
                "Microsoft .NET Runtime - 8.0",
                "Microsoft Corporation",
                "",
                "",
            ),
            raw(
                "NVIDIA Графический драйвер 621.47",
                "NVIDIA Corporation",
                "",
                "",
            ),
            raw("NVIDIA App 11.0.9", "NVIDIA Corporation", "", ""),
            raw(
                "Intel(R) Computing Improvement Program",
                "Intel Corporation",
                "",
                "",
            ),
            raw("Autodesk Genuine Service", "Autodesk", "", ""),
            raw(
                "Autodesk AutoCAD 2027 - Русский",
                "Autodesk",
                "E:\\AutoCAD\\",
                "",
            ),
            raw("Steam", "Valve Corporation", "E:\\Steam", ""),
        ];
        let mut update = raw("Update for Discord", "Discord Inc.", "", "");
        update.release = "Security Update".into();
        entries.push(update);
        let mut system = raw("System Component", "Vendor", "", "");
        system.system = true;
        entries.push(system);
        let mut child = raw("Child Component", "Vendor", "", "");
        child.parent = "{PARENT}".into();
        entries.push(child);
        entries.push(raw("Discord", "Discord Inc.", "", "")); // duplicate
        let apps = finalize_entries(entries);
        let names: Vec<&str> = apps.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names.iter().filter(|n| **n == "Discord").count(), 1);
        assert!(names.contains(&"Google Chrome"));
        assert!(names.contains(&"Steam"));
        assert!(names.contains(&"NVIDIA App 11.0.9"));
        assert!(names.contains(&"Autodesk AutoCAD 2027 - Русский"));
        assert!(!names.contains(&"Node.js"));
        assert!(!names.contains(&"NVIDIA Графический драйвер 621.47"));
        assert!(!names.contains(&"Intel(R) Computing Improvement Program"));
        assert!(!names.contains(&"Autodesk Genuine Service"));
        assert!(!names.contains(&"Update for Discord"));
        assert!(!names.contains(&"System Component"));
        assert!(!names.contains(&"Child Component"));
        let chrome = apps.iter().find(|a| a.name == "Google Chrome").unwrap();
        assert!(chrome.executable.ends_with("chrome.exe"));
        assert_eq!(chrome.kind, "browser");
        let discord = apps.iter().find(|a| a.name == "Discord").unwrap();
        assert_eq!(discord.profile_key.as_deref(), Some("discord"));
        assert!(!discord.targets.is_empty());
    }

    #[test]
    fn app_specific_profiles_use_app_namespace_and_primary_url() {
        let apps = finalize_entries(vec![
            raw("Steam", "Valve Corporation", "E:\\Steam", ""),
            raw(
                "Meta Horizon Link",
                "Facebook Technologies, LLC",
                "E:\\Meta Horizon",
                "",
            ),
            raw("WizTree v4.33", "Antibody Software", "E:\\WizTree", ""),
        ]);
        let steam = apps.iter().find(|a| a.name == "Steam").unwrap();
        assert_eq!(steam.kind, "dpi");
        assert_eq!(steam.profile_key.as_deref(), Some("app:steam"));
        assert!(steam.domains.contains(&"steampowered.com".to_string()));
        assert_eq!(
            primary_url_for_profile_key("app:steam").as_deref(),
            Some("https://store.steampowered.com/")
        );
        let meta = apps.iter().find(|a| a.name == "Meta Horizon Link").unwrap();
        assert_eq!(meta.kind, "meta");
        assert!(meta.profile_key.is_none());
        assert!(meta.targets.iter().any(|u| u.contains("oculus.com")));
        let unknown = apps.iter().find(|a| a.name == "WizTree v4.33").unwrap();
        assert_eq!(unknown.kind, "unknown");
        assert!(unknown.profile_id.is_none());
        assert!(unknown.targets.is_empty());
    }

    #[test]
    fn inventory_json_shape_and_display_icon_parsing() {
        let json = r#"{"items":[{"name":"Discord","publisher":"Discord Inc.","version":"","location":"C:\\Discord","icon":"","system":false,"parent":"","release":""}]}"#;
        let apps = parse_registry_inventory(json).unwrap();
        assert_eq!(apps.len(), 1);
        assert_eq!(apps[0].kind, "dpi");
        assert_eq!(executable_from_icon("\"C:\\A\\a.exe\",0"), "C:\\A\\a.exe");
        assert_eq!(executable_from_icon("C:\\A\\a.exe,12"), "C:\\A\\a.exe");
        assert_eq!(executable_from_icon("C:\\A\\icon.ico"), "");
        assert!(parse_registry_inventory("").unwrap().is_empty());
    }

    #[tokio::test]
    #[ignore = "reads the live uninstall registry (read-only); run manually on Windows"]
    async fn live_scan_inventory_readonly() {
        let apps = scan_installed().await.expect("inventory scan must work");
        assert!(!apps.is_empty());
        println!("{} user-facing apps", apps.len());
        for app in &apps {
            println!(
                "{} | {} | {} | {:?}",
                app.name, app.publisher, app.kind, app.profile_key
            );
        }
    }
}
