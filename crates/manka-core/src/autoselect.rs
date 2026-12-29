//! Strategy autoselection: try candidates one by one, probe the same target
//! set through each, rank by success rate and latency.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::history::{HistoryRun, SavedResult};
use crate::model::{Engine, SiteResult, Source, Strategy};
use crate::paths::Paths;
use crate::probe;
use crate::runner::ProcessManager;
use crate::settings::Settings;

#[derive(Serialize, Deserialize, Clone, Debug, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../app/src/lib/generated/")]
pub struct AutoRequest {
    pub engines: Vec<Engine>,
    pub targets: Vec<String>,
    pub full: bool,
    pub include_store: bool,
    pub requests: u32,
    pub timeout_sec: u32,
    pub stop_after_perfect: u32,
    /// None = global run (split into a common strategy and per-service
    /// profiles). Some(id) = scoped run for one service tab.
    pub service_id: Option<String>,
}

/// One service decision made by a global autoselection run. `dedicated` means
/// the service works noticeably better on `strategy_id` than on the common
/// strategy, so the apply step will add a profile for it.
#[derive(Serialize, Clone, Debug, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../app/src/lib/generated/")]
pub struct ServiceChoice {
    pub id: String,
    pub name: String,
    pub strategy_id: String,
    pub strategy_name: String,
    pub template: String,
    pub percent: u32,
    pub ok: u32,
    pub total: u32,
    pub dedicated: bool,
    /// Domains the dedicated profile must match. Empty for the common choice.
    #[serde(default)]
    pub domains: Vec<String>,
}

#[derive(Serialize, Clone, Debug, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../app/src/lib/generated/")]
pub struct CandidateResult {
    pub strategy_id: String,
    pub name: String,
    pub engine: Engine,
    pub source: Source,
    pub template: String,
    pub percent: u32,
    pub ok: u32,
    pub total: u32,
    #[ts(type = "number")]
    pub avg_ms: u64,
    pub sites: Vec<SiteResult>,
    pub start_error: Option<String>,
    /// All YouTube-critical resources (main page + API) answered.
    pub critical_ok: bool,
    /// The never-blocked control sites still work with this strategy, i.e. the
    /// bypass did not break normal internet.
    pub control_ok: bool,
}

#[derive(Serialize, Clone, Debug, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../app/src/lib/generated/")]
pub struct AutoState {
    pub phase: String,
    pub engines: Vec<Engine>,
    pub current: u32,
    pub total: u32,
    pub current_name: String,
    pub current_engine: Option<Engine>,
    pub targets: Vec<String>,
    pub baseline: Vec<SiteResult>,
    pub results: Vec<CandidateResult>,
    pub error: Option<String>,
    /// Scoped run: the service's primary URL is unreachable at TCP/IP level.
    /// No DPI strategy can fix it; the UI blocks applying a false-positive
    /// strategy and explains that a tunnel/VPN is required.
    #[serde(default)]
    pub ip_block: Option<crate::model::IpBlockInfo>,
    /// Set for a service-scoped run; empty for a global run.
    pub scope_id: Option<String>,
    /// Global run: the strategy chosen for everything that has no dedicated
    /// profile.
    pub common: Option<ServiceChoice>,
    /// Global run: one row per tested service group, with `dedicated` marking
    /// the groups that need their own profile.
    pub services: Vec<ServiceChoice>,
}

impl AutoState {
    pub fn sorted(&self) -> Vec<&CandidateResult> {
        let mut v: Vec<&CandidateResult> = self.results.iter().collect();
        v.sort_by(|a, b| {
            b.percent.cmp(&a.percent).then_with(|| {
                let am = if a.avg_ms == 0 { u64::MAX } else { a.avg_ms };
                let bm = if b.avg_ms == 0 { u64::MAX } else { b.avg_ms };
                am.cmp(&bm)
            })
        });
        v
    }

    /// The best strategy, ranked by what actually matters:
    /// 1. normal internet still works (control sites),
    /// 2. YouTube's main page and API both work,
    /// 3. aggregate success rate.
    ///
    /// A raw 85% strategy that leaves `youtubei.googleapis.com` dead used to
    /// beat an 80% strategy that plays YouTube; the user saw a black player.
    pub fn best(&self) -> Option<&CandidateResult> {
        let sorted = self.sorted();
        sorted
            .iter()
            .find(|r| r.control_ok && r.critical_ok && r.percent > 0)
            .or_else(|| sorted.iter().find(|r| r.control_ok && r.percent > 0))
            .or_else(|| sorted.iter().find(|r| r.percent > 0))
            .copied()
    }

    pub fn best_by_engine(&self) -> Vec<CandidateResult> {
        let mut out: Vec<CandidateResult> = Vec::new();
        for engine in &self.engines {
            let sorted = self.sorted();
            if let Some(best) = sorted
                .iter()
                .find(|r| r.percent > 0 && r.engine == *engine && r.control_ok && r.critical_ok)
                .or_else(|| {
                    sorted
                        .iter()
                        .find(|r| r.percent > 0 && r.engine == *engine && r.control_ok)
                })
                .or_else(|| sorted.iter().find(|r| r.percent > 0 && r.engine == *engine))
            {
                out.push((**best).clone());
            }
        }
        out
    }
}

#[derive(Clone, Debug)]
struct GroupScore {
    id: &'static str,
    name: &'static str,
    ok: u32,
    total: u32,
    percent: u32,
}

/// Per-group score of one candidate. Only URLs that were actually probed are
/// counted, so a quick run (two URLs per group) still produces a decision for
/// every selected group.
fn group_scores(result: &CandidateResult) -> Vec<GroupScore> {
    let mut out: Vec<GroupScore> = Vec::new();
    for (id, name, urls) in crate::TARGET_GROUPS {
        if *id == "telegram" {
            continue;
        }
        let mut ok = 0u32;
        let mut total = 0u32;
        let mut found = false;
        for url in urls.iter() {
            if let Some(site) = result.sites.iter().find(|s| s.url == *url) {
                found = true;
                ok += site.ok;
                total += site.total;
            }
        }
        if *id == "discord" {
            if let Some(site) = result
                .sites
                .iter()
                .find(|s| s.url == crate::probe::DISCORD_GATEWAY_URL)
            {
                found = true;
                ok += site.ok;
                total += site.total;
            }
            // Voice is the part of Discord that TLS probes cannot see: the RTC
            // control socket is TCP/8443 and the media path is UDP. Counting both
            // makes autoselection prefer a candidate whose voice pipeline really
            // works, instead of a 100% TLS score with a dead call.
            for site in result
                .sites
                .iter()
                .filter(|s| s.url.starts_with("voice://") || s.url.starts_with("voice-rtc://"))
            {
                found = true;
                ok += site.ok;
                total += site.total;
            }
        }
        if found && total > 0 {
            out.push(GroupScore {
                id,
                name,
                ok,
                total,
                percent: ok.saturating_mul(100) / total,
            });
        }
    }
    out
}

