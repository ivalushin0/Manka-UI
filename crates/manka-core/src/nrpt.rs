//! Manka-owned Windows NRPT rules using native Win32 Registry APIs.
//!
//! Previously this module spawned hidden `powershell.exe -ExecutionPolicy Bypass`
//! from the LocalSystem service, which is one of the strongest Endpoint Security
//! behavioral triggers. Windows stores local NRPT rules directly under
//! `HKLM\SYSTEM\CurrentControlSet\Services\Dnscache\Parameters\DnsPolicyConfig\<GUID>`
//! (and GPO rules read-only under `HKLM\SOFTWARE\Policies\Microsoft\Windows NT\DNSClient\DnsPolicyConfig`).
//! Reading/writing those keys natively via `advapi32` and flushing the resolver
//! cache via `dnsapi.dll!DnsFlushResolverCache` eliminates PowerShell entirely.

use std::path::PathBuf;

use rand::Rng;

use crate::ai::{self, NrptCreate, NrptOwnedState, NrptRule, AI_DNS_BIND};
use crate::paths::Paths;
use crate::util;

const LOCAL_NRPT_KEY: &str = r"SYSTEM\CurrentControlSet\Services\Dnscache\Parameters\DnsPolicyConfig";
const POLICY_NRPT_KEY: &str = r"SOFTWARE\Policies\Microsoft\Windows NT\DNSClient\DnsPolicyConfig";
/// `DNS_POLICY_CONFIG_GENERIC_DNS_SERVER` flag in Windows NRPT `ConfigOptions`.
const CONFIG_GENERIC_DNS_SERVER: u32 = 8;
const NRPT_VERSION: u32 = 2;

#[derive(Clone, Copy)]
pub struct NrptOwner {
    pub dir: &'static str,
    pub display_name: &'static str,
    /// Semicolon on Meta's prefix keeps diagnostic lookalikes foreign.
    pub comment_prefix: &'static str,
    pub server: &'static str,
}

pub const AI_OWNER: NrptOwner = NrptOwner {
    dir: "ai",
    display_name: ai::NRPT_DISPLAY_NAME,
    comment_prefix: ai::NRPT_COMMENT_PREFIX,
    server: AI_DNS_BIND,
};

pub const META_OWNER: NrptOwner = NrptOwner {
    dir: "meta",
    display_name: "Manka Meta DNS",
    comment_prefix: "Manka Meta DNS;",
    // Both features resolve through the single shared dnsproxy; ownership is
    // still separated by display name, comment, snapshot and namespace set.
    server: AI_DNS_BIND,
};

fn owned_file(paths: &Paths, owner: NrptOwner) -> PathBuf {
    paths.user_dir().join(owner.dir).join("nrpt-owned.json")
}

fn read_owned(paths: &Paths, owner: NrptOwner) -> NrptOwnedState {
    std::fs::read_to_string(owned_file(paths, owner))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn write_owned(paths: &Paths, owner: NrptOwner, state: &NrptOwnedState) -> Result<(), String> {
    let file = owned_file(paths, owner);
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("NRPT state dir: {e}"))?;
    }
    let bytes = serde_json::to_vec_pretty(state).map_err(|e| format!("NRPT state json: {e}"))?;
    util::atomic_write(&file, &bytes).map_err(|e| format!("NRPT state: {e}"))
}

fn rule_is_owned(rule: &NrptRule, owner: NrptOwner) -> bool {
    rule.display_name.trim() == owner.display_name
        || rule.comment.trim().starts_with(owner.comment_prefix)
}

fn generate_guid() -> String {
    let mut bytes = [0u8; 16];
    rand::rng().fill_bytes(&mut bytes);
    // RFC 4122 version 4 UUID layout
    bytes[6] = (bytes[6] & 0x0f) | 0x40;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;
    format!(
        "{{{:02X}{:02X}{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}}}",
        bytes[0], bytes[1], bytes[2], bytes[3],
        bytes[4], bytes[5],
        bytes[6], bytes[7],
        bytes[8], bytes[9],
        bytes[10], bytes[11], bytes[12], bytes[13], bytes[14], bytes[15]
    )
}

