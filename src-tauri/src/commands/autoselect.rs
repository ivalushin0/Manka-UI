use std::sync::atomic::Ordering;

use manka_core::autoselect::{self, AutoRequest, AutoState};
use manka_core::model::{Engine, SiteResult, Strategy};
use manka_core::paths::Paths;
use manka_core::{builtin, repository};
use tauri::{Emitter, State};

use crate::engine::bring_engine_up;
use crate::state::{app_log, persist_settings, settings_of, CoreState};
use crate::tray::refresh_tray;

/// Append the real video edges to a YouTube target set. The page, thumbnail
/// and redirector can all answer while every `rr*.googlevideo.com` edge is
/// blackholed; without this, autoselect reports 100% for a strategy that never
/// plays a video.
async fn extend_with_video(mut targets: Vec<String>, timeout_sec: u32) -> Vec<String> {
    if targets.iter().any(|u| u.contains("youtube.com")) {
        targets.extend(manka_core::probe::youtube_video_targets(timeout_sec).await);
    }
    targets
}

#[tauri::command]
pub async fn probe_targets(
    state: State<'_, CoreState>,
    targets: Vec<String>,
    requests: u32,
    timeout_sec: u32,
) -> Result<Vec<SiteResult>, String> {
    let settings = settings_of(&state);
    let socks = if settings.engine == manka_core::model::Engine::Byedpi
        && crate::engine::engine_running(&state).await
    {
        Some(settings.byedpi_socks_url())
    } else {
        None
    };
    manka_core::probe::set_socks_proxy(socks);
    let targets = if targets.is_empty() {
        settings_of(&state).all_targets()
    } else {
        targets
    };
    let timeout = timeout_sec.max(2);
    let targets = extend_with_video(targets, timeout).await;
    let mut results = manka_core::probe::check_sites(&targets, requests.max(1), timeout, 8).await;
    if targets
        .iter()
        .any(|u| u.contains("discord.com") || u.contains("discord.gg"))
    {
        results.push(manka_core::probe::check_discord_gateway(timeout).await);
    }
    Ok(results)
}

/// Candidate runner that delegates starting/stopping each strategy to
/// `MankaHubd` so autoselection and watchdog auto-fix work in an unprivileged
/// GUI without UAC prompts.
pub(crate) struct HubCandidateRunner;

impl autoselect::CandidateRunner for HubCandidateRunner {
    fn start<'a>(
        &'a self,
        candidate: &'a Strategy,
        _rendered: &'a manka_core::args::Rendered,
        _engine_log: &'a std::path::Path,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<(), String>> + Send + 'a>> {
        Box::pin(async move {
            match crate::hub_client::start_candidate(
                candidate.engine,
                &candidate.id,
                &candidate.template,
            )
            .await
            {
                Some(Ok(_)) => Ok(()),
                Some(Err(e)) => Err(e),
                None => Err("Служба MankaHubd недоступна".into()),
            }
        })
    }

    fn is_running<'a>(
        &'a self,
        _engine_log: &'a std::path::Path,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = bool> + Send + 'a>> {
        Box::pin(async move {
            matches!(
                crate::hub_client::status().await,
                Some(Ok((engine, _))) if engine.running
            )
        })
    }

    fn stop<'a>(
        &'a self,
        _engine_log: &'a std::path::Path,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send + 'a>> {
        Box::pin(async move {
            let _ = crate::hub_client::engine_down().await;
        })
    }
}