fn choice(
    id: &str,
    name: &str,
    candidate: &CandidateResult,
    score: &GroupScore,
    dedicated: bool,
    domains: Vec<String>,
) -> ServiceChoice {
    ServiceChoice {
        id: id.to_string(),
        name: name.to_string(),
        strategy_id: candidate.strategy_id.clone(),
        strategy_name: candidate.name.clone(),
        template: candidate.template.clone(),
        percent: score.percent,
        ok: score.ok,
        total: score.total,
        dedicated,
        domains,
    }
}

/// General sites are a catch-all. A dedicated profile for them must not steal
/// Instagram/Facebook/TikTok traffic: those have their own measurements and
/// often work on the common strategy. The remaining hosts are exactly the
/// non-service sites (X, LinkedIn, Rutracker, Proton, OpenDesign).
fn general_profile_domains() -> Vec<String> {
    let mut out = crate::group_domains("general");
    let mut others: Vec<String> = Vec::new();
    for group in ["instagram", "facebook", "tiktok", "youtube", "discord"] {
        others.extend(crate::group_domains(group));
    }
    out.retain(|d| {
        !others
            .iter()
            .any(|o| d == o || d.ends_with(&format!(".{o}")))
    });
    for domain in out.clone() {
        if let Some(parent) = domain.strip_prefix("www.") {
            if !out.iter().any(|d| d == parent) {
                out.push(parent.to_string());
            }
        }
    }
    out
}

/// Decide which candidate is the common strategy and which service groups
/// need their own profile. The common strategy is the one that keeps normal
/// internet alive and is perfect on the most groups; a group gets a dedicated
/// profile only when another candidate is clearly better on that group.
fn choose_services(state: &AutoState) -> (Option<ServiceChoice>, Vec<ServiceChoice>) {
    // Build the split from atomic (non-composite) candidates so an older
    // composite never hides that one service needed a dedicated profile.
    let mut candidates: Vec<&CandidateResult> = state
        .results
        .iter()
        .filter(|r| {
            r.start_error.is_none() && r.total > 0 && !r.strategy_id.starts_with("user-composite-")
        })
        .collect();
    if candidates.is_empty() {
        candidates = state
            .results
            .iter()
            .filter(|r| r.start_error.is_none() && r.total > 0)
            .collect();
    }
    if candidates.is_empty() {
        return (None, Vec::new());
    }
    let scores: Vec<Vec<GroupScore>> = candidates.iter().map(|c| group_scores(c)).collect();

    let mut common_index = 0usize;
    let mut common_key = (
        false,
        0usize,
        0usize,
        false,
        0u32,
        std::cmp::Reverse(u64::MAX),
    );
    for (i, candidate) in candidates.iter().enumerate() {
        let perfect = scores[i].iter().filter(|g| g.percent == 100).count();
        let good = scores[i].iter().filter(|g| g.percent >= 80).count();
        let key = (
            candidate.control_ok,
            perfect,
            good,
            candidate.critical_ok,
            candidate.percent,
            std::cmp::Reverse(candidate.avg_ms),
        );
        if i == 0 || key > common_key {
            common_key = key;
            common_index = i;
        }
    }
    let common = candidates[common_index];
    let common_score = &scores[common_index];
    let common_choice = common_score
        .iter()
        .find(|g| g.id == "general")
        .map(|g| choice("common", "Общая стратегия", common, g, false, Vec::new()))
        .or_else(|| {
            common_score
                .first()
                .map(|g| choice("common", "Общая стратегия", common, g, false, Vec::new()))
        })
        .map(|mut c| {
            // The split card shows the overall result; per-service rows keep
            // their own group percentage.
            c.percent = common.percent;
            c.ok = common.ok;
            c.total = common.total;
            c
        });

    let mut services: Vec<ServiceChoice> = Vec::new();
    for group in common_score {
        // Cloudflare CDN is a probe bucket, not a user-facing service. General
        // sites are eligible: if the common fails X/LinkedIn, that needs its
        // own narrowly scoped profile too.
        if group.id == "cdn" {
            continue;
        }
        let mut best_index = common_index;
        let mut best_score = group.clone();
        for (i, candidate) in candidates.iter().enumerate() {
            let Some(score) = scores[i].iter().find(|g| g.id == group.id) else {
                continue;
            };
            let youtube_ok = group.id != "youtube" || candidate.critical_ok;
            let best_youtube_ok = group.id != "youtube" || candidates[best_index].critical_ok;
            let better = score.percent > best_score.percent
                || (score.percent == best_score.percent && youtube_ok && !best_youtube_ok)
                || (score.percent == best_score.percent
                    && youtube_ok == best_youtube_ok
                    && candidate.control_ok
                    && !candidates[best_index].control_ok)
                || (score.percent == best_score.percent
                    && youtube_ok == best_youtube_ok
                    && candidate.control_ok == candidates[best_index].control_ok
                    && candidate.avg_ms != 0
                    && (candidates[best_index].avg_ms == 0
                        || candidate.avg_ms < candidates[best_index].avg_ms));
            if better {
                best_index = i;
                best_score = score.clone();
            }
        }
        let best = candidates[best_index];
        let common_percent = group.percent;
        let best_percent = best_score.percent;
        let youtube_critical = group.id != "youtube" || best.critical_ok || !common.critical_ok;
        let clearly_better = best_percent >= common_percent.saturating_add(10)
            || (common_percent < 80 && best_percent >= 80);
        let dedicated =
            best_index != common_index && clearly_better && best_percent >= 50 && youtube_critical;
        if dedicated {
            let domains = if group.id == "general" {
                general_profile_domains()
            } else {
                crate::group_domains(group.id)
            };
            services.push(choice(
                group.id,
                group.name,
                best,
                &best_score,
                true,
                domains,
            ));
        } else {
            services.push(choice(
                group.id,
                group.name,
                common,
                group,
                false,
                Vec::new(),
            ));
        }
    }

    (common_choice, services)
}

