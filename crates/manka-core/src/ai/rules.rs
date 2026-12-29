use super::*;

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
        "--hosts-file-enabled=false".to_string(),
        "--cache".to_string(),
        "--cache-optimistic".to_string(),
        "--timeout=4s".to_string(),
        "--upstream-mode=parallel".to_string(),
        "--bootstrap=https://8.8.8.8/dns-query".to_string(),
        "--bootstrap=https://1.1.1.1/dns-query".to_string(),
        "--fallback=https://8.8.8.8/dns-query".to_string(),
        "--fallback=https://1.1.1.1/dns-query".to_string(),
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

fn local_dnsproxy_archive(paths: &Paths) -> Option<std::path::PathBuf> {
    let mut candidates = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(
                dir.join("resources")
                    .join("aidns")
                    .join(DNSPROXY_ARCHIVE_NAME),
            );
            candidates.push(dir.join("aidns").join(DNSPROXY_ARCHIVE_NAME));
        }
    }
    candidates.push(
        paths
            .root()
            .join("resources")
            .join("aidns")
            .join(DNSPROXY_ARCHIVE_NAME),
    );
    candidates.push(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("assets")
            .join("aidns")
            .join(DNSPROXY_ARCHIVE_NAME),
    );
    candidates.into_iter().find(|p| p.is_file())
}

fn extract_dnsproxy_archive(
    paths: &Paths,
    archive_bytes: &[u8],
) -> Result<std::path::PathBuf, String> {
    use sha2::Digest as _;
    let archive_hash = hex::encode(Sha256::digest(archive_bytes));
    if archive_hash != DNSPROXY_ARCHIVE_SHA256 {
        return Err("архив aidns не прошёл проверку SHA256".into());
    }
    let dir = paths
        .component("aidns")
        .join(format!("v{DNSPROXY_VERSION}"));
    let exe = dir.join("dnsproxy.exe");
    std::fs::create_dir_all(&dir).map_err(|e| format!("aidns dir: {e}"))?;
    let mut zip = zip::ZipArchive::new(Cursor::new(archive_bytes))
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

/// Extract and verify the official AdGuard dnsproxy binary from the external
/// resource archive (never embedded into the main executable).
pub fn ensure_dnsproxy(paths: &Paths) -> Result<std::path::PathBuf, String> {
    use sha2::Digest as _;
    let dir = paths
        .component("aidns")
        .join(format!("v{DNSPROXY_VERSION}"));
    let exe = dir.join("dnsproxy.exe");
    if let Ok(bytes) = std::fs::read(&exe) {
        if hex::encode(Sha256::digest(&bytes)) == DNSPROXY_EXE_SHA256 {
            return Ok(exe);
        }
    }
    let archive_path = local_dnsproxy_archive(paths).ok_or_else(|| {
        format!(
            "архив {DNSPROXY_ARCHIVE_NAME} не найден рядом с программой; требуется загрузка компонента"
        )
    })?;
    let archive_bytes =
        std::fs::read(&archive_path).map_err(|e| format!("aidns archive read: {e}"))?;
    extract_dnsproxy_archive(paths, &archive_bytes)
}

/// Async version of [`ensure_dnsproxy`]: uses the already installed binary or
/// bundled external archive first, and falls back to downloading the official
/// GitHub release verified against the pinned SHA256 digests.
pub async fn ensure_dnsproxy_async(paths: &Paths) -> Result<std::path::PathBuf, String> {
    if let Ok(exe) = ensure_dnsproxy(paths) {
        return Ok(exe);
    }
    let temp_dir = paths.temp();
    let _ = std::fs::create_dir_all(&temp_dir);
    let dest = temp_dir.join(DNSPROXY_ARCHIVE_NAME);
    let noop = |_p: crate::http::Progress| {};
    crate::http::download(DNSPROXY_DOWNLOAD_URL, &dest, &noop, "aidns", "download").await?;
    let bytes = std::fs::read(&dest).map_err(|e| format!("aidns downloaded archive: {e}"))?;
    let _ = std::fs::remove_file(&dest);
    extract_dnsproxy_archive(paths, &bytes)
}
