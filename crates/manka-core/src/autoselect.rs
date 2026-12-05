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

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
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
#[derive(Serialize, Clone, Debug, Default)]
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

#[derive(Serialize, Clone, Debug, Default)]
pub struct CandidateResult {
    pub strategy_id: String,
    pub name: String,
    pub engine: Engine,
    pub source: Source,
    pub template: String,
    pub percent: u32,
    pub ok: u32,
    pub total: u32,
    pub avg_ms: u64,
    pub sites: Vec<SiteResult>,
    pub start_error: Option<String>,
    /// All YouTube-critical resources (main page + API) answered.
    pub critical_ok: bool,
    /// The never-blocked control sites still work with this strategy, i.e. the
    /// bypass did not break normal internet.
    pub control_ok: bool,
}

#[derive(Serialize, Clone, Debug, Default)]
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
    let candidates: Vec<&CandidateResult> = state
        .results
        .iter()
        .filter(|r| r.start_error.is_none() && r.total > 0)
        .collect();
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
    // A global run must start from atomic strategies. Feeding a previously
    // built composite back into the split hides the fact that one service
    // needed a dedicated profile: the composite already contains it.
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
            if !(global && is_composite(&c)) {
                out.push(c);
            }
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
                    .filter(|s| s.engine == *engine && s.source == Source::Store)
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
    match state.best() {
        Some(best) => !(best.control_ok && best.critical_ok && best.percent >= GOOD_ENOUGH),
        None => true,
    }
}

fn render_args(
    paths: &Paths,
    settings: &Settings,
    strategy: &Strategy,
) -> Result<crate::args::Rendered, String> {
    let kit = strategy.kit_id.as_ref().map(|id| paths.kit(id));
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

#[allow(clippy::too_many_arguments)]
async fn test_candidate(
    paths: &Paths,
    settings: &Settings,
    processes: &ProcessManager,
    request: &AutoRequest,
    targets: &[String],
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
    let Some(exe) = rendered.exe.clone() else {
        return CandidateResult {
            strategy_id: candidate.id.clone(),
            name: candidate.name.clone(),
            engine: candidate.engine,
            source: candidate.source,
            template: candidate.template.clone(),
            start_error: Some("Zapret не установлен — откройте «Компоненты»".into()),
            ..Default::default()
        };
    };

    let start = processes
        .start_engine(
            &exe,
            &rendered.args,
            rendered.working_dir.as_deref(),
            engine_log,
        )
        .await;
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

    let settle = if candidate.source == Source::Store {
        1600
    } else {
        800
    };
    tokio::time::sleep(Duration::from_millis(settle)).await;
    let status = processes.engine_status(engine_log).await;
    if !status.running {
        let detail = tail(engine_log, 8);
        processes.stop_engine(engine_log).await;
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
    }
    let (percent, avg_ms) = probe::score(&sites);
    let ok: u32 = sites.iter().map(|s| s.ok).sum();
    let total: u32 = sites.iter().map(|s| s.total).sum();
    let critical_ok = critical_ok(&sites);
    let control_ok = control.iter().any(|s| s.ok > 0);
    processes.stop_engine(engine_log).await;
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

    let _ = processes.stop_engine(&engine_log).await;
    // Only one winws may exist while candidates are tested; leftovers from a
    // crash would attach a second WinDivert filter and poison every probe.
    let _ = crate::util::kill_orphan_engines(&paths.components());
    crate::util::trim_log(&engine_log, 2 * 1024 * 1024);

    state.baseline = probe::check_sites(
        &targets,
        request.requests.max(1),
        request.timeout_sec.max(2),
        8,
    )
    .await;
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
            processes,
            request,
            &targets,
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
                processes,
                request,
                &targets,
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
}