/// Voice is the one path where "the provider blocks it by IP" and "our strategy
/// broke it" look identical in the TLS score. The baseline (no bypass) tells
/// them apart: if voice already failed there, no DPI trick will help; if it
/// worked, the added voice/media profile is what killed it.
fn voice_block_error(state: &AutoState) -> Option<String> {
    let voice = |sites: &[SiteResult]| {
        sites
            .iter()
            .find(|s| s.url.starts_with("voice://"))
            .cloned()
    };
    let baseline = voice(&state.baseline)?;
    let voices: Vec<SiteResult> = state
        .results
        .iter()
        .filter_map(|r| voice(&r.sites))
        .collect();
    if voices.is_empty() || voices.iter().any(|v| v.ok > 0) {
        return None;
    }
    if baseline.ok == 0 {
        Some(
            "Голосовой сервер Discord не отвечает даже без обхода: провайдер блокирует его по IP. Стратегии DPI это не лечат — нужен VPN/WARP или другой маршрут.".into(),
        )
    } else {
        Some(
            "Голос Discord работал без обхода, но ни одна стратегия его не сохранила. Отключите «Голос Discord» в настройках и запустите подбор заново, либо обновите Manka.".into(),
        )
    }
}

/// Primary page URL of a scoped service run. Built-in groups use their first
/// target; custom services use the URL the user originally entered.
fn scoped_primary_url(settings: &Settings, request: &AutoRequest) -> Option<String> {
    let id = request.service_id.as_deref()?.trim();
    if let Some(custom_id) = id.strip_prefix("custom:") {
        let service = settings
            .custom_services
            .iter()
            .find(|s| s.id == custom_id)?;
        let url = service.url.trim();
        return (!url.is_empty()).then(|| url.to_string());
    }
    if let Some(url) = crate::apps::primary_url_for_profile_key(id) {
        return Some(url);
    }
    crate::TARGET_GROUPS
        .iter()
        .find(|(group_id, _, _)| *group_id == id)
        .and_then(|(_, _, urls)| urls.first().map(|url| (*url).to_string()))
}

fn ip_block_error(info: &crate::model::IpBlockInfo) -> String {
    format!(
        "IP-блокировка: {} ({}) не принимают TCP-соединения — нужен VPN/WARP или другой туннель.",
        info.host,
        info.ips.join(", ")
    )
}

/// Telegram web/API cannot be fixed by a DPI desync: the endpoints are blocked
/// at the IP level and are restored by the MTProto proxy. Probing them during
/// DPI autoselection marks every candidate degraded and prevents "perfect".
fn is_telegram_url(url: &str) -> bool {
    url.contains("telegram.org") || url.contains("t.me")
}

fn probe_targets(settings: &Settings, request: &AutoRequest) -> Vec<String> {
    let mut targets = request.targets.clone();
    if settings.tgws_enabled {
        targets.retain(|u| !is_telegram_url(u));
    }
    if targets.is_empty() {
        request.targets.clone()
    } else {
        targets
    }
}

/// A strategy is only acceptable when the resources YouTube actually needs
/// answered. If YouTube is not among the selected targets, every strategy is
/// fine from this point of view.
fn critical_ok(sites: &[SiteResult]) -> bool {
    let pages_ok = [
        "https://www.youtube.com/",
        "https://youtubei.googleapis.com/",
    ]
    .iter()
    .all(|url| {
        sites
            .iter()
            .find(|s| s.url == *url)
            .map(|s| s.ok > 0)
            .unwrap_or(true)
    });
    // If the run has real `rr*.googlevideo.com` edges, at least one must
    // answer: YouTube picks another edge when one is blocked, so requiring
    // every discovered host would reject a strategy that actually plays.
    let video: Vec<&SiteResult> = sites
        .iter()
        .filter(|s| s.url.contains("googlevideo.com") && s.url.contains("/generate_204"))
        .collect();
    let video_ok = video.is_empty() || video.iter().any(|s| s.ok > 0);
    // Discord's web roots answer even when the client gateway is dead.
    let discord = sites.iter().find(|s| s.url == probe::DISCORD_GATEWAY_URL);
    let discord_ok = discord.map(|s| s.ok > 0).unwrap_or(true);
    pages_ok && video_ok && discord_ok
}

/// Existing presets: the active strategy, Manka's built-ins and the store kits.
/// These keep their human names and are always tested first.
fn is_composite(s: &Strategy) -> bool {
    s.tags.iter().any(|t| t == "composite")
}

fn ready_candidates(
    strategies: &[Strategy],
    settings: &Settings,
    request: &AutoRequest,
) -> Vec<Strategy> {
    let mut out: Vec<Strategy> = Vec::new();
    // Feed atomic strategies into global autoselect so `choose_services` builds
    // a clean split, while still keeping the currently active strategy (even if
    // it is already a composite) so callers like the watchdog can compare new
    // candidates against what is actually running.
    let global = request.service_id.is_none();
    for engine in &request.engines {
        let active = settings.active_strategy(*engine).and_then(|id| {
            strategies
                .iter()
                .find(|s| &s.id == id && s.engine == *engine)
                .cloned()
        });
        let current = active.or_else(|| {
            strategies
                .iter()
                .find(|s| s.engine == *engine && s.source == Source::Builtin)
                .cloned()
        });
        if let Some(c) = current {
            out.push(c);
        }
        out.extend(
            strategies
                .iter()
                .filter(|s| s.engine == *engine && s.source == Source::Builtin)
                .cloned(),
        );
        // Strategies saved by the user or kept from another network are ready-made
        // candidates too. Android treats STORE, USER, BUILTIN and AUTO the same way:
        // testing them does not create a new preset.
        out.extend(
            strategies
                .iter()
                .filter(|s| {
                    s.engine == *engine
                        && matches!(s.source, Source::User | Source::Auto)
                        && !(global && is_composite(s))
                })
                .cloned(),
        );
        if request.include_store {
            let store_limit = if request.full { usize::MAX } else { 6 };
            out.extend(
                strategies
                    .iter()
                    .filter(|s| {
                        s.engine == *engine
                            && matches!(s.source, Source::Store | Source::Zapretgui)
                    })
                    .take(store_limit)
                    .cloned(),
            );
        }
    }
    dedup_candidates(&mut out);
    out
}

