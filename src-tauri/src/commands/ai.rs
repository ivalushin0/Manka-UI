//! Commands for the AI Smart DNS screen. Probing runs in the GUI process and
//! never modifies OS DNS; applying rules is delegated to MankaHubd, which owns
//! Aidns and Manka-only NRPT rules.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use manka_core::ai::{self, AiCatalog, AiProvider, AiRuntimeStatus, AiState, AI_CUSTOM_ID};
use manka_core::settings::Settings;
use serde::Serialize;
use tauri::{Emitter, State};

use crate::state::{app_log, persist_settings, settings_of, CoreState};

#[derive(Serialize, ts_rs::TS)]
#[ts(
    export,
    rename = "AiStatusDto",
    export_to = "../../app/src/lib/generated/"
)]
pub struct AiStatusDto {
    pub catalog: AiCatalog,
    pub state: AiState,
    pub runtime: Option<AiRuntimeStatus>,
    pub service_available: bool,
    pub service_error: Option<String>,
    pub warp_connected: bool,
    pub warp_mode: String,
    pub warp_split_enabled: bool,
    pub bypass_enabled: bool,
    pub engine_running: bool,
    #[ts(type = "number")]
    pub catalog_updated: i64,
}

#[derive(Clone, Serialize)]
struct AiProgressEvent {
    done: u32,
    total: u32,
}

/// One probe at a time: the background auto-check and a manual "Проверить
/// снова" click must never double the DNS burst.
static AI_CHECK_RUNNING: AtomicBool = AtomicBool::new(false);

fn sanitize_ai_settings(settings: &mut Settings) {
    let catalog = ai::catalog_from_settings(settings);
    let known_services: std::collections::HashSet<String> =
        catalog.services.iter().map(|s| s.id.clone()).collect();
    let mut selected: Vec<String> = Vec::new();
    for raw in &settings.ai_services {
        let id = raw.trim().to_ascii_lowercase();
        if known_services.contains(&id) && !selected.contains(&id) {
            selected.push(id);
        }
    }
    settings.ai_services = selected;
    settings.ai_custom_name = settings
        .ai_custom_name
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(60)
        .collect();
    settings.ai_custom_doh = settings.ai_custom_doh.trim().to_string();
    if !ai::valid_doh_url(&settings.ai_custom_doh) {
        settings.ai_custom_doh.clear();
        settings.ai_custom_name.clear();
        settings.ai_overrides.retain(|_, p| p != AI_CUSTOM_ID);
    }
    // Validate manual pins against the sanitized catalog/custom provider and
    // known compatible services; unknown/malformed ids are dropped.
    let all_providers: Vec<AiProvider> = ai::providers_with_custom(&catalog, settings);
    let provider_by_id: std::collections::HashMap<String, &AiProvider> =
        all_providers.iter().map(|p| (p.id.clone(), p)).collect();
    let cleaned: std::collections::BTreeMap<String, String> = settings
        .ai_overrides
        .iter()
        .filter_map(|(s, p)| {
            let s = s.trim().to_ascii_lowercase();
            let p = p.trim().to_ascii_lowercase();
            if known_services.contains(&s)
                && provider_by_id
                    .get(&p)
                    .is_some_and(|provider| ai::supports(provider, &s))
            {
                Some((s, p))
            } else {
                None
            }
        })
        .collect();
    settings.ai_overrides = cleaned;
    // Old snapshots only verified the landing page; drop them so neither the
    // UI nor a manual pin can keep using a provider that breaks sign-in.
    if !ai::state_is_current(&settings.ai_state) {
        settings.ai_state = AiState::default();
    }
    // Normalize state to known ids and provider ids, and recompute automatic
    // choice from the stored result flags (so a forged `chosen` is ignored).
    let known_provider_ids: std::collections::HashSet<String> =
        all_providers.iter().map(|p| p.id.clone()).collect();
    settings.ai_state.services.retain_mut(|svc| {
        if !known_services.contains(&svc.service_id) {
            return false;
        }
        svc.results.retain(|r| {
            known_provider_ids.contains(&r.provider_id)
                && r.coverage <= r.total
                && r.latency_ms <= 24 * 60 * 60 * 1000
        });
        for r in &mut svc.results {
            r.error = r.error.chars().take(160).collect();
            r.exit_country = r.exit_country.chars().take(8).collect();
            if !r.ok {
                r.latency_ms = 0;
                r.exit_country.clear();
            }
        }
        let prev = svc.chosen.clone();
        svc.chosen = ai::choose_provider_sticky(&svc.results, None, prev.as_deref());
        svc.manual = settings.ai_overrides.contains_key(&svc.service_id);
        true
    });
}

