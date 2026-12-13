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

/// The TLS pipeline autoselection actually measured, extended to every port the
/// winning strategy used for TLS. Store kits carry a separate Discord media
/// profile on 2053/2083/2087/2096/8443 (the RTC control socket lives there), but
/// that pipeline is not the one the probes verified: Flowseal #18993 showed the
/// kit's media desync failing while the 443 method connected. Copying the
/// measured 443 pipeline onto the media ports keeps voice working whichever
/// voice server Discord assigns.
fn service_profiles(
    service: &Strategy,
    settings: &Settings,
    paths: &Paths,
    service_domains: &[String],
) -> Result<Vec<Vec<String>>, String> {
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
    let tls: Vec<&Vec<String>> = profiles.iter().filter(|p| is_tls_profile(p)).collect();
    if tls.is_empty() {
        return Err("В выбранной стратегии нет TLS-профиля".to_string());
    }
    // The generic 443 pipeline is the candidate autoselect scored. A profile
    // with its own hostlist (YouTube, media) is a special case.
    let primary = tls
        .iter()
        .find(|p| hostlist_domains(p).is_empty() && tls_ports(p).iter().any(|port| port == "443"))
        .or_else(|| tls.first())
        .copied()
        .expect("tls is not empty");
    let mut ports: Vec<String> = Vec::new();
    for profile in &tls {
        for port in tls_ports(profile) {
            if port != "80" && !ports.iter().any(|p| p == &port) {
                ports.push(port);
            }
        }
    }
    // Even a minimal 443-only strategy must cover Discord's RTC control ports:
    // Discord picks one at random, so a missing 8443 rule is a coin flip and the
    // socket that bypasses DPI gets throttled after ~2 minutes.
    if service_domains
        .iter()
        .any(|d| d == "discord.media" || d.ends_with(".discord.media"))
    {
        for port in ["2053", "2083", "2087", "2096", "8443"] {
            if !ports.iter().any(|p| p == port) {
                ports.push(port.to_string());
            }
        }
    }
    if ports.is_empty() {
        ports.push("443".into());
    }
    let mut chosen = strip_host_filters(primary);
    chosen.retain(|a| !a.starts_with("--filter-tcp="));
    chosen.insert(0, format!("--filter-tcp={}", ports.join(",")));
    if !chosen.iter().any(|a| a.starts_with("--filter-l7=")) {
        chosen.insert(1, "--filter-l7=tls".into());
    }
    if !chosen.iter().any(|a| a == "--payload=tls_client_hello") {
        chosen.insert(2, "--payload=tls_client_hello".into());
    }
    // Carry any `--blob=<name>:...` definitions from the service strategy
    // that the chosen TLS profile references (store kits declare blobs at the
    // top of the command line before `--new`).
    let joined_chosen = chosen.join(" ");
    for arg in &rendered.args {
        if let Some(rest) = arg.strip_prefix("--blob=") {
            if let Some((name, _)) = rest.split_once(':') {
                if !name.is_empty()
                    && (joined_chosen.contains(&format!("blob={name}"))
                        || joined_chosen.contains(&format!("pattern={name}")))
                    && !chosen.iter().any(|c| c == arg)
                {
                    chosen.insert(0, arg.clone());
                }
            }
        }
    }
    Ok(vec![chosen])
}

