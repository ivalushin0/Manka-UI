//! Background self-healing ("сторож"): periodically probe the active bypass
//! and report degradation, so the shell can re-run autoselection before the
//! user even notices that "вчера всё работало, а сегодня YouTube мёртв".
//!
//! The watchdog is deliberately conservative: a single failed probe must never
//! trigger a strategy change. The shell applies auto-fix only when
//! [`autofix_allowed`] and [`is_worth_applying`] agree, and verifies the fix
//! with a re-check afterwards (rolling back on failure).

use serde::Serialize;

use crate::probe;
use crate::settings::Settings;

/// URLs that are never blocked and therefore must answer even when the
/// strategy is broken. If they fail too, the problem is the network itself
/// and re-picking a strategy would not help.
pub const CONTROL_URLS: &[&str] = &["https://www.gstatic.com/generate_204", "https://ya.ru/"];

/// Success rate at or above which the strategy is considered healthy.
/// Probing goes through the same DPI filters as the browser, so demanding
/// 100% would flap on every single lost packet. Unavailable groups are listed
/// in the report but are not a hard gate: a strategy that keeps YouTube alive
/// must not be re-picked just because Discord or Instagram are blocked at the
/// IP level on this ISP.
pub const HEALTHY_PERCENT: u32 = 60;
/// Consecutive degraded checks required before auto-fix may run.
pub const AUTOFIX_STREAK: u32 = 2;
/// Wait before confirming a first degraded reading. Using 45s instead of the
/// full 15-minute interval prevents a morning network/ISP shift from leaving
/// the user without YouTube for 16 minutes while still ignoring single blips.
pub const RECHECK_ON_FAIL_MS: i64 = 45_000;
/// Minimum pause between auto-fix runs. A full autoselect keeps the engine
/// down for minutes; running it often turns "self-healing" into self-harm.
pub const AUTOFIX_COOLDOWN_MS: i64 = 2 * 3_600_000;
/// A replacement strategy must score at least this to be applied at all…
pub const MIN_FIX_PERCENT: u32 = 50;
/// …and beat the currently active strategy by this many percentage points.
pub const MIN_IMPROVEMENT: u32 = 20;
/// Delay of the post-fix verification check.
pub const RECHECK_DELAY_MS: i64 = 5 * 60_000;

/// Subresources without which YouTube does not actually play. A strategy can
/// score 85% overall while `youtubei.googleapis.com` is dead — the site opens,
/// the video never starts. Such a strategy must never count as healthy.
const CRITICAL_URLS: &[&str] = &[
    "https://www.youtube.com/",
    "https://youtubei.googleapis.com/",
];

#[derive(Serialize, Clone, Debug, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../app/src/lib/generated/")]
pub struct WatchdogReport {
    pub checked: bool,
    pub healthy: bool,
    /// 0..=100 — success rate over the probe targets.
    pub percent: u32,
    /// false when even the never-blocked control sites failed. The shell then
    /// stops the engine once and re-checks, to tell "no internet" apart from
    /// "the bypass broke the internet".
    pub control_ok: bool,
    pub detail: String,
    #[ts(type = "number")]
    pub checked_at: i64,
}

/// Whether the auto-fix may start: several consecutive degraded checks and
/// the cooldown since the previous fix has expired.
pub fn autofix_allowed(streak: u32, last_fix: i64, now: i64) -> bool {
    streak >= AUTOFIX_STREAK && now - last_fix >= AUTOFIX_COOLDOWN_MS
}

/// Whether the strategy found by auto-fix is actually worth switching to.
/// `current_percent` is the score of the currently active strategy measured
/// in the same run (it is always a candidate); without it any acceptable
/// score is fine.
pub fn is_worth_applying(best_percent: u32, current_percent: Option<u32>) -> bool {
    if best_percent < MIN_FIX_PERCENT {
        return false;
    }
    match current_percent {
        Some(cur) => best_percent >= cur.saturating_add(MIN_IMPROVEMENT),
        None => true,
    }
}

/// Ranked variant: a strategy that fixes YouTube's critical resources wins
/// even when its aggregate score is lower. The 85%-but-broken-YouTube strategy
/// used to block this switch because 85 + 20 > 100.
pub fn is_worth_applying_ranked(
    best_percent: u32,
    best_critical_ok: bool,
    current_percent: Option<u32>,
    current_critical_ok: bool,
) -> bool {
    if best_critical_ok && !current_critical_ok && best_percent >= MIN_FIX_PERCENT {
        return true;
    }
    is_worth_applying(best_percent, current_percent)
}

