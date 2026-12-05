//! Build a per-service composite strategy.
//!
//! Autoselection can find different winners for different services: the
//! strategy that opens YouTube video may break Discord, and vice versa. Zapret
//! supports several profiles in one `winws2` command, so the composite keeps
//! the current global strategy and appends a service-specific TLS profile.
//!
//! The builder is intentionally profile-aware. Blind string concatenation
//! would leave two generic TLS rules matching the same traffic, and WinDivert
//! would apply whichever comes first.

use crate::args;
use crate::model::Engine;
use crate::paths::Paths;
use crate::settings::Settings;
use crate::Strategy;

fn split_profiles(args: &[String]) -> Vec<Vec<String>> {
    let mut out: Vec<Vec<String>> = Vec::new();
    let mut current: Vec<String> = Vec::new();
    for arg in args {
        if arg == "--new" {
            if !current.is_empty() {
                out.push(std::mem::take(&mut current));
            }
        } else {
            current.push(arg.clone());
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

fn is_tls_profile(profile: &[String]) -> bool {
    profile
        .iter()
        .any(|a| a.starts_with("--filter-l7=tls") || a == "--payload=tls_client_hello")
        && !profile.iter().any(|a| a.starts_with("--filter-udp="))
}

fn is_tcp_web_profile(profile: &[String]) -> bool {
    let tcp = profile.iter().any(|a| a.starts_with("--filter-tcp="));
    let web = profile.iter().any(|a| {
        a.starts_with("--filter-l7=tls")
            || a.starts_with("--filter-l7=http")
            || a == "--payload=tls_client_hello"
            || a == "--payload=http_req"
    });
    tcp && web && !profile.iter().any(|a| a.starts_with("--filter-udp="))
}

fn hostlist_domains(profile: &[String]) -> Vec<String> {
    for arg in profile {
        if let Some(rest) = arg.strip_prefix("--hostlist-domains=") {
            return rest
                .split(',')
                .map(|s| s.trim().to_ascii_lowercase())
                .filter(|s| !s.is_empty())
                .collect();
        }
    }
    Vec::new()
}

fn covered(profile_domains: &[String], service_domains: &[String]) -> bool {
    !profile_domains.is_empty()
        && profile_domains.iter().all(|d| {
            service_domains
                .iter()
                .any(|s| d == s || d.ends_with(&format!(".{s}")))
        })
}

fn strip_host_filters(profile: &[String]) -> Vec<String> {
    profile
        .iter()
        .filter(|a| {
            !a.starts_with("--hostlist=")
                && !a.starts_with("--hostlist-domains=")
                && !a.starts_with("--hostlist-exclude=")
                && !a.starts_with("--hostlist-exclude-domains=")
                && !a.starts_with("--wf-")
                && !a.starts_with("--lua-init=")
        })
        .cloned()
        .collect()
}

/// The service rule works on TCP/443 TLS only. The winning strategy can carry
/// HTTP, QUIC, voice and game profiles; those belong to the global strategy
/// and must not be duplicated for one service.
fn service_profile(
    service: &Strategy,
    settings: &Settings,
    paths: &Paths,
) -> Result<Vec<String>, String> {
    let kit = service.kit_id.as_ref().map(|id| paths.kit(id));
    let engine_dir = paths.engine_dir();
    // Render with overlays disabled: Discord voice/game/ipset profiles are
    // global settings, not part of the winning TLS pipeline.
    let mut clean = settings.clone();
    clean.bypass_scope = "all".into();
    clean.discord_voice = false;
    clean.game_filter_mode = "off".into();
    clean.ipset_enabled = false;
    clean.block_quic = false;
    let rendered = args::render(
        service,
        &clean,
        paths,
        engine_dir.as_deref(),
        kit.as_deref(),
    )?;
    let profiles = split_profiles(&rendered.args);
    let mut chosen = profiles
        .iter()
        .find(|p| is_tls_profile(p))
        .cloned()
        .ok_or_else(|| "В выбранной стратегии нет TLS-профиля".to_string())?;
    chosen = strip_host_filters(&chosen);
    chosen.retain(|a| !a.starts_with("--filter-tcp="));
    chosen.insert(0, "--filter-tcp=443".into());
    if !chosen.iter().any(|a| a.starts_with("--filter-l7=")) {
        chosen.insert(1, "--filter-l7=tls".into());
    }
    if !chosen.iter().any(|a| a == "--payload=tls_client_hello") {
        chosen.insert(2, "--payload=tls_client_hello".into());
    }
    Ok(chosen)
}

fn insert_exclusion(profile: &mut Vec<String>, domains: &str) {
    if let Some(arg) = profile
        .iter_mut()
        .find(|a| a.starts_with("--hostlist-exclude-domains="))
    {
        let rest = arg
            .strip_prefix("--hostlist-exclude-domains=")
            .unwrap_or_default();
        let mut all: Vec<&str> = rest.split(',').filter(|s| !s.is_empty()).collect();
        for d in domains.split(',') {
            if !d.is_empty() && !all.contains(&d) {
                all.push(d);
            }
        }
        *arg = format!("--hostlist-exclude-domains={}", all.join(","));
        return;
    }
    let position = profile
        .iter()
        .position(|a| a.starts_with("--payload=") || a.starts_with("--lua-desync="))
        .unwrap_or(profile.len());
    profile.insert(position, format!("--hostlist-exclude-domains={domains}"));
}

/// Validate user-provided domains before they become a comma-separated
/// WinDivert argument. Anything that is not a host is rejected instead of
/// being silently dropped, so the profile cannot end up matching nothing.
pub fn normalize_domains(input: &[String]) -> Result<Vec<String>, String> {
    let mut out: Vec<String> = Vec::new();
    for raw in input {
        let host =
            crate::host_of(raw.trim()).ok_or_else(|| format!("Некорректный домен: {raw}"))?;
        if !out.iter().any(|d| d == &host) {
            out.push(host);
        }
        if out.len() >= 100 {
            break;
        }
    }
    if out.is_empty() {
        return Err("Список доменов для сервиса пуст".into());
    }
    Ok(out)
}

fn compose_base(base: &Strategy, domains: &[String]) -> Result<String, String> {
    if base.engine != Engine::Zapret2 {
        return Err("Композитные профили поддерживаются для Zapret 2".into());
    }
    let domains = normalize_domains(domains)?;
    let domain_list = domains.join(",");
    let mut profiles = split_profiles(&args::split(&base.template));
    if profiles.is_empty() {
        return Err("У базовой стратегии нет профилей".into());
    }
    // If the base already has a profile for exactly these domains, the new
    // rule would be a second match. Drop the old one: the service winner is
    // the more recent, measured choice.
    profiles.retain(|profile| !covered(&hostlist_domains(profile), &domains));
    for profile in &mut profiles {
        if is_tcp_web_profile(profile) && hostlist_domains(profile).is_empty() {
            insert_exclusion(profile, &domain_list);
        }
    }
    let mut composed = String::new();
    for profile in &profiles {
        if !composed.is_empty() {
            composed.push_str(" --new ");
        }
        composed.push_str(&args::join(profile));
    }
    Ok(composed)
}

/// Full pipeline: base profiles, exclusions for the service domains, and the
/// winning strategy's TLS profile narrowed to those domains.
pub fn build(
    base: &Strategy,
    service: &Strategy,
    domains: &[String],
    settings: &Settings,
    paths: &Paths,
) -> Result<String, String> {
    if service.engine != Engine::Zapret2 {
        return Err("Композитные профили поддерживаются для Zapret 2".into());
    }
    let domains = normalize_domains(domains)?;
    let profile = service_profile(service, settings, paths)?;
    let base_template = compose_base(base, &domains)?;
    append_service_profile(base_template, &profile, &domains)
}

/// Complete the template with the rendered service TLS pipeline. Kept separate
/// from `compose` so the profile selection can be unit-tested without paths.
pub fn append_service_profile(
    base_template: String,
    profile: &[String],
    domains: &[String],
) -> Result<String, String> {
    let domains = normalize_domains(domains)?;
    if profile.is_empty() {
        return Err("Пустой сервисный профиль".into());
    }
    let mut profile = profile.to_vec();
    let position = profile
        .iter()
        .position(|a| a.starts_with("--payload=") || a.starts_with("--lua-desync="))
        .unwrap_or(profile.len());
    profile.insert(
        position,
        format!("--hostlist-domains={}", domains.join(",")),
    );
    Ok(format!("{base_template} --new {}", args::join(&profile)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn profile_split_and_detect() {
        let args: Vec<String> = [
            "--filter-tcp=80",
            "--filter-l7=http",
            "--payload=http_req",
            "--lua-desync=fake",
            "--new",
            "--filter-tcp=443",
            "--filter-l7=tls",
            "--payload=tls_client_hello",
            "--lua-desync=fake",
            "--new",
            "--filter-udp=443",
            "--filter-l7=quic",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let profiles = split_profiles(&args);
        assert_eq!(profiles.len(), 3);
        assert!(is_tls_profile(&profiles[1]));
        assert!(!is_tls_profile(&profiles[2]));
    }

    #[test]
    fn domains_are_validated_and_deduped() {
        let list = normalize_domains(&[
            "https://Discord.com/app".into(),
            "discord.com".into(),
            "gateway.discord.gg".into(),
        ])
        .unwrap();
        assert_eq!(list, vec!["discord.com", "gateway.discord.gg"]);
        assert!(normalize_domains(&["not a domain".into()]).is_err());
    }

    #[test]
    fn composite_keeps_youtube_and_scopes_discord() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new(dir.path());
        let settings = Settings::default();
        let base = crate::builtin::builtin()
            .into_iter()
            .find(|s| s.id == "flowseal-alt12")
            .unwrap();
        let service = base.clone();
        let domains = vec![
            "discord.com".to_string(),
            "discord.gg".to_string(),
            "discord.media".to_string(),
        ];
        let template = build(&base, &service, &domains, &settings, &paths).unwrap();
        assert!(
            template.contains("--hostlist-exclude-domains=discord.com,discord.gg,discord.media")
        );
        assert!(template.contains("--hostlist-domains=discord.com,discord.gg,discord.media"));
        // The base's own YouTube profile must survive and stay scoped.
        assert!(template
            .contains("--hostlist-domains=youtube.com,googlevideo.com,youtubei.googleapis.com"));
        // The Discord media profile is replaced by the new Discord rule.
        assert!(!template.contains("--hostlist-domains=discord.media"));
    }

    #[test]
    fn service_profile_replaces_host_filters() {
        let profile: Vec<String> = [
            "--filter-tcp=443",
            "--filter-l7=tls",
            "--hostlist-exclude=$EXCLUDE",
            "--payload=tls_client_hello",
            "--lua-desync=fake",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect();
        let cleaned = strip_host_filters(&profile);
        assert!(!cleaned.iter().any(|a| a.starts_with("--hostlist")));
    }
}
