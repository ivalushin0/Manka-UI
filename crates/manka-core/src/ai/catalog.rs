use super::*;

pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 32
        && id
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_')
}

pub fn clean_domain(value: &str) -> Option<String> {
    let d = value.trim().trim_end_matches('.').to_ascii_lowercase();
    if d.is_empty() || d.len() > 253 {
        return None;
    }
    let labels: Vec<&str> = d.split('.').collect();
    if labels.len() < 2 {
        return None;
    }
    for label in &labels {
        if label.is_empty() || label.len() > 63 {
            return None;
        }
        let bytes = label.as_bytes();
        if !bytes[0].is_ascii_lowercase() && !bytes[0].is_ascii_digit() {
            return None;
        }
        if !bytes[bytes.len() - 1].is_ascii_lowercase() && !bytes[bytes.len() - 1].is_ascii_digit()
        {
            return None;
        }
        if !bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
        {
            return None;
        }
    }
    if labels
        .last()
        .is_some_and(|l| l.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    Some(d)
}

pub fn valid_doh_url(url: &str) -> bool {
    let url = url.trim();
    if url.is_empty() || url.len() > 300 || !url.starts_with("https://") {
        return false;
    }
    let rest = &url["https://".len()..];
    if rest.contains(['@', '?', '#', '\\', '"', '\'', '<', '>', ' '])
        || rest.chars().any(|c| c.is_control())
    {
        return false;
    }
    let (host_port, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, ""),
    };
    if host_port.is_empty() {
        return false;
    }
    if host_port.starts_with('[') {
        // IPv6 literal endpoints are not used by the catalog or custom v1 UI.
        return false;
    }
    let host = if let Some((h, port)) = host_port.rsplit_once(':') {
        if port.is_empty() || !port.chars().all(|c| c.is_ascii_digit()) {
            return false;
        }
        if port.parse::<u16>().ok().filter(|p| *p != 0).is_none() {
            return false;
        }
        h
    } else {
        host_port
    };
    if host.is_empty()
        || host.len() > 253
        || !host
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-')
    {
        return false;
    }
    path.chars().all(|c| {
        c.is_ascii_alphanumeric()
            || matches!(c, '.' | '_' | '~' | '%' | '/' | '=' | '+' | '-' | ':')
    })
}

pub fn valid_udp_endpoint(value: &str) -> bool {
    let value = value.trim();
    if value.is_empty() || value.len() > 21 {
        return false;
    }
    let (ip, port) = match value.split_once(':') {
        Some((ip, port)) => {
            if port.is_empty() || !port.chars().all(|c| c.is_ascii_digit()) {
                return false;
            }
            if port.parse::<u16>().ok().filter(|p| *p != 0).is_none() {
                return false;
            }
            (ip, Some(port))
        }
        None => (value, None),
    };
    let _ = port;
    ip.parse::<Ipv4Addr>().is_ok()
}

pub fn endpoint(provider: &AiProvider) -> Option<(String, &'static str)> {
    if valid_doh_url(&provider.doh) {
        Some((provider.doh.trim().to_string(), "doh"))
    } else if valid_udp_endpoint(&provider.udp) {
        Some((provider.udp.trim().to_string(), "udp"))
    } else {
        None
    }
}

pub fn cached_services(text: &str) -> Option<(u32, Vec<AiService>)> {
    let file: AiServicesFile = serde_json::from_str(text).ok()?;
    let services = sanitize_services(&file);
    (!services.is_empty()).then_some((file.version, services))
}

pub fn cached_providers(text: &str) -> Option<(u32, Vec<AiProvider>)> {
    let file: AiProvidersFile = serde_json::from_str(text).ok()?;
    let providers = sanitize_providers(&file);
    (!providers.is_empty()).then_some((file.version, providers))
}

pub fn builtin_versions() -> (u32, u32) {
    let services = serde_json::from_str::<AiServicesFile>(BUILTIN_AI_SERVICES_JSON)
        .map(|f| f.version)
        .unwrap_or(0);
    let providers = serde_json::from_str::<AiProvidersFile>(BUILTIN_AI_PROVIDERS_JSON)
        .map(|f| f.version)
        .unwrap_or(0);
    (services, providers)
}

pub fn parse_services(text: &str) -> Option<Vec<AiService>> {
    cached_services(text).map(|(_, services)| services)
}

pub fn parse_providers(text: &str) -> Option<Vec<AiProvider>> {
    cached_providers(text).map(|(_, providers)| providers)
}

