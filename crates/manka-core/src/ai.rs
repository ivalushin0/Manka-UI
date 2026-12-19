//! AI Smart DNS: catalog, provider checks and the per-domain resolver plan.
//!
//! This module is intentionally independent from the global adapter DNS code in
//! `dns.rs`. The desktop app only ever sends the selected AI hostnames to a
//! separate loopback resolver; ordinary resolver settings stay untouched.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::{Cursor, Read};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use ts_rs::TS;

use crate::paths::Paths;
use crate::settings::Settings;

pub const AI_CUSTOM_ID: &str = "custom";
pub const AI_DNS_BIND: &str = "127.61.0.1";
pub const AI_DNS_PORT: u16 = 53;
pub const AI_DOH_TIMEOUT_MS: u64 = 6000;
pub const AI_HTTPS_TIMEOUT_MS: u64 = 10000;
/// Several provider probes run their own DNS/TLS fan-out; six concurrent
/// checks keep latency measurements representative instead of saturating the
/// uplink and producing false timeouts during a full catalogue check.
pub const AI_PROBE_CONCURRENCY: usize = 6;
/// Version of the provider verification algorithm. Version 2 added sign-in
/// domain checks; each later bump invalidates snapshots after expanding the AI
/// domain catalogue, static-CDN probe rules and DNS provider generation.
pub const AI_CHECK_VERSION: u32 = 5;
pub const AI_DEFAULT_UPSTREAMS: [&str; 2] =
    ["https://1.1.1.1/dns-query", "https://8.8.8.8/dns-query"];

pub const BUILTIN_AI_SERVICES_JSON: &str = include_str!("../assets/ai-services.json");
pub const BUILTIN_AI_PROVIDERS_JSON: &str = include_str!("../assets/ai-providers.json");

pub const AI_SERVICES_URL: &str =
    "https://raw.githubusercontent.com/ivalushin0/manka/main/net/ai-services.json";
pub const AI_SERVICES_URL_MIRROR: &str =
    "https://github.com/ivalushin0/manka/raw/main/net/ai-services.json";
pub const AI_PROVIDERS_URL: &str =
    "https://raw.githubusercontent.com/ivalushin0/manka/main/net/ai-providers.json";
pub const AI_PROVIDERS_URL_MIRROR: &str =
    "https://github.com/ivalushin0/manka/raw/main/net/ai-providers.json";

pub const DNSPROXY_VERSION: &str = "0.87.1";
pub const DNSPROXY_ARCHIVE_SHA256: &str =
    "6d4e1b18be48e5b7799d73c4f9fab024c2821987b3a56f2663e0dd3a496d8478";
pub const DNSPROXY_EXE_SHA256: &str =
    "87ef5a96e99784a7e05feaf67e4509808aa70a020ee224571596b4f65a0f9f9b";
const DNSPROXY_ARCHIVE: &[u8] =
    include_bytes!("../assets/aidns/dnsproxy-windows-amd64-v0.87.1.zip");

pub const NRPT_DISPLAY_NAME: &str = "Manka AI Smart DNS";
pub const NRPT_COMMENT_PREFIX: &str = "Manka AI Smart DNS";

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(
    export,
    rename_all = "camelCase",
    export_to = "../../../app/src/lib/generated/"
)]
pub struct AiService {
    pub id: String,
    pub name: String,
    pub vendor: String,
    pub default: bool,
    pub domains: Vec<String>,
    pub probe_domains: Vec<String>,
    pub probe_host: String,
    pub probe_path: String,
    pub probe_mode: String,
    pub expect: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(
    export,
    rename_all = "camelCase",
    export_to = "../../../app/src/lib/generated/"
)]
pub struct AiProvider {
    pub id: String,
    pub name: String,
    pub doh: String,
    pub note: String,
    pub udp: String,
    pub skip_services: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq, TS)]
#[serde(default)]
#[ts(export, export_to = "../../../app/src/lib/generated/")]
pub struct AiCatalog {
    pub services: Vec<AiService>,
    pub providers: Vec<AiProvider>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(
    export,
    rename_all = "camelCase",
    export_to = "../../../app/src/lib/generated/"
)]
pub struct AiProviderResult {
    pub provider_id: String,
    pub ok: bool,
    #[ts(type = "number")]
    pub latency_ms: u64,
    pub coverage: u32,
    pub total: u32,
    pub exit_country: String,
    pub error: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(
    export,
    rename_all = "camelCase",
    export_to = "../../../app/src/lib/generated/"
)]
pub struct AiServiceResult {
    pub service_id: String,
    pub results: Vec<AiProviderResult>,
    pub chosen: Option<String>,
    pub manual: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(
    export,
    rename_all = "camelCase",
    export_to = "../../../app/src/lib/generated/"
)]
pub struct AiState {
    /// Verification algorithm version; zero/missing means a legacy snapshot.
    pub check_version: u32,
    #[ts(type = "number")]
    pub checked_at: i64,
    pub services: Vec<AiServiceResult>,
}