#[tauri::command]
pub async fn auto_start(
    app: tauri::AppHandle,
    state: State<'_, CoreState>,
    mut request: AutoRequest,
) -> Result<AutoState, String> {
    let _guard = state
        .auto_lock
        .try_lock()
        .map_err(|_| "Автоподбор уже выполняется".to_string())?;
    let service_active = crate::hub_client::is_active().await;
    if !service_active && !manka_core::util::is_elevated() {
        return Err(
            "Автоподбор требует службы MankaHubd или прав администратора: перезапустите Manka от имени администратора."
                .into(),
        );
    }
    state.cancel.store(false, Ordering::Relaxed);
    let settings = settings_of(&state);
    // Global runs use the same target list as the watchdog. A service tab
    // sends its own discovered targets instead: testing the whole internet
    // would hide the one service that is broken behind an unrelated 95%.
    if request.targets.is_empty() {
        // A global run is the one that decides the common strategy and the
        // per-service split. It needs every URL of each selected group, not
        // the two-URL quick sample: otherwise a blocked image/CDN path can be
        // invisible and the service gets no dedicated profile.
        request.targets = manka_core::target_urls(&settings, true);
    }
    // The watchdog uses these same values. Taking them from settings (not
    // from the request) keeps a stale open page from measuring differently.
    request.requests = settings.autoselect_requests.max(1);
    request.timeout_sec = settings.autoselect_timeout.max(2);
    request.stop_after_perfect = settings.autoselect_stop_after_perfect;
    // The first global run must see every ready candidate: the overall winner
    // may not be the winner for Discord or YouTube.
    if request.service_id.is_none() && !request.full {
        request.stop_after_perfect = 0;
    }
    // A video edge is the difference between "YouTube opens" and "YouTube
    // plays". Fetch it once per run; the helper caches hosts for an hour.
    request.targets = extend_with_video(request.targets, request.timeout_sec).await;
    // candidates come from the repository (builtin+store+user) plus the
    // machine catalogue that `autoselect::candidates` adds per engine
    let strategies = repository::all(&state.paths);
    let app_progress = app.clone();
    let progress = move |s: &AutoState| {
        let _ = app_progress.emit("auto-progress", s);
    };
    let result = if service_active {
        autoselect::run_with_runner(
            &state.paths,
            &settings,
            &strategies,
            &HubCandidateRunner,
            &request,
            &state.cancel,
            progress,
        )
        .await
    } else {
        autoselect::run(
            &state.paths,
            &settings,
            &strategies,
            &state.processes,
            &request,
            &state.cancel,
            progress,
        )
        .await
    };
    if settings.enabled {
        let _ = bring_engine_up(&state).await;
    }
    refresh_tray(&app).await;
    let _ = app.emit("auto-finished", &result);
    Ok(result)
}

#[tauri::command]
pub fn auto_cancel(state: State<'_, CoreState>) {
    state.cancel.store(true, Ordering::Relaxed);
    app_log(&state, "autoselect cancel requested");
}

#[derive(serde::Deserialize)]
pub struct ApplyCandidate {
    pub engine: Engine,
    pub name: String,
    pub template: String,
    pub percent: u32,
}

/// `auto_apply` runs winws with administrator rights, and winws can execute
/// arbitrary Lua (`--lua-init=@file`). So the template must come from a known
/// source: the built-in catalogue, installed strategies, or a recorded
/// autoselection history entry — never arbitrary IPC input.
pub(crate) fn template_allowed(paths: &Paths, engine: Engine, template: &str) -> bool {
    let t = template.trim();
    if t.is_empty() {
        return false;
    }
    builtin::catalog(engine, true)
        .iter()
        .any(|s| s.template.trim() == t)
        || repository::all(paths)
            .iter()
            .any(|s| s.engine == engine && s.template.trim() == t)
        || manka_core::history::load(paths).iter().any(|run| {
            run.results
                .iter()
                .any(|r| r.engine == engine.id() && r.template.trim() == t)
        })
}

fn sanitize_service_id(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ':'))
        .take(120)
        .collect()
}

pub(crate) fn strategy_by_template(paths: &Paths, template: &str) -> Option<Strategy> {
    repository::all(paths)
        .into_iter()
        .chain(builtin::catalog(Engine::Zapret2, true))
        .find(|s| s.engine == Engine::Zapret2 && s.template.trim() == template.trim())
}

