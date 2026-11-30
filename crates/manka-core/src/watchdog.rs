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
const CONTROL_URLS: &[&str] = &["https://www.gstatic.com/generate_204", "https://ya.ru/"];

/// Success rate at or above which the strategy is considered healthy.
/// Probing goes through the same DPI filters as the browser, so demanding
/// 100% would flap on every single lost packet.
pub const HEALTHY_PERCENT: u32 = 80;
/// Consecutive degraded checks required before auto-fix may run.
pub const AUTOFIX_STREAK: u32 = 2;
/// Minimum pause between auto-fix runs. A full autoselect keeps the engine
/// down for minutes; running it often turns "self-healing" into self-harm.
pub const AUTOFIX_COOLDOWN_MS: i64 = 2 * 3_600_000;
/// A replacement strategy must score at least this to be applied at all…
pub const MIN_FIX_PERCENT: u32 = 50;
/// …and beat the currently active strategy by this many percentage points.
pub const MIN_IMPROVEMENT: u32 = 20;
/// Delay of the post-fix verification check.
pub const RECHECK_DELAY_MS: i64 = 5 * 60_000;

/// How many URLs of one target group the watchdog probes. Two representative
/// URLs per group are enough to notice a dead strategy without hammering the
/// network every interval.
const URLS_PER_GROUP: usize = 2;
const MAX_TARGETS: usize = 8;

#[derive(Serialize, Clone, Debug, Default)]
pub struct WatchdogReport {
    pub checked: bool,
    pub healthy: bool,
    /// 0..=100 — success rate over the probe targets.
    pub percent: u32,
    pub detail: String,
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

/// Probe targets: a couple of URLs per selected group plus up to two custom
/// ones. Never the alphabetical first-N of the merged list, which used to
/// bias the check towards whichever group sorted first.
pub fn targets(settings: &Settings) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for (id, _, urls) in crate::TARGET_GROUPS {
        if settings.targets.iter().any(|t| t == id) {
            out.extend(urls.iter().take(URLS_PER_GROUP).map(|u| u.to_string()));
        }
    }
    out.extend(settings.custom_target_urls().into_iter().take(2));
    out.dedup();
    out.truncate(MAX_TARGETS);
    out
}

/// Probe a small target set through the running engine. Cheap by design:
/// two requests per URL, short timeouts, at most [`MAX_TARGETS`] URLs.
pub async fn check(settings: &Settings) -> WatchdogReport {
    let targets = targets(settings);
    if targets.is_empty() {
        return WatchdogReport {
            checked: false,
            healthy: true,
            detail: "нет целей для проверки".into(),
            checked_at: crate::util::now_ms(),
            ..Default::default()
        };
    }
    // Two requests per URL: a single lost packet must not read as a dead
    // strategy. Timeout stays short so a full check takes seconds, not minutes.
    let sites = probe::check_sites(&targets, 2, 5, 6).await;
    let (percent, _) = probe::score(&sites);
    let ok: u32 = sites.iter().map(|s| s.ok).sum();
    let total: u32 = sites.iter().map(|s| s.total).sum();

    if percent >= HEALTHY_PERCENT {
        return WatchdogReport {
            checked: true,
            healthy: true,
            percent,
            detail: format!("{ok}/{total} запросов успешно"),
            checked_at: crate::util::now_ms(),
        };
    }

    // Targets fail — is it the strategy or the whole network?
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
    let control_ok: u32 = control.iter().map(|s| s.ok).sum();
    if control_ok == 0 {
        return WatchdogReport {
            checked: true,
            healthy: true, // не виновата стратегия — сети нет вовсе
            percent,
            detail: "цели недоступны, но и контрольные сайты не отвечают — похоже, пропал интернет"
                .into(),
            checked_at: crate::util::now_ms(),
        };
    }

    WatchdogReport {
        checked: true,
        healthy: false,
        percent,
        detail: format!(
            "доступность {percent}% ({ok}/{total}) — стратегия, похоже, перестала работать"
        ),
        checked_at: crate::util::now_ms(),
    }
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
    fn targets_take_two_urls_per_group() {
        let s = Settings::default(); // youtube + discord + general
        let t = targets(&s);
        // 2 URLs per selected group: 3 groups → 6 targets
        assert_eq!(t.len(), 6);
        // every selected group contributes, not just the alphabetically first
        assert!(t.iter().any(|u| u.contains("youtube")));
        assert!(t.iter().any(|u| u.contains("discord")));
        assert!(t
            .iter()
            .any(|u| u.contains("rutracker") || u.contains("instagram")));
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
