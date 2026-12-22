use manka_core::compose;
use manka_core::discover::DiscoveredSite;
use manka_core::model::{Engine, Source, Strategy};
use manka_core::{builtin, repository};
use tauri::{Emitter, State};

use crate::engine::bring_engine_up;
use crate::state::{persist_settings, settings_of, CoreState};
use crate::tray::refresh_tray;

use super::autoselect::template_allowed;

#[tauri::command]
pub async fn discover_site(
    url: String,
    timeout_sec: Option<u32>,
) -> Result<DiscoveredSite, String> {
    let timeout = timeout_sec.unwrap_or(10).clamp(3, 30);
    manka_core::discover::discover(&url, timeout).await
}

#[derive(serde::Deserialize)]
pub struct ComposeRequest {
    /// Strategy currently used for the rest of the internet.
    pub base_id: String,
    /// Service tab id: a target group id or `custom:<id>`.
    pub service_id: String,
    pub service_name: String,
    /// Winning template from a service-scoped autoselection run.
    pub service_template: String,
    pub domains: Vec<String>,
    pub percent: u32,
}

fn find_by_template(paths: &manka_core::paths::Paths, template: &str) -> Option<Strategy> {
    repository::all(paths)
        .into_iter()
        .chain(builtin::catalog(Engine::Zapret2, true))
        .find(|s| s.engine == Engine::Zapret2 && s.template.trim() == template.trim())
}

fn clean_name(raw: &str, fallback: &str) -> String {
    let text: String = raw
        .chars()
        .filter(|c| !c.is_control())
        .collect::<String>()
        .trim()
        .chars()
        .take(80)
        .collect();
    if text.is_empty() {
        fallback.to_string()
    } else {
        text
    }
}

/// Build and apply a strategy that keeps the current global profiles and adds
/// a TLS profile from the service winner, limited to the service domains.
#[tauri::command]
pub async fn compose_service_strategy(
    app: tauri::AppHandle,
    state: State<'_, CoreState>,
    request: ComposeRequest,
) -> Result<Strategy, String> {
    if !manka_core::util::is_elevated() && !crate::hub_client::is_active().await {
        return Err(
            "Для применения стратегии нужна служба MankaHubd или права администратора".into(),
        );
    }
    let service_id: String = request
        .service_id
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ':'))
        .take(120)
        .collect();
    if service_id.is_empty() {
        return Err("Не указан сервис для профиля".into());
    }
    if !template_allowed(&state.paths, Engine::Zapret2, &request.service_template) {
        return Err("Шаблон сервисной стратегии не найден в каталоге".into());
    }
    let mut settings = settings_of(&state);
    let base = repository::by_id(&state.paths, &request.base_id)
        .or_else(|| repository::active(&state.paths, &settings, settings.engine))
        .ok_or("Базовая стратегия не найдена")?;
    if base.engine != Engine::Zapret2 {
        return Err("Композитные профили поддерживаются для Zapret 2".into());
    }
    let service = find_by_template(&state.paths, &request.service_template)
        .ok_or("Сервисная стратегия не найдена в каталоге")?;
    let domains = compose::normalize_domains(&request.domains)?;
    let template = compose::build(&base, &service, &domains, &settings, &state.paths)?;
    let service_name = clean_name(&request.service_name, "сервис");
    let mut strategy = Strategy::new(
        format!("user-composite-{}", manka_core::util::hash_id(&template)),
        Engine::Zapret2,
        format!("Композит · {service_name}"),
        template,
    );
    strategy.source = Source::User;
    strategy.kit_id = base.kit_id.clone();
    strategy.score = Some(request.percent.min(100));
    strategy.created_at = manka_core::util::now_ms();
    strategy.variables = base.variables.clone();
    strategy.options = base.options.clone();
    strategy.flags = base.flags.clone();
    strategy.tags = vec!["composite".into(), "service".into()];
    strategy.description = Some(format!(
        "Профили «{}» для всего трафика плюс отдельное правило для {} ({} доменов).",
        base.name,
        service_name,
        domains.len()
    ));
    repository::save_user(&state.paths, strategy.clone())?;

    // Keep the base strategy's custom option/flag choices in the composite.
    let prefix = format!("{}::", base.id);
    let new_prefix = format!("{}::", strategy.id);
    for (key, value) in settings.option_value.clone() {
        if let Some(rest) = key.strip_prefix(&prefix) {
            settings
                .option_value
                .insert(format!("{new_prefix}{rest}"), value);
        }
    }
    for (key, value) in settings.flag_value.clone() {
        if let Some(rest) = key.strip_prefix(&prefix) {
            settings
                .flag_value
                .insert(format!("{new_prefix}{rest}"), value);
        }
    }

    settings.set_active(Engine::Zapret2, &strategy.id);
    settings.engine = Engine::Zapret2;
    settings.enabled = true;
    let now = manka_core::util::now_ms();
    // The new composite contains every profile of the base composite, so all
    // service mappings that pointed at the base must follow it. Otherwise the
    // Discord row would keep pointing at the previous composite after a YouTube
    // profile was added on top of it.
    for profile in settings.service_profiles.values_mut() {
        if profile.strategy_id == base.id {
            profile.strategy_id = strategy.id.clone();
            profile.strategy_name = strategy.name.clone();
            profile.updated_at = now;
        }
    }
    settings.service_profiles.insert(
        service_id,
        manka_core::settings::ServiceProfile {
            strategy_id: strategy.id.clone(),
            strategy_name: strategy.name.clone(),
            percent: request.percent.min(100),
            updated_at: now,
        },
    );
    settings.last_check = now;
    settings.last_check_rate = request.percent.min(100) as i64;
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
                engine: Engine::Zapret2.id().to_string(),
                strategy_id: strategy.id.clone(),
                strategy_name: strategy.name.clone(),
                percent: request.percent.min(100),
                updated_at: now,
            },
        );
    }
    persist_settings(&state, &settings)?;
    bring_engine_up(&state).await?;
    refresh_tray(&app).await;
    let _ = app.emit("strategies-changed", ());
    Ok(strategy)
}
