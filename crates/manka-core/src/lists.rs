//! External domain lists with mirrors and scheduled refresh.
//!
//! The effective hostlist the engine uses is the union of the built-in
//! `manka-hostlist.txt` and downloaded remote lists, de-duplicated into
//! `effective-hostlist.txt`. Banks/gov services stay protected by
//! `manka-exclude.txt`, which is applied separately.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use futures_util::StreamExt;
use serde::{Deserialize, Serialize};

use crate::http;
use crate::paths::Paths;
use crate::settings::Settings;

/// A list source: display name plus URLs tried in order (primary, mirrors).
pub struct ListSource {
    pub name: &'static str,
    pub urls: &'static [&'static str],
}

/// Built-in sources. Re-filter is the de-facto community list; jsDelivr is a
/// mirror for networks where raw.githubusercontent.com is blocked.
pub const DEFAULT_SOURCES: &[ListSource] = &[ListSource {
    name: "Re-filter (список доменов)",
    urls: &[
        "https://raw.githubusercontent.com/1andrevich/Re-filter-lists/main/domains_all.lst",
        "https://cdn.jsdelivr.net/gh/1andrevich/Re-filter-lists@main/domains_all.lst",
    ],
}];

const MAX_LIST_BYTES: u64 = 16 * 1024 * 1024;

#[derive(Serialize, Clone, Debug, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../app/src/lib/generated/")]
pub struct ListsReport {
    pub sources_ok: u32,
    pub sources_failed: u32,
    pub domains: u32,
    pub errors: Vec<String>,
    #[ts(type = "number")]
    pub updated_at: i64,
}

pub fn remote_list_file(paths: &Paths) -> PathBuf {
    paths.lists().join("remote-hostlist.txt")
}

/// Cloudflare-proxy domains used by tg-ws-proxy-rs. They are not blocked
/// resources by themselves, but the proxy's TLS/WS connections to them must be
/// desynced on networks where Cloudflare is filtered. The list is fetched from
/// the proxy's upstream, deobfuscated and merged into the effective hostlist.
pub fn tgws_domains_file(paths: &Paths) -> PathBuf {
    paths.lists().join("tgws-cf-domains.txt")
}

const TGWS_DOMAINS_ASSET: &str = include_str!("../assets/tgws-cf-domains.txt");
/// This is the same source hard-coded in `valnesfjord/tg-ws-proxy-rs`
/// (`src/default_domains.rs`, `DOMAINS_URL_PATH`). Keeping one URL means the
/// proxy binary and Manka's hostlist can never drift to different CF domains;
/// the fork's embedded fallback is only used when GitHub is unreachable.
const TGWS_DOMAINS_URL: &str =
    "https://raw.githubusercontent.com/Flowseal/tg-ws-proxy/refs/heads/main/.github/cfproxy-domains.txt";
const TGWS_DOMAINS_MAX_BYTES: u64 = 256 * 1024;

pub fn effective_hostlist_file(paths: &Paths) -> PathBuf {
    paths.lists().join("effective-hostlist.txt")
}

/// CIDR list used by the optional `--ipset` profiles. The user can paste it
/// or build it from DNS names; it is never downloaded behind their back.
pub fn ipset_file(paths: &Paths) -> PathBuf {
    paths.lists().join("ipset-all.txt")
}

/// The hostlist the engine should actually use: the merged file when it
/// exists, otherwise the built-in one.
pub fn effective_hostlist(paths: &Paths) -> PathBuf {
    let merged = effective_hostlist_file(paths);
    if merged.exists() {
        merged
    } else {
        paths.hostlist_file()
    }
}

/// Keep lines that look like hostnames: no comments, no blanks, no spaces.
/// A leading `^` is preserved: zapret uses it for an exact host without
/// subdomains.
fn normalize(text: &str, into: &mut BTreeSet<String>) {
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty()
            || line.starts_with('#')
            || line.starts_with('!')
            || line.starts_with("//")
        {
            continue;
        }
        let exact = line.starts_with('^');
        let line = line.trim_start_matches('^').trim();
        let line = line
            .trim_start_matches("+.")
            .trim_start_matches("*.")
            .to_lowercase();
        if line.len() > 253 || line.contains(char::is_whitespace) {
            continue;
        }
        if line
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
            && line.contains('.')
        {
            into.insert(if exact { format!("^{line}") } else { line });
        }
    }
}

