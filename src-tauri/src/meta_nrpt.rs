//! Ownership and reconciliation of the NRPT rule used by Meta DNS.
//!
//! All cmdlets run through one fixed PowerShell script using hidden PowerShell;
//! rule IDs and JSON travel through environment variables/files and are never
//! interpolated into command text. Only the dedicated Manka Meta DNS rule is
//! ever removed or changed. AI Smart DNS (`Manka AI Smart DNS`) and corporate
//! or user NRPT policies are foreign and are treated as read-only conflicts.

use std::collections::BTreeSet;
use std::path::PathBuf;

use manka_core::ai::{self, NrptCreate, NrptOwnedState, NrptRule};
use manka_core::paths::Paths;
use serde_json::{json, Value};

use crate::meta_dns::META_DNS_BIND;

pub const META_NRPT_DISPLAY_NAME: &str = "Manka Meta DNS";
/// Semicolon is deliberate: a diagnostic rule named "Manka Meta DNS ..."
/// without this ownership marker must remain foreign and untouched.
pub const META_NRPT_COMMENT_PREFIX: &str = "Manka Meta DNS;";

const NRPT_SCRIPT: &str = r#"
$ErrorActionPreference = 'Stop'
$ProgressPreference = 'SilentlyContinue'
[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
function Read-Rules {
  $items = @(Get-DnsClientNrptRule -ErrorAction Stop | ForEach-Object {
    [pscustomobject]@{
      name = [string]$_.Name
      displayName = [string]$_.DisplayName
      comment = [string]$_.Comment
      namespaces = @($_.Namespace | ForEach-Object { [string]$_ })
      nameServers = @($_.NameServers | ForEach-Object { [string]$_ })
    }
  })
  [pscustomobject]@{ rules = $items } | ConvertTo-Json -Depth 6 -Compress
}
switch ($env:MANKA_META_NRPT_ACTION) {
  'list' { Read-Rules }
  'add' {
    $in = Get-Content -LiteralPath $env:MANKA_META_NRPT_INPUT -Raw -Encoding UTF8 | ConvertFrom-Json
    $r = Add-DnsClientNrptRule -Namespace @($in.namespaces) -NameServers @($in.nameServers) -DisplayName ([string]$in.displayName) -Comment ([string]$in.comment) -PassThru -ErrorAction Stop
    [pscustomobject]@{
      name = [string]$r.Name
      displayName = [string]$in.displayName
      comment = [string]$in.comment
      namespaces = @($in.namespaces | ForEach-Object { [string]$_ })
      nameServers = @($in.nameServers | ForEach-Object { [string]$_ })
    } | ConvertTo-Json -Depth 6 -Compress
  }
  'remove' {
    $name = [string]$env:MANKA_META_NRPT_NAME
    if ($name -notmatch '^\{?[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}\}?$') { throw 'invalid NRPT rule id' }
    Remove-DnsClientNrptRule -Name $name -Force -ErrorAction Stop
    '{"ok":true}'
  }
  default { throw 'unknown NRPT action' }
}
"#;

fn owned_file(paths: &Paths) -> PathBuf {
    paths.user_dir().join("meta").join("nrpt-owned.json")
}

fn read_owned(paths: &Paths) -> NrptOwnedState {
    std::fs::read_to_string(owned_file(paths))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn write_owned(paths: &Paths, state: &NrptOwnedState) -> Result<(), String> {
    let file = owned_file(paths);
    if let Some(parent) = file.parent() {
        std::fs::create_dir_all(parent).map_err(|e| format!("NRPT state dir: {e}"))?;
    }
    let bytes = serde_json::to_vec_pretty(state).map_err(|e| format!("NRPT state json: {e}"))?;
    manka_core::util::atomic_write(&file, &bytes).map_err(|e| format!("NRPT state: {e}"))
}

async fn run_ps(action: &str, extra_env: &[(&str, String)]) -> Result<String, String> {
    let mut cmd = manka_core::util::hidden_tokio_command("powershell.exe");
    cmd.args([
        "-NoLogo",
        "-NoProfile",
        "-NonInteractive",
        "-ExecutionPolicy",
        "Bypass",
        "-Command",
        NRPT_SCRIPT,
    ])
    .env("MANKA_META_NRPT_ACTION", action);
    for (k, v) in extra_env {
        cmd.env(k, v);
    }
    let out = cmd
        .output()
        .await
        .map_err(|e| format!("PowerShell NRPT {action}: {e}"))?;
    if !out.status.success() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let msg = stderr
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .collect::<Vec<_>>()
            .join(" | ");
        return Err(format!(
            "NRPT {action}: {}",
            msg.chars().take(300).collect::<String>()
        ));
    }
    Ok(String::from_utf8_lossy(&out.stdout)
        .trim_start_matches('\u{feff}')
        .trim()
        .to_string())
}

fn validate_rules_for_write(rules: &[NrptRule]) -> Result<(), String> {
    for rule in rules {
        if !ai::valid_nrpt_rule_name(&rule.name) {
            return Err(format!("invalid NRPT rule id: {}", rule.name));
        }
    }
    Ok(())
}

pub async fn list_rules() -> Result<Vec<NrptRule>, String> {
    let text = run_ps("list", &[]).await?;
    let value: Value = serde_json::from_str(&text).map_err(|e| {
        format!(
            "NRPT list json: {e}; output={}",
            text.chars().take(120).collect::<String>()
        )
    })?;
    let rules: Vec<NrptRule> = serde_json::from_value(value["rules"].clone())
        .map_err(|e| format!("NRPT list shape: {e}"))?;
    validate_rules_for_write(&rules)?;
    Ok(rules)
}

async fn add_rule(create: &NrptCreate) -> Result<NrptRule, String> {
    if create.namespaces.is_empty() || !create.name_servers.iter().all(|s| s == META_DNS_BIND) {
        return Err("invalid NRPT rule parameters".into());
    }
    let file = std::env::temp_dir().join(format!(
        "manka-meta-nrpt-{}-{}.json",
        std::process::id(),
        manka_core::util::now_ms()
    ));
    let body = serde_json::to_vec(&json!({
        "displayName": create.display_name,
        "comment": create.comment,
        "namespaces": create.namespaces,
        "nameServers": create.name_servers,
    }))
    .map_err(|e| e.to_string())?;
    std::fs::write(&file, body).map_err(|e| format!("NRPT input: {e}"))?;
    let result = run_ps(
        "add",
        &[("MANKA_META_NRPT_INPUT", file.to_string_lossy().to_string())],
    )
    .await;
    let _ = std::fs::remove_file(&file);
    let rule: NrptRule =
        serde_json::from_str(&result?).map_err(|e| format!("NRPT add json: {e}"))?;
    validate_rules_for_write(std::slice::from_ref(&rule))?;
    Ok(rule)
}

async fn remove_rule(name: &str) -> Result<(), String> {
    if !ai::valid_nrpt_rule_name(name) {
        return Err("invalid NRPT rule id".into());
    }
    run_ps("remove", &[("MANKA_META_NRPT_NAME", name.to_string())]).await?;
    Ok(())
}

fn rule_is_owned(rule: &NrptRule) -> bool {
    rule.display_name.trim() == META_NRPT_DISPLAY_NAME
        || rule.comment.trim().starts_with(META_NRPT_COMMENT_PREFIX)
}

fn normalize_namespace(ns: &str) -> String {
    ns.trim()
        .trim_start_matches('.')
        .trim_end_matches('.')
        .to_ascii_lowercase()
}

fn valid_root(root: &str) -> Option<String> {
    let root = normalize_namespace(root);
    if root.is_empty()
        || root.len() > 200
        || !root
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '.')
        || root.starts_with('.')
        || root.ends_with('.')
        || root.contains("..")
    {
        None
    } else {
        Some(root)
    }
}