pub(super) fn sanitize_services(file: &AiServicesFile) -> Vec<AiService> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for raw in &file.services {
        let id = raw.id.trim().to_ascii_lowercase();
        if raw.id != id || !valid_id(&id) || !seen.insert(id.clone()) {
            continue;
        }
        let mut domains: Vec<String> = Vec::new();
        for d in &raw.domains {
            if let Some(clean) = clean_domain(d) {
                if !domains.contains(&clean) {
                    domains.push(clean);
                }
            }
        }
        if domains.is_empty() {
            continue;
        }
        let probe_host = clean_domain(&raw.probe_host).unwrap_or_else(|| domains[0].clone());
        let mut probe_domains = Vec::new();
        for d in raw.probe_domains.iter().chain(std::iter::once(&probe_host)) {
            if let Some(clean) = clean_domain(d) {
                if !probe_domains.contains(&clean) {
                    probe_domains.push(clean);
                }
            }
        }
        if !domains.contains(&probe_host) {
            domains.push(probe_host.clone());
        }
        let mode = match raw.probe_mode.trim().to_ascii_lowercase().as_str() {
            "trace" => "trace",
            "title" => "title",
            _ => "status",
        };
        let path = if raw.probe_path.starts_with('/')
            && raw.probe_path.len() <= 200
            && !raw
                .probe_path
                .chars()
                .any(|c| c.is_whitespace() || c.is_control())
        {
            raw.probe_path.trim().to_string()
        } else {
            "/".to_string()
        };
        out.push(AiService {
            name: if raw.name.trim().is_empty() {
                id.clone()
            } else {
                raw.name.trim().to_string()
            },
            id,
            vendor: raw.vendor.trim().to_string(),
            default: raw.default,
            domains,
            probe_domains,
            probe_host,
            probe_path: path,
            probe_mode: mode.to_string(),
            expect: raw.expect.trim().to_string(),
        });
    }
    out
}

pub(super) fn sanitize_providers(file: &AiProvidersFile) -> Vec<AiProvider> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for raw in &file.providers {
        let id = raw.id.trim().to_ascii_lowercase();
        if raw.id != id || !valid_id(&id) || id == AI_CUSTOM_ID || !seen.insert(id.clone()) {
            continue;
        }
        let doh_ok = valid_doh_url(&raw.doh);
        let udp_ok = valid_udp_endpoint(&raw.udp);
        if !doh_ok && !udp_ok {
            continue;
        }
        let skip_services = raw
            .skip_services
            .iter()
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| valid_id(s))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        out.push(AiProvider {
            id,
            name: if raw.name.trim().is_empty() {
                raw.id.clone()
            } else {
                raw.name.trim().to_string()
            },
            doh: if doh_ok {
                raw.doh.trim().to_string()
            } else {
                String::new()
            },
            note: raw.note.trim().to_string(),
            udp: if udp_ok {
                raw.udp.trim().to_string()
            } else {
                String::new()
            },
            skip_services,
        });
    }
    out
}

pub fn builtin_catalog() -> AiCatalog {
    AiCatalog {
        services: parse_services(BUILTIN_AI_SERVICES_JSON).unwrap_or_default(),
        providers: parse_providers(BUILTIN_AI_PROVIDERS_JSON).unwrap_or_default(),
    }
}

/// Load the sanitized catalog. A cached remote copy is used only when its
/// schema version is at least the bundled one; otherwise new built-in
/// providers/services shipped by a Manka update would stay invisible for up
/// to a day (or forever when the remote repository still serves an older
/// version). Older snapshots remain harmless on disk and are superseded.
pub fn catalog_from_settings(settings: &Settings) -> AiCatalog {
    let builtin = builtin_catalog();
    let (builtin_services, builtin_providers) = builtin_versions();
    let services = match cached_services(&settings.ai_catalog_services) {
        Some((version, list)) if version >= builtin_services => list,
        _ => builtin.services,
    };
    let providers = match cached_providers(&settings.ai_catalog_providers) {
        Some((version, list)) if version >= builtin_providers => list,
        _ => builtin.providers,
    };
    AiCatalog {
        services,
        providers,
    }
}

pub fn default_services(catalog: &AiCatalog) -> Vec<String> {
    let mut ids: Vec<String> = catalog
        .services
        .iter()
        .filter(|s| s.default)
        .map(|s| s.id.clone())
        .collect();
    if ids.is_empty() {
        ids = catalog
            .services
            .iter()
            .take(3)
            .map(|s| s.id.clone())
            .collect();
    }
    ids
}

pub fn selected_services(settings: &Settings, catalog: &AiCatalog) -> Vec<String> {
    let known: HashSet<&str> = catalog.services.iter().map(|s| s.id.as_str()).collect();
    let mut seen = HashSet::new();
    settings
        .ai_services
        .iter()
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| known.contains(s.as_str()) && seen.insert(s.clone()))
        .collect()
}

pub fn supports(provider: &AiProvider, service_id: &str) -> bool {
    !provider
        .skip_services
        .iter()
        .any(|s| s.eq_ignore_ascii_case(service_id))
}