fn normalize_and_persist(state: &CoreState, settings: &mut Settings) -> Result<(), String> {
    sanitize_ai_settings(settings);
    persist_settings(state, settings)
}

async fn push_apply(state: &CoreState, note: &str) {
    match crate::hub_client::ai_apply().await {
        Some(Ok(runtime)) => {
            app_log(
                state,
                &format!(
                    "ai apply ({note}): enabled={} running={} nrpt={} error={:?}",
                    runtime.enabled, runtime.running, runtime.nrpt_rules, runtime.error
                ),
            );
        }
        Some(Err(e)) => app_log(state, &format!("ai apply ({note}) failed: {e}")),
        None => app_log(state, &format!("ai apply ({note}): MankaHubd unavailable")),
    }
}

async fn build_dto(state: &CoreState, mut settings: Settings) -> Result<AiStatusDto, String> {
    // The canonical state file may have been updated by the service while the
    // GUI was closed; the GUI is the only writer of settings.json, so mirror it.
    let file_state = ai::read_state(&state.paths);
    if let Some(file) = &file_state {
        if file.checked_at > settings.ai_state.checked_at {
            settings.ai_state = file.clone();
            let _ = persist_settings(state, &settings);
        }
    }
    let catalog = ai::catalog_from_settings(&settings);
    let effective_state = ai::effective_state(&state.paths, &settings);
    let (runtime, service_available, service_error) = match crate::hub_client::ai_status().await {
        Some(Ok(rt)) => {
            let available = crate::hub_client::is_active().await;
            (Some(rt), available, None)
        }
        Some(Err(e)) => (None, true, Some(e)),
        None => (
            None,
            false,
            Some("Нужна установленная служба MankaHubd".into()),
        ),
    };
    let warp = manka_core::warp::status().await;
    let engine_running = crate::engine::engine_running(state).await;
    Ok(AiStatusDto {
        catalog,
        state: effective_state,
        runtime,
        service_available,
        service_error,
        warp_connected: warp.connected,
        warp_mode: warp.mode,
        warp_split_enabled: settings.warp_split_enabled,
        bypass_enabled: settings.enabled && engine_running,
        engine_running,
        catalog_updated: settings.ai_catalog_updated,
    })
}

#[tauri::command]
pub async fn ai_status(state: State<'_, CoreState>) -> Result<AiStatusDto, String> {
    let settings = settings_of(&state);
    build_dto(&state, settings).await
}

/// One AI-provider audit: refresh the catalog when stale, probe every selected
/// service against the providers, persist the result and push it to
/// MankaHubd. Runs in the GUI process only — both from the manual "Проверить
/// снова" button and from the periodic auto-check (`ai_auto.rs`). It must
/// never move back into the SYSTEM service: Kaspersky's behavior detection
/// flagged `manka.exe --hubd` for exactly this probe burst.
pub(crate) async fn run_ai_check(
    app: &tauri::AppHandle,
    state: &CoreState,
    note: &str,
) -> Result<AiStatusDto, String> {
    if AI_CHECK_RUNNING.swap(true, Ordering::SeqCst) {
        return Err("Проверка уже выполняется".into());
    }
    // Releases the flag on every exit path, including early returns.
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            AI_CHECK_RUNNING.store(false, Ordering::SeqCst);
        }
    }
    let _reset = Reset;

    let tag = if note == "auto" {
        "ai_auto_check"
    } else {
        "ai check"
    };
    let mut settings = settings_of(state);
    if !settings.enabled {
        return Err("Сначала включите обход".into());
    }
    if !crate::engine::engine_running(state).await {
        return Err("Сначала включите обход".into());
    }
    let now = manka_core::util::now_ms();
    if now.saturating_sub(settings.ai_catalog_updated) >= 24 * 60 * 60 * 1000 {
        let (services, providers) = ai::refresh_catalog_remote().await;
        let got = services.is_some() || providers.is_some();
        if let Some(text) = services {
            settings.ai_catalog_services = text;
        }
        if let Some(text) = providers {
            settings.ai_catalog_providers = text;
        }
        if got {
            settings.ai_catalog_updated = now;
            let _ = persist_settings(state, &settings);
            app_log(state, "ai catalog refreshed from upstream");
        }
    }
    sanitize_ai_settings(&mut settings);
    let catalog = ai::catalog_from_settings(&settings);
    let selected_before: Vec<String> = settings.ai_services.clone();
    if selected_before.is_empty() {
        return Err("Выберите хотя бы один сервис".into());
    }
    app_log(state, &format!("{tag}: started"));
    let app_progress = app.clone();
    let progress = Arc::new(move |done: u32, total: u32| {
        let _ = app_progress.emit("ai-progress", AiProgressEvent { done, total });
    });
    let prev_state = ai::effective_state(&state.paths, &settings);
    let new_state =
        ai::check_with_previous(&settings, &catalog, Some(&prev_state), Some(progress)).await?;
    if let Err(e) = ai::write_state(&state.paths, &new_state) {
        app_log(state, &format!("{tag}: state write failed: {e}"));
        return Err(e);
    }
    settings.ai_state = new_state;
    settings.ai_services = selected_before;
    sanitize_ai_settings(&mut settings);
    let total = settings.ai_state.services.len();
    let working = settings
        .ai_state
        .services
        .iter()
        .filter(|s| {
            ai::chosen_for(&settings, &settings.ai_state, &catalog, &s.service_id).is_some()
        })
        .count();
    persist_settings(state, &settings)?;
    app_log(
        state,
        &format!("{tag}: checked {total} service(s), working {working}"),
    );
    if working == 0 {
        app_log(
            state,
            &format!("{tag}: no working DNS for selected AI services"),
        );
    }
    push_apply(state, note).await;
    build_dto(state, settings_of(state)).await
}