fn namespace_overlaps(ns: &str, root: &str) -> bool {
    let base = normalize_namespace(ns);
    !base.is_empty()
        && (root == base
            || root.ends_with(&format!(".{base}"))
            || base.ends_with(&format!(".{root}")))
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

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct MetaPlan {
    remove_rule_names: Vec<String>,
    create: Option<NrptCreate>,
    conflicts: Vec<String>,
    skipped_roots: Vec<String>,
    unchanged: bool,
}

/// Plan one Manka-owned rule for all non-conflicting roots. A foreign rule on
/// any parent or child namespace excludes only that root; other Meta namespaces
/// can still be repaired. When no root is usable the old own rule is removed.
fn plan_meta_nrpt(
    existing: &[NrptRule],
    pinned_owned_names: &[String],
    roots: &[&str],
) -> MetaPlan {
    let pinned: BTreeSet<String> = pinned_owned_names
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
    let mut plan = MetaPlan::default();
    let mut namespaces = BTreeSet::new();
    for raw_root in roots {
        let Some(root) = valid_root(raw_root) else {
            continue;
        };
        if let Some(bad) = foreign.iter().find(|rule| {
            rule.namespaces
                .iter()
                .any(|ns| namespace_overlaps(ns, &root))
        }) {
            let owner = if bad.display_name.trim().is_empty() {
                bad.name.clone()
            } else {
                bad.display_name.trim().to_string()
            };
            plan.skipped_roots.push(root.clone());
            plan.conflicts.push(format!("{root}: {owner}"));
            continue;
        }
        namespaces.insert(root.clone());
        namespaces.insert(format!(".{root}"));
    }
    let create = if namespaces.is_empty() {
        None
    } else {
        Some(NrptCreate {
            display_name: META_NRPT_DISPLAY_NAME.to_string(),
            comment: format!("{META_NRPT_COMMENT_PREFIX} managed by Manka"),
            namespaces: namespaces.into_iter().collect(),
            name_servers: vec![META_DNS_BIND.to_string()],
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
    old_owned: &[NrptRule],
    removed_names: &[String],
) -> Result<Vec<NrptRule>, String> {
    let mut restored = Vec::new();
    for rule in old_owned {
        if removed_names
            .iter()
            .any(|n| n.eq_ignore_ascii_case(&rule.name))
        {
            match add_rule(&restore_create(rule)).await {
                Ok(new_rule) => restored.push(new_rule),
                Err(e) => return Err(format!("could not restore NRPT rule: {e}")),
            }
        }
    }
    let state = NrptOwnedState {
        rules: restored.clone(),
        updated_at: manka_core::util::now_ms(),
    };
    let _ = write_owned(paths, &state);
    Ok(restored)
}

#[derive(Clone, Debug, Default)]
pub struct NrptOutcome {
    pub owned_rules: u32,
    pub warnings: Vec<String>,
    pub conflicts: Vec<String>,
}

/// Reconcile only the Manka Meta DNS rule. The roots are fixed constants; a
/// snapshot of the owned GUID protects cleanup even if labels or namespaces
/// were partially written before a crash.
pub async fn sync_nrpt(paths: &Paths, roots: &[String]) -> Result<NrptOutcome, String> {
    let existing = list_rules().await?;
    let previous = read_owned(paths);
    let pinned: Vec<String> = previous.rules.iter().map(|r| r.name.clone()).collect();
    let root_refs: Vec<&str> = roots.iter().map(String::as_str).collect();
    let plan = plan_meta_nrpt(&existing, &pinned, &root_refs);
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
            .filter(|r| pinned.iter().any(|p| p.eq_ignore_ascii_case(&r.name)) || rule_is_owned(r))
            .count() as u32;
        return Ok(outcome);
    }
    let mut removed = Vec::new();
    for name in &plan.remove_rule_names {
        if let Err(e) = remove_rule(name).await {
            let _ = restore_removed(paths, &previous.rules, &removed).await;
            return Err(e);
        }
        removed.push(name.clone());
    }
    if let Some(create) = &plan.create {
        match add_rule(create).await {
            Ok(rule) => {
                let state = NrptOwnedState {
                    rules: vec![rule],
                    updated_at: manka_core::util::now_ms(),
                };
                write_owned(paths, &state)?;
                outcome.owned_rules = 1;
            }
            Err(e) => {
                let restore = restore_removed(paths, &previous.rules, &removed).await;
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
            && (pinned.iter().any(|p| p.eq_ignore_ascii_case(&r.name)) || rule_is_owned(r))
    }) {
        let state = NrptOwnedState {
            rules: vec![keep.clone()],
            updated_at: manka_core::util::now_ms(),
        };
        write_owned(paths, &state)?;
        outcome.owned_rules = 1;
    } else {
        let state = NrptOwnedState {
            rules: Vec::new(),
            updated_at: manka_core::util::now_ms(),
        };
        write_owned(paths, &state)?;
        outcome.owned_rules = 0;
    }
    Ok(outcome)
}

pub async fn clear_owned(paths: &Paths) -> Result<NrptOutcome, String> {
    sync_nrpt(paths, &[]).await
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
    fn script_is_fixed_and_never_contains_a_server_or_user_text() {
        assert!(NRPT_SCRIPT.contains("MANKA_META_NRPT_ACTION"));
        assert!(!NRPT_SCRIPT.contains("127.61"));
        assert!(!NRPT_SCRIPT.contains("Manka Meta DNS"));
    }

    #[test]
    fn diagnostic_lookalike_is_foreign_not_owned() {
        let diag = foreign(
            "{51391B83-476D-408D-AE98-97D672CB4DA0}",
            "Manka Meta DNS diagnostic",
            &[".oculus.com", ".meta.com"],
        );
        assert!(!rule_is_owned(&diag));
        let plan = plan_meta_nrpt(&[diag], &[], &["oculus.com", "meta.com", "facebook.com"]);
        // Only the unaffected root is redirected; the foreign rule is reported
        // and never included in remove_rule_names.
        assert!(plan.remove_rule_names.is_empty());
        assert_eq!(plan.skipped_roots, vec!["oculus.com", "meta.com"]);
        assert_eq!(plan.conflicts.len(), 2);
        let create = plan.create.expect("facebook rule");
        assert_eq!(create.name_servers, vec![META_DNS_BIND.to_string()]);
        assert!(create.namespaces.contains(&"facebook.com".to_string()));
        assert!(create.namespaces.contains(&".facebook.com".to_string()));
        assert_eq!(create.namespaces.len(), 2);
    }

    #[test]
    fn own_rule_is_kept_when_namespaces_match() {
        let mut own = foreign(
            "{00000000-0000-0000-0000-000000000001}",
            META_NRPT_DISPLAY_NAME,
            &["oculus.com", ".oculus.com"],
        );
        own.comment = format!("{META_NRPT_COMMENT_PREFIX} managed by Manka");
        own.name_servers = vec![META_DNS_BIND.into()];
        let plan = plan_meta_nrpt(std::slice::from_ref(&own), &[], &["oculus.com"]);
        assert!(plan.unchanged);
        assert!(plan.create.is_none());
        assert!(plan.remove_rule_names.is_empty());
    }

    #[test]
    fn unrelated_foreign_and_ai_rules_are_not_modified() {
        let ai_rule = foreign(
            "{00000000-0000-0000-0000-000000000002}",
            "Manka AI Smart DNS",
            &[".chatgpt.com"],
        );
        let plan = plan_meta_nrpt(
            std::slice::from_ref(&ai_rule),
            &[],
            &["oculus.com", "meta.com"],
        );
        assert!(plan.remove_rule_names.is_empty());
        assert!(plan.conflicts.is_empty());
        let create = plan.create.expect("meta rule");
        assert_eq!(create.namespaces.len(), 4);
        assert!(!rule_is_owned(&ai_rule));
    }
}