/// Rebuild `effective-hostlist.txt` from the built-in list, remote lists and
/// the Telegram Cloudflare proxy domains.
pub fn rebuild_effective(paths: &Paths) -> std::io::Result<u32> {
    let mut domains = BTreeSet::new();
    if let Ok(text) = fs::read_to_string(paths.hostlist_file()) {
        normalize(&text, &mut domains);
    }
    if let Ok(text) = fs::read_to_string(remote_list_file(paths)) {
        normalize(&text, &mut domains);
    }
    // Lists installed from the store are plain domain files. They used to be
    // written to `lists/<store-id>.txt` and never read by the engine, so the
    // UI said "installed" while nothing changed.
    if let Ok(entries) = fs::read_dir(paths.store_lists()) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("txt") {
                continue;
            }
            if let Ok(text) = fs::read_to_string(&path) {
                normalize(&text, &mut domains);
            }
        }
    }
    if let Ok(text) = fs::read_to_string(tgws_domains_file(paths)) {
        normalize(&text, &mut domains);
    }
    let body: String = domains.iter().map(|d| format!("{d}\n")).collect();
    let file = effective_hostlist_file(paths);
    if fs::read(&file).ok().as_deref() != Some(body.as_bytes()) {
        crate::util::atomic_write(&file, body.as_bytes())?;
    }
    Ok(domains.len() as u32)
}

/// Create the managed Telegram proxy domain list from the built-in snapshot
/// when it does not exist yet, and rebuild the effective hostlist. Called on
/// every start. After the first successful upstream refresh the file is owned
/// by `refresh_tgws_domains` and replaced wholesale — merging the snapshot
/// into it here would resurrect domains that already died upstream.
pub fn ensure_defaults(paths: &Paths) -> std::io::Result<u32> {
    let file = tgws_domains_file(paths);
    if !file.exists() {
        crate::util::atomic_write(&file, TGWS_DOMAINS_ASSET.as_bytes())?;
    }
    rebuild_effective(paths)
}

/// Decode one entry of the proxy upstream's obfuscated CF domain list.
/// Every alphabetic character of the prefix is shifted backward by the number
/// of alphabetic characters, and `.com` is restored to `.co.uk`.
pub fn deobfuscate_cf_domain(encoded: &str) -> Option<String> {
    let prefix = encoded.trim().strip_suffix(".com")?;
    if prefix.is_empty() {
        return None;
    }
    let shift = prefix.chars().filter(|c| c.is_ascii_alphabetic()).count() as i32;
    let decoded: String = prefix
        .chars()
        .map(|c| {
            if c.is_ascii_lowercase() {
                let v = ((c as i32 - 'a' as i32 - shift).rem_euclid(26) as u8) + b'a';
                v as char
            } else if c.is_ascii_uppercase() {
                let v = ((c as i32 - 'A' as i32 - shift).rem_euclid(26) as u8) + b'A';
                v as char
            } else {
                c
            }
        })
        .collect();
    Some(format!("{decoded}.co.uk"))
}

/// Fetch the current Telegram proxy domain list, deobfuscate and store it.
/// The upstream file is the source of truth: the local copy is REPLACED, so
/// domains that died upstream disappear instead of accumulating forever (the
/// old merge-only behaviour slowly filled the proxy with dead hosts, each
/// costing a connect timeout). Returns true when the effective hostlist
/// changed.
pub async fn refresh_tgws_domains(paths: &Paths) -> bool {
    let Ok(text) = http::get_text(TGWS_DOMAINS_URL, TGWS_DOMAINS_MAX_BYTES).await else {
        return false;
    };
    let domains: BTreeSet<String> = text
        .lines()
        .filter_map(deobfuscate_cf_domain)
        .filter(|d| d.contains('.') && !d.contains(char::is_whitespace))
        .collect();
    if domains.is_empty() {
        return false;
    }
    let body = format!("{}\n", domains.into_iter().collect::<Vec<_>>().join("\n"));
    let file = tgws_domains_file(paths);
    if fs::read_to_string(&file)
        .map(|old| old == body)
        .unwrap_or(false)
    {
        return false;
    }
    if crate::util::atomic_write(&file, body.as_bytes()).is_err() {
        return false;
    }
    let _ = rebuild_effective(paths);
    true
}

fn user_sources(settings: &Settings) -> Vec<String> {
    settings
        .lists_sources
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter(|l| l.starts_with("https://"))
        .map(str::to_string)
        .collect()
}