/// Fast active-provider health probe and automatic failover.
///
/// Checks only the currently active provider(s) for selected services (1-4
/// probes). When a provider drops, tries cached working backups first for a
/// 1-2 second switchover; if none pass, triggers a full re-check immediately.
pub(crate) async fn run_ai_health_failover(
    app: &tauri::AppHandle,
    state: &CoreState,
    reason: &str,
) {
    if AI_CHECK_RUNNING.swap(true, Ordering::SeqCst) {
        return;
    }
    struct Reset;
    impl Drop for Reset {
        fn drop(&mut self) {
            AI_CHECK_RUNNING.store(false, Ordering::SeqCst);
        }
    }
    let _reset = Reset;

    let mut settings = settings_of(state);
    if !settings.enabled || !settings.ai_enabled || settings.ai_services.is_empty() {
        return;
    }
    if !crate::engine::engine_running(state).await || !crate::hub_client::is_active().await {
        return;
    }
    let catalog = ai::catalog_from_settings(&settings);
    let current_state = ai::effective_state(&state.paths, &settings);
    if !ai::state_is_current(&current_state) {
        drop(_reset);
        let _ = run_ai_check(app, state, reason).await;
        return;
    }
    let report = ai::probe_active_health(&settings, &current_state, &catalog).await;
    if report.offline || report.failed_services.is_empty() {
        return;
    }
    app_log(
        state,
        &format!(
            "ai failover ({reason}): active provider down for [{}], searching replacement",
            report.failed_services.join(", ")
        ),
    );
    if let Some(updated) =
        ai::failover_failed_services(&settings, &current_state, &catalog, &report.failed_services)
            .await
    {
        if let Err(e) = ai::write_state(&state.paths, &updated) {
            app_log(state, &format!("ai failover: state write failed: {e}"));
            return;
        }
        settings.ai_state = updated;
        sanitize_ai_settings(&mut settings);
        let _ = persist_settings(state, &settings);
        app_log(
            state,
            &format!(
                "ai failover ({reason}): switched to backup provider for [{}]",
                report.failed_services.join(", ")
            ),
        );
        push_apply(state, "failover").await;
        let _ = app.emit("status-changed", ());
        return;
    }
    // No cached backup passed — release lock and run a full provider sweep.
    drop(_reset);
    if let Err(e) = run_ai_check(app, state, "failover").await {
        app_log(
            state,
            &format!("ai failover ({reason}) full check failed: {e}"),
        );
    } else {
        let _ = app.emit("status-changed", ());
    }
}

/// Run the full DNS + HTTPS probe for all selected services/providers. Emits
/// `ai-progress` {done,total}; never changes OS DNS.
#[tauri::command]
pub async fn ai_check(
    app: tauri::AppHandle,
    state: State<'_, CoreState>,
) -> Result<AiStatusDto, String> {
    run_ai_check(&app, &state, "check").await
}

#[tauri::command]
pub async fn ai_set_enabled(
    state: State<'_, CoreState>,
    enabled: bool,
) -> Result<AiStatusDto, String> {
    let mut settings = settings_of(&state);
    if enabled {
        if !settings.enabled || !crate::engine::engine_running(&state).await {
            return Err("Сначала включите обход".into());
        }
        if !crate::hub_client::is_active().await {
            return Err("Для Smart DNS нужна установленная служба MankaHubd".into());
        }
    }
    let old = settings.ai_enabled;
    settings.ai_enabled = enabled;
    normalize_and_persist(&state, &mut settings)?;
    if enabled {
        match crate::hub_client::ai_apply().await {
            Some(Ok(runtime)) => {
                app_log(
                    &state,
                    &format!(
                        "ai enabled: running={} nrpt={} error={:?}",
                        runtime.running, runtime.nrpt_rules, runtime.error
                    ),
                );
            }
            Some(Err(e)) => {
                settings.ai_enabled = old;
                let _ = persist_settings(&state, &settings);
                return Err(e);
            }
            None => {
                settings.ai_enabled = old;
                let _ = persist_settings(&state, &settings);
                return Err("Для Smart DNS нужна установленная служба MankaHubd".into());
            }
        }
    } else {
        push_apply(&state, "disabled").await;
    }
    build_dto(&state, settings_of(&state)).await
}