/// Generated variations, used only when the ready-made presets are not good
/// enough or when the user explicitly asked for a full scan.
fn generated_candidates(engines: &[Engine], full: bool) -> Vec<Strategy> {
    let mut out: Vec<Strategy> = Vec::new();
    for engine in engines {
        out.extend(crate::builtin::catalog(*engine, full));
    }
    dedup_candidates(&mut out);
    out
}

fn dedup_candidates(list: &mut Vec<Strategy>) {
    let mut seen = std::collections::BTreeSet::new();
    list.retain(|s| seen.insert(format!("{}::{}", s.engine.id(), s.template)));
}

/// A ready-made preset is good enough when it actually restores the selected
/// targets, keeps YouTube's critical resources alive and does not break normal
/// internet. Below that, Manka generates its own variations instead of leaving
/// the user with a half-working bypass.
fn needs_generated(state: &AutoState) -> bool {
    const GOOD_ENOUGH: u32 = 80;
    // Voice probes are advisory: when the provider blocks the voice server by
    // IP, no candidate can pass them, and a Discord-only run would otherwise
    // generate the whole catalogue on every start. Judge ready presets by the
    // TLS/gateway part; voice quality still drives `choose_services`.
    !state.results.iter().any(|r| {
        r.start_error.is_none()
            && r.control_ok
            && r.critical_ok
            && non_voice_percent(r) >= GOOD_ENOUGH
    })
}

/// Percent without the synthetic voice probes. Used only for the "generate more
/// candidates?" decision; ranking and service choice keep the voice weight.
fn non_voice_percent(result: &CandidateResult) -> u32 {
    let sites: Vec<SiteResult> = result
        .sites
        .iter()
        .filter(|s| !s.url.starts_with("voice"))
        .cloned()
        .collect();
    if sites.is_empty() {
        // Synthetic candidates in tests (and an engine that returned no sites)
        // still need the stored percentage to be meaningful.
        return result.percent;
    }
    probe::score(&sites).0
}

fn render_args(
    paths: &Paths,
    settings: &Settings,
    strategy: &Strategy,
) -> Result<crate::args::Rendered, String> {
    let kit = paths.strategy_kit_dir(strategy);
    let engine_dir = paths.engine_dir();
    crate::args::render(
        strategy,
        settings,
        paths,
        engine_dir.as_deref(),
        kit.as_deref(),
    )
}

fn tail(path: &std::path::Path, n: usize) -> String {
    crate::util::tail_lines(path, n).join(" | ")
}

/// Identify the voice pipeline of a rendered candidate. Built-ins append one
/// shared profile, store kits carry their own UDP rules; only the voice profile
/// decides whether the UDP ping can pass, so KEY must ignore the TLS/QUIC
/// profiles (otherwise every candidate would ping the server separately).
fn voice_profile_key(args: &[String]) -> String {
    let is_voice = |profile: &[String]| {
        profile.iter().any(|a| {
            (a.starts_with("--filter-udp=")
                && (a.contains("19294-19344") || a.contains("50000-50100")))
                || a.contains("discord_ip_discovery")
                || a.contains("dtls_client_hello")
        })
    };
    let mut key: Vec<String> = Vec::new();
    let mut profile: Vec<String> = Vec::new();
    for arg in args {
        if arg == "--new" {
            if is_voice(&profile) {
                key.extend(profile.iter().cloned());
            }
            profile.clear();
        } else {
            profile.push(arg.clone());
        }
    }
    if is_voice(&profile) {
        key.extend(profile.iter().cloned());
    }
    key.join("|")
}

/// Abstraction over how autoselection starts and stops a candidate engine.
/// Direct elevated runs use [`LocalRunner`] (`ProcessManager`), while an
/// unprivileged GUI delegates to `MankaHubd` over the named pipe.
pub trait CandidateRunner: Send + Sync {
    fn start<'a>(
        &'a self,
        candidate: &'a Strategy,
        rendered: &'a crate::args::Rendered,
        engine_log: &'a std::path::Path,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), String>> + Send + 'a>>;

    fn is_running<'a>(
        &'a self,
        engine_log: &'a std::path::Path,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = bool> + Send + 'a>>;

    fn stop<'a>(
        &'a self,
        engine_log: &'a std::path::Path,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + 'a>>;
}

pub struct LocalRunner<'a>(pub &'a ProcessManager);

impl CandidateRunner for LocalRunner<'_> {
    fn start<'a>(
        &'a self,
        _candidate: &'a Strategy,
        rendered: &'a crate::args::Rendered,
        engine_log: &'a std::path::Path,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), String>> + Send + 'a>> {
        Box::pin(async move {
            let Some(exe) = rendered.exe.as_ref() else {
                return Err("Zapret не установлен — откройте «Компоненты»".into());
            };
            self.0
                .start_engine(
                    exe,
                    &rendered.args,
                    rendered.working_dir.as_deref(),
                    engine_log,
                )
                .await
                .map(|_| ())
        })
    }

    fn is_running<'a>(
        &'a self,
        engine_log: &'a std::path::Path,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = bool> + Send + 'a>> {
        Box::pin(async move { self.0.engine_status(engine_log).await.running })
    }

    fn stop<'a>(
        &'a self,
        engine_log: &'a std::path::Path,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + 'a>> {
        Box::pin(async move {
            self.0.stop_engine(engine_log).await;
        })
    }
}