/// Download all sources (built-in with mirrors + user URLs), merge and
/// rebuild the effective hostlist.
pub async fn update(paths: &Paths, settings: &Settings) -> ListsReport {
    let mut report = ListsReport::default();
    let mut domains = BTreeSet::new();

    for source in DEFAULT_SOURCES {
        let mut last_err = String::new();
        let mut ok = false;
        for url in source.urls {
            match http::get_text(url, MAX_LIST_BYTES).await {
                Ok(text) => {
                    normalize(&text, &mut domains);
                    ok = true;
                    break;
                }
                Err(e) => last_err = e,
            }
        }
        if ok {
            report.sources_ok += 1;
        } else {
            report.sources_failed += 1;
            report.errors.push(format!("{}: {last_err}", source.name));
        }
    }

    for url in user_sources(settings) {
        match http::get_text(&url, MAX_LIST_BYTES).await {
            Ok(text) => {
                normalize(&text, &mut domains);
                report.sources_ok += 1;
            }
            Err(e) => {
                report.sources_failed += 1;
                report.errors.push(e);
            }
        }
    }

    if report.sources_ok > 0 {
        let body: String = domains.iter().map(|d| format!("{d}\n")).collect();
        let _ = crate::util::atomic_write(&remote_list_file(paths), body.as_bytes());
        match rebuild_effective(paths) {
            Ok(total) => report.domains = total,
            Err(e) => report.errors.push(format!("effective-hostlist: {e}")),
        }
        report.updated_at = crate::util::now_ms();
    }
    // The Telegram proxy's Cloudflare domains must always be in the hostlist,
    // even when the regular list update failed.
    let _ = refresh_tgws_domains(paths).await;
    report
}

