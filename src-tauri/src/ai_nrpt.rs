//! NRPT ownership for AI Smart DNS. All cmdlets are invoked through a fixed
//! PowerShell script with arguments passed via environment variables/files,
//! never interpolated into shell text. The global adapter DNS is not touched.

use std::path::PathBuf;

use manka_core::ai::{self, NrptCreate, NrptOwnedState, NrptRule, AI_DNS_BIND, NRPT_DISPLAY_NAME};
use manka_core::paths::Paths;
use serde_json::{json, Value};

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
switch ($env:MANKA_AI_NRPT_ACTION) {
  'list' { Read-Rules }
  'add' {
    $in = Get-Content -LiteralPath $env:MANKA_AI_NRPT_INPUT -Raw -Encoding UTF8 | ConvertFrom-Json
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
    $name = [string]$env:MANKA_AI_NRPT_NAME
    if ($name -notmatch '^\{?[0-9a-fA-F]{8}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{4}-[0-9a-fA-F]{12}\}?$') { throw 'invalid NRPT rule id' }
    Remove-DnsClientNrptRule -Name $name -Force -ErrorAction Stop
    '{"ok":true}'
  }
  default { throw 'unknown NRPT action' }
}
"#;

fn owned_file(paths: &Paths) -> PathBuf {
    paths.user_dir().join("ai").join("nrpt-owned.json")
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
    .env("MANKA_AI_NRPT_ACTION", action);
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
            return Err(format!(
                "некорректный идентификатор NRPT-правила: {}",
                rule.name
            ));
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
    if create.namespaces.is_empty() || !create.name_servers.iter().all(|s| s == AI_DNS_BIND) {
        return Err("некорректные параметры NRPT-правила".into());
    }
    let dir = std::env::temp_dir();
    let file = dir.join(format!(
        "manka-ai-nrpt-{}-{}.json",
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
        &[("MANKA_AI_NRPT_INPUT", file.to_string_lossy().to_string())],
    )
    .await;
    let _ = std::fs::remove_file(&file);
    let text = result?;
    let rule: NrptRule = serde_json::from_str(&text).map_err(|e| format!("NRPT add json: {e}"))?;
    validate_rules_for_write(std::slice::from_ref(&rule))?;
    Ok(rule)
}

async fn remove_rule(name: &str) -> Result<(), String> {
    if !ai::valid_nrpt_rule_name(name) {
        return Err("некорректный идентификатор NRPT-правила".into());
    }
    run_ps("remove", &[("MANKA_AI_NRPT_NAME", name.to_string())]).await?;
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
                Err(e) => return Err(format!("не удалось восстановить NRPT-правило: {e}")),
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

/// Sync only Manka-owned NRPT rules. `domains` are exact service FQDNs; the
/// planner expands each to exact + leading-dot suffix namespaces. Foreign rules
/// are read-only and any overlap skips that domain with a warning.
pub async fn sync_nrpt(paths: &Paths, domains: &[String]) -> Result<NrptOutcome, String> {
    let existing = list_rules().await?;
    let previous = read_owned(paths);
    let pinned: Vec<String> = previous.rules.iter().map(|r| r.name.clone()).collect();
    let plan = ai::plan_nrpt(&existing, &pinned, domains, AI_DNS_BIND);
    let mut outcome = NrptOutcome {
        owned_rules: previous.rules.len() as u32,
        warnings: plan
            .conflicts
            .iter()
            .map(|c| format!("NRPT-конфликт, домен пропущен: {c}"))
            .collect(),
        conflicts: plan.conflicts.clone(),
    };
    if plan.unchanged {
        outcome.owned_rules = existing
            .iter()
            .filter(|r| {
                pinned.iter().any(|p| p.eq_ignore_ascii_case(&r.name))
                    || r.display_name == NRPT_DISPLAY_NAME
                    || r.comment.starts_with(ai::NRPT_COMMENT_PREFIX)
            })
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
    } else {
        // No new rule is needed: either all owned rules were removed, or an
        // existing matching Manka rule was kept (possibly after removing orphans).
        if let Some(keep) = existing.iter().find(|r| {
            ai::valid_nrpt_rule_name(&r.name)
                && !plan
                    .remove_rule_names
                    .iter()
                    .any(|n| n.eq_ignore_ascii_case(&r.name))
                && (pinned.iter().any(|p| p.eq_ignore_ascii_case(&r.name))
                    || r.display_name == NRPT_DISPLAY_NAME
                    || r.comment.starts_with(ai::NRPT_COMMENT_PREFIX))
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
    }
    Ok(outcome)
}

/// Remove all rules owned by Manka (snapshot + orphan prefix), leaving foreign rules intact.
pub async fn clear_owned(paths: &Paths) -> Result<NrptOutcome, String> {
    sync_nrpt(paths, &[]).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn script_is_fixed_and_contains_no_user_interpolation() {
        assert!(NRPT_SCRIPT.contains("MANKA_AI_NRPT_ACTION"));
        assert!(!NRPT_SCRIPT.contains("127.61"));
        assert!(!NRPT_SCRIPT.contains("Manka AI"));
    }

    /// Read-only live smoke test for the PowerShell list adapter. It never
    /// creates, changes or removes NRPT rules.
    #[tokio::test]
    #[ignore = "reads live NRPT rules (read-only); run manually on Windows"]
    async fn live_list_nrpt_readonly() {
        let rules = list_rules().await.expect("NRPT list must parse");
        println!("read {} NRPT rule(s)", rules.len());
        for rule in &rules {
            assert!(ai::valid_nrpt_rule_name(&rule.name));
        }
    }
}