fn read_rules_from_key(base_key: &str) -> Vec<NrptRule> {
    let mut out = Vec::new();
    for sub in util::reg_enum_subkeys_hklm(base_key) {
        if !ai::valid_nrpt_rule_name(&sub) {
            continue;
        }
        let full = format!("{base_key}\\{sub}");
        let namespaces = util::reg_get_multi_sz_hklm(&full, "Name").unwrap_or_default();
        let servers_raw = util::reg_get_hklm(&full, "GenericDNSServers").unwrap_or_default();
        let name_servers: Vec<String> = servers_raw
            .split([';', ',', ' '])
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .collect();
        let display_name = util::reg_get_hklm(&full, "DisplayName").unwrap_or_default();
        let comment = util::reg_get_hklm(&full, "Comment").unwrap_or_default();
        out.push(NrptRule {
            name: sub,
            display_name,
            comment,
            namespaces,
            name_servers,
        });
    }
    out
}

pub async fn list_rules() -> Result<Vec<NrptRule>, String> {
    tokio::task::spawn_blocking(|| {
        let mut rules = read_rules_from_key(LOCAL_NRPT_KEY);
        // Include GPO-managed NRPT rules (read-only) so any corporate/VPN policy
        // namespaces are recognized as foreign conflicts and never overridden.
        for gpo in read_rules_from_key(POLICY_NRPT_KEY) {
            if !rules
                .iter()
                .any(|r| r.name.eq_ignore_ascii_case(&gpo.name))
            {
                rules.push(gpo);
            }
        }
        rules
    })
    .await
    .map_err(|e| format!("NRPT list: {e}"))
}

async fn add_rule(create: &NrptCreate, owner: NrptOwner) -> Result<NrptRule, String> {
    if create.namespaces.is_empty() || !create.name_servers.iter().all(|s| s == owner.server) {
        return Err("invalid NRPT rule parameters".into());
    }
    let create = create.clone();
    tokio::task::spawn_blocking(move || {
        let guid = generate_guid();
        let full = format!("{LOCAL_NRPT_KEY}\\{guid}");
        util::reg_create_key_hklm(&full)?;
        let write_result = (|| -> Result<(), String> {
            util::reg_set_dword_hklm(&full, "Version", NRPT_VERSION)?;
            util::reg_set_dword_hklm(&full, "ConfigOptions", CONFIG_GENERIC_DNS_SERVER)?;
            util::reg_set_hklm_multi_sz(&full, "Name", &create.namespaces)?;
            util::reg_set_hklm_sz(&full, "GenericDNSServers", &create.name_servers.join(";"))?;
            util::reg_set_hklm_sz(&full, "DisplayName", &create.display_name)?;
            util::reg_set_hklm_sz(&full, "Comment", &create.comment)?;
            Ok(())
        })();
        if let Err(e) = write_result {
            let _ = util::reg_delete_tree_hklm(&full);
            return Err(e);
        }
        util::flush_dns_resolver_cache();
        Ok(NrptRule {
            name: guid,
            display_name: create.display_name,
            comment: create.comment,
            namespaces: create.namespaces,
            name_servers: create.name_servers,
        })
    })
    .await
    .map_err(|e| format!("NRPT add: {e}"))?
}

async fn remove_rule(name: &str) -> Result<(), String> {
    if !ai::valid_nrpt_rule_name(name) {
        return Err("invalid NRPT rule id".into());
    }
    let name = name.to_string();
    tokio::task::spawn_blocking(move || {
        let full = format!("{LOCAL_NRPT_KEY}\\{name}");
        util::reg_delete_tree_hklm(&full)?;
        util::flush_dns_resolver_cache();
        Ok(())
    })
    .await
    .map_err(|e| format!("NRPT remove: {e}"))?
}