#[tauri::command]
pub async fn ai_set_services(
    state: State<'_, CoreState>,
    services: Vec<String>,
) -> Result<AiStatusDto, String> {
    let mut settings = settings_of(&state);
    let catalog = ai::catalog_from_settings(&settings);
    let known: std::collections::HashSet<String> =
        catalog.services.iter().map(|s| s.id.clone()).collect();
    let mut cleaned = Vec::new();
    for s in services {
        let id = s.trim().to_ascii_lowercase();
        if known.contains(&id) && !cleaned.contains(&id) {
            cleaned.push(id);
        }
    }
    settings.ai_services = cleaned;
    normalize_and_persist(&state, &mut settings)?;
    if settings.ai_enabled {
        push_apply(&state, "selection").await;
    }
    build_dto(&state, settings_of(&state)).await
}

#[tauri::command]
pub async fn ai_set_override(
    state: State<'_, CoreState>,
    service_id: String,
    provider_id: Option<String>,
) -> Result<AiStatusDto, String> {
    let mut settings = settings_of(&state);
    let catalog = ai::catalog_from_settings(&settings);
    let service_id = service_id.trim().to_ascii_lowercase();
    if !catalog.services.iter().any(|s| s.id == service_id) {
        return Err("Неизвестный ИИ-сервис".into());
    }
    match provider_id {
        Some(raw) => {
            let pid = raw.trim().to_ascii_lowercase();
            let providers = ai::providers_with_custom(&catalog, &settings);
            let provider = providers
                .iter()
                .find(|p| p.id == pid)
                .ok_or_else(|| "Неизвестный DNS-провайдер".to_string())?;
            if !ai::supports(provider, &service_id) {
                return Err("Провайдер не подходит для этого приложения".into());
            }
            settings.ai_overrides.insert(service_id, pid);
        }
        None => {
            settings.ai_overrides.remove(&service_id);
        }
    }
    normalize_and_persist(&state, &mut settings)?;
    if settings.ai_enabled {
        push_apply(&state, "override").await;
    }
    build_dto(&state, settings_of(&state)).await
}

#[tauri::command]
pub async fn ai_set_auto_check(
    state: State<'_, CoreState>,
    enabled: bool,
) -> Result<AiStatusDto, String> {
    let mut settings = settings_of(&state);
    settings.ai_auto_check = enabled;
    persist_settings(&state, &settings)?;
    build_dto(&state, settings_of(&state)).await
}

#[tauri::command]
pub async fn ai_set_custom(
    state: State<'_, CoreState>,
    name: String,
    doh: String,
) -> Result<AiStatusDto, String> {
    let doh = doh.trim().to_string();
    if !ai::valid_doh_url(&doh) {
        return Err(
            "URL должен начинаться с https://, без пробелов, query и учётных данных".into(),
        );
    }
    let name: String = name
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(60)
        .collect();
    let mut settings = settings_of(&state);
    let previous_doh = settings.ai_custom_doh.trim().to_string();
    let changed = previous_doh != doh;
    settings.ai_custom_name = name;
    settings.ai_custom_doh = doh;
    if changed {
        // Old probe results and pins belong to the previous endpoint, not to
        // the new URL the user just entered.
        settings.ai_overrides.retain(|_, p| p != AI_CUSTOM_ID);
        for svc in &mut settings.ai_state.services {
            svc.results.retain(|r| r.provider_id != AI_CUSTOM_ID);
        }
    }
    normalize_and_persist(&state, &mut settings)?;
    if settings.ai_enabled {
        push_apply(&state, "custom").await;
    }
    build_dto(&state, settings_of(&state)).await
}

#[tauri::command]
pub async fn ai_clear_custom(state: State<'_, CoreState>) -> Result<AiStatusDto, String> {
    let mut settings = settings_of(&state);
    settings.ai_custom_name.clear();
    settings.ai_custom_doh.clear();
    settings.ai_overrides.retain(|_, p| p != AI_CUSTOM_ID);
    normalize_and_persist(&state, &mut settings)?;
    if settings.ai_enabled {
        push_apply(&state, "custom removed").await;
    }
    build_dto(&state, settings_of(&state)).await
}