/// TCP ports of a TLS profile. `--filter-tcp` may carry ranges; those are kept
/// verbatim because WinDivert understands them.
fn tls_ports(profile: &[String]) -> Vec<String> {
    profile
        .iter()
        .find(|a| a.starts_with("--filter-tcp="))
        .map(|a| {
            a.trim_start_matches("--filter-tcp=")
                .split(',')
                .filter(|p| !p.is_empty())
                .map(ToString::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// Add the service profile ports to the WinDivert TCP filter, otherwise winws
/// never sees media ports that the base strategy did not list (a built-in
/// base carries only 80,443 while a store winner may need 8443).
fn widen_wf_tcp(template: &str, extra: &[String]) -> String {
    if extra.is_empty() {
        return template.to_string();
    }
    let mut parts = args::split(template);
    if let Some(arg) = parts
        .iter_mut()
        .find(|a| a.starts_with("--wf-tcp-out=") || a.starts_with("--wf-tcp="))
    {
        let prefix = if arg.starts_with("--wf-tcp-out=") {
            "--wf-tcp-out="
        } else {
            "--wf-tcp="
        };
        let rest = arg.strip_prefix(prefix).unwrap_or("").to_string();
        let mut ports: Vec<String> = rest
            .split(',')
            .filter(|p| !p.is_empty())
            .map(ToString::to_string)
            .collect();
        for port in extra {
            if !ports.iter().any(|p| p == port) {
                ports.push(port.clone());
            }
        }
        *arg = format!("{prefix}{}", ports.join(","));
        return args::join(&parts);
    }
    // A template without a WinDivert filter would get the render-time default
    // 80,443, silently dropping the service ports again. Build the filter from
    // every profile port plus the service ports.
    let mut ports: Vec<String> = Vec::new();
    for arg in &parts {
        if let Some(rest) = arg.strip_prefix("--filter-tcp=") {
            for port in rest.split(',').filter(|p| !p.is_empty()) {
                if !ports.iter().any(|p| p == port) {
                    ports.push(port.to_string());
                }
            }
        }
    }
    for port in extra {
        if !ports.iter().any(|p| p == port) {
            ports.push(port.clone());
        }
    }
    if ports.is_empty() {
        return template.to_string();
    }
    parts.insert(0, format!("--wf-tcp-out={}", ports.join(",")));
    args::join(&parts)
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

fn compose_base(
    base: &Strategy,
    domains: &[String],
    settings: &Settings,
) -> Result<String, String> {
    if base.engine != Engine::Zapret2 {
        return Err("Композитные профили поддерживаются для Zapret 2".into());
    }
    let domains = normalize_domains(domains)?;
    let domain_list = domains.join(",");
    // Store kits put TLS arguments inside `%VAR%` / `$LOCALCONDITION(...)`.
    // Expand those before inspecting profiles, otherwise `is_tls_profile`
    // misses the base TLS block and fails to add domain exclusions.
    let expanded = args::expand_variables(base, settings);
    let mut profiles = split_profiles(&args::split(&expanded));
    if profiles.is_empty() {
        return Err("У базовой стратегии нет профилей".into());
    }
    // If the base already has a profile for exactly these domains, the new
    // rule would be a second match. Drop the old one: the service winner is
    // the more recent, measured choice.
    profiles.retain(|profile| !covered(&hostlist_domains(profile), &domains));
    // Only TLS profiles get the exclusion. The service rule replaces exactly one
    // TLS/443 pipeline, so excluding the service domains from the HTTP/80
    // profile as well would leave plain HTTP (redirects, login helpers) with no
    // profile at all: main skips it and the service block never matches port 80.
    for profile in &mut profiles {
        if is_tls_profile(profile) && hostlist_domains(profile).is_empty() {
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
    let profiles = service_profiles(service, settings, paths, &domains)?;
    let base_template = compose_base(base, &domains, settings)?;
    append_service_profiles(base_template, &profiles, &domains)
}

/// Complete the template with the rendered service TLS pipelines. Kept separate
/// from `compose` so the profile selection can be unit-tested without paths.
pub fn append_service_profiles(
    base_template: String,
    profiles: &[Vec<String>],
    domains: &[String],
) -> Result<String, String> {
    let domains = normalize_domains(domains)?;
    if profiles.is_empty() || profiles.iter().any(Vec::is_empty) {
        return Err("Пустой сервисный профиль".into());
    }
    let mut template = base_template;
    // Ports are collected from every scope, otherwise a store winner whose media
    // pipeline sits on 8443 would pass the hostlist but never reach WinDivert.
    let mut ports: Vec<String> = Vec::new();
    for profile in profiles {
        let mut profile = profile.clone();
        // Extract `--blob=` arguments so they sit at the global top of the
        // template rather than inside the trailing `--new` block.
        let mut global_blobs: Vec<String> = Vec::new();
        profile.retain(|a| {
            if a.starts_with("--blob=") {
                global_blobs.push(a.clone());
                false
            } else {
                true
            }
        });
        for blob in global_blobs {
            if !template.contains(&blob) {
                template = format!("{} {template}", args::join(&[blob]));
            }
        }
        let position = profile
            .iter()
            .position(|a| a.starts_with("--payload=") || a.starts_with("--lua-desync="))
            .unwrap_or(profile.len());
        profile.insert(
            position,
            format!("--hostlist-domains={}", domains.join(",")),
        );
        if let Some(arg) = profile.iter().find(|a| a.starts_with("--filter-tcp=")) {
            for port in arg.trim_start_matches("--filter-tcp=").split(',') {
                if !port.is_empty() && !ports.iter().any(|p| p == port) {
                    ports.push(port.to_string());
                }
            }
        }
        template = format!("{template} --new {}", args::join(&profile));
    }
    Ok(widen_wf_tcp(&template, &ports))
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
        // Discord media (RTC control socket) is served on 2053-8443. The
        // winning 443 pipeline must be extended to those ports, otherwise
        // Discord hangs on "Connecting to RTC" (Flowseal #18993).
        assert!(template.contains("--filter-tcp=443,2053,2083,2087,2096,8443"));
        assert!(template.contains("--hostlist-domains=discord.com,discord.gg,discord.media"));
        // The kit's own media pipeline is replaced by the measured one.
        assert!(!template.contains("--hostlist-domains=discord.media"));
    }

    #[test]
    fn composite_widens_wf_for_store_media_ports() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new(dir.path());
        let settings = Settings::default();
        // A store kit whose media pipeline lives on 8443 but whose WinDivert
        // filter only captures 80/443: without widening, winws never sees the
        // RTC control socket and Discord heartbeats time out every 2 minutes.
        let strategy = crate::Strategy::new(
            "store-kit",
            Engine::Zapret2,
            "store kit",
            "--wf-tcp-out=80,443 --wf-udp-out=443 \
--filter-tcp=443 --filter-l7=tls --hostlist-exclude=$EXCLUDE --payload=tls_client_hello \
--lua-desync=multisplit:pos=1 \
--new \
--filter-tcp=2053,2083,2087,2096,8443 --hostlist-domains=discord.media --filter-l7=tls \
--payload=tls_client_hello --lua-desync=fake:blob=fake_default_tls",
        );
        let domains = vec!["discord.com".to_string(), "discord.media".to_string()];
        let template = build(&strategy, &strategy, &domains, &settings, &paths).unwrap();
        assert!(template.contains("--wf-tcp-out=80,443,2053,2083,2087,2096,8443"));
        assert!(template.contains("--filter-tcp=443,2053,2083,2087,2096,8443"));
        assert!(template.contains("--lua-desync=multisplit:pos=1"));
        // The kit's separate media pipeline must not survive as a second rule.
        assert!(!template.contains("--hostlist-domains=discord.media"));
    }

    #[test]
    fn discord_media_ports_are_added_to_a_443_only_winner() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new(dir.path());
        let settings = Settings::default();
        // A generic Zapret2 candidate has no media profile at all. Without the
        // explicit port union Discord's RTC socket on 8443 would be unmatched.
        let strategy = crate::Strategy::new(
            "z2",
            Engine::Zapret2,
            "z2",
            "--filter-tcp=443 --filter-l7=tls --payload=tls_client_hello \
--lua-desync=fake:blob=fake_default_tls",
        );
        let domains = vec!["discord.com".to_string(), "discord.media".to_string()];
        let template = build(&strategy, &strategy, &domains, &settings, &paths).unwrap();
        assert!(template.contains("--filter-tcp=443,2053,2083,2087,2096,8443"));
        // A template without --wf-tcp must still get a filter, otherwise the
        // render-time default 80,443 would drop the media ports.
        assert!(template.contains("--wf-tcp-out=443,2053,2083,2087,2096,8443"));
        // Non-Discord services stay on 443 only.
        let youtube = build(
            &strategy,
            &strategy,
            &["youtube.com".to_string()],
            &settings,
            &paths,
        )
        .unwrap();
        assert!(youtube.contains("--filter-tcp=443"));
        assert!(!youtube.contains("8443"));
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

    #[test]
    fn composite_expands_variables_and_carries_blobs() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new(dir.path());
        let settings = Settings::default();
        let mut base = crate::Strategy::new(
            "store-var",
            Engine::Zapret2,
            "store-var",
            "--wf-tcp-out=443 --filter-tcp=443 %TLS_BLOCK%",
        );
        base.variables.insert(
            "TLS_BLOCK".into(),
            "--filter-l7=tls --payload=tls_client_hello --lua-desync=fake:blob=fake_default_tls"
                .into(),
        );
        let service = crate::Strategy::new(
            "svc-blob",
            Engine::Zapret2,
            "svc-blob",
            "--blob=my_tls:0x160301 --filter-tcp=443 --filter-l7=tls --payload=tls_client_hello --lua-desync=fake:blob=my_tls",
        );
        let template = build(&base, &service, &["x.com".into()], &settings, &paths).unwrap();
        assert!(template.contains("--hostlist-exclude-domains=x.com"));
        assert!(template.contains("--blob=my_tls:0x160301"));
        assert!(template.contains("--hostlist-domains=x.com"));
    }
}