fn restore_create(rule: &NrptRule) -> NrptCreate {
    NrptCreate {
        display_name: rule.display_name.clone(),
        comment: rule.comment.clone(),
        namespaces: rule.namespaces.clone(),
        name_servers: rule.name_servers.clone(),
    }
}

async fn restore_removed(
    paths: &Paths,
    owner: NrptOwner,
    old_owned: &[NrptRule],
    removed_names: &[String],
) -> Result<Vec<NrptRule>, String> {
    let mut restored = Vec::new();
    for rule in old_owned {
        if removed_names
            .iter()
            .any(|n| n.eq_ignore_ascii_case(&rule.name))
        {
            match add_rule(&restore_create(rule), owner).await {
                Ok(new_rule) => restored.push(new_rule),
                Err(e) => return Err(format!("could not restore NRPT rule: {e}")),
            }
        }
    }
    let state = NrptOwnedState {
        rules: restored.clone(),
        updated_at: util::now_ms(),
    };
    let _ = write_owned(paths, owner, &state);
    Ok(restored)
}

#[derive(Clone, Debug, Default)]
pub struct NrptOutcome {
    pub owned_rules: u32,
    pub warnings: Vec<String>,
    pub conflicts: Vec<String>,
}

/// Reconcile only `owner`'s rule. Foreign rules and the other Manka feature's
/// rule are read-only conflicts; the snapshot protects cleanup after a crash.
pub async fn sync_nrpt(
    paths: &Paths,
    owner: NrptOwner,
    domains: &[String],
) -> Result<NrptOutcome, String> {
    let existing = list_rules().await?;
    let previous = read_owned(paths, owner);
    let pinned: Vec<String> = previous.rules.iter().map(|r| r.name.clone()).collect();
    let plan = ai::plan_nrpt_for(
        &existing,
        &pinned,
        domains,
        owner.server,
        owner.display_name,
        owner.comment_prefix,
    );
    let mut outcome = NrptOutcome {
        owned_rules: previous.rules.len() as u32,
        warnings: plan
            .conflicts
            .iter()
            .map(|c| format!("NRPT conflict, skipped: {c}"))
            .collect(),
        conflicts: plan.conflicts.clone(),
    };
    if plan.unchanged {
        outcome.owned_rules = existing
            .iter()
            .filter(|r| {
                pinned.iter().any(|p| p.eq_ignore_ascii_case(&r.name)) || rule_is_owned(r, owner)
            })
            .count() as u32;
        return Ok(outcome);
    }
    let mut removed = Vec::new();
    for name in &plan.remove_rule_names {
        if let Err(e) = remove_rule(name).await {
            let _ = restore_removed(paths, owner, &previous.rules, &removed).await;
            return Err(e);
        }
        removed.push(name.clone());
    }
    if let Some(create) = &plan.create {
        match add_rule(create, owner).await {
            Ok(rule) => {
                let state = NrptOwnedState {
                    rules: vec![rule],
                    updated_at: util::now_ms(),
                };
                write_owned(paths, owner, &state)?;
                outcome.owned_rules = 1;
            }
            Err(e) => {
                let restore = restore_removed(paths, owner, &previous.rules, &removed).await;
                return Err(match restore {
                    Ok(_) => e,
                    Err(re) => format!("{e}; {re}"),
                });
            }
        }
    } else if let Some(keep) = existing.iter().find(|r| {
        ai::valid_nrpt_rule_name(&r.name)
            && !plan
                .remove_rule_names
                .iter()
                .any(|n| n.eq_ignore_ascii_case(&r.name))
            && (pinned.iter().any(|p| p.eq_ignore_ascii_case(&r.name)) || rule_is_owned(r, owner))
    }) {
        let state = NrptOwnedState {
            rules: vec![keep.clone()],
            updated_at: util::now_ms(),
        };
        write_owned(paths, owner, &state)?;
        outcome.owned_rules = 1;
    } else {
        let state = NrptOwnedState {
            rules: Vec::new(),
            updated_at: util::now_ms(),
        };
        write_owned(paths, owner, &state)?;
        outcome.owned_rules = 0;
    }
    Ok(outcome)
}

