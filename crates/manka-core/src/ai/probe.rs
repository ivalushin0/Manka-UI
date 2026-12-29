use super::*;

pub fn clean_title(raw: &str) -> String {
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

pub async fn read_stream_until<F>(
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

pub fn contains_ascii_case_insensitive(haystack: &[u8], needle: &[u8]) -> bool {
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
pub fn is_auth_domain(domain: &str) -> bool {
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

pub fn probe_domains(service: &AiService) -> Vec<String> {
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

pub fn proxy_ips(answers: &[String], base: &HashSet<&str>, limit: usize) -> Vec<String> {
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
pub async fn secondary_probe(domain: &str, ips: &[String], auth: bool) -> Result<u64, String> {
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

pub async fn probe_pair(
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

pub async fn probe_pair_safe(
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

/// Lightweight active-provider liveness report used for fast failover between
/// full 30-minute sweeps.
#[derive(Clone, Debug, Default)]
pub struct ActiveHealthReport {
    pub offline: bool,
    pub checked: usize,
    pub failed_services: Vec<String>,
}

/// Probe every selected service against every allowed provider, keeping already
/// working providers sticky to avoid jitter churn. Fails without wiping state
/// if ordinary DNS (baseline) is completely unreachable.
pub async fn check_with_previous(
    settings: &Settings,
    catalog: &AiCatalog,
    previous: Option<&AiState>,
    on_progress: Option<Arc<dyn Fn(u32, u32) + Send + Sync>>,
) -> Result<AiState, String> {
    let providers = providers_with_custom(catalog, settings);
    let selected = selected_services(settings, catalog);
    let services: Vec<AiService> = catalog
        .services
        .iter()
        .filter(|s| selected.contains(&s.id))
        .cloned()
        .collect();
    if services.is_empty() || providers.is_empty() {
        return Ok(AiState {
            check_version: AI_CHECK_VERSION,
            checked_at: crate::util::now_ms(),
            services: Vec::new(),
        });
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
    if baselines_map.is_empty() {
        return Err("обычный DNS не отвечает — текущие правила Smart DNS сохранены".into());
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
    let prev_valid = previous.filter(|s| state_is_current(s));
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
            let prev_chosen = prev_valid.and_then(|st| {
                st.services
                    .iter()
                    .find(|s| s.service_id == service.id)
                    .and_then(|s| s.chosen.as_deref())
            });
            let chosen = choose_provider_sticky(&list, None, prev_chosen);
            AiServiceResult {
                service_id: service.id.clone(),
                results: list,
                chosen,
                manual: settings.ai_overrides.contains_key(&service.id),
            }
        })
        .collect();
    Ok(AiState {
        check_version: AI_CHECK_VERSION,
        checked_at: crate::util::now_ms(),
        services: service_results,
    })
}

/// Probe every selected service against every allowed provider, select the
/// fastest fully working provider and return a report. Never touches OS DNS.
pub async fn check(
    settings: &Settings,
    catalog: &AiCatalog,
    on_progress: Option<Arc<dyn Fn(u32, u32) + Send + Sync>>,
) -> AiState {
    check_with_previous(settings, catalog, None, on_progress)
        .await
        .unwrap_or_else(|_| AiState {
            check_version: AI_CHECK_VERSION,
            checked_at: crate::util::now_ms(),
            services: Vec::new(),
        })
}

/// Probe ONLY the currently active provider for each selected AI service (1-4
/// fast checks). Used every 2 minutes and on network changes to detect a dead
/// provider quickly without spamming all 16 providers.
pub async fn probe_active_health(
    settings: &Settings,
    state: &AiState,
    catalog: &AiCatalog,
) -> ActiveHealthReport {
    if !state_is_current(state) {
        return ActiveHealthReport::default();
    }
    if baseline_query("example.com", 2500).await.is_none() {
        return ActiveHealthReport {
            offline: true,
            ..Default::default()
        };
    }
    let providers = providers_with_custom(catalog, settings);
    let selected = selected_services(settings, catalog);
    let mut active_pairs: Vec<(AiService, AiProvider)> = Vec::new();
    let mut unique_domains = BTreeSet::new();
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
        for d in probe_domains(service) {
            unique_domains.insert(d);
        }
        active_pairs.push((service.clone(), provider.clone()));
    }
    if active_pairs.is_empty() {
        return ActiveHealthReport::default();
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
    if baselines_map.is_empty() {
        return ActiveHealthReport {
            offline: true,
            ..Default::default()
        };
    }
    let baselines = Arc::new(baselines_map);
    let checked = active_pairs.len();
    let results: Vec<(String, AiProviderResult)> = futures_util::stream::iter(active_pairs)
        .map(|(service, provider)| {
            let baselines = baselines.clone();
            async move {
                let res = probe_pair_safe(&service, &provider, baselines).await;
                (service.id, res)
            }
        })
        .buffer_unordered(4)
        .collect()
        .await;
    let failed_services = results
        .into_iter()
        .filter(|(_, r)| !r.ok)
        .map(|(sid, _)| sid)
        .collect();
    ActiveHealthReport {
        offline: false,
        checked,
        failed_services,
    }
}

/// Fast failover for services whose active provider just failed: tests cached
/// previously-working backup providers in latency order and switches as soon
/// as a verified replacement passes. Returns `None` if any failed service needs
/// a full catalog re-probe.
pub async fn failover_failed_services(
    settings: &Settings,
    state: &AiState,
    catalog: &AiCatalog,
    failed_services: &[String],
) -> Option<AiState> {
    let providers = providers_with_custom(catalog, settings);
    let mut next = state.clone();
    let mut all_recovered = true;
    let mut any_changed = false;

    for sid in failed_services {
        // Respect explicit manual pins: do not silently override user choice.
        if settings.ai_overrides.contains_key(sid) {
            all_recovered = false;
            continue;
        }
        let Some(service) = catalog.services.iter().find(|s| &s.id == sid) else {
            continue;
        };
        let Some(svc_state) = next.services.iter_mut().find(|s| &s.service_id == sid) else {
            all_recovered = false;
            continue;
        };
        let dead_pid = svc_state.chosen.clone();
        if let Some(dead) = &dead_pid {
            if let Some(r) = svc_state
                .results
                .iter_mut()
                .find(|r| &r.provider_id == dead)
            {
                r.ok = false;
                r.latency_ms = 0;
                r.error = "провайдер перестал отвечать (failover)".into();
            }
        }
        let mut candidates: Vec<(String, u64)> = svc_state
            .results
            .iter()
            .filter(|r| r.ok && Some(&r.provider_id) != dead_pid.as_ref())
            .map(|r| (r.provider_id.clone(), r.latency_ms))
            .collect();
        candidates.sort_by_key(|(_, lat)| *lat);

        let domains = probe_domains(service);
        let mut baselines_map = HashMap::new();
        for d in &domains {
            if let Some(addrs) = baseline_query(d, 2500).await {
                baselines_map.insert(d.clone(), addrs);
            }
        }
        if baselines_map.is_empty() {
            return None;
        }
        let baselines = Arc::new(baselines_map);

        let mut replacement: Option<String> = None;
        for (pid, _) in candidates {
            let Some(provider) = providers.iter().find(|p| p.id == pid) else {
                continue;
            };
            if !supports(provider, sid) {
                continue;
            }
            let res = probe_pair_safe(service, provider, baselines.clone()).await;
            let ok = res.ok;
            if let Some(slot) = svc_state.results.iter_mut().find(|r| r.provider_id == pid) {
                *slot = res;
            }
            if ok {
                replacement = Some(pid);
                break;
            }
        }
        if let Some(pid) = replacement {
            svc_state.chosen = Some(pid);
            any_changed = true;
        } else {
            all_recovered = false;
        }
    }

    if all_recovered && any_changed {
        next.check_version = AI_CHECK_VERSION;
        Some(next)
    } else {
        None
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