#[allow(clippy::too_many_arguments)]
async fn test_candidate(
    paths: &Paths,
    settings: &Settings,
    runner: &dyn CandidateRunner,
    request: &AutoRequest,
    targets: &[String],
    voice_endpoint: Option<&str>,
    rtc_endpoint: Option<&str>,
    voice_cache: &mut std::collections::HashMap<String, crate::model::SiteResult>,
    candidate: &Strategy,
    engine_log: &std::path::Path,
    perfect: &mut std::collections::BTreeMap<Engine, u32>,
    start_failures: &mut std::collections::BTreeMap<Engine, u32>,
) -> CandidateResult {
    let rendered = match render_args(paths, settings, candidate) {
        Ok(r) => r,
        Err(e) => {
            return CandidateResult {
                strategy_id: candidate.id.clone(),
                name: candidate.name.clone(),
                engine: candidate.engine,
                source: candidate.source,
                template: candidate.template.clone(),
                start_error: Some(e),
                ..Default::default()
            };
        }
    };
    if rendered.exe.is_none() {
        return CandidateResult {
            strategy_id: candidate.id.clone(),
            name: candidate.name.clone(),
            engine: candidate.engine,
            source: candidate.source,
            template: candidate.template.clone(),
            start_error: Some("Zapret не установлен — откройте «Компоненты»".into()),
            ..Default::default()
        };
    }

    let start = runner.start(candidate, &rendered, engine_log).await;
    if let Err(e) = start {
        return CandidateResult {
            strategy_id: candidate.id.clone(),
            name: candidate.name.clone(),
            engine: candidate.engine,
            source: candidate.source,
            template: candidate.template.clone(),
            start_error: Some(e),
            ..Default::default()
        };
    }

    // A large effective-hostlist (~81k lines) takes longer for winws2 to parse
    // on startup; probing too early causes false failures on the first targets.
    let large_hostlist = settings.bypass_scope != "all"
        && crate::lists::effective_hostlist(paths)
            .metadata()
            .map(|m| m.len() > 256 * 1024)
            .unwrap_or(false);
    let settle = if candidate.source == Source::Store || large_hostlist {
        1500
    } else {
        900
    };
    tokio::time::sleep(Duration::from_millis(settle)).await;
    if !runner.is_running(engine_log).await {
        let detail = tail(engine_log, 8);
        runner.stop(engine_log).await;
        *start_failures.entry(candidate.engine).or_insert(0) += 1;
        return CandidateResult {
            strategy_id: candidate.id.clone(),
            name: candidate.name.clone(),
            engine: candidate.engine,
            source: candidate.source,
            template: candidate.template.clone(),
            start_error: Some(if detail.is_empty() {
                "движок не запустился".into()
            } else {
                format!("движок не запустился: {detail}")
            }),
            ..Default::default()
        };
    }

    if candidate.engine == Engine::Byedpi {
        probe::set_socks_proxy(Some(settings.byedpi_socks_url()));
    } else {
        probe::set_socks_proxy(None);
    }
    // Targets and control sites are probed together: the control result tells
    // us whether this strategy keeps normal internet alive.
    let control_urls: Vec<String> = crate::watchdog::CONTROL_URLS
        .iter()
        .map(|s| s.to_string())
        .collect();
    let (mut sites, control) = tokio::join!(
        probe::check_sites(
            targets,
            request.requests.max(1),
            request.timeout_sec.max(2),
            8
        ),
        probe::check_sites(&control_urls, 1, 5, 2)
    );
    if targets
        .iter()
        .any(|u| u.contains("discord.com") || u.contains("discord.gg"))
    {
        sites.push(probe::check_discord_gateway(request.timeout_sec).await);
        if let Some(endpoint) = voice_endpoint {
            // The voice result depends on the candidate's voice pipeline, not on
            // its TLS profile. Built-ins share one appended profile, every store
            // kit carries its own; cache by that pipeline so a 50-candidate run
            // does not ping the voice server 50 times. ByeDPI SOCKS only carries
            // TCP, so a UDP voice probe would fail for reasons the engine cannot
            // fix; leave it out instead of skewing the comparison.
            if candidate.engine != Engine::Byedpi {
                let voice_key = voice_profile_key(&rendered.args);
                let result = match voice_cache.get(&voice_key) {
                    Some(cached) => cached.clone(),
                    None => {
                        let r = probe::check_discord_voice(endpoint, request.timeout_sec).await;
                        voice_cache.insert(voice_key, r.clone());
                        r
                    }
                };
                sites.push(result);
            }
        }
        if let Some(endpoint) = rtc_endpoint {
            sites.push(probe::check_discord_rtc(endpoint, request.timeout_sec).await);
        }
    }
    let (percent, avg_ms) = probe::score(&sites);
    let ok: u32 = sites.iter().map(|s| s.ok).sum();
    let total: u32 = sites.iter().map(|s| s.total).sum();
    let critical_ok = critical_ok(&sites);
    let control_ok = control.iter().any(|s| s.ok > 0);
    probe::set_socks_proxy(None);
    runner.stop(engine_log).await;
    if total > 0 && ok == total {
        *perfect.entry(candidate.engine).or_insert(0) += 1;
    }
    CandidateResult {
        strategy_id: candidate.id.clone(),
        name: candidate.name.clone(),
        engine: candidate.engine,
        source: candidate.source,
        template: candidate.template.clone(),
        percent,
        ok,
        total,
        avg_ms,
        sites,
        start_error: None,
        critical_ok,
        control_ok,
    }
}

pub async fn run<F>(
    paths: &Paths,
    settings: &Settings,
    strategies: &[Strategy],
    processes: &ProcessManager,
    request: &AutoRequest,
    cancel: &AtomicBool,
    progress: F,
) -> AutoState
where
    F: Fn(&AutoState) + Send + Sync,
{
    let runner = LocalRunner(processes);
    run_with_runner(
        paths, settings, strategies, &runner, request, cancel, progress,
    )
    .await
}

