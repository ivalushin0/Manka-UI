//! Manka-owned Windows NRPT rules for both loopback DNS resolvers.
//!
//! AI Smart DNS and Meta Horizon DNS have separate labels, snapshots and
//! loopback servers, but identical ownership/reconciliation mechanics. One
//! implementation keeps validation and rollback identical for both.
//! All cmdlets run through one fixed hidden PowerShell script; rule ids and
//! JSON travel through environment variables/files, never command text.

use std::path::PathBuf;

use manka_core::ai::{self, NrptCreate, NrptOwnedState, NrptRule, AI_DNS_BIND};
use manka_core::paths::Paths;
use serde_json::{json, Value};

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
switch ($env:MANKA_NRPT_ACTION) {
  'list' { Read-Rules }
  'add' {
    $in = Get-Content -LiteralPath $env:MANKA_NRPT_INPUT -Raw -Encoding UTF8 | ConvertFrom-Json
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
    $name = [string]$env:MANKA_NRPT_NAME
    if ($name -notmatch '^\{?[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}\}?$') { throw 'invalid NRPT rule id' }
    Remove-DnsClientNrptRule -Name $name -Force -ErrorAction Stop
    '{"ok":true}'
  }
  default { throw 'unknown NRPT action' }
}
"#;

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
    manka_core::util::atomic_write(&file, &bytes).map_err(|e| format!("NRPT state: {e}"))
}

fn rule_is_owned(rule: &NrptRule, owner: NrptOwner) -> bool {
    rule.display_name.trim() == owner.display_name
        || rule.comment.trim().starts_with(owner.comment_prefix)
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
    .env("MANKA_NRPT_ACTION", action);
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

async fn add_rule(create: &NrptCreate, owner: NrptOwner) -> Result<NrptRule, String> {
    if create.namespaces.is_empty() || !create.name_servers.iter().all(|s| s == owner.server) {
        return Err("invalid NRPT rule parameters".into());
    }
    let file = std::env::temp_dir().join(format!(
        "manka-nrpt-{}-{}.json",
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
        &[("MANKA_NRPT_INPUT", file.to_string_lossy().to_string())],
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
    run_ps("remove", &[("MANKA_NRPT_NAME", name.to_string())]).await?;
    Ok(())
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
        updated_at: manka_core::util::now_ms(),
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
                    updated_at: manka_core::util::now_ms(),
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
            updated_at: manka_core::util::now_ms(),
        };
        write_owned(paths, owner, &state)?;
        outcome.owned_rules = 1;
    } else {
        let state = NrptOwnedState {
            rules: Vec::new(),
            updated_at: manka_core::util::now_ms(),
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
    fn script_is_fixed_and_has_no_user_interpolation() {
        assert!(NRPT_SCRIPT.contains("MANKA_NRPT_ACTION"));
        assert!(!NRPT_SCRIPT.contains("127.61"));
        assert!(!NRPT_SCRIPT.contains("Manka "));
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
        // The Meta owner replaces only its own stale rule; the AI owner's
        // rule is foreign to this reconciliation and must never be removed.
        assert_eq!(plan.remove_rule_names, vec![own_name]);
        assert!(!plan.remove_rule_names.contains(&ai_name));
        let create = plan.create.expect("new meta rule");
        assert_eq!(create.namespaces.len(), 2);
    }
}