#[derive(Serialize, Clone, Debug, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../app/src/lib/generated/")]
pub struct ListsStatus {
    pub hostlist: u32,
    pub effective: u32,
    pub exclude: u32,
    pub scope: String,
    #[ts(type = "number")]
    pub last_update: i64,
    pub hostlist_path: String,
    pub exclude_path: String,
    pub effective_path: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../app/src/lib/generated/")]
pub struct HostFailure {
    pub domain: String,
    pub error: String,
    /// dns | timeout | tls | connect | network
    #[serde(default)]
    pub kind: String,
}

#[derive(Serialize, Clone, Debug, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../app/src/lib/generated/")]
pub struct HostlistCheckProgress {
    pub checked: u32,
    pub total: u32,
    pub failed: u32,
    pub dns_failed: u32,
    pub skipped_excluded: u32,
    pub cancelled: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../app/src/lib/generated/")]
pub struct HostlistCheckReport {
    #[ts(type = "number")]
    pub started_at: i64,
    #[ts(type = "number")]
    pub finished_at: i64,
    pub total: u32,
    pub checked: u32,
    pub failed: u32,
    #[serde(default)]
    pub dns_failed: u32,
    pub skipped_excluded: u32,
    pub cancelled: bool,
    pub failures: Vec<HostFailure>,
}

fn count_domains(path: &Path) -> u32 {
    fs::read_to_string(path)
        .map(|text| parse_domain_lines(&text).len() as u32)
        .unwrap_or(0)
}

pub fn status(paths: &Paths, settings: &Settings) -> ListsStatus {
    ListsStatus {
        hostlist: count_domains(&paths.hostlist_file()),
        effective: count_domains(&effective_hostlist_file(paths)),
        exclude: count_domains(&paths.exclude_list()),
        scope: settings.bypass_scope.clone(),
        last_update: settings.last_lists_update,
        hostlist_path: paths.hostlist_file().to_string_lossy().to_string(),
        exclude_path: paths.exclude_list().to_string_lossy().to_string(),
        effective_path: effective_hostlist_file(paths).to_string_lossy().to_string(),
    }
}

fn parse_domain_lines(text: &str) -> Vec<(String, bool)> {
    let mut out: Vec<(String, bool)> = Vec::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let exact = line.starts_with('^');
        let mut domain = line
            .trim_start_matches('^')
            .trim_start_matches("*.")
            .to_lowercase();
        while domain.ends_with('.') {
            domain.pop();
        }
        if domain.is_empty()
            || domain.len() > 253
            || !domain.contains('.')
            || domain.contains(char::is_whitespace)
        {
            continue;
        }
        if domain
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        {
            out.push((domain, exact));
        }
    }
    out
}

fn exclude_covers(domain: &str, exclude: &[(String, bool)]) -> bool {
    exclude.iter().any(|(blocked, exact)| {
        if *exact {
            domain == blocked
        } else {
            domain == blocked || domain.ends_with(&format!(".{blocked}"))
        }
    })
}

fn domains_for_check(
    paths: &Paths,
    include_excluded: bool,
    limit: Option<u32>,
) -> Result<(Vec<String>, u32), String> {
    let file = effective_hostlist_file(paths);
    let mut text = fs::read_to_string(&file)
        .map_err(|e| format!("Не удалось прочитать {}: {e}", file.display()))?;
    let mut set: BTreeSet<String> = parse_domain_lines(&text)
        .into_iter()
        .map(|(domain, _)| domain)
        .collect();
    if set.is_empty() {
        rebuild_effective(paths).map_err(|e| format!("Не удалось собрать список: {e}"))?;
        text = fs::read_to_string(&file)
            .map_err(|e| format!("Не удалось прочитать {}: {e}", file.display()))?;
        set = parse_domain_lines(&text)
            .into_iter()
            .map(|(domain, _)| domain)
            .collect();
    }
    let excluded = fs::read_to_string(paths.exclude_list())
        .map(|t| parse_domain_lines(&t))
        .unwrap_or_default();
    let mut out: Vec<String> = Vec::new();
    let mut skipped = 0u32;
    for domain in set {
        if !include_excluded && exclude_covers(&domain, &excluded) {
            skipped += 1;
            continue;
        }
        out.push(domain);
    }
    if let Some(limit) = limit.filter(|n| *n > 0) {
        let limit = limit as usize;
        if out.len() > limit {
            let step = (out.len() / limit).max(1);
            out = out.into_iter().step_by(step).take(limit).collect();
        }
    }
    Ok((out, skipped))
}

/// Probe every domain from the effective hostlist. A domain is considered
/// reachable when TLS and the HTTP response complete and up to 24 KB of the
/// body can be read; this catches both an SNI block and the 16–20 KB freeze.
pub async fn check_effective<F>(
    paths: &Paths,
    limit: Option<u32>,
    timeout_sec: u32,
    include_excluded: bool,
    cancel: &AtomicBool,
    progress: F,
) -> Result<HostlistCheckReport, String>
where
    F: Fn(&HostlistCheckProgress) + Send + Sync,
{
    let (domains, skipped_excluded) = domains_for_check(paths, include_excluded, limit)?;
    if domains.is_empty() {
        return Err("Список доменов пуст".into());
    }
    let total = domains.len() as u32;
    let client = crate::probe::client(timeout_sec.max(2));
    let mut report = HostlistCheckReport {
        started_at: crate::util::now_ms(),
        total,
        skipped_excluded,
        ..Default::default()
    };
    progress(&HostlistCheckProgress {
        total,
        skipped_excluded,
        ..Default::default()
    });

    let mut cancelled = false;
    for chunk in domains.chunks(256) {
        if cancel.load(Ordering::Relaxed) {
            cancelled = true;
            break;
        }
        let results = futures_util::stream::iter(chunk.iter().cloned())
            .map(|domain| {
                let client = client.clone();
                async move {
                    let result = crate::probe::check_reachable(&client, &domain).await;
                    (domain, result)
                }
            })
            .buffer_unordered(64)
            .collect::<Vec<_>>()
            .await;
        for (domain, result) in results {
            if let Err(error) = result {
                if error.kind == "dns" {
                    report.dns_failed += 1;
                }
                report.failures.push(HostFailure {
                    domain,
                    error: error.message,
                    kind: error.kind,
                });
            }
        }
        report.checked += chunk.len() as u32;
        report.failed = report.failures.len() as u32;
        progress(&HostlistCheckProgress {
            checked: report.checked,
            total,
            failed: report.failed,
            dns_failed: report.dns_failed,
            skipped_excluded,
            cancelled: false,
        });
    }
    report.cancelled = cancelled;
    report.finished_at = crate::util::now_ms();
    let report_file = paths.results().join("hostlist-check.json");
    crate::util::write_json(&report_file, &report)
        .map_err(|e| format!("Не удалось сохранить отчёт: {e}"))?;
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_filters_junk() {
        let mut set = BTreeSet::new();
        normalize(
            "# comment\nyoutube.com\n*.googlevideo.com\n+.#bad\nnot a domain\nlocalhost\nOK.Example.COM\n^dns.google\n",
            &mut set,
        );
        assert!(set.contains("youtube.com"));
        assert!(set.contains("googlevideo.com"));
        assert!(set.contains("ok.example.com"));
        assert!(set.contains("^dns.google"));
        assert!(!set.iter().any(|d| d.contains(' ')));
        assert!(!set.contains("localhost"));
    }

    #[test]
    fn deobfuscates_cf_domains() {
        assert_eq!(
            deobfuscate_cf_domain("virkgj.com").as_deref(),
            Some("pclead.co.uk")
        );
        assert_eq!(
            deobfuscate_cf_domain("zaftuzsftqdq.com").as_deref(),
            Some("nothingthere.co.uk")
        );
        assert_eq!(deobfuscate_cf_domain("not-a-domain"), None);
    }

    #[test]
    fn ensure_defaults_creates_tgws_file_once() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new(dir.path());
        fs::create_dir_all(paths.lists()).unwrap();
        fs::write(paths.hostlist_file(), "^dns.google\nyoutube.com\n").unwrap();
        let count = ensure_defaults(&paths).unwrap();
        assert!(count >= 21);
        let effective = fs::read_to_string(effective_hostlist_file(&paths)).unwrap();
        assert!(effective.contains("^dns.google"));
        assert!(effective.contains("youtube.com"));
        assert!(effective.contains("pclead.co.uk"));
        assert!(effective.contains("nothingthere.co.uk"));
        // an existing file is left untouched: after the first upstream
        // refresh it is owned by refresh_tgws_domains (wholesale replace)
        fs::write(tgws_domains_file(&paths), "custom.co.uk\n").unwrap();
        ensure_defaults(&paths).unwrap();
        let text = fs::read_to_string(tgws_domains_file(&paths)).unwrap();
        assert_eq!(text, "custom.co.uk\n");
        let effective = fs::read_to_string(effective_hostlist_file(&paths)).unwrap();
        assert!(effective.contains("custom.co.uk"));
        assert!(!effective.contains("pclead.co.uk"));
    }