pub async fn clear_owned(paths: &Paths, owner: NrptOwner) -> Result<NrptOutcome, String> {
    sync_nrpt(paths, owner, &[]).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn foreign(name: &str, display: &str, ns: &[&str]) -> NrptRule {
        NrptRule {
            name: name.into(),
            display_name: display.into(),
            comment: String::new(),
            namespaces: ns.iter().map(|s| s.to_string()).collect(),
            name_servers: vec!["10.0.0.53".into()],
        }
    }

    #[test]
    fn generated_guid_passes_nrpt_validation() {
        let g1 = generate_guid();
        let g2 = generate_guid();
        assert!(ai::valid_nrpt_rule_name(&g1));
        assert!(ai::valid_nrpt_rule_name(&g2));
        assert_ne!(g1, g2);
    }

    #[test]
    fn meta_lookalike_remains_foreign() {
        let diag = foreign(
            "{51391B83-476D-408D-AE98-97D672CB4DA0}",
            "Manka Meta DNS diagnostic",
            &[".oculus.com", ".meta.com"],
        );
        assert!(!rule_is_owned(&diag, META_OWNER));
        let plan = ai::plan_nrpt_for(
            std::slice::from_ref(&diag),
            &[],
            &[
                "oculus.com".into(),
                "meta.com".into(),
                "facebook.com".into(),
            ],
            META_OWNER.server,
            META_OWNER.display_name,
            META_OWNER.comment_prefix,
        );
        assert!(plan.remove_rule_names.is_empty());
        assert_eq!(plan.skipped_domains, vec!["oculus.com", "meta.com"]);
        let create = plan.create.expect("facebook rule");
        assert_eq!(create.name_servers, vec![AI_DNS_BIND.to_string()]);
        assert_eq!(META_OWNER.server, AI_OWNER.server);
        assert_eq!(create.comment, "Manka Meta DNS; managed by Manka");
        assert!(create.namespaces.contains(&"facebook.com".to_string()));
        assert!(create.namespaces.contains(&".facebook.com".to_string()));
        assert_eq!(create.namespaces.len(), 2);
    }

    #[test]
    fn matching_rule_is_kept_and_other_owner_stays_untouched() {
        let mut own = foreign(
            "{00000000-0000-0000-0000-000000000001}",
            "Manka Meta DNS",
            &["oculus.com", ".oculus.com"],
        );
        own.comment = "Manka Meta DNS; managed by Manka".into();
        own.name_servers = vec![AI_DNS_BIND.into()];
        let meta = ai::plan_nrpt_for(
            std::slice::from_ref(&own),
            &[],
            &["oculus.com".into()],
            META_OWNER.server,
            META_OWNER.display_name,
            META_OWNER.comment_prefix,
        );
        assert!(meta.unchanged);
        assert!(meta.create.is_none());

        let ai_rule = foreign(
            "{00000000-0000-0000-0000-000000000002}",
            "Manka AI Smart DNS",
            &[".chatgpt.com"],
        );
        assert!(!rule_is_owned(&ai_rule, META_OWNER));
        let ai_name = ai_rule.name.clone();
        let own_name = own.name.clone();
        let rules = [own, ai_rule];
        let plan = ai::plan_nrpt_for(
            &rules,
            &[],
            &["meta.com".into()],
            META_OWNER.server,
            META_OWNER.display_name,
            META_OWNER.comment_prefix,
        );
        assert!(plan.conflicts.is_empty());
        assert_eq!(plan.remove_rule_names, vec![own_name]);
        assert!(!plan.remove_rule_names.contains(&ai_name));
        let create = plan.create.expect("new meta rule");
        assert_eq!(create.namespaces.len(), 2);
    }
}