pub async fn run_with_runner<F>(
    paths: &Paths,
    settings: &Settings,
    strategies: &[Strategy],
    runner: &dyn CandidateRunner,
    request: &AutoRequest,
    cancel: &AtomicBool,
    progress: F,
) -> AutoState
where
    F: Fn(&AutoState) + Send + Sync,
{
    let engine_log = paths.logs().join("engine.log");
    let mut list = ready_candidates(strategies, settings, request);
    if request.full {
        list.extend(generated_candidates(&request.engines, true));
        dedup_candidates(&mut list);
    }
    let mut state = AutoState {
        phase: "baseline".into(),
        engines: request.engines.clone(),
        total: list.len() as u32,
        targets: request.targets.clone(),
        scope_id: request.service_id.clone(),
        ..Default::default()
    };
    progress(&state);

    if list.is_empty() {
        state.phase = "error".into();
        state.error = Some("Нет стратегий для проверки".into());
        progress(&state);
        return state;
    }
    if request.targets.is_empty() {
        state.phase = "error".into();
        state.error = Some("Не выбраны цели проверки".into());
        progress(&state);
        return state;
    }

    // Telegram is restored by the MTProto proxy, not by a DPI desync.
    let targets = probe_targets(settings, request);
    state.targets = targets.clone();

    // Autoselection must score the voice path, not only the Discord web page:
    // the 2026 backend blocks DTLS/RTP and the TCP/8443 control socket while
    // TLS/443 stays alive, so a TLS-only run happily picks a strategy with a
    // dead call. Both endpoints come from the recent Discord client log and
    // are only used when Discord is among the selected targets; the probes run
    // through each candidate's test engine, so the candidate's own voice/media
    // profile is what gets measured.
    let discord_run = targets
        .iter()
        .any(|u| u.contains("discord.com") || u.contains("discord.gg"));
    let voice_endpoint = if discord_run {
        probe::discord_voice_endpoint()
    } else {
        None
    };
    let rtc_endpoint = if discord_run {
        probe::discord_rtc_endpoint()
    } else {
        None
    };
    let mut voice_cache: std::collections::HashMap<String, crate::model::SiteResult> =
        std::collections::HashMap::new();

    runner.stop(&engine_log).await;
    // Only one engine may exist while candidates are tested; leftovers from a
    // crash would attach a second WinDivert filter or squat the SOCKS port and
    // poison every probe.
    if crate::util::is_elevated() {
        let _ = crate::util::kill_orphan_engines(&paths.components());
    }
    probe::set_socks_proxy(None);
    crate::util::trim_log(&engine_log, 2 * 1024 * 1024);

    // A scoped service can be blocked by IP/route, not by a DPI signature.
    // Static CDN assets may still answer, so scoring every target produces a
    // misleading 70%+ "winner" that cannot open the site. Check the primary
    // page first over raw TCP (engine stopped) and stop with an explicit
    // IP-block diagnosis instead of testing useless strategies.
    if let Some(primary) = scoped_primary_url(settings, request) {
        if let Some(info) = probe::diagnose_ip_block(&primary, request.timeout_sec).await {
            state.error = Some(ip_block_error(&info));
            state.ip_block = Some(info);
            state.phase = "done".into();
            state.current = 0;
            state.total = 0;
            state.current_name.clear();
            state.current_engine = None;
            progress(&state);
            return state;
        }
    }

    state.baseline = probe::check_sites(
        &targets,
        request.requests.max(1),
        request.timeout_sec.max(2),
        8,
    )
    .await;
    // The "before" picture must include the same Discord paths as the
    // candidates, otherwise a dead voice baseline is invisible and the user
    // cannot tell a provider block from a strategy failure.
    if discord_run {
        state
            .baseline
            .push(probe::check_discord_gateway(request.timeout_sec).await);
        if let Some(endpoint) = voice_endpoint.as_deref() {
            state
                .baseline
                .push(probe::check_discord_voice(endpoint, request.timeout_sec).await);
        }
        if let Some(endpoint) = rtc_endpoint.as_deref() {
            state
                .baseline
                .push(probe::check_discord_rtc(endpoint, request.timeout_sec).await);
        }
    }
    state.phase = "testing".into();
    progress(&state);

    let mut perfect: std::collections::BTreeMap<Engine, u32> = std::collections::BTreeMap::new();
    let mut start_failures: std::collections::BTreeMap<Engine, u32> =
        std::collections::BTreeMap::new();

    for (idx, candidate) in list.iter().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            state.phase = "cancelled".into();
            break;
        }
        if let Some(limit) = Some(request.stop_after_perfect).filter(|n| *n > 0) {
            if perfect.get(&candidate.engine).copied().unwrap_or(0) >= limit {
                continue;
            }
        }
        state.current = idx as u32 + 1;
        state.current_name = candidate.name.clone();
        state.current_engine = Some(candidate.engine);
        progress(&state);
        let result = test_candidate(
            paths,
            settings,
            runner,
            request,
            &targets,
            voice_endpoint.as_deref(),
            rtc_endpoint.as_deref(),
            &mut voice_cache,
            candidate,
            &engine_log,
            &mut perfect,
            &mut start_failures,
        )
        .await;
        state.results.push(result);
        progress(&state);
    }

    // Ready-made presets are tested first. If none restores the selected
    // targets well enough, Manka generates its own variations and tests those
    // instead of leaving the user with a half-working bypass. This mirrors the
    // Android app: existing strategies first, own combinations only when needed.
    if !request.full && state.phase != "cancelled" && needs_generated(&state) {
        let mut extra = generated_candidates(&request.engines, false);
        extra.retain(|candidate| {
            !list.iter().any(|tested| {
                tested.engine == candidate.engine && tested.template == candidate.template
            })
        });
        if !extra.is_empty() {
            state.total += extra.len() as u32;
            progress(&state);
        }
        for candidate in &extra {
            if cancel.load(Ordering::Relaxed) {
                state.phase = "cancelled".into();
                break;
            }
            if let Some(limit) = Some(request.stop_after_perfect).filter(|n| *n > 0) {
                if perfect.get(&candidate.engine).copied().unwrap_or(0) >= limit {
                    continue;
                }
            }
            state.current += 1;
            state.current_name = candidate.name.clone();
            state.current_engine = Some(candidate.engine);
            progress(&state);
            let result = test_candidate(
                paths,
                settings,
                runner,
                request,
                &targets,
                voice_endpoint.as_deref(),
                rtc_endpoint.as_deref(),
                &mut voice_cache,
                candidate,
                &engine_log,
                &mut perfect,
                &mut start_failures,
            )
            .await;
            state.results.push(result);
            progress(&state);
        }
    }

    if state.phase != "cancelled" {
        state.phase = "done".into();
        let baseline_ok: u32 = state.baseline.iter().map(|s| s.ok).sum();
        let best = state.results.iter().map(|r| r.percent).max().unwrap_or(0);
        if baseline_ok == 0 && best == 0 {
            state.error = Some(
                "Ни одна проверка не прошла даже без обхода: провайдер блокирует по адресу или DNS, включён нерабочий IPv6 либо мешает другая программа. Запустите «Доктор»: IPv6, конфликты, антивирус.".into(),
            );
        } else if best == 0 {
            state.error = Some(
                "Без обхода адреса открываются, но ни одна стратегия не улучшила результат. Проверьте «Доктор»: второй DPI-инструмент, антивирус, IPv6.".into(),
            );
        } else if let Some(error) = voice_block_error(&state) {
            state.error = Some(error);
        }
        if request.service_id.is_none() {
            let (common, services) = choose_services(&state);
            state.common = common;
            state.services = services;
        }
    }
    state.current_engine = None;
    progress(&state);

    // Do not create a preset for every tested candidate. The Strategies screen
    // now keeps the existing built-in/store names; only an explicitly applied
    // winner is saved (repository::save_auto reuses a matching preset).

    // history: keep every tested strategy (including failures) so the UI can
    // show the complete picture of a run.
    let results: Vec<SavedResult> = state
        .sorted()
        .into_iter()
        .map(|r| SavedResult {
            name: r.name.clone(),
            template: r.template.clone(),
            strategy_id: r.strategy_id.clone(),
            engine: r.engine.id().to_string(),
            percent: r.percent,
            ok: r.ok,
            total: r.total,
            avg_ms: r.avg_ms,
            sites: r.sites.clone(),
            start_error: r.start_error.clone(),
        })
        .collect();
    if !results.is_empty() {
        crate::history::append(
            paths,
            HistoryRun {
                id: crate::util::now_ms().to_string(),
                time: crate::util::now_ms(),
                engine: request.engines.first().map(|e| e.id().to_string()),
                targets: request.targets.clone(),
                baseline_ok: state.baseline.iter().map(|s| s.ok).sum(),
                baseline_total: state.baseline.iter().map(|s| s.total).sum(),
                baseline: state.baseline.clone(),
                tested: state.results.len() as u32,
                results,
            },
        );
    }
    state
}