#[derive(serde::Deserialize)]
pub struct CompositeService {
    pub id: String,
    pub name: String,
    pub template: String,
    pub percent: u32,
    /// Domains chosen by the autoselect split. Empty falls back to the whole
    /// target group for older clients.
    #[serde(default)]
    pub domains: Vec<String>,
}

#[derive(serde::Deserialize)]
pub struct CompositeSelection {
    pub base_template: String,
    pub base_percent: u32,
    pub services: Vec<CompositeService>,
}

pub(crate) async fn apply_composite_impl(
    app: &tauri::AppHandle,
    state: &CoreState,
    selection: CompositeSelection,
) -> Result<Strategy, String> {
    if !template_allowed(&state.paths, Engine::Zapret2, &selection.base_template) {
        return Err("Шаблон общей стратегии не найден в каталоге".into());
    }
    let base = strategy_by_template(&state.paths, &selection.base_template)
        .ok_or("Общая стратегия не найдена в каталоге")?;
    if base.engine != Engine::Zapret2 {
        return Err("Композитные профили поддерживаются для Zapret 2".into());
    }
    let services: Vec<(&CompositeService, String)> = selection
        .services
        .iter()
        .filter_map(|s| {
            let id = sanitize_service_id(&s.id);
            if id.is_empty() || s.percent == 0 {
                return None;
            }
            Some((s, id))
        })
        .collect();
    if services.is_empty() {
        return Err("Автоподбор не выбрал отдельных сервисов".into());
    }

    let settings = settings_of(state);
    let mut current = Strategy::new(
        "composite-base",
        Engine::Zapret2,
        base.name.clone(),
        base.template.clone(),
    );
    current.kit_id = base.kit_id.clone();
    current.variables = base.variables.clone();
    current.options = base.options.clone();
    current.flags = base.flags.clone();
    for (service, service_id) in &services {
        if !template_allowed(&state.paths, Engine::Zapret2, &service.template) {
            return Err(format!("Шаблон стратегии для {} не найден", service.name));
        }
        let service_strategy = strategy_by_template(&state.paths, &service.template)
            .ok_or_else(|| format!("Стратегия для {} не найдена", service.name))?;
        let domains = if service.domains.is_empty() {
            manka_core::group_domains(service_id)
        } else {
            manka_core::compose::normalize_domains(&service.domains)?
        };
        if domains.is_empty() {
            // A custom site is handled by compose_service_strategy, not here.
            continue;
        }
        current.template = manka_core::compose::build(
            &current,
            &service_strategy,
            &domains,
            &settings,
            &state.paths,
        )?;
    }

    let mut strategy = Strategy::new(
        format!(
            "user-composite-{}",
            manka_core::util::hash_id(&current.template)
        ),
        Engine::Zapret2,
        "Композит · автоподбор",
        current.template,
    );
    strategy.source = manka_core::model::Source::User;
    strategy.kit_id = base.kit_id.clone();
    strategy.score = Some(selection.base_percent.min(100));
    strategy.created_at = manka_core::util::now_ms();
    strategy.variables = base.variables.clone();
    strategy.options = base.options.clone();
    strategy.flags = base.flags.clone();
    strategy.tags = vec!["composite".into(), "autoselect".into()];
    strategy.description = Some(
        "Общая стратегия автоподбора плюс отдельные TLS-профили для сервисов, которым нужна другая стратегия."
            .into(),
    );
    repository::save_user(&state.paths, strategy.clone())?;

    let mut settings = settings_of(state);
    settings.set_active(Engine::Zapret2, &strategy.id);
    settings.engine = Engine::Zapret2;
    settings.enabled = true;
    let now = manka_core::util::now_ms();
    settings.last_check = now;
    settings.last_check_rate = selection.base_percent.min(100) as i64;
    settings.last_watchdog_check = now;
    settings.watchdog_fail_streak = 0;
    settings.watchdog_recheck_at = 0;
    settings.watchdog_prev_strategy.clear();
    settings.watchdog_applied_strategy.clear();
    settings.service_profiles.clear();
    for (service, service_id) in &services {
        if !manka_core::group_domains(service_id).is_empty() {
            settings.service_profiles.insert(
                service_id.clone(),
                manka_core::settings::ServiceProfile {
                    strategy_id: strategy.id.clone(),
                    strategy_name: format!("Композит · {}", service.name),
                    percent: service.percent.min(100),
                    updated_at: now,
                },
            );
        }
    }
    if manka_core::network::is_usable(&settings.network_key) {
        settings.network_profiles.insert(
            settings.network_key.clone(),
            manka_core::network::NetworkProfile {
                label: manka_core::network::label(&settings.network_key),
                engine: Engine::Zapret2.id().to_string(),
                strategy_id: strategy.id.clone(),
                strategy_name: strategy.name.clone(),
                percent: selection.base_percent.min(100),
                updated_at: now,
            },
        );
    }
    persist_settings(state, &settings)?;
    bring_engine_up(state).await?;
    refresh_tray(app).await;
    let _ = app.emit("strategies-changed", ());
    Ok(strategy)
}