pub fn custom_provider(settings: &Settings) -> Option<AiProvider> {
    let doh = settings.ai_custom_doh.trim();
    if !valid_doh_url(doh) {
        return None;
    }
    Some(AiProvider {
        id: AI_CUSTOM_ID.to_string(),
        name: if settings.ai_custom_name.trim().is_empty() {
            "Custom DoH".into()
        } else {
            settings.ai_custom_name.trim().to_string()
        },
        doh: doh.to_string(),
        note: String::new(),
        udp: String::new(),
        skip_services: Vec::new(),
    })
}

pub fn providers_with_custom(catalog: &AiCatalog, settings: &Settings) -> Vec<AiProvider> {
    let mut providers = catalog.providers.clone();
    if let Some(custom) = custom_provider(settings) {
        providers.push(custom);
    }
    providers
}

pub fn state_file(paths: &Paths) -> std::path::PathBuf {
    paths.user_dir().join("ai").join("state.json")
}

pub fn read_state(paths: &Paths) -> Option<AiState> {
    let text = std::fs::read_to_string(state_file(paths)).ok()?;
    let state: AiState = serde_json::from_str(&text).ok()?;
    (state.check_version == AI_CHECK_VERSION).then_some(state)
}

pub fn state_is_current(state: &AiState) -> bool {
    state.check_version == AI_CHECK_VERSION
}

pub fn write_state(paths: &Paths, state: &AiState) -> Result<(), String> {
    let file = state_file(paths);
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("ai state dir: {e}"))?;
    }
    let bytes = serde_json::to_vec_pretty(state).map_err(|e| format!("ai state json: {e}"))?;
    crate::util::atomic_write(&file, &bytes).map_err(|e| format!("ai state: {e}"))
}

/// Canonical check state: the GUI mirrors it in settings.json, while the service
/// can update the file for scheduled checks when the GUI is closed.
pub fn effective_state(paths: &Paths, settings: &Settings) -> AiState {
    let file = read_state(paths);
    let memory = state_is_current(&settings.ai_state).then(|| settings.ai_state.clone());
    match (file, memory) {
        (Some(file), Some(mem)) if file.checked_at >= mem.checked_at => file,
        (_, Some(mem)) => mem,
        (Some(file), None) => file,
        (None, None) => AiState::default(),
    }
}

pub fn result_for<'a>(
    state: &'a AiState,
    service_id: &str,
    provider_id: &str,
) -> Option<&'a AiProviderResult> {
    state
        .services
        .iter()
        .find(|s| s.service_id == service_id)?
        .results
        .iter()
        .find(|r| r.provider_id == provider_id)
}

/// Select the active provider for a service with hysteresis: if `current` is
/// still working, keep it unless the fastest challenger is both at least 35%
/// and 350 ms faster. Eliminates 30-minute restart churn from normal latency
/// jitter while failing over immediately when `current` stops working.
pub fn choose_provider_sticky(
    results: &[AiProviderResult],
    manual: Option<&str>,
    current: Option<&str>,
) -> Option<String> {
    let mut working: Vec<&AiProviderResult> = results.iter().filter(|r| r.ok).collect();
    working.sort_by_key(|r| r.latency_ms);
    if let Some(pin) = manual {
        return working
            .into_iter()
            .find(|r| r.provider_id == pin)
            .map(|r| r.provider_id.clone());
    }
    let best = working.first()?;
    if let Some(cur) = current {
        if let Some(cur_res) = working.iter().find(|r| r.provider_id == cur) {
            let much_faster = best.provider_id != cur
                && best.latency_ms + 350 < cur_res.latency_ms
                && best.latency_ms.saturating_mul(100) <= cur_res.latency_ms.saturating_mul(65);
            if !much_faster {
                return Some(cur.to_string());
            }
        }
    }
    Some(best.provider_id.clone())
}

pub fn choose_provider(results: &[AiProviderResult], manual: Option<&str>) -> Option<String> {
    choose_provider_sticky(results, manual, None)
}

pub fn chosen_for(
    settings: &Settings,
    state: &AiState,
    catalog: &AiCatalog,
    service_id: &str,
) -> Option<String> {
    if !state_is_current(state) {
        return None;
    }
    let override_id = settings
        .ai_overrides
        .get(service_id)
        .map(|s| s.trim().to_ascii_lowercase());
    if let Some(pin) = override_id {
        let ok = result_for(state, service_id, &pin).is_some_and(|r| r.ok);
        if !ok {
            return None;
        }
        let provider = providers_with_custom(catalog, settings)
            .into_iter()
            .find(|p| p.id == pin)?;
        if !supports(&provider, service_id) {
            return None;
        }
        return Some(pin);
    }
    let chosen = state
        .services
        .iter()
        .find(|s| s.service_id == service_id)?
        .chosen
        .clone()?;
    if !result_for(state, service_id, &chosen).is_some_and(|r| r.ok) {
        return None;
    }
    let provider = providers_with_custom(catalog, settings)
        .into_iter()
        .find(|p| p.id == chosen)?;
    supports(&provider, service_id).then_some(chosen)
}
