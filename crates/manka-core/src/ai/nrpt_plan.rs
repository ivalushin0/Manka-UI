use super::*;

// ---------------------------------------------------------------------------
// Windows NRPT ownership planning (pure; actual cmdlets are called by hubd)

pub fn normalize_namespace(ns: &str) -> String {
    ns.trim()
        .trim_start_matches('.')
        .trim_end_matches('.')
        .to_ascii_lowercase()
}

pub fn namespace_overlaps(ns: &str, domain: &str) -> bool {
    let base = normalize_namespace(ns);
    let Some(domain) = clean_domain(domain) else {
        return false;
    };
    if base.is_empty() {
        return false;
    }
    domain == base || domain.ends_with(&format!(".{base}")) || base.ends_with(&format!(".{domain}"))
}

pub fn rule_is_owned_by(rule: &NrptRule, display_name: &str, comment_prefix: &str) -> bool {
    rule.display_name.trim() == display_name || rule.comment.trim().starts_with(comment_prefix)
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

pub fn rule_matches_create(rule: &NrptRule, create: &NrptCreate) -> bool {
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
    plan_nrpt_for(
        existing,
        pinned_owned_names,
        desired_domains,
        server,
        NRPT_DISPLAY_NAME,
        NRPT_COMMENT_PREFIX,
    )
}

/// Ownership-aware planner shared by AI Smart DNS and Meta Horizon DNS.
/// `display_name` and `comment_prefix` isolate each feature's rules: only its
/// own rule is removed or changed, everything else is a read-only conflict.
pub fn plan_nrpt_for(
    existing: &[NrptRule],
    pinned_owned_names: &[String],
    desired_domains: &[String],
    server: &str,
    display_name: &str,
    comment_prefix: &str,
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
        if pinned.contains(&name_key) || rule_is_owned_by(rule, display_name, comment_prefix) {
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
        let comment = if comment_prefix.ends_with(';') {
            format!("{comment_prefix} managed by Manka")
        } else {
            format!("{comment_prefix}; managed by Manka")
        };
        Some(NrptCreate {
            display_name: display_name.to_string(),
            comment,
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
    for rule in existing
        .iter()
        .filter(|r| !rule_is_owned_by(r, NRPT_DISPLAY_NAME, NRPT_COMMENT_PREFIX))
    {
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