/// Probe the same targets as autoselect. This used to be a separate list with
/// a hard cap of 10 URLs, so the watchdog measured 85% for a strategy that
/// autoselect had scored 76%, and the two features fought each other. The
/// shared builder also keeps Telegram out while the MTProto proxy is enabled.
pub fn targets(settings: &Settings) -> Vec<String> {
    crate::target_urls(settings, settings.autoselect_full)
}

/// Probe a small target set through the running engine. Cheap by design:
/// two requests per URL, short timeouts, at most [`MAX_TARGETS`] URLs.
pub async fn check(settings: &Settings) -> WatchdogReport {
    if settings.engine == crate::model::Engine::Byedpi {
        probe::set_socks_proxy(Some(settings.byedpi_socks_url()));
    } else {
        probe::set_socks_proxy(None);
    }
    // Use the same request count and timeout as autoselect. Otherwise the same
    // strategy is scored against a different reality in the two screens. The
    // UI already bounds these values; max(1) protects an old settings file.
    let requests = settings.autoselect_requests.max(1);
    let timeout = settings.autoselect_timeout.max(2);
    let mut targets = targets(settings);
    if targets.iter().any(|u| u.contains("youtube.com")) {
        targets.extend(probe::youtube_video_targets(timeout).await);
    }
    if targets.is_empty() {
        return WatchdogReport {
            checked: false,
            healthy: true,
            detail: "нет целей для проверки".into(),
            checked_at: crate::util::now_ms(),
            ..Default::default()
        };
    }
    let sites = probe::check_sites(&targets, requests, timeout, 8).await;
    let (percent, _) = probe::score(&sites);
    let ok: u32 = sites.iter().map(|s| s.ok).sum();
    let total: u32 = sites.iter().map(|s| s.total).sum();
    let pages_ok = CRITICAL_URLS.iter().all(|url| {
        sites
            .iter()
            .find(|s| s.url == *url)
            .map(|s| s.ok > 0)
            .unwrap_or(true)
    });
    let video: Vec<&crate::model::SiteResult> = sites
        .iter()
        .filter(|s| s.url.contains("googlevideo.com") && s.url.contains("/generate_204"))
        .collect();
    let video_ok = video.is_empty() || video.iter().any(|s| s.ok > 0);
    let critical_ok = pages_ok && video_ok;

    // A group is "alive" when at least one of its probed URLs answers. A
    // provider may block Discord/Instagram at the IP level while YouTube works
    // fine; that is not a reason to tear down a working YouTube strategy.
    let mut failed_groups: Vec<&str> = Vec::new();
    for (id, title, urls) in crate::TARGET_GROUPS {
        if !settings.targets.iter().any(|t| t == id) {
            continue;
        }
        if *id == "telegram" && settings.tgws_enabled {
            continue;
        }
        let probed: Vec<&&str> = urls
            .iter()
            .filter(|u| sites.iter().any(|s| s.url == **u))
            .collect();
        if probed.is_empty() {
            continue;
        }
        let any_ok = probed.iter().any(|u| {
            sites
                .iter()
                .find(|s| s.url == ***u)
                .map(|s| s.ok > 0)
                .unwrap_or(false)
        });
        if !any_ok {
            failed_groups.push(title);
        }
    }
    // An unavailable group is not automatically a broken strategy: Instagram,
    // Facebook and Discord voice are often blocked at the IP level, where no
    // DPI desync can help. Treat them as information, not as a reason to tear
    // down a strategy that keeps YouTube and the rest of the internet alive.
    // The hard gates are aggregate success, YouTube's critical resources and
    // the never-blocked control sites.
    let groups_ok = failed_groups.is_empty();
    let control_ok = control_reachable().await;

    if percent >= HEALTHY_PERCENT && critical_ok && control_ok {
        return WatchdogReport {
            checked: true,
            healthy: true,
            percent,
            control_ok: true,
            detail: if groups_ok {
                format!("{ok}/{total} запросов успешно")
            } else {
                format!(
                    "{ok}/{total} запросов успешно; недоступны: {}",
                    failed_groups.join(", ")
                )
            },
            checked_at: crate::util::now_ms(),
        };
    }
    let critical_note = if critical_ok {
        String::new()
    } else {
        " Ключевые ресурсы YouTube не отвечают — видео не запустится.".to_string()
    };
    let group_note = if groups_ok {
        String::new()
    } else {
        format!(" Недоступные группы: {}.", failed_groups.join(", "))
    };
    WatchdogReport {
        checked: true,
        healthy: false,
        percent,
        control_ok,
        detail: if control_ok {
            format!(
                "доступность {percent}% ({ok}/{total}) — стратегия, похоже, перестала работать.{critical_note}{group_note}"
            )
        } else {
            "контрольные сайты не отвечают — проверяю, не сломал ли обход сеть".into()
        },
        checked_at: crate::util::now_ms(),
    }
}