/// Service-side status of the dedicated Aidns resolver and its NRPT ownership.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(
    export,
    rename_all = "camelCase",
    export_to = "../../../app/src/lib/generated/"
)]
pub struct AiRuntimeStatus {
    /// Smart DNS was requested in settings and the bypass is switched on.
    pub enabled: bool,
    pub running: bool,
    pub pid: Option<u32>,
    pub listening: bool,
    pub bind: String,
    #[ts(type = "number")]
    pub rules: u32,
    #[ts(type = "number")]
    pub domains: u32,
    #[ts(type = "number")]
    pub nrpt_rules: u32,
    pub config_version: String,
    pub error: Option<String>,
    pub warnings: Vec<String>,
    pub conflicts: Vec<String>,
    #[ts(type = "number")]
    pub updated_at: i64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct AiRule {
    pub provider_id: String,
    pub endpoint: String,
    /// "doh" or "udp"
    pub kind: String,
    pub domains: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
struct AiServicesFile {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    services: Vec<AiService>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
struct AiProvidersFile {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    providers: Vec<AiProvider>,
}

#[derive(Deserialize, Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct NrptRule {
    pub name: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub comment: String,
    #[serde(default)]
    pub namespaces: Vec<String>,
    #[serde(default)]
    pub name_servers: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct NrptOwnedState {
    pub rules: Vec<NrptRule>,
    #[serde(default)]
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NrptCreate {
    pub display_name: String,
    pub comment: String,
    pub namespaces: Vec<String>,
    pub name_servers: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NrptPlan {
    pub remove_rule_names: Vec<String>,
    pub create: Option<NrptCreate>,
    pub skipped_domains: Vec<String>,
    pub conflicts: Vec<String>,
    pub unchanged: bool,
}

fn valid_id(id: &str) -> bool {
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

fn cached_services(text: &str) -> Option<(u32, Vec<AiService>)> {
    let file: AiServicesFile = serde_json::from_str(text).ok()?;
    let services = sanitize_services(&file);
    (!services.is_empty()).then_some((file.version, services))
}

fn cached_providers(text: &str) -> Option<(u32, Vec<AiProvider>)> {
    let file: AiProvidersFile = serde_json::from_str(text).ok()?;
    let providers = sanitize_providers(&file);
    (!providers.is_empty()).then_some((file.version, providers))
}

fn builtin_versions() -> (u32, u32) {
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

fn sanitize_services(file: &AiServicesFile) -> Vec<AiService> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for raw in &file.services {
        let id = raw.id.trim().to_ascii_lowercase();
        if raw.id != id || !valid_id(&id) || !seen.insert(id.clone()) {
            continue;
        }
        let mut domains: Vec<String> = Vec::new();
        for d in &raw.domains {
            if raw.domains.iter().any(|x| x != d.trim()) {
                // Catalog values are exact lower-case FQDNs. A modified upper/trailing-dot
                // entry is ignored instead of silently broadening what gets redirected.
            }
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

fn sanitize_providers(file: &AiProvidersFile) -> Vec<AiProvider> {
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

pub fn choose_provider(results: &[AiProviderResult], manual: Option<&str>) -> Option<String> {
    let mut working: Vec<&AiProviderResult> = results.iter().filter(|r| r.ok).collect();
    working.sort_by_key(|r| r.latency_ms);
    if let Some(pin) = manual {
        return working
            .into_iter()
            .find(|r| r.provider_id == pin)
            .map(|r| r.provider_id.clone());
    }
    working.first().map(|r| r.provider_id.clone())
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

/// Build one dnsproxy upstream rule per provider used by the selected services.
/// Only services with a working automatic choice or a working manual pin produce rules.
pub fn build_rules(settings: &Settings, state: &AiState, catalog: &AiCatalog) -> Vec<AiRule> {
    if !settings.ai_enabled {
        return Vec::new();
    }
    let selected = selected_services(settings, catalog);
    if selected.is_empty() {
        return Vec::new();
    }
    let providers = providers_with_custom(catalog, settings);
    let order: HashMap<&str, usize> = providers
        .iter()
        .enumerate()
        .map(|(i, p)| (p.id.as_str(), i))
        .collect();
    let mut grouped: BTreeMap<usize, AiRule> = BTreeMap::new();
    let mut used_domains: HashSet<String> = HashSet::new();
    for service in &catalog.services {
        if !selected.contains(&service.id) {
            continue;
        }
        let Some(pid) = chosen_for(settings, state, catalog, &service.id) else {
            continue;
        };
        let Some(provider) = providers.iter().find(|p| p.id == pid) else {
            continue;
        };
        if !supports(provider, &service.id) {
            continue;
        }
        let Some((ep, kind)) = endpoint(provider) else {
            continue;
        };
        let idx = *order.get(pid.as_str()).unwrap_or(&usize::MAX);
        let rule = grouped.entry(idx).or_insert_with(|| AiRule {
            provider_id: pid.clone(),
            endpoint: ep,
            kind: kind.to_string(),
            domains: Vec::new(),
        });
        for domain in &service.domains {
            if let Some(clean) = clean_domain(domain) {
                if used_domains.insert(clean.clone()) {
                    rule.domains.push(clean);
                }
            }
        }
    }
    grouped
        .into_values()
        .filter(|r| !r.domains.is_empty())
        .collect()
}

pub fn plain_resolver_ips(rules: &[AiRule]) -> Vec<String> {
    rules
        .iter()
        .filter(|r| r.kind == "udp")
        .filter_map(|r| r.endpoint.split(':').next().map(str::to_string))
        .collect()
}

pub fn dnsproxy_args(bind: &str, port: u16, rules: &[AiRule]) -> Vec<String> {
    let mut args = vec![
        format!("--listen={bind}"),
        format!("--port={port}"),
        "--cache".to_string(),
        "--cache-optimistic".to_string(),
        "--timeout=2s".to_string(),
        "--upstream-mode=parallel".to_string(),
        "--bootstrap=8.8.8.8".to_string(),
        "--bootstrap=1.1.1.1".to_string(),
    ];
    for upstream in AI_DEFAULT_UPSTREAMS {
        args.push(format!("--upstream={upstream}"));
    }
    for rule in rules {
        if rule.domains.is_empty()
            || !rule
                .domains
                .iter()
                .all(|d| clean_domain(d).as_deref() == Some(d))
        {
            continue;
        }
        let valid = (rule.kind == "doh" && valid_doh_url(&rule.endpoint))
            || (rule.kind == "udp" && valid_udp_endpoint(&rule.endpoint));
        if valid {
            // dnsproxy's domain-scoped upstream syntax requires the trailing
            // slash before `]`: `[/domain1/domain2/]endpoint`. Without it the
            // daemon exits with "wrong upstream format" at startup.
            args.push(format!(
                "--upstream=[/{}/]{}",
                rule.domains.join("/"),
                rule.endpoint
            ));
        }
    }
    args
}

pub fn rules_fingerprint(args: &[String]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(args.join("\n").as_bytes());
    hex::encode(hasher.finalize())[..16].to_string()
}

pub fn rules_summary(rules: &[AiRule]) -> (u32, u32) {
    let domains: usize = rules.iter().map(|r| r.domains.len()).sum();
    (rules.len() as u32, domains as u32)
}

/// Extract and verify the bundled official AdGuard dnsproxy binary.
pub fn ensure_dnsproxy(paths: &Paths) -> Result<std::path::PathBuf, String> {
    use sha2::Digest as _;
    let archive_hash = hex::encode(Sha256::digest(DNSPROXY_ARCHIVE));
    if archive_hash != DNSPROXY_ARCHIVE_SHA256 {
        return Err("встроенный архив aidns повреждён (SHA256)".into());
    }
    let dir = paths
        .component("aidns")
        .join(format!("v{DNSPROXY_VERSION}"));
    let exe = dir.join("dnsproxy.exe");
    if let Ok(bytes) = std::fs::read(&exe) {
        if hex::encode(Sha256::digest(&bytes)) == DNSPROXY_EXE_SHA256 {
            return Ok(exe);
        }
    }
    std::fs::create_dir_all(&dir).map_err(|e| format!("aidns dir: {e}"))?;
    let mut zip = zip::ZipArchive::new(Cursor::new(DNSPROXY_ARCHIVE))
        .map_err(|e| format!("aidns archive: {e}"))?;
    let mut exe_bytes = Vec::new();
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|e| format!("aidns entry: {e}"))?;
        let name = entry
            .name()
            .map_err(|e| format!("aidns entry name: {e}"))?
            .replace('\\', "/");
        if name.ends_with("/dnsproxy.exe") || name == "dnsproxy.exe" {
            if entry.size() > 32 * 1024 * 1024 {
                return Err("aidns exe unexpectedly large".into());
            }
            entry
                .read_to_end(&mut exe_bytes)
                .map_err(|e| format!("aidns exe read: {e}"))?;
        } else if name.ends_with("/LICENSE") || name == "LICENSE" {
            let mut license = Vec::new();
            entry
                .read_to_end(&mut license)
                .map_err(|e| format!("aidns license read: {e}"))?;
            let _ = std::fs::write(dir.join("LICENSE"), license);
        }
    }
    if hex::encode(Sha256::digest(&exe_bytes)) != DNSPROXY_EXE_SHA256 {
        return Err("dnsproxy.exe не прошёл проверку SHA256".into());
    }
    crate::util::atomic_write(&exe, &exe_bytes).map_err(|e| format!("aidns exe write: {e}"))?;
    crate::util::atomic_write(
        &dir.join("NOTICE.txt"),
        format!(
            "dnsproxy v{DNSPROXY_VERSION} (AdGuard Team)\nSource: https://github.com/AdguardTeam/dnsproxy/releases/tag/v{DNSPROXY_VERSION}\nLicense: Apache-2.0\nArchive SHA256: {DNSPROXY_ARCHIVE_SHA256}\ndnsproxy.exe SHA256: {DNSPROXY_EXE_SHA256}\n"
        )
        .as_bytes(),
    )
    .map_err(|e| format!("aidns notice write: {e}"))?;
    Ok(exe)
}

// ---------------------------------------------------------------------------
// DNS wire helpers and probes

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DnsWireAnswer {
    pub rcode: u8,
    pub addresses: Vec<String>,
}

#[derive(Clone, Debug, Default)]
pub struct DnsAnswer {
    pub rcode: u8,
    pub addresses: Vec<String>,
    pub elapsed_ms: u64,
}

#[derive(Clone, Debug, Default)]
pub struct ProbeReply {
    pub ok: bool,
    pub ttfb_ms: u64,
    pub exit_country: String,
    pub error: String,
}

pub fn build_dns_query(domain: &str, id: u16) -> Result<Vec<u8>, String> {
    let domain =
        clean_domain(domain).ok_or_else(|| "некорректный домен DNS-запроса".to_string())?;
    let mut out = Vec::with_capacity(32 + domain.len());
    out.extend_from_slice(&id.to_be_bytes());
    out.extend_from_slice(&[0x01, 0x00]); // RD
    out.extend_from_slice(&[0x00, 0x01]); // QDCOUNT=1
    out.extend_from_slice(&[0x00, 0x00, 0x00, 0x00, 0x00, 0x00]);
    for label in domain.split('.') {
        out.push(label.len() as u8);
        out.extend_from_slice(label.as_bytes());
    }
    out.push(0);
    out.extend_from_slice(&[0x00, 0x01, 0x00, 0x01]); // A IN
    Ok(out)
}

fn read_u16(data: &[u8], at: usize) -> Result<u16, String> {
    data.get(at..at + 2)
        .map(|b| u16::from_be_bytes([b[0], b[1]]))
        .ok_or_else(|| "короткий DNS-ответ".to_string())
}

fn skip_dns_name(data: &[u8], start: usize) -> Result<usize, String> {
    let mut p = start;
    let mut guard = 0;
    while p < data.len() && guard < 128 {
        guard += 1;
        let len = data[p] as usize;
        if len == 0 {
            return Ok(p + 1);
        }
        if len & 0xC0 == 0xC0 {
            if p + 1 >= data.len() {
                return Err("плохой указатель DNS-имени".into());
            }
            return Ok(p + 2);
        }
        if len & 0xC0 != 0 || p + 1 + len > data.len() {
            return Err("плохое DNS-имя".into());
        }
        p += 1 + len;
    }
    Err("слишком длинное DNS-имя".into())
}

pub fn parse_dns_response(data: &[u8], expected_id: Option<u16>) -> Result<DnsWireAnswer, String> {
    if data.len() < 12 {
        return Err("короткий DNS-ответ".into());
    }
    if data.len() > 65536 {
        return Err("слишком большой DNS-ответ".into());
    }
    let id = u16::from_be_bytes([data[0], data[1]]);
    if let Some(expected) = expected_id {
        if id != expected {
            return Err("DNS id mismatch".into());
        }
    }
    let flags = u16::from_be_bytes([data[2], data[3]]);
    if flags & 0x8000 == 0 {
        return Err("not a response".into());
    }
    let rcode = (flags & 0x000F) as u8;
    let qd = read_u16(data, 4)? as usize;
    let an = read_u16(data, 6)? as usize;
    let mut p = 12usize;
    for _ in 0..qd {
        p = skip_dns_name(data, p)?;
        if p + 4 > data.len() {
            return Err("truncated question".into());
        }
        p += 4;
    }
    let mut addresses = Vec::new();
    for _ in 0..an {
        p = skip_dns_name(data, p)?;
        if p + 10 > data.len() {
            return Err("truncated answer".into());
        }
        let rtype = read_u16(data, p)?;
        let class = read_u16(data, p + 2)?;
        let rdlen = read_u16(data, p + 8)? as usize;
        p += 10;
        if p + rdlen > data.len() {
            return Err("truncated rdata".into());
        }
        if rtype == 1 && class == 1 && rdlen == 4 {
            addresses.push(format!(
                "{}.{}.{}.{}",
                data[p],
                data[p + 1],
                data[p + 2],
                data[p + 3]
            ));
        }
        p += rdlen;
    }
    Ok(DnsWireAnswer { rcode, addresses })
}

pub fn is_proxy_answer(answers: &[String], baseline: &[String]) -> bool {
    if answers.is_empty() || baseline.is_empty() {
        return false;
    }
    if answers.iter().any(|a| a == "0.0.0.0" || a == "::") {
        return false;
    }
    let base: HashSet<&str> = baseline.iter().map(String::as_str).collect();
    answers.iter().any(|a| !base.contains(a.as_str()))
}

async fn read_doh_body(resp: reqwest::Response) -> Result<Vec<u8>, String> {
    if resp.content_length().is_some_and(|n| n > 65536) {
        return Err("DoH ответ слишком большой".into());
    }
    let mut out = Vec::new();
    let mut stream = resp.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let bytes = chunk.map_err(|e| format!("DoH body: {e}"))?;
        if out.len() + bytes.len() > 65536 {
            return Err("DoH ответ слишком большой".into());
        }
        out.extend_from_slice(&bytes);
    }
    Ok(out)
}

pub async fn doh_query(url: &str, domain: &str, timeout_ms: u64) -> Result<DnsAnswer, String> {
    if !valid_doh_url(url) {
        return Err("некорректный DoH URL".into());
    }
    let started = Instant::now();
    let id: u16 = rand::random::<u16>().max(1);
    let query = build_dns_query(domain, id)?;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_millis(timeout_ms))
        .connect_timeout(Duration::from_millis(timeout_ms))
        .redirect(reqwest::redirect::Policy::none())
        .no_proxy()
        .build()
        .map_err(|e| format!("DoH client: {e}"))?;
    let resp = client
        .post(url.trim())
        .header(reqwest::header::CONTENT_TYPE, "application/dns-message")
        .header(reqwest::header::ACCEPT, "application/dns-message")
        .header(reqwest::header::USER_AGENT, "Manka")
        .body(query)
        .send()
        .await
        .map_err(|e| format!("DoH не ответил: {}", compact_net_error(&e)))?;
    let status = resp.status();
    if status.as_u16() != 200 {
        return Err(format!("HTTP {}", status.as_u16()));
    }
    let bytes = read_doh_body(resp).await?;
    let parsed = parse_dns_response(&bytes, Some(id)).map_err(|e| format!("DoH: {e}"))?;
    Ok(DnsAnswer {
        rcode: parsed.rcode,
        addresses: parsed.addresses,
        elapsed_ms: started.elapsed().as_millis() as u64,
    })
}

fn compact_net_error(e: &(dyn std::error::Error + 'static)) -> String {
    let mut cur: &(dyn std::error::Error + 'static) = e;
    let mut text = cur.to_string();
    while let Some(src) = cur.source() {
        cur = src;
        let s = cur.to_string();
        if s.len() <= 120 {
            text = s;
        }
    }
    text.chars().take(140).collect()
}

pub async fn udp_query(endpoint: &str, domain: &str, timeout_ms: u64) -> Result<DnsAnswer, String> {
    if !valid_udp_endpoint(endpoint) {
        return Err("некорректный UDP endpoint".into());
    }
    let addr_text = if endpoint.contains(':') {
        endpoint.trim().to_string()
    } else {
        format!("{}:53", endpoint.trim())
    };
    let target: SocketAddr = addr_text
        .parse()
        .map_err(|_| "некорректный UDP endpoint".to_string())?;
    let started = Instant::now();
    let id: u16 = rand::random::<u16>().max(1);
    let query = build_dns_query(domain, id)?;
    let socket = tokio::net::UdpSocket::bind("0.0.0.0:0")
        .await
        .map_err(|e| format!("UDP socket: {e}"))?;
    socket
        .connect(target)
        .await
        .map_err(|e| format!("UDP connect: {e}"))?;
    socket
        .send(&query)
        .await
        .map_err(|e| format!("UDP send: {e}"))?;
    let mut buf = [0u8; 4096];
    let n = tokio::time::timeout(Duration::from_millis(timeout_ms), socket.recv(&mut buf))
        .await
        .map_err(|_| "UDP timeout".to_string())?
        .map_err(|e| format!("UDP recv: {e}"))?;
    let parsed = parse_dns_response(&buf[..n], Some(id)).map_err(|e| format!("UDP: {e}"))?;
    Ok(DnsAnswer {
        rcode: parsed.rcode,
        addresses: parsed.addresses,
        elapsed_ms: started.elapsed().as_millis() as u64,
    })
}

/// Ordinary (non-Smart-DNS) answer used as the "did DNS actually change?"
/// baseline. While Smart DNS is enabled, Windows NRPT redirects the selected AI
/// domains even for the process's own `lookup_host`, so using the system
/// resolver would compare a provider against the *currently active* proxy
/// answer and make rechecks reject the working provider. Query public DoH by IP
/// instead: that path bypasses NRPT and has no dependency on the active rules.
pub async fn baseline_query(domain: &str, timeout_ms: u64) -> Option<Vec<String>> {
    let domain = clean_domain(domain)?;
    let queries = AI_DEFAULT_UPSTREAMS
        .iter()
        .map(|url| doh_query(url, domain.as_str(), timeout_ms));
    let answers = futures_util::future::join_all(queries).await;
    for answer in answers.into_iter().flatten() {
        if answer.rcode == 0 && !answer.addresses.is_empty() {
            let mut out: Vec<String> = Vec::new();
            for addr in answer.addresses {
                if !out.contains(&addr) {
                    out.push(addr);
                }
            }
            return Some(out);
        }
    }
    None
}

/// Probe a local resolver on a UDP port (used to verify Aidns actually answers).
pub async fn loopback_query(
    addr: SocketAddr,
    domain: &str,
    timeout_ms: u64,
) -> Result<DnsAnswer, String> {
    let started = Instant::now();
    let id: u16 = rand::random::<u16>().max(1);
    let query = build_dns_query(domain, id)?;
    let bind = if addr.ip().is_ipv4() {
        "127.0.0.1:0"
    } else {
        "[::1]:0"
    };
    let socket = tokio::net::UdpSocket::bind(bind)
        .await
        .map_err(|e| format!("UDP socket: {e}"))?;
    socket
        .send_to(&query, addr)
        .await
        .map_err(|e| format!("UDP send: {e}"))?;
    let mut buf = [0u8; 4096];
    let (n, _) = tokio::time::timeout(
        Duration::from_millis(timeout_ms),
        socket.recv_from(&mut buf),
    )
    .await
    .map_err(|_| "UDP timeout".to_string())?
    .map_err(|e| format!("UDP recv: {e}"))?;
    let parsed = parse_dns_response(&buf[..n], Some(id)).map_err(|e| format!("UDP: {e}"))?;
    Ok(DnsAnswer {
        rcode: parsed.rcode,
        addresses: parsed.addresses,
        elapsed_ms: started.elapsed().as_millis() as u64,
    })
}

fn clean_title(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut in_tag = false;
    for ch in raw.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => {
                in_tag = false;
                out.push(' ');
            }
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    let decoded = out
        .replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">");
    decoded.split_whitespace().collect::<Vec<_>>().join(" ")
}

async fn read_stream_until<F>(
    resp: reqwest::Response,
    max: usize,
    timeout_ms: u64,
    stop: F,
) -> Result<Vec<u8>, String>
where
    F: Fn(&[u8]) -> bool,
{
    let mut out = Vec::new();
    let mut stream = resp.bytes_stream();
    // Per-chunk timeout alone lets a provider that drips bytes slowly keep a
    // probe (and therefore the whole auto-check) busy forever. Keep the
    // generous allowance for Gemini's ~0.84 MB SPA title, but enforce an
    // absolute three-timeout ceiling for the complete body read.
    let deadline = Instant::now() + Duration::from_millis(timeout_ms.saturating_mul(3).max(15_000));
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err("HTTPS body timeout".to_string());
        }
        let wait = Duration::from_millis(timeout_ms).min(remaining);
        let next = tokio::time::timeout(wait, stream.next())
            .await
            .map_err(|_| "HTTPS body timeout".to_string())?;
        let Some(chunk) = next else {
            break;
        };
        let bytes = chunk.map_err(|e| format!("HTTPS body: {}", compact_net_error(&e)))?;
        let left = max.saturating_sub(out.len());
        if bytes.len() > left {
            out.extend_from_slice(&bytes[..left]);
        } else {
            out.extend_from_slice(&bytes);
        }
        if stop(&out) || out.len() >= max {
            break;
        }
    }
    Ok(out)
}

fn contains_ascii_case_insensitive(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() {
        return true;
    }
    haystack.windows(needle.len()).any(|w| {
        w.iter()
            .zip(needle.iter())
            .all(|(a, b)| a.eq_ignore_ascii_case(b))
    })
}

/// TLS + HTTP(S) probe to the exact proxy IP returned by a Smart DNS provider.
/// `reqwest::ClientBuilder::resolve` pins the IP while keeping URL/SNI/Host = host.
pub async fn https_probe(
    host: &str,
    ip: &str,
    path: &str,
    mode: &str,
    expect: &str,
    timeout_ms: u64,
) -> ProbeReply {
    let started = Instant::now();
    let result: Result<ProbeReply, String> = async {
        let host = clean_domain(host).ok_or_else(|| "некорректный probeHost".to_string())?;
        let ip: Ipv4Addr = ip
            .parse()
            .map_err(|_| "некорректный IP для HTTPS-пробы".to_string())?;
        if ip == Ipv4Addr::UNSPECIFIED {
            return Err("адрес 0.0.0.0 не подходит".into());
        }
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_millis(timeout_ms))
            .redirect(reqwest::redirect::Policy::none())
            // The probe is deliberately an HTTP/1.1 GET with Connection: close,
            // matching the Android reference and the simple TLS proxies some
            // Smart DNS providers run on their returned IPs. HTTP/2 ALPN
            // caused "unspecific protocol error" against MagicDNS/Gemini.
            .http1_only()
            .resolve(&host, SocketAddr::new(IpAddr::V4(ip), 443))
            .no_proxy()
            .user_agent("Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36")
            .build()
            .map_err(|e| format!("HTTPS client: {e}"))?;
        let url = format!("https://{host}{path}");
        let mut req = client.get(&url).header(
            reqwest::header::ACCEPT,
            "text/html,application/xhtml+xml,application/xml;q=0.9,*/*;q=0.8",
        );
        req = req.header(reqwest::header::ACCEPT_ENCODING, "identity");
        let resp = tokio::time::timeout(Duration::from_millis(timeout_ms), req.send())
            .await
            .map_err(|_| "HTTPS timeout".to_string())?
            .map_err(|e| format!("HTTPS не подключился: {}", compact_net_error(&e)))?;
        let code = resp.status().as_u16();
        let ttfb = started.elapsed().as_millis() as u64;
        match mode {
            // Secondary probe domains (API, CDN, auth0 aliases) do not share
            // the main page's path: any HTTP response after a valid TLS
            // handshake proves this provider edge serves the hostname.
            "reachable" => Ok(ProbeReply {
                ok: true,
                ttfb_ms: ttfb,
                exit_country: String::new(),
                error: String::new(),
            }),
            "status" => {
                let ok = (200..400).contains(&code);
                Ok(ProbeReply {
                    ok,
                    ttfb_ms: ttfb,
                    exit_country: String::new(),
                    error: if ok { String::new() } else { format!("HTTP {code}") },
                })
            }
            "trace" => {
                let body = read_stream_until(resp, 4096, timeout_ms, |_| false).await?;
                let text = String::from_utf8_lossy(&body);
                let loc = text
                    .lines()
                    .find_map(|line| line.trim().strip_prefix("loc="))
                    .map(|v| v.trim().to_ascii_uppercase())
                    .filter(|v| v.len() == 2 && v.chars().all(|c| c.is_ascii_alphabetic()))
                    .unwrap_or_default();
                let ok = code == 200 && !loc.is_empty() && loc != "RU";
                Ok(ProbeReply {
                    ok,
                    ttfb_ms: ttfb,
                    exit_country: loc.clone(),
                    error: if ok {
                        String::new()
                    } else if code != 200 {
                        format!("HTTP {code}")
                    } else if loc.is_empty() {
                        "trace без loc".into()
                    } else {
                        "выход: RU".into()
                    },
                })
            }
            "title" => {
                let body = read_stream_until(resp, 2 * 1024 * 1024, timeout_ms, |buf| {
                    contains_ascii_case_insensitive(buf, b"</title>")
                })
                .await?;
                let text = String::from_utf8_lossy(&body);
                let lower = text.to_ascii_lowercase();
                let title = lower
                    .find("<title")
                    .and_then(|start| lower[start..].find('>').map(|gt| (start, start + gt + 1)))
                    .and_then(|(_, content_start)| {
                        lower[content_start..]
                            .find("</title>")
                            .map(|end| &text[content_start..content_start + end])
                    })
                    .map(clean_title)
                    .unwrap_or_default();
                let ok = code == 200
                    && (expect.trim().is_empty()
                        || title.to_lowercase().contains(&expect.trim().to_lowercase()));
                Ok(ProbeReply {
                    ok,
                    ttfb_ms: ttfb,
                    exit_country: String::new(),
                    error: if ok {
                        String::new()
                    } else if code != 200 {
                        format!("HTTP {code}")
                    } else if title.is_empty() {
                        "нет заголовка".into()
                    } else {
                        format!("заголовок: {}", title.chars().take(40).collect::<String>())
                    },
                })
            }
            _ => Err("неизвестный режим проверки".into()),
        }
    }
    .await;
    result.unwrap_or_else(|e| ProbeReply {
        ok: false,
        ttfb_ms: started.elapsed().as_millis() as u64,
        exit_country: String::new(),
        error: e,
    })
}

/// Labels that identify a sign-in/account edge rather than a static asset.
/// Providers sometimes route the landing page correctly while their shared IP
/// only has a certificate for that one hostname; login then dies on TLS. These
/// domains are therefore checked over HTTPS, not only over DNS.
fn is_auth_domain(domain: &str) -> bool {
    let mut labels = domain.split('.');
    let first = labels.next().unwrap_or("");
    // Static assets used by an identity page (cdn.auth0.com, static.*) can be
    // loaded directly even when the provider does not hijack that CDN. They
    // belong in the routing list but must not disqualify a provider from
    // signing in; testing them as an auth endpoint rejected nine good nodes.
    if matches!(first, "cdn" | "static" | "assets" | "img" | "js" | "files") {
        return false;
    }
    labels.chain(std::iter::once(first)).any(|label| {
        matches!(
            label,
            "auth"
                | "auth0"
                | "accounts"
                | "account"
                | "login"
                | "signin"
                | "sign-in"
                | "sso"
                | "oauth"
                | "oauth2"
                | "authentication"
                | "identity"
                | "idp"
        ) || label.starts_with("auth-")
            || label.starts_with("auth0-")
            || label.starts_with("login-")
            || label.starts_with("signin-")
    })
}

fn probe_domains(service: &AiService) -> Vec<String> {
    let mut out = Vec::new();
    for d in service
        .probe_domains
        .iter()
        .chain(std::iter::once(&service.probe_host))
        .chain(service.domains.iter().filter(|d| is_auth_domain(d)))
    {
        if let Some(clean) = clean_domain(d) {
            if !out.contains(&clean) {
                out.push(clean);
            }
        }
    }
    out
}

fn proxy_ips(answers: &[String], base: &HashSet<&str>, limit: usize) -> Vec<String> {
    let mut ips = Vec::new();
    for ip in answers {
        if ip != "0.0.0.0" && ip != "::" && !base.contains(ip.as_str()) && !ips.contains(ip) {
            ips.push(ip.clone());
            if ips.len() == limit {
                break;
            }
        }
    }
    ips
}

/// Verify that the provider edge for one extra domain actually completes TLS
/// with a certificate valid for that exact hostname. Auth domains must also
/// answer HTTP 2xx/3xx; API/CDN aliases may return 4xx for `/` (the transport
/// and certificate are what matter for them).
async fn secondary_probe(domain: &str, ips: &[String], auth: bool) -> Result<u64, String> {
    if ips.is_empty() {
        return Err("нет IP для проверки TLS".into());
    }
    let mode = if auth { "status" } else { "reachable" };
    let probes = ips.iter().map(|ip| {
        let domain = domain.to_string();
        let ip = ip.clone();
        async move { https_probe(&domain, &ip, "/", mode, "", AI_HTTPS_TIMEOUT_MS).await }
    });
    let replies = futures_util::future::join_all(probes).await;
    if let Some(best) = replies.iter().filter(|r| r.ok).min_by_key(|r| r.ttfb_ms) {
        return Ok(best.ttfb_ms);
    }
    let error = replies
        .iter()
        .find_map(|r| (!r.error.is_empty()).then(|| r.error.clone()))
        .unwrap_or_else(|| "HTTPS не ответил".into());
    Err(error)
}

async fn probe_pair(
    service: &AiService,
    provider: &AiProvider,
    baselines: Arc<HashMap<String, Vec<String>>>,
) -> AiProviderResult {
    let domains = probe_domains(service);
    let total = domains.len() as u32;
    if total == 0 {
        return AiProviderResult {
            provider_id: provider.id.clone(),
            error: "нет доменов для проверки".into(),
            ..Default::default()
        };
    }
    if !supports(provider, &service.id) {
        return AiProviderResult {
            provider_id: provider.id.clone(),
            total,
            error: "не подходит для приложения".into(),
            ..Default::default()
        };
    }
    let Some((ep, kind)) = endpoint(provider) else {
        return AiProviderResult {
            provider_id: provider.id.clone(),
            total,
            error: "неподдерживаемый endpoint".into(),
            ..Default::default()
        };
    };
    let futures = domains.iter().cloned().map(|domain| {
        let ep = ep.clone();
        let kind = kind.to_string();
        async move {
            let reply = if kind == "doh" {
                doh_query(&ep, &domain, AI_DOH_TIMEOUT_MS).await
            } else {
                udp_query(&ep, &domain, AI_DOH_TIMEOUT_MS).await
            };
            (domain, reply)
        }
    });
    let replies: Vec<(String, Result<DnsAnswer, String>)> =
        futures_util::future::join_all(futures).await;
    let mut covered = 0u32;
    let mut dns_ms = 0u64;
    let mut last_error = String::new();
    let mut missing: Vec<String> = Vec::new();
    let mut host_answers: Option<Vec<String>> = None;
    let mut resolved: HashMap<String, Vec<String>> = HashMap::new();
    for (domain, reply) in replies {
        match reply {
            Err(e) => {
                missing.push(domain);
                last_error = if e.contains("DoH") {
                    "DoH не ответил".into()
                } else if e.contains("UDP timeout") {
                    "UDP timeout".into()
                } else {
                    e
                };
            }
            Ok(answer) => {
                dns_ms = dns_ms.max(answer.elapsed_ms);
                if answer.rcode != 0 {
                    missing.push(domain);
                    last_error = format!("rcode {}", answer.rcode);
                    continue;
                }
                let Some(base) = baselines.get(&domain) else {
                    missing.push(domain);
                    last_error = "обычный DNS не ответил".into();
                    continue;
                };
                if is_proxy_answer(&answer.addresses, base) {
                    covered += 1;
                    resolved.insert(domain.clone(), answer.addresses.clone());
                    if domain == service.probe_host {
                        host_answers = Some(answer.addresses);
                    }
                } else if answer.addresses.is_empty() {
                    missing.push(domain);
                    last_error = "нет A-ответа".into();
                } else {
                    missing.push(domain);
                    last_error = "DNS не подменяется".into();
                }
            }
        }
    }
    if covered < total {
        return AiProviderResult {
            provider_id: provider.id.clone(),
            ok: false,
            coverage: covered,
            total,
            error: if covered == 0 {
                if last_error.is_empty() {
                    "нет покрытия".into()
                } else {
                    last_error
                }
            } else {
                format!("частично {covered}/{total}: {}", missing.join(", "))
            },
            ..Default::default()
        };
    }
    let Some(answers) = host_answers else {
        return AiProviderResult {
            provider_id: provider.id.clone(),
            ok: false,
            coverage: covered,
            total,
            error: format!("нет ответа для {}", service.probe_host),
            ..Default::default()
        };
    };
    let base: HashSet<&str> = baselines
        .get(&service.probe_host)
        .map(|v| v.iter().map(String::as_str).collect())
        .unwrap_or_default();
    let mut ips: Vec<String> = Vec::new();
    for ip in answers {
        if ip != "0.0.0.0" && ip != "::" && !base.contains(ip.as_str()) && !ips.contains(&ip) {
            ips.push(ip);
            if ips.len() == 3 {
                break;
            }
        }
    }
    if ips.is_empty() {
        return AiProviderResult {
            provider_id: provider.id.clone(),
            ok: false,
            coverage: covered,
            total,
            error: "нет подходящих IP".into(),
            ..Default::default()
        };
    }
    let probes = ips.iter().map(|ip| {
        let host = service.probe_host.clone();
        let path = service.probe_path.clone();
        let mode = service.probe_mode.clone();
        let expect = service.expect.clone();
        let ip = ip.clone();
        async move { https_probe(&host, &ip, &path, &mode, &expect, AI_HTTPS_TIMEOUT_MS).await }
    });
    // Verify API/CDN/auth aliases concurrently with the landing-page probe.
    // DNS alone is not enough: one popular provider maps every domain to the
    // same edge IP, which serves chatgpt.com but presents the wrong TLS
    // certificate for auth.openai.com/api.openai.com.
    let extra_domains: Vec<String> = domains
        .iter()
        .filter(|d| d.as_str() != service.probe_host)
        .cloned()
        .collect();
    let extra_probes = extra_domains.iter().map(|domain| {
        let base: HashSet<&str> = baselines
            .get(domain)
            .map(|v| v.iter().map(String::as_str).collect())
            .unwrap_or_default();
        let answers = resolved.get(domain).cloned().unwrap_or_default();
        let secondary_ips = proxy_ips(&answers, &base, 2);
        let domain = domain.clone();
        async move {
            let auth = is_auth_domain(&domain);
            let result = secondary_probe(&domain, &secondary_ips, auth).await;
            (domain, result)
        }
    });
    let (host_replies, extra_results) = futures_util::future::join(
        futures_util::future::join_all(probes),
        futures_util::future::join_all(extra_probes),
    )
    .await;
    let host_ok = host_replies
        .iter()
        .filter(|r| r.ok)
        .min_by_key(|r| r.ttfb_ms)
        .cloned();
    let failed_extra = extra_results
        .iter()
        .find_map(|(domain, result)| result.as_ref().err().map(|e| (domain, e)));
    if let Some((domain, error)) = failed_extra {
        return AiProviderResult {
            provider_id: provider.id.clone(),
            ok: false,
            latency_ms: 0,
            coverage: covered,
            total,
            exit_country: String::new(),
            error: format!("{domain}: {error}"),
        };
    }
    let Some(best) = host_ok else {
        let error = host_replies
            .iter()
            .find_map(|r| (!r.error.is_empty()).then(|| r.error.clone()))
            .unwrap_or_else(|| "HTTPS не ответил".into());
        return AiProviderResult {
            provider_id: provider.id.clone(),
            ok: false,
            latency_ms: dns_ms,
            coverage: covered,
            total,
            exit_country: String::new(),
            error,
        };
    };
    let extra_ms = extra_results
        .iter()
        .filter_map(|(_, result)| result.as_ref().ok().copied())
        .max()
        .unwrap_or(0);
    AiProviderResult {
        provider_id: provider.id.clone(),
        ok: true,
        latency_ms: dns_ms + best.ttfb_ms.max(extra_ms),
        coverage: covered,
        total,
        exit_country: best.exit_country.clone(),
        error: String::new(),
    }
}

async fn probe_pair_safe(
    service: &AiService,
    provider: &AiProvider,
    baselines: Arc<HashMap<String, Vec<String>>>,
) -> AiProviderResult {
    let total = probe_domains(service).len() as u32;
    let provider_id = provider.id.clone();
    match tokio::spawn({
        let service = service.clone();
        let provider = provider.clone();
        async move { probe_pair(&service, &provider, baselines).await }
    })
    .await
    {
        Ok(result) => result,
        Err(_) => AiProviderResult {
            provider_id,
            ok: false,
            total,
            error: "проба аварийно завершилась".into(),
            ..Default::default()
        },
    }
}

/// Probe every selected service against every allowed provider, select the
/// fastest fully working provider and return a report. Never touches OS DNS.
pub async fn check(
    settings: &Settings,
    catalog: &AiCatalog,
    on_progress: Option<Arc<dyn Fn(u32, u32) + Send + Sync>>,
) -> AiState {
    let providers = providers_with_custom(catalog, settings);
    let selected = selected_services(settings, catalog);
    let services: Vec<AiService> = catalog
        .services
        .iter()
        .filter(|s| selected.contains(&s.id))
        .cloned()
        .collect();
    if services.is_empty() || providers.is_empty() {
        return AiState {
            check_version: AI_CHECK_VERSION,
            checked_at: crate::util::now_ms(),
            services: Vec::new(),
        };
    }
    // Baseline is resolved once per unique domain over the ordinary system path.
    let mut unique_domains = BTreeSet::new();
    for service in &services {
        for d in probe_domains(service) {
            unique_domains.insert(d);
        }
    }
    let baseline_futs = unique_domains.into_iter().map(|domain| async move {
        let result = baseline_query(&domain, 2500).await;
        (domain, result)
    });
    let mut baselines_map: HashMap<String, Vec<String>> = HashMap::new();
    for (domain, answer) in futures_util::future::join_all(baseline_futs).await {
        if let Some(addrs) = answer {
            baselines_map.insert(domain, addrs);
        }
    }
    let baselines = Arc::new(baselines_map);
    let total_pairs = (services.len() * providers.len()) as u32;
    let done = Arc::new(std::sync::atomic::AtomicU32::new(0));
    let pairs: Vec<(AiService, AiProvider)> = services
        .iter()
        .flat_map(|service| providers.iter().map(move |p| (service.clone(), p.clone())))
        .collect();
    let results: Vec<(String, AiProviderResult)> = futures_util::stream::iter(pairs)
        .map(|(service, provider)| {
            let baselines = baselines.clone();
            let done = done.clone();
            let on_progress = on_progress.clone();
            async move {
                let result = probe_pair_safe(&service, &provider, baselines).await;
                let n = done.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
                if let Some(cb) = on_progress {
                    cb(n, total_pairs);
                }
                (service.id, result)
            }
        })
        .buffer_unordered(AI_PROBE_CONCURRENCY)
        .collect()
        .await;
    let mut by_service: HashMap<String, Vec<AiProviderResult>> = HashMap::new();
    for (sid, result) in results {
        by_service.entry(sid).or_default().push(result);
    }
    let service_results = services
        .iter()
        .map(|service| {
            let list: Vec<AiProviderResult> = providers
                .iter()
                .map(|p| {
                    by_service
                        .get(&service.id)
                        .and_then(|items| items.iter().find(|r| r.provider_id == p.id))
                        .cloned()
                        .unwrap_or_else(|| AiProviderResult {
                            provider_id: p.id.clone(),
                            ok: false,
                            total: probe_domains(service).len() as u32,
                            error: "не проверялся".into(),
                            ..Default::default()
                        })
                })
                .collect();
            let chosen = choose_provider(&list, None);
            AiServiceResult {
                service_id: service.id.clone(),
                results: list,
                chosen,
                manual: settings.ai_overrides.contains_key(&service.id),
            }
        })
        .collect();
    AiState {
        check_version: AI_CHECK_VERSION,
        checked_at: crate::util::now_ms(),
        services: service_results,
    }
}

/// Fetch both catalogs from the upstream Android repo. Only validated copies
/// are returned, and built-ins remain active whenever either fetch fails.
pub async fn refresh_catalog_remote() -> (Option<String>, Option<String>) {
    let mut services_raw = None;
    for url in [AI_SERVICES_URL, AI_SERVICES_URL_MIRROR] {
        if let Ok(text) = crate::http::get_text(url, 512 * 1024).await {
            if parse_services(&text).is_some() {
                services_raw = Some(text);
                break;
            }
        }
    }
    let mut providers_raw = None;
    for url in [AI_PROVIDERS_URL, AI_PROVIDERS_URL_MIRROR] {
        if let Ok(text) = crate::http::get_text(url, 256 * 1024).await {
            if parse_providers(&text).is_some() {
                providers_raw = Some(text);
                break;
            }
        }
    }
    (services_raw, providers_raw)
}

// ---------------------------------------------------------------------------
// Windows NRPT ownership planning (pure; actual cmdlets are called by hubd)

fn normalize_namespace(ns: &str) -> String {
    ns.trim()
        .trim_start_matches('.')
        .trim_end_matches('.')
        .to_ascii_lowercase()
}

fn namespace_overlaps(ns: &str, domain: &str) -> bool {
    let base = normalize_namespace(ns);
    let Some(domain) = clean_domain(domain) else {
        return false;
    };
    if base.is_empty() {
        return false;
    }
    domain == base || domain.ends_with(&format!(".{base}")) || base.ends_with(&format!(".{domain}"))
}

fn rule_is_owned(rule: &NrptRule) -> bool {
    rule.display_name.trim() == NRPT_DISPLAY_NAME
        || rule.comment.trim().starts_with(NRPT_COMMENT_PREFIX)
}

pub fn nrpt_desired_namespaces(domains: &[String]) -> Vec<String> {
    let mut out = BTreeSet::new();
    for domain in domains {
        if let Some(clean) = clean_domain(domain) {
            out.insert(clean.clone());
            out.insert(format!(".{clean}"));
        }
    }
    out.into_iter().collect()
}

fn rule_matches_create(rule: &NrptRule, create: &NrptCreate) -> bool {
    let ns: BTreeSet<String> = rule
        .namespaces
        .iter()
        .map(|n| n.trim().to_ascii_lowercase())
        .collect();
    let want: BTreeSet<String> = create.namespaces.iter().cloned().collect();
    let servers: BTreeSet<String> = rule
        .name_servers
        .iter()
        .map(|s| s.trim().to_string())
        .collect();
    ns == want
        && servers == create.name_servers.iter().cloned().collect::<BTreeSet<_>>()
        && rule.display_name.trim() == create.display_name
        && rule.comment.trim() == create.comment
}

/// Compute the minimal ownership-preserving NRPT transition. Foreign rules are
/// never touched; any desired domain overlapping a foreign rule is skipped and
/// reported with the owner display name (or GUID when unnamed).
pub fn plan_nrpt(
    existing: &[NrptRule],
    pinned_owned_names: &[String],
    desired_domains: &[String],
    server: &str,
) -> NrptPlan {
    let mut plan = NrptPlan::default();
    let pinned: HashSet<String> = pinned_owned_names
        .iter()
        .map(|s| s.trim().to_ascii_lowercase())
        .collect();
    let mut own = Vec::new();
    let mut foreign = Vec::new();
    for rule in existing {
        let name_key = rule.name.trim().to_ascii_lowercase();
        if pinned.contains(&name_key) || rule_is_owned(rule) {
            own.push(rule);
        } else {
            foreign.push(rule);
        }
    }
    let mut allowed_domains = Vec::new();
    for domain in desired_domains {
        let Some(clean) = clean_domain(domain) else {
            continue;
        };
        if let Some(foreign_rule) = foreign.iter().find(|rule| {
            rule.namespaces
                .iter()
                .any(|ns| namespace_overlaps(ns, &clean))
        }) {
            let owner = if foreign_rule.display_name.trim().is_empty() {
                foreign_rule.name.clone()
            } else {
                foreign_rule.display_name.trim().to_string()
            };
            plan.skipped_domains.push(clean.clone());
            plan.conflicts.push(format!("{clean}: {owner}"));
        } else {
            allowed_domains.push(clean);
        }
    }
    let namespaces = nrpt_desired_namespaces(&allowed_domains);
    let create = if namespaces.is_empty() {
        None
    } else {
        Some(NrptCreate {
            display_name: NRPT_DISPLAY_NAME.to_string(),
            comment: format!("{NRPT_COMMENT_PREFIX}; managed by Manka"),
            namespaces,
            name_servers: vec![server.to_string()],
        })
    };
    let matching_own = create
        .as_ref()
        .and_then(|wanted| own.iter().find(|rule| rule_matches_create(rule, wanted)));
    if let Some(keep) = matching_own {
        for rule in &own {
            if rule.name != keep.name {
                plan.remove_rule_names.push(rule.name.clone());
            }
        }
        // The existing rule already has the desired namespaces/servers/labels;
        // only orphaned Manka rules (if any) are removed.
        plan.create = None;
        plan.unchanged = plan.remove_rule_names.is_empty();
        return plan;
    }
    for rule in &own {
        plan.remove_rule_names.push(rule.name.clone());
    }
    plan.create = create;
    plan.unchanged = plan.remove_rule_names.is_empty() && plan.create.is_none();
    plan
}

/// Namespace conflict check used by diagnostics before starting Aidns.
pub fn existing_nrpt_conflicts(existing: &[NrptRule], domains: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for rule in existing.iter().filter(|r| !rule_is_owned(r)) {
        let owner = if rule.display_name.trim().is_empty() {
            rule.name.clone()
        } else {
            rule.display_name.trim().to_string()
        };
        for domain in domains {
            if rule
                .namespaces
                .iter()
                .any(|ns| namespace_overlaps(ns, domain))
            {
                let line = format!("{domain}: {owner}");
                if !out.contains(&line) {
                    out.push(line);
                }
            }
        }
    }
    out
}

pub fn valid_nrpt_rule_name(name: &str) -> bool {
    let n = name.trim();
    let inner = n.strip_prefix('{').unwrap_or(n);
    let inner = inner.strip_suffix('}').unwrap_or(inner);
    let parts: Vec<&str> = inner.split('-').collect();
    !(parts.len() != 5
        || [8, 4, 4, 4, 12]
            .iter()
            .zip(parts.iter())
            .any(|(len, p)| p.len() != *len || !p.chars().all(|c| c.is_ascii_hexdigit())))
}

pub fn default_service_ids() -> Vec<String> {
    default_services(&builtin_catalog())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn catalog() -> AiCatalog {
        builtin_catalog()
    }

    #[test]
    fn builtin_catalog_valid_and_complete() {
        let c = catalog();
        assert_eq!(c.services.len(), 15);
        assert_eq!(c.providers.len(), 16);
        for (id, endpoint) in [
            ("magicinfo", "https://api.magicinfo.art/dns-query"),
            ("magicinfo_8443", "https://api.magicinfo.art:8443/dns-query"),
            ("dagami_luma", "https://luma.dagami.ru/dns-query"),
            ("lunemi", "https://lunemi.ru/dns-query"),
            ("xrock_de", "https://dns2.xrock.cc/dns-query"),
            ("weave", "https://dns.weavevpn.com/dns-query"),
            ("bezmezhau_sync", "https://sync.bezmezhau.com/dns-query"),
        ] {
            let p = c
                .providers
                .iter()
                .find(|p| p.id == id)
                .unwrap_or_else(|| panic!("missing provider {id}"));
            assert_eq!(p.doh, endpoint);
        }
        let ids: Vec<&str> = c.services.iter().map(|s| s.id.as_str()).collect();
        for id in [
            "chatgpt",
            "gemini",
            "claude",
            "grok",
            "copilot",
            "perplexity",
            "openrouter",
            "qwen",
            "cursor",
            "github_copilot",
            "adobe_firefly",
            "midjourney",
            "suno",
            "elevenlabs",
            "notion",
        ] {
            assert!(ids.contains(&id), "missing {id}");
        }
        let gemini = c.services.iter().find(|s| s.id == "gemini").unwrap();
        assert_eq!(gemini.domains.len(), 63);
        for key in [
            "ai.studio",
            "alkalicore-pa.clients6.google.com",
            "notebooklm.googleapis.com",
            "notebook.google.com",
            "opal.withgoogle.com",
            "flowmusic.app",
            "signaler-pa.clients6.google.com",
            "antigravity-pa.googleapis.com",
        ] {
            assert!(
                gemini.domains.contains(&key.to_string()),
                "missing domain {key}"
            );
        }
        let chatgpt = c.services.iter().find(|s| s.id == "chatgpt").unwrap();
        assert_eq!(chatgpt.domains.len(), 30);
        for key in [
            "webrtc.chatgpt.com",
            "operator.chatgpt.com",
            "sora.chatgpt.com",
            "tcr9i.chat.openai.com",
            "sora.com",
            "videos.openai.com",
            "cdn.auth0.com",
            "android.apis.google.com",
        ] {
            assert!(
                chatgpt.domains.contains(&key.to_string()),
                "missing domain {key}"
            );
        }
        assert!(
            !probe_domains(chatgpt).contains(&"cdn.auth0.com".to_string()),
            "static auth0 CDN reachable directly must not be an auth-endpoint probe"
        );
        assert!(!is_auth_domain("cdn.auth0.com"));
        assert!(!is_auth_domain("static.login.example.com"));
        for key in [
            "gemini.google.com",
            "robinfrontend-pa.googleapis.com",
            "signaler-pa.googleapis.com",
            "proactivebackend-pa.googleapis.com",
            "geminiweb-pa.clients6.google.com",
            "appsgenaiserver-pa.clients6.google.com",
            "generativelanguage.googleapis.com",
        ] {
            assert!(
                gemini.probe_domains.contains(&key.to_string()),
                "missing probe {key}"
            );
            assert!(
                gemini.domains.contains(&key.to_string()),
                "missing domain {key}"
            );
        }
        for broad in [
            "google.com",
            "googleapis.com",
            "accounts.google.com",
            "gstatic.com",
        ] {
            assert!(!gemini.domains.contains(&broad.to_string()));
        }
        let zombiez = c.providers.iter().find(|p| p.id == "zombiez").unwrap();
        assert_eq!(zombiez.skip_services, vec!["gemini"]);
        assert_eq!(zombiez.udp, "186.243.168.31");
        let magic = c.providers.iter().find(|p| p.id == "magicdns").unwrap();
        assert_eq!(magic.doh, "https://dns.magicdns.ru/dns-query");
    }

    #[test]
    fn older_cached_catalog_does_not_hide_new_builtin_providers() {
        let mut settings = Settings {
            // v1/v3 caches from the old remote repository must not hide the
            // bundled v2/v4 catalogues.
            ai_catalog_services: r#"{"version":1,"services":[{"id":"old_only","domains":["old.example"]}]}"#.into(),
            ai_catalog_providers: r#"{"version":3,"providers":[{"id":"old_only","doh":"https://old.example/dns-query"}]}"#.into(),
            ..Default::default()
        };
        let c = catalog_from_settings(&settings);
        assert!(c.providers.iter().any(|p| p.id == "lunemi"));
        assert!(c.providers.iter().any(|p| p.id == "magicinfo"));
        assert!(!c.providers.iter().any(|p| p.id == "old_only"));
        assert!(c.services.iter().any(|s| s.id == "gemini"));
        assert!(!c.services.iter().any(|s| s.id == "old_only"));
        // A cache with an equal/newer schema version still wins so remote
        // provider updates and retirements continue to work.
        settings.ai_catalog_providers =
            r#"{"version":4,"providers":[{"id":"remote_only","doh":"https://new.example/dns-query"}]}"#
                .into();
        let c = catalog_from_settings(&settings);
        assert_eq!(c.providers.len(), 1);
        assert_eq!(c.providers[0].id, "remote_only");
    }

    #[test]
    fn catalog_sanitization_rejects_bad_values() {
        let bad_services = r#"{
          "version": 1,
          "services": [
            {"id":"Good_1","name":"","domains":["Example.COM.","bad domain","*.wild.com","1.2.3.4","-x.com","a..b.com"],"probeHost":"example.com","probeMode":"BAD","probePath":"no-slash"},
            {"id":"Good_1","domains":["dupe.example.com"]},
            {"id":"bad-id","domains":["x.example.com"]},
            {"id":"empty","domains":["bad domain"]}
          ]
        }"#;
        let parsed: AiServicesFile = serde_json::from_str(bad_services).unwrap();
        let out = sanitize_services(&parsed);
        // Upper-case id is not normalized silently; only canonical lower-case ids are accepted.
        assert!(out.is_empty());
        let good = r#"{"version":1,"services":[{"id":"good_1","domains":["Example.COM.","example.com","bad domain","1.2.3.4","*.wild.com"],"probeHost":"example.com"}]}"#;
        let parsed: AiServicesFile = serde_json::from_str(good).unwrap();
        let out = sanitize_services(&parsed);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].domains, vec!["example.com"]);
        assert_eq!(out[0].probe_mode, "status");
        assert_eq!(out[0].probe_path, "/");
        let bad_providers = r#"{"version":3,"providers":[
          {"id":"custom","doh":"https://a.example/dns-query"},
          {"id":"UPPER","doh":"https://a.example/dns-query"},
          {"id":"userinfo","doh":"https://u:p@a.example/dns-query"},
          {"id":"query","doh":"https://a.example/dns-query?x=1"},
          {"id":"http","doh":"http://a.example/dns-query"},
          {"id":"port0","doh":"https://a.example:0/dns-query"},
          {"id":"badudp","udp":"999.1.1.1"},
          {"id":"good","doh":"https://a.example:8443/dns-query","skipServices":["GEMINI","bad-id","gemini"]},
          {"id":"good","doh":"https://dupe.example/dns-query"}
        ]}"#;
        let parsed: AiProvidersFile = serde_json::from_str(bad_providers).unwrap();
        let out = sanitize_providers(&parsed);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].id, "good");
        assert_eq!(out[0].skip_services, vec!["gemini"]);
    }

    #[test]
    fn valid_endpoints_rules() {
        assert!(valid_doh_url("https://dns.magicdns.ru/dns-query"));
        assert!(valid_doh_url("https://a.example:8443/q"));
        assert!(!valid_doh_url("https://a.example/dns-query?q=1"));
        assert!(!valid_doh_url("http://a.example/dns-query"));
        assert!(!valid_doh_url("https://u:p@a.example/dns-query"));
        assert!(valid_udp_endpoint("186.243.168.31"));
        assert!(valid_udp_endpoint("186.243.168.31:5353"));
        assert!(!valid_udp_endpoint("186.243.168.31:0"));
        assert!(!valid_udp_endpoint("dns.example"));
        assert!(!valid_udp_endpoint("999.243.168.31"));
    }

    #[test]
    fn dns_wire_build_parse_and_flags() {
        let q = build_dns_query("chatgpt.com", 0x1234).unwrap();
        assert_eq!(&q[..2], &[0x12, 0x34]);
        assert_eq!(q[2], 0x01);
        // response: header + question + CNAME (skipped) + A record + AAAA (ignored)
        let mut r = vec![0x12, 0x34, 0x81, 0x80, 0, 1, 0, 3, 0, 0, 0, 0];
        r.extend_from_slice(&q[12..]);
        // CNAME answer with compressed name and rdata pointer
        r.extend_from_slice(&[0xc0, 0x0c, 0, 5, 0, 1, 0, 0, 0, 60, 0, 2, 0xc0, 0x0c]);
        // A 1.2.3.4
        r.extend_from_slice(&[0xc0, 0x0c, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4, 1, 2, 3, 4]);
        // AAAA
        r.extend_from_slice(&[
            0xc0, 0x0c, 0, 28, 0, 1, 0, 0, 0, 60, 0, 16, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            0, 1,
        ]);
        let p = parse_dns_response(&r, Some(0x1234)).unwrap();
        assert_eq!(p.rcode, 0);
        assert_eq!(p.addresses, vec!["1.2.3.4"]);
        assert!(parse_dns_response(&r, Some(0x9999))
            .unwrap_err()
            .contains("mismatch"));
        let nx = [0x12, 0x34, 0x81, 0x83, 0, 0, 0, 0, 0, 0, 0, 0];
        assert_eq!(parse_dns_response(&nx, Some(0x1234)).unwrap().rcode, 3);
        assert!(parse_dns_response(&r[..10], None).is_err());
        assert!(build_dns_query("bad domain", 1).is_err());
        let mut trunc = r.clone();
        trunc.truncate(r.len() - 2);
        assert!(parse_dns_response(&trunc, Some(0x1234)).is_err());
    }

    #[test]
    fn proxy_answer_rejects_sinkholes_and_baseline() {
        let base = vec!["1.1.1.1".to_string()];
        assert!(is_proxy_answer(&["2.2.2.2".into()], &base));
        assert!(!is_proxy_answer(&["1.1.1.1".into()], &base));
        assert!(!is_proxy_answer(&["0.0.0.0".into()], &base));
        assert!(!is_proxy_answer(&[], &base));
        assert!(!is_proxy_answer(&["2.2.2.2".into()], &[]));
        assert!(!is_proxy_answer(&["::".into()], &base));
    }

    #[test]
    fn selection_only_ok_full_coverage_min_latency_and_provider_order() {
        let r = |id: &str, ok: bool, latency: u64, cov: u32, total: u32| AiProviderResult {
            provider_id: id.into(),
            ok,
            latency_ms: latency,
            coverage: cov,
            total,
            ..Default::default()
        };
        let list = vec![
            r("slow", true, 900, 3, 3),
            r("fast_fail", false, 1, 3, 3),
            r("fast_ok", true, 200, 3, 3),
            r("tie_later", true, 200, 3, 3),
        ];
        assert_eq!(choose_provider(&list, None).as_deref(), Some("fast_ok"));
        assert_eq!(
            choose_provider(&list, Some("slow")).as_deref(),
            Some("slow")
        );
        assert_eq!(choose_provider(&list, Some("fast_fail")), None);
        assert_eq!(choose_provider(&list, Some("unknown")), None);
    }

    #[test]
    fn rules_skip_zombiez_for_gemini_and_group_domains() {
        let c = catalog();
        let mut settings = Settings {
            enabled: true,
            ai_enabled: true,
            ai_services: vec!["gemini".into(), "chatgpt".into(), "claude".into()],
            ..Default::default()
        };
        // Forge a state where Zombiez has latency 0 for everything, including Gemini.
        let mut services = Vec::new();
        for s in &c.services {
            if !settings.ai_services.contains(&s.id) {
                continue;
            }
            let mut results = Vec::new();
            for p in &c.providers {
                let ok = p.id == "magicdns" || (p.id == "zombiez" && s.id != "gemini");
                results.push(AiProviderResult {
                    provider_id: p.id.clone(),
                    ok,
                    latency_ms: if p.id == "zombiez" { 0 } else { 1000 },
                    coverage: 1,
                    total: 1,
                    ..Default::default()
                });
            }
            services.push(AiServiceResult {
                service_id: s.id.clone(),
                chosen: choose_provider(&results, None),
                results,
                manual: false,
            });
        }
        let state = AiState {
            check_version: AI_CHECK_VERSION,
            checked_at: 1,
            services,
        };
        assert_eq!(
            chosen_for(&settings, &state, &c, "gemini").as_deref(),
            Some("magicdns")
        );
        assert_eq!(
            chosen_for(&settings, &state, &c, "chatgpt").as_deref(),
            Some("zombiez")
        );
        let rules = build_rules(&settings, &state, &c);
        assert_eq!(rules.len(), 2);
        let magic = rules.iter().find(|r| r.provider_id == "magicdns").unwrap();
        assert_eq!(magic.kind, "doh");
        assert_eq!(magic.domains.len(), 63);
        assert!(magic
            .domains
            .contains(&"appsgenaiserver-pa.clients6.google.com".to_string()));
        assert!(!magic.domains.contains(&"accounts.google.com".to_string()));
        let zombie = rules.iter().find(|r| r.provider_id == "zombiez").unwrap();
        assert_eq!(zombie.kind, "udp");
        let all: Vec<&String> = rules.iter().flat_map(|r| r.domains.iter()).collect();
        let unique: HashSet<&&String> = all.iter().collect();
        assert_eq!(all.len(), unique.len(), "domains must not be duplicated");
        assert_eq!(magic.domains.len() + zombie.domains.len(), all.len());
        let args = dnsproxy_args("127.61.0.1", 53, &rules);
        assert!(args.contains(&"--listen=127.61.0.1".to_string()));
        assert!(args.contains(&"--port=53".to_string()));
        let magic_arg = args
            .iter()
            .find(|a| a.contains("https://dns.magicdns.ru/dns-query"))
            .expect("MagicDNS upstream rule");
        assert!(magic_arg.starts_with("--upstream=[/"));
        assert!(
            magic_arg.contains("/]https://dns.magicdns.ru/dns-query"),
            "dnsproxy requires trailing slash before ]: {magic_arg}"
        );
        assert!(args
            .iter()
            .any(|a| a.starts_with("--upstream=[/") && a.contains("dns.magicdns.ru")));
        assert!(args.iter().all(|a| !a.contains("accounts.google.com")));
        assert!(plain_resolver_ips(&rules) == vec!["186.243.168.31".to_string()]);
        // A dead manual pin is not silently replaced.
        settings
            .ai_overrides
            .insert("gemini".into(), "zombiez".into());
        assert_eq!(chosen_for(&settings, &state, &c, "gemini"), None);
        let rules = build_rules(&settings, &state, &c);
        assert!(rules.iter().all(|r| r.provider_id != "magicdns"));
        assert!(rules.iter().any(|r| r
            .domains
            .iter()
            .all(|d| d != "accounts.google.com" && d != "myaccount.google.com")));
        // Disabled mode produces no rules.
        settings.ai_enabled = false;
        assert!(build_rules(&settings, &state, &c).is_empty());
    }

    #[test]
    fn auth_domains_are_included_and_verified_beyond_landing_page() {
        let c = catalog();
        let chatgpt = c.services.iter().find(|s| s.id == "chatgpt").unwrap();
        let probes = probe_domains(chatgpt);
        for key in [
            "chatgpt.com",
            "api.openai.com",
            "auth.openai.com",
            "auth0.openai.com",
        ] {
            assert!(probes.contains(&key.to_string()), "missing probe {key}");
        }
        assert_eq!(probes.iter().filter(|d| *d == "chatgpt.com").count(), 1);
        let grok = c.services.iter().find(|s| s.id == "grok").unwrap();
        assert!(probe_domains(grok).contains(&"auth.grok.com".to_string()));
        let cursor = c.services.iter().find(|s| s.id == "cursor").unwrap();
        assert!(probe_domains(cursor).contains(&"prod.authentication.cursor.sh".to_string()));
        assert!(is_auth_domain("accounts.x.ai"));
        assert!(is_auth_domain("login.microsoftonline.com"));
        assert!(!is_auth_domain("files.oaiusercontent.com"));
        assert!(!is_auth_domain("cdn.oaistatic.com"));
    }

    #[test]
    fn legacy_state_without_auth_verification_is_ignored() {
        let c = catalog();
        let settings = Settings {
            enabled: true,
            ai_enabled: true,
            ai_services: vec!["chatgpt".into()],
            ..Default::default()
        };
        let mut results = Vec::new();
        for p in &c.providers {
            results.push(AiProviderResult {
                provider_id: p.id.clone(),
                ok: p.id == "zombiez",
                latency_ms: if p.id == "zombiez" { 1 } else { 0 },
                coverage: 3,
                total: 3,
                ..Default::default()
            });
        }
        // Serialised in the old shape (no checkVersion) — e.g. the state that
        // selected Zombiez before sign-in edges were verified.
        let legacy: AiState = serde_json::from_str(&format!(
            r#"{{"checkedAt":1,"services":[{{"serviceId":"chatgpt","results":{},"chosen":"zombiez","manual":false}}]}}"#,
            serde_json::to_string(&results).unwrap()
        ))
        .unwrap();
        assert_eq!(legacy.check_version, 0);
        assert!(!state_is_current(&legacy));
        assert_eq!(chosen_for(&settings, &legacy, &c, "chatgpt"), None);
        assert!(build_rules(&settings, &legacy, &c).is_empty());
        let current = AiState {
            check_version: AI_CHECK_VERSION,
            ..legacy
        };
        assert_eq!(
            chosen_for(&settings, &current, &c, "chatgpt").as_deref(),
            Some("zombiez")
        );
        assert!(!build_rules(&settings, &current, &c).is_empty());
    }

    #[test]
    fn rules_empty_when_no_working_or_selection_empty() {
        let c = catalog();
        let mut settings = Settings {
            ai_enabled: true,
            enabled: true,
            ai_services: vec!["gemini".into()],
            ..Default::default()
        };
        let state = AiState {
            check_version: AI_CHECK_VERSION,
            checked_at: 1,
            services: vec![AiServiceResult {
                service_id: "gemini".into(),
                chosen: Some("magicdns".into()),
                ..Default::default()
            }],
        };
        // chosen without a successful result is not trusted
        assert!(build_rules(&settings, &state, &c).is_empty());
        settings.ai_services.clear();
        assert!(build_rules(&settings, &state, &c).is_empty());
    }

    #[test]
    fn custom_doh_is_validated_and_removed_override_ignored() {
        let c = catalog();
        let mut settings = Settings {
            ai_enabled: true,
            enabled: true,
            ai_custom_name: " My DoH ".into(),
            ai_custom_doh: "https://dns.example/dns-query".into(),
            ..Default::default()
        };
        let p = custom_provider(&settings).unwrap();
        assert_eq!(p.id, "custom");
        assert_eq!(p.name, "My DoH");
        settings.ai_custom_doh = "http://bad/dns-query".into();
        assert!(custom_provider(&settings).is_none());
        assert_eq!(
            providers_with_custom(&c, &settings).len(),
            c.providers.len()
        );
    }

    #[test]
    fn settings_defaults_and_serde_backcompat() {
        let s = Settings::default();
        assert!(!s.ai_enabled);
        assert_eq!(s.ai_services, vec!["chatgpt", "gemini", "claude"]);
        assert!(s.ai_auto_check);
        assert!(s.ai_overrides.is_empty());
        let old = r#"{"enabled":true,"engine":"zapret2","active":{},"option_value":{},"flag_value":{},"fake_sni":"www.google.com","block_quic":true,"autostart":false,"start_minimized":true,"bypass_scope":"list","tgws_enabled":false,"tgws_port":1443,"tgws_secret":"abcd","tgws_pool_size":4,"tgws_buf_kb":256,"tgws_cloudflare":true,"tgws_dc_ips":"","tgws_extra":"","targets":[],"custom_targets":"","autoselect_full":false,"autoselect_include_store":true,"autoselect_requests":2,"autoselect_timeout":8,"autoselect_stop_after_perfect":2,"autoselect_targets":[],"last_check":0,"last_check_rate":0,"network_key":"","network_profiles":{},"watchdog_enabled":true,"watchdog_interval_min":15,"watchdog_auto_fix":true,"last_watchdog_check":0,"watchdog_fail_streak":0,"last_watchdog_fix":0,"watchdog_recheck_at":0,"watchdog_prev_strategy":"","watchdog_applied_strategy":"","last_known_good":"","lists_auto_update":false,"lists_update_interval_hours":24,"lists_sources":"","last_lists_update":0,"update_interval_hours":6,"last_update_check":0,"update_repo":"ivalushin0/Manka-UI","auto_update_check":true,"app_update_interval_hours":24,"last_app_update_check":0,"debug_logs":false,"language":"ru","theme":"dark","close_to_tray":true,"setup_completed":true}"#;
        let parsed: Settings = serde_json::from_str(old).unwrap();
        assert!(!parsed.ai_enabled);
        assert_eq!(parsed.ai_services, vec!["chatgpt", "gemini", "claude"]);
        assert!(parsed.ai_auto_check);
        assert_eq!(parsed.ai_state, AiState::default());
        assert!(parsed.ai_custom_doh.is_empty());
    }

    #[test]
    fn nrpt_plan_ownership_conflicts_idempotent_and_removal() {
        let foreign = NrptRule {
            name: "{11111111-1111-1111-1111-111111111111}".into(),
            display_name: "Corp VPN".into(),
            comment: String::new(),
            namespaces: vec![".google.com".into()],
            name_servers: vec!["10.0.0.1".into()],
        };
        let domains: Vec<String> = vec![
            "gemini.google.com".into(),
            "robinfrontend-pa.googleapis.com".into(),
        ];
        // Foreign .google.com conflicts with gemini only; sibling googleapis domain is allowed.
        let plan = plan_nrpt(std::slice::from_ref(&foreign), &[], &domains, "127.61.0.1");
        assert_eq!(plan.skipped_domains, vec!["gemini.google.com"]);
        assert!(plan.conflicts[0].contains("Corp VPN"));
        let create = plan.create.as_ref().unwrap();
        assert!(create
            .namespaces
            .contains(&"robinfrontend-pa.googleapis.com".to_string()));
        assert!(create
            .namespaces
            .contains(&".robinfrontend-pa.googleapis.com".to_string()));
        assert!(!create
            .namespaces
            .iter()
            .any(|n| n.trim_start_matches('.') == "googleapis.com"));
        assert_eq!(plan.remove_rule_names.len(), 0);
        // Apply yields own rule; repeat is idempotent and leaves foreign untouched.
        let own = NrptRule {
            name: "{22222222-2222-2222-2222-222222222222}".into(),
            display_name: create.display_name.clone(),
            comment: create.comment.clone(),
            namespaces: create.namespaces.clone(),
            name_servers: create.name_servers.clone(),
        };
        let existing = vec![foreign.clone(), own.clone()];
        let again = plan_nrpt(&existing, &[], &domains, "127.61.0.1");
        assert!(again.unchanged);
        assert!(again.remove_rule_names.is_empty());
        assert!(again.create.is_none());
        // Removal when disabled (empty domains) removes own only.
        let off = plan_nrpt(&existing, &[], &[], "127.61.0.1");
        assert_eq!(off.remove_rule_names, vec![own.name.clone()]);
        assert!(off.create.is_none());
        assert!(!off.remove_rule_names.contains(&foreign.name));
        // Orphan own rule without snapshot is cleaned; another foreign stays.
        let orphan = NrptRule {
            name: "{33333333-3333-3333-3333-333333333333}".into(),
            display_name: NRPT_DISPLAY_NAME.into(),
            comment: String::new(),
            namespaces: vec![".old.example.com".into()],
            name_servers: vec!["127.61.0.1".into()],
        };
        let cleanup = plan_nrpt(&[foreign.clone(), orphan.clone()], &[], &[], "127.65.0.1");
        assert_eq!(cleanup.remove_rule_names, vec![orphan.name]);
        assert!(!cleanup.remove_rule_names.contains(&foreign.name));
        // Pinned owned snapshot recognized even if labels were edited by the user.
        let edited = NrptRule {
            display_name: "renamed".into(),
            ..own.clone()
        };
        let pinned_plan = plan_nrpt(
            std::slice::from_ref(&edited),
            std::slice::from_ref(&edited.name),
            &domains[1..],
            "127.61.0.1",
        );
        assert_eq!(pinned_plan.remove_rule_names, vec![edited.name.clone()]);
        assert!(pinned_plan.create.is_some());
        assert!(valid_nrpt_rule_name(&edited.name));
        assert!(!valid_nrpt_rule_name("not-a-guid"));
        assert!(!valid_nrpt_rule_name(
            "{22222222-2222-2222-2222-222222222222}; calc"
        ));
    }

    #[test]
    fn bundled_dnsproxy_verifies_and_extracts() {
        let archive_hash = hex::encode(Sha256::digest(DNSPROXY_ARCHIVE));
        assert_eq!(archive_hash, DNSPROXY_ARCHIVE_SHA256);
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new(dir.path());
        std::fs::create_dir_all(paths.components()).unwrap();
        let exe = ensure_dnsproxy(&paths).unwrap();
        assert!(exe.exists());
        assert_eq!(
            hex::encode(Sha256::digest(std::fs::read(&exe).unwrap())),
            DNSPROXY_EXE_SHA256
        );
        assert!(exe.parent().unwrap().join("LICENSE").exists());
        // Second call reuses verified binary.
        assert_eq!(ensure_dnsproxy(&paths).unwrap(), exe);
    }

    #[test]
    fn title_clean_handles_ltr_and_entities() {
        let t = clean_title("<title>\u{200e}Google &amp; Gemini</title>");
        assert_eq!(t, "\u{200e}Google & Gemini");
        assert!(t.to_lowercase().contains("google & gemini"));
        assert!(contains_ascii_case_insensitive(
            b"xxxx</TITLE>",
            b"</title>"
        ));
    }

    #[test]
    fn https_probe_rejects_invalid_inputs_without_panicking() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let reply = rt.block_on(https_probe(
            "bad domain",
            "127.0.0.1",
            "/",
            "status",
            "",
            50,
        ));
        assert!(!reply.ok);
        let reply = rt.block_on(https_probe("example.com", "0.0.0.0", "/", "status", "", 50));
        assert!(!reply.ok);
        let reply = rt.block_on(https_probe(
            "example.com",
            "not-an-ip",
            "/",
            "status",
            "",
            50,
        ));
        assert!(!reply.ok);
    }

    #[test]
    fn loopback_query_reports_timeout_fast() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let res = rt.block_on(loopback_query(
            "127.0.0.1:9".parse().unwrap(),
            "example.com",
            120,
        ));
        assert!(res.is_err());
    }
}