/// Apply the global autoselection result as one strategy: the common winner
/// for everything plus a narrow TLS profile for every service that needs a
/// different one. This is the one-click path the user expects after a single
/// autoselect run.
#[tauri::command]
pub async fn auto_apply_composite(
    app: tauri::AppHandle,
    state: State<'_, CoreState>,
    selection: CompositeSelection,
) -> Result<Strategy, String> {
    if !manka_core::util::is_elevated() && !crate::hub_client::is_active().await {
        return Err(
            "Для применения стратегии нужна служба MankaHubd или права администратора".into(),
        );
    }
    apply_composite_impl(&app, &state, selection).await
}

#[tauri::command]
pub async fn auto_apply(
    app: tauri::AppHandle,
    state: State<'_, CoreState>,
    candidate: ApplyCandidate,
) -> Result<Strategy, String> {
    if !template_allowed(&state.paths, candidate.engine, &candidate.template) {
        return Err("Шаблон стратегии не найден в каталоге — применение отклонено".into());
    }
    let saved = repository::save_auto(
        &state.paths,
        &candidate.name,
        candidate.engine,
        &candidate.template,
        candidate.percent,
    )?;
    let mut settings = settings_of(&state);
    settings.set_active(candidate.engine, &saved.id);
    settings.engine = candidate.engine;
    settings.enabled = true;
    // The winner replaces the global strategy, so dedicated service profiles
    // no longer describe what is running.
    settings
        .service_profiles
        .retain(|_, profile| profile.strategy_id == saved.id);
    let now = manka_core::util::now_ms();
    settings.last_check = now;
    settings.last_check_rate = candidate.percent as i64;
    // A user-chosen autoselect winner must not be re-judged by the watchdog
    // on the very next background tick. Give it one full interval; otherwise
    // "autoselect says 100%, watchdog says 85% and replaces it" happens again.
    settings.last_watchdog_check = now;
    settings.watchdog_fail_streak = 0;
    settings.watchdog_recheck_at = 0;
    settings.watchdog_prev_strategy.clear();
    settings.watchdog_applied_strategy.clear();
    if manka_core::network::is_usable(&settings.network_key) {
        settings.network_profiles.insert(
            settings.network_key.clone(),
            manka_core::network::NetworkProfile {
                label: manka_core::network::label(&settings.network_key),
                engine: candidate.engine.id().to_string(),
                strategy_id: saved.id.clone(),
                strategy_name: saved.name.clone(),
                percent: candidate.percent,
                updated_at: manka_core::util::now_ms(),
            },
        );
    }
    persist_settings(&state, &settings)?;
    bring_engine_up(&state).await?;
    refresh_tray(&app).await;
    Ok(saved)
}

#[tauri::command]
pub fn get_history(state: State<'_, CoreState>) -> Vec<manka_core::history::HistoryRun> {
    manka_core::history::load(&state.paths)
}