/// Whether the never-blocked control sites answer. Used to separate a dead
/// ISP link from a bypass that intercepts and breaks otherwise working traffic.
pub async fn control_reachable() -> bool {
    let control = probe::check_sites(
        &CONTROL_URLS
            .iter()
            .map(|s| s.to_string())
            .collect::<Vec<_>>(),
        1,
        5,
        2,
    )
    .await;
    control.iter().any(|s| s.ok > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_targets_report_not_checked() {
        // all_targets() of default settings is non-empty, so build one that is
        let mut s = Settings::default();
        s.targets.clear();
        s.custom_targets.clear();
        let rt = tokio::runtime::Runtime::new().unwrap();
        let r = rt.block_on(check(&s));
        assert!(!r.checked);
    }

    #[test]
    fn targets_cover_each_group_and_youtube_api() {
        let s = Settings::default(); // every group except Telegram
        let t = targets(&s);
        assert!(t.len() >= 10);
        assert!(t.iter().any(|u| u == "https://www.youtube.com/"));
        assert!(t.iter().any(|u| u.contains("youtubei.googleapis.com")));
        assert!(t.iter().any(|u| u.contains("discord")));
        assert!(t.iter().any(|u| u.contains("rutracker")));
        assert!(t.iter().any(|u| u.contains("instagram")));
        assert!(t.iter().any(|u| u.contains("facebook")));
        assert!(t.iter().any(|u| u.contains("tiktok")));
        assert!(t.iter().any(|u| u.contains("cloudflare")));
        assert!(!t.iter().any(|u| u.contains("telegram")));
    }

    #[test]
    fn full_mode_probes_more_urls_than_quick_mode() {
        let s = Settings::default();
        let quick = targets(&s);
        let mut full_settings = s.clone();
        full_settings.autoselect_full = true;
        let full = targets(&full_settings);
        assert!(full.len() > quick.len());
    }

    #[test]
    fn telegram_is_skipped_while_proxy_is_enabled() {
        let mut s = Settings {
            targets: vec!["youtube".into(), "telegram".into()],
            tgws_enabled: true,
            ..Default::default()
        };
        let t = targets(&s);
        assert!(!t.iter().any(|u| u.contains("telegram")));
        s.tgws_enabled = false;
        let t = targets(&s);
        assert!(t.iter().any(|u| u.contains("telegram")));
    }

    #[test]
    fn targets_include_custom_urls() {
        let mut s = Settings::default();
        s.targets.clear();
        s.custom_targets = "example.com\n# comment\nhttps://test.org/path".into();
        let t = targets(&s);
        assert_eq!(t, vec!["https://example.com/", "https://test.org/path"]);
    }

    #[test]
    fn autofix_requires_streak_and_cooldown() {
        let now = 10 * AUTOFIX_COOLDOWN_MS;
        // streak too short
        assert!(!autofix_allowed(1, 0, now));
        // streak ok, no previous fix
        assert!(autofix_allowed(AUTOFIX_STREAK, 0, now));
        // cooldown not expired
        assert!(!autofix_allowed(AUTOFIX_STREAK, now - 1000, now));
        // cooldown expired
        assert!(autofix_allowed(
            AUTOFIX_STREAK,
            now - AUTOFIX_COOLDOWN_MS,
            now
        ));
    }

    #[test]
    fn worth_applying_needs_margin_over_current() {
        // below the floor — never
        assert!(!is_worth_applying(10, None));
        assert!(!is_worth_applying(MIN_FIX_PERCENT - 1, Some(0)));
        // no current measurement — floor is enough
        assert!(is_worth_applying(MIN_FIX_PERCENT, None));
        // current is close — not worth the churn
        assert!(!is_worth_applying(90, Some(85)));
        assert!(!is_worth_applying(100, Some(95)));
        // clear improvement — apply
        assert!(is_worth_applying(90, Some(60)));
        // current is perfect — nothing to gain
        assert!(!is_worth_applying(100, Some(100)));
    }
}