    #[test]
    fn rebuild_merges_builtin_and_remote() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new(dir.path());
        fs::create_dir_all(paths.lists()).unwrap();
        fs::write(paths.hostlist_file(), "youtube.com\n discord.com \n").unwrap();
        fs::write(remote_list_file(&paths), "x.com\nyoutube.com\n").unwrap();
        let n = rebuild_effective(&paths).unwrap();
        assert_eq!(n, 3);
        let text = fs::read_to_string(effective_hostlist_file(&paths)).unwrap();
        assert!(text.contains("discord.com"));
        assert!(text.contains("x.com"));
        // effective file is preferred once it exists
        assert_eq!(effective_hostlist(&paths), effective_hostlist_file(&paths));
    }

    #[test]
    fn rebuild_merges_store_lists() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new(dir.path());
        fs::create_dir_all(paths.store_lists()).unwrap();
        fs::write(paths.hostlist_file(), "youtube.com\n").unwrap();
        fs::write(
            paths.store_lists().join("SNZEFL041.txt"),
            "blocked.example\n# comment\nyoutube.com\n",
        )
        .unwrap();
        let n = rebuild_effective(&paths).unwrap();
        assert_eq!(n, 2);
        let text = fs::read_to_string(effective_hostlist_file(&paths)).unwrap();
        assert!(text.contains("blocked.example"));
        assert!(text.contains("youtube.com"));
        // A non-txt file in the store folder must never leak into the list.
        fs::write(paths.store_lists().join("notes.md"), "evil.example\n").unwrap();
        rebuild_effective(&paths).unwrap();
        let text = fs::read_to_string(effective_hostlist_file(&paths)).unwrap();
        assert!(!text.contains("evil.example"));
    }

    #[test]
    fn user_sources_require_https() {
        let s = Settings {
            lists_sources: "https://example.com/list.txt\nhttp://evil/list\n# comment\n".into(),
            ..Default::default()
        };
        let urls = user_sources(&s);
        assert_eq!(urls, vec!["https://example.com/list.txt"]);
    }

    fn domain_list(text: &str) -> Vec<(String, bool)> {
        text.lines()
            .map(str::trim)
            .filter(|line| !line.is_empty() && !line.starts_with('#'))
            .map(|line| {
                let exact = line.starts_with('^');
                (line.trim_start_matches('^').to_ascii_lowercase(), exact)
            })
            .collect()
    }

    fn covered(host: &str, host_exact: bool, excluded: &str, excluded_exact: bool) -> bool {
        if host_exact || excluded_exact {
            host == excluded
        } else {
            host == excluded || host.ends_with(&format!(".{excluded}"))
        }
    }

    #[test]
    fn hostlist_and_exclude_do_not_overlap() {
        let host = domain_list(include_str!("../assets/manka-hostlist.txt"));
        let exclude = domain_list(include_str!("../assets/manka-exclude.txt"));
        for (h, hexact) in &host {
            for (e, eexact) in &exclude {
                assert!(
                    !covered(h, *hexact, e, *eexact),
                    "hostlist entry {h} is covered by exclude entry {e}"
                );
                assert!(
                    !covered(e, *eexact, h, *hexact),
                    "exclude entry {e} is covered by hostlist entry {h}"
                );
            }
        }
    }
}