#[cfg(test)]
mod tests {
    use super::*;

    fn synthetic_candidate(
        name: &str,
        critical_ok: bool,
        per_group: &[(&str, u32)],
    ) -> CandidateResult {
        let mut sites = Vec::new();
        for (group, percent) in per_group {
            let Some((_, _, urls)) = crate::TARGET_GROUPS.iter().find(|(id, _, _)| id == group)
            else {
                continue;
            };
            if let Some(url) = urls.first() {
                sites.push(SiteResult {
                    url: (*url).to_string(),
                    ok: percent / 10,
                    total: 10,
                    avg_ms: 100,
                    status: Some(200),
                    bytes: 100,
                    error: None,
                });
            }
        }
        let ok: u32 = sites.iter().map(|s| s.ok).sum();
        let total: u32 = sites.iter().map(|s| s.total).sum();
        CandidateResult {
            strategy_id: name.to_lowercase(),
            name: name.into(),
            template: format!("--template={name}"),
            percent: ok.saturating_mul(100).checked_div(total).unwrap_or(0),
            ok,
            total,
            avg_ms: 100,
            sites,
            critical_ok,
            control_ok: true,
            ..Default::default()
        }
    }

    #[test]
    fn scoped_primary_url_prefers_custom_service_url() {
        let settings = Settings {
            custom_services: vec![crate::settings::CustomService {
                id: "site-abc".into(),
                name: "Example".into(),
                url: "https://example.com/".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let request = AutoRequest {
            service_id: Some("custom:site-abc".into()),
            ..Default::default()
        };
        assert_eq!(
            scoped_primary_url(&settings, &request).as_deref(),
            Some("https://example.com/")
        );
        let group = AutoRequest {
            service_id: Some("youtube".into()),
            ..Default::default()
        };
        assert_eq!(
            scoped_primary_url(&settings, &group).as_deref(),
            Some("https://www.youtube.com/")
        );
        let app = AutoRequest {
            service_id: Some("app:steam".into()),
            ..Default::default()
        };
        assert_eq!(
            scoped_primary_url(&settings, &app).as_deref(),
            Some("https://store.steampowered.com/")
        );
        let global = AutoRequest::default();
        assert!(scoped_primary_url(&settings, &global).is_none());
    }

    #[test]
    fn splits_common_strategy_and_dedicated_services() {
        let all_good = |youtube: u32, discord: u32| {
            vec![
                ("youtube", youtube),
                ("discord", discord),
                ("general", 100),
                ("instagram", 100),
                ("facebook", 100),
                ("tiktok", 100),
                ("cdn", 100),
            ]
        };
        let state = AutoState {
            results: vec![
                synthetic_candidate("A", false, &all_good(0, 100)),
                synthetic_candidate("B", true, &all_good(100, 0)),
                synthetic_candidate("C", false, &all_good(80, 80)),
            ],
            ..Default::default()
        };
        let (common, services) = choose_services(&state);
        let common = common.expect("common strategy");
        assert_eq!(common.strategy_name, "B");
        let discord = services
            .iter()
            .find(|s| s.id == "discord")
            .expect("discord choice");
        assert!(discord.dedicated);
        assert_eq!(discord.strategy_name, "A");
        let youtube = services
            .iter()
            .find(|s| s.id == "youtube")
            .expect("youtube choice");
        assert!(!youtube.dedicated);
        assert_eq!(youtube.strategy_name, "B");
    }

    #[test]
    fn voice_failure_lowers_discord_group() {
        let mut candidate = synthetic_candidate("A", true, &[("discord", 100)]);
        let group = |c: &CandidateResult| {
            group_scores(c)
                .into_iter()
                .find(|g| g.id == "discord")
                .expect("discord group")
                .percent
        };
        assert_eq!(group(&candidate), 100);
        candidate.sites.push(SiteResult {
            url: "voice-rtc://c-arn09.discord.media:8443".into(),
            ok: 0,
            total: 1,
            avg_ms: 0,
            status: None,
            bytes: 0,
            error: Some("timeout".into()),
        });
        candidate.sites.push(SiteResult {
            url: "voice://104.29.136.184:19341".into(),
            ok: 2,
            total: 2,
            avg_ms: 31,
            status: None,
            bytes: 0,
            error: None,
        });
        // 12 ok of 13 total: the dead RTC socket pulls Discord down.
        assert_eq!(group(&candidate), 92);
    }

    #[test]
    fn voice_cache_key_ignores_tls_and_tracks_voice_desync() {
        let args = |v: &[&str]| v.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let base = args(&[
            "--filter-tcp=443 --filter-l7=tls",
            "--lua-desync=multisplit:pos=1",
            "--new",
            "--filter-udp=19294-19344,50000-50100",
            "--payload=discord_ip_discovery,stun,dtls_client_hello",
            "--lua-desync=fake:blob=manka_voice:repeats=6",
        ]);
        let other_tls = args(&[
            "--filter-tcp=443 --filter-l7=tls",
            "--lua-desync=hostfakesplit:host=www.google.com",
            "--new",
            "--filter-udp=19294-19344,50000-50100",
            "--payload=discord_ip_discovery,stun,dtls_client_hello",
            "--lua-desync=fake:blob=manka_voice:repeats=6",
        ]);
        let other_voice = args(&[
            "--filter-tcp=443 --filter-l7=tls",
            "--lua-desync=multisplit:pos=1",
            "--new",
            "--filter-udp=19294-19344,50000-50100",
            "--payload=discord_ip_discovery,stun,dtls_client_hello",
            "--lua-desync=fake:blob=0x00000000:repeats=6",
        ]);
        assert_eq!(voice_profile_key(&base), voice_profile_key(&other_tls));
        assert_ne!(voice_profile_key(&base), voice_profile_key(&other_voice));
        let no_voice = args(&["--filter-tcp=443 --filter-l7=tls"]);
        assert!(voice_profile_key(&no_voice).is_empty());
    }

    #[test]
    fn generates_only_when_ready_presets_are_weak() {
        let good = AutoState {
            results: vec![CandidateResult {
                percent: 92,
                control_ok: true,
                critical_ok: true,
                ..Default::default()
            }],
            ..Default::default()
        };
        assert!(!needs_generated(&good));

        let weak = AutoState {
            results: vec![CandidateResult {
                percent: 60,
                control_ok: true,
                critical_ok: true,
                ..Default::default()
            }],
            ..Default::default()
        };
        assert!(needs_generated(&weak));

        let youtube_broken = AutoState {
            results: vec![CandidateResult {
                percent: 95,
                control_ok: true,
                critical_ok: false,
                ..Default::default()
            }],
            ..Default::default()
        };
        assert!(needs_generated(&youtube_broken));
        assert!(needs_generated(&AutoState::default()));

        // A dead voice path must not trigger the generated catalogue when the
        // TLS part is already perfect: the provider may block voice by IP.
        let voice_dead = AutoState {
            results: vec![CandidateResult {
                percent: 33,
                control_ok: true,
                critical_ok: true,
                sites: vec![
                    SiteResult {
                        url: "https://www.youtube.com/".into(),
                        ok: 1,
                        total: 1,
                        avg_ms: 50,
                        status: Some(200),
                        bytes: 1,
                        error: None,
                    },
                    SiteResult {
                        url: "voice://104.29.136.184:19341".into(),
                        ok: 0,
                        total: 2,
                        avg_ms: 0,
                        status: None,
                        bytes: 0,
                        error: Some("timeout".into()),
                    },
                ],
                ..Default::default()
            }],
            ..Default::default()
        };
        assert!(!needs_generated(&voice_dead));
    }

    #[test]
    fn best_ignores_zero() {
        let s = AutoState {
            results: vec![
                CandidateResult {
                    percent: 0,
                    avg_ms: 10,
                    ..Default::default()
                },
                CandidateResult {
                    percent: 80,
                    avg_ms: 500,
                    ..Default::default()
                },
                CandidateResult {
                    percent: 80,
                    avg_ms: 200,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        assert_eq!(s.best().unwrap().avg_ms, 200);
    }

    #[test]
    fn best_prefers_playable_youtube_over_higher_score() {
        let s = AutoState {
            results: vec![
                CandidateResult {
                    percent: 85,
                    avg_ms: 100,
                    critical_ok: false, // youtubei dead
                    control_ok: true,
                    ..Default::default()
                },
                CandidateResult {
                    percent: 80,
                    avg_ms: 300,
                    critical_ok: true,
                    control_ok: true,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let best = s.best().unwrap();
        assert_eq!(best.percent, 80);
        assert!(best.critical_ok);
    }

    #[test]
    fn video_edge_is_critical() {
        let site = |url: &str, ok: u32| SiteResult {
            url: url.into(),
            ok,
            total: 1,
            avg_ms: 100,
            status: Some(if ok > 0 { 204 } else { 0 }),
            bytes: 0,
            error: None,
        };
        let page = site("https://www.youtube.com/", 1);
        let api = site("https://youtubei.googleapis.com/", 1);
        let video_ok = site("https://rr1---sn-test.googlevideo.com/generate_204", 1);
        let video_bad = site("https://rr1---sn-test.googlevideo.com/generate_204", 0);
        assert!(critical_ok(&[page.clone(), api.clone(), video_ok]));
        assert!(!critical_ok(&[page, api, video_bad]));
    }

    #[test]
    fn best_skips_strategies_that_break_normal_internet() {
        let s = AutoState {
            results: vec![
                CandidateResult {
                    percent: 90,
                    avg_ms: 100,
                    critical_ok: true,
                    control_ok: false,
                    ..Default::default()
                },
                CandidateResult {
                    percent: 60,
                    avg_ms: 300,
                    critical_ok: false,
                    control_ok: true,
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        assert_eq!(s.best().unwrap().percent, 60);
    }

    #[test]
    fn ready_candidates_keeps_active_composite_while_split_skips_it() {
        let mut comp = Strategy::new("user-composite-1234", Engine::Zapret2, "Композит", "--x");
        comp.source = Source::User;
        comp.tags = vec!["composite".into()];
        let mut single = Strategy::new("builtin-z2-faketls", Engine::Zapret2, "Single", "--y");
        single.source = Source::Builtin;
        let mut settings = Settings::default();
        settings.set_active(Engine::Zapret2, "user-composite-1234");
        let req = AutoRequest {
            engines: vec![Engine::Zapret2],
            include_store: false,
            ..Default::default()
        };
        let list = ready_candidates(&[comp, single], &settings, &req);
        assert!(list.iter().any(|s| s.id == "user-composite-1234"));

        let mut comp_res = synthetic_candidate("user-composite-1234", true, &[("youtube", 100)]);
        comp_res.strategy_id = "user-composite-1234".into();
        let mut single_res = synthetic_candidate("Single", true, &[("youtube", 80)]);
        single_res.strategy_id = "builtin-z2-faketls".into();
        let state = AutoState {
            results: vec![comp_res, single_res],
            ..Default::default()
        };
        let (common, _) = choose_services(&state);
        assert_eq!(common.unwrap().strategy_id, "builtin-z2-faketls");
    }
}
