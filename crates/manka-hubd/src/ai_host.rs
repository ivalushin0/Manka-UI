//! Shared service-owned loopback DNS runtime for AI Smart DNS and Meta
//! Horizon DNS.
//!
//! Both features need the same verified AdGuard `dnsproxy` binary on a private
//! loopback address. Running one process instead of two saves ~20–25 MB of
//! working set and keeps startup/backoff/crash cleanup in one place. Feature
//! ownership stays separate: each feature has its own NRPT rule (`AI_OWNER` /
//! `META_OWNER`), its own snapshot and its own enable flag. Turning AI off
//! removes only the AI rule while Meta keeps resolving, and vice versa.
//! Ordinary adapter DNS and hosts are never touched.

use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use manka_core::ai::{self, AiRuntimeStatus, AI_DNS_BIND, AI_DNS_PORT, DNSPROXY_VERSION};
use manka_core::paths::Paths;
use manka_core::settings::Settings;
use tokio::process::Child;
use tokio::sync::Mutex;

use manka_core::nrpt::{self, AI_OWNER, META_OWNER};

/// Root namespaces redirected to clean DoH for Meta Horizon Link's native
/// runtime and UI. Shared by the single loopback resolver through its NRPT
/// rule; the AI rule never loses ownership when Meta is toggled.
pub(crate) const META_DNS_ROOTS: &[&str] = &[
    "oculus.com",
    "oculuscdn.com",
    "meta.com",
    "facebook.com",
    "facebook.net",
    "fbcdn.net",
    "fbsbx.com",
];

struct Inner {
    child: Option<Child>,
    pid: Option<u32>,
    /// Fingerprint of the running dnsproxy arguments.
    config_key: String,
    /// Last desired feature/config signature; lets an idle tick skip work.
    desired_key: String,
    synced: bool,
    /// True when an NRPT rule owned by that feature may still exist and must
    /// be removed when the feature is switched off.
    ai_was_active: bool,
    meta_was_active: bool,
    ai_owned_rules: u32,
    meta_owned_rules: u32,
    failures: u32,
    retry_at_ms: i64,
    status: AiRuntimeStatus,
}

impl Inner {
    fn new() -> Self {
        Self {
            child: None,
            pid: None,
            config_key: String::new(),
            desired_key: String::new(),
            synced: false,
            // Start optimistic: the first pass must clean NRPT rules left by
            // a previous service process even if both features are now off.
            ai_was_active: true,
            meta_was_active: true,
            ai_owned_rules: 0,
            meta_owned_rules: 0,
            failures: 0,
            retry_at_ms: 0,
            status: AiRuntimeStatus {
                bind: format!("{AI_DNS_BIND}:{AI_DNS_PORT}"),
                ..Default::default()
            },
        }
    }
}

/// Desired feature state for one reconciliation pass. Holds are explicit user
/// stops (`ai_stop` / `stop_all`); settings changes release the relevant hold.
fn feature_flags(settings: &Settings, ai_hold: bool, meta_hold: bool) -> (bool, bool) {
    let ai_on = settings.enabled && settings.ai_enabled && !ai_hold;
    let meta_on = settings.meta_horizon_dns && !meta_hold;
    (ai_on, meta_on)
}

pub struct DnsHost {
    lock: Mutex<()>,
    inner: Mutex<Inner>,
    ai_hold: AtomicBool,
    meta_hold: AtomicBool,
}

impl DnsHost {
    pub fn new() -> Self {
        Self {
            lock: Mutex::new(()),
            inner: Mutex::new(Inner::new()),
            ai_hold: AtomicBool::new(false),
            meta_hold: AtomicBool::new(false),
        }
    }

    fn log(paths: &Paths, line: &str) {
        manka_core::util::append_log(&paths.logs().join("dns-host.log"), line);
    }

    pub async fn status(&self) -> AiRuntimeStatus {
        self.inner.lock().await.status.clone()
    }

    pub fn hold_all(&self) {
        self.ai_hold.store(true, Ordering::SeqCst);
        self.meta_hold.store(true, Ordering::SeqCst);
    }

    fn alive(child: &mut Child) -> bool {
        matches!(child.try_wait(), Ok(None))
    }

    async fn kill_child(inner: &mut Inner) {
        if let Some(mut child) = inner.child.take() {
            let _ = child.kill().await;
            let _ = child.wait().await;
        }
        inner.pid = None;
    }

    fn backoff_seconds(failures: u32) -> i64 {
        (30i64 * 2i64.pow(failures.saturating_sub(1).min(4))).min(480)
    }

    async fn start_process(paths: &Paths, args: &[String]) -> Result<(Child, u32), String> {
        let exe = ai::ensure_dnsproxy_async(paths).await?;
        let log_file = paths.logs().join("dns-host-process.log");
        let stdout = std::fs::File::create(&log_file).map_err(|e| format!("dnsproxy log: {e}"))?;
        let stderr = stdout
            .try_clone()
            .map_err(|e| format!("dnsproxy log clone: {e}"))?;
        let mut cmd = manka_core::util::hidden_tokio_command(&exe);
        cmd.args(args)
            .stdin(Stdio::null())
            .stdout(Stdio::from(stdout))
            .stderr(Stdio::from(stderr))
            .kill_on_drop(true);
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("dnsproxy не запустился: {e}"))?;
        let pid = child.id().unwrap_or(0);
        let bind: std::net::SocketAddr = format!("{AI_DNS_BIND}:{AI_DNS_PORT}")
            .parse()
            .map_err(|_| "некорректный bind DNS".to_string())?;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(6);
        let mut listening = false;
        while tokio::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(120)).await;
            if let Ok(Some(status)) = child.try_wait() {
                return Err(format!("dnsproxy завершился при старте ({status})"));
            }
            if let Ok(ans) = ai::loopback_query(bind, "example.com", 450).await {
                if ans.rcode == 0 || !ans.addresses.is_empty() {
                    listening = true;
                    break;
                }
            }
        }
        if !listening {
            let _ = child.kill().await;
            let _ = child.wait().await;
            return Err(format!(
                "dnsproxy не ответил на контрольный запрос на {AI_DNS_BIND}:{AI_DNS_PORT}"
            ));
        }
        Ok((child, pid))
    }

    async fn clear_if_active(
        paths: &Paths,
        inner: &mut Inner,
        owner: nrpt::NrptOwner,
        log_prefix: &str,
    ) -> Option<String> {
        let active = match owner.dir {
            "ai" => inner.ai_was_active || inner.ai_owned_rules > 0,
            _ => inner.meta_was_active || inner.meta_owned_rules > 0,
        };
        if !active {
            match owner.dir {
                "ai" => {
                    inner.ai_was_active = false;
                    inner.ai_owned_rules = 0;
                }
                _ => {
                    inner.meta_was_active = false;
                    inner.meta_owned_rules = 0;
                }
            }
            return None;
        }
        match nrpt::clear_owned(paths, owner).await {
            Ok(_) => {
                match owner.dir {
                    "ai" => {
                        inner.ai_was_active = false;
                        inner.ai_owned_rules = 0;
                    }
                    _ => {
                        inner.meta_was_active = false;
                        inner.meta_owned_rules = 0;
                    }
                }
                None
            }
            Err(e) => {
                Self::log(paths, &format!("{log_prefix}: NRPT cleanup failed: {e}"));
                Some(e)
            }
        }
    }

    async fn record_failure(paths: &Paths, inner: &mut Inner, error: String, ai_enabled: bool) {
        let now = manka_core::util::now_ms();
        inner.failures = inner.failures.saturating_add(1);
        let backoff = Self::backoff_seconds(inner.failures);
        inner.retry_at_ms = now + backoff * 1000;
        inner.synced = false;
        Self::kill_child(inner).await;
        inner.config_key.clear();
        let _ = Self::clear_if_active(paths, inner, AI_OWNER, "aidns").await;
        let _ = Self::clear_if_active(paths, inner, META_OWNER, "metadns").await;
        let status = &mut inner.status;
        status.enabled = ai_enabled;
        status.running = false;
        status.listening = false;
        status.pid = None;
        status.rules = 0;
        status.domains = 0;
        status.nrpt_rules = inner.ai_owned_rules;
        status.config_version.clear();
        status.error = Some(format!("{error} (повтор через {backoff} с)"));
        status.updated_at = now;
        Self::log(
            paths,
            &format!(
                "dns-host failure #{}: {error}; retry in {backoff}s",
                inner.failures
            ),
        );
    }

    /// Reconcile both features into the shared dnsproxy and their own NRPT
    /// rules. `explicit` resets crash backoff (user clicked retry/apply).
    async fn reconcile(
        &self,
        paths: &Paths,
        settings: &Settings,
        explicit: bool,
        network_changed: bool,
    ) -> AiRuntimeStatus {
        let _guard = self.lock.lock().await;
        let mut inner = self.inner.lock().await;
        let previous_key = inner.desired_key.clone();
        let had_any_rule = inner.ai_owned_rules > 0 || inner.meta_owned_rules > 0;
        if explicit {
            inner.failures = 0;
            inner.retry_at_ms = 0;
        }

        let (ai_on, meta_on) = feature_flags(
            settings,
            self.ai_hold.load(Ordering::SeqCst),
            self.meta_hold.load(Ordering::SeqCst),
        );
        let catalog = ai::catalog_from_settings(settings);
        let state = ai::effective_state(paths, settings);
        let selected = ai::selected_services(settings, &catalog);
        let rules = if ai_on {
            ai::build_rules(settings, &state, &catalog)
        } else {
            Vec::new()
        };
        let (rule_count, domain_count) = ai::rules_summary(&rules);
        let args = ai::dnsproxy_args(AI_DNS_BIND, AI_DNS_PORT, &rules);
        let fp = ai::rules_fingerprint(&args);
        let ai_has_rules = ai_on && !rules.is_empty();
        let needs_process = meta_on || ai_has_rules;
        let desired_key = format!("{ai_on}|{meta_on}|{fp}");
        let same_desired = previous_key == desired_key;
        let now = manka_core::util::now_ms();

        // Dead child: never leave Manka NRPT rules pointing at a dead loopback
        // port. First two crashes recover immediately; repeated ones back off.
        let alive = inner.child.as_mut().is_some_and(Self::alive);
        if inner.child.is_some() && !alive {
            Self::kill_child(&mut inner).await;
            inner.config_key.clear();
            let _ = Self::clear_if_active(paths, &mut inner, AI_OWNER, "aidns").await;
            let _ = Self::clear_if_active(paths, &mut inner, META_OWNER, "metadns").await;
            inner.failures = inner.failures.saturating_add(1);
            inner.synced = false;
            let backoff = Self::backoff_seconds(inner.failures);
            inner.status.running = false;
            inner.status.listening = false;
            inner.status.pid = None;
            inner.status.nrpt_rules = inner.ai_owned_rules;
            inner.status.updated_at = now;
            if inner.failures >= 3 {
                inner.retry_at_ms = now + backoff * 1000;
                let message = format!(
                    "dnsproxy несколько раз подряд завершился; DNS остановлен, обычный DNS не тронут (повтор через {backoff} с)"
                );
                inner.status.error = Some(message.clone());
                Self::log(
                    paths,
                    &format!(
                        "dns-host crashed repeatedly ({}), rules removed, retry in {backoff}s",
                        inner.failures
                    ),
                );
                return inner.status.clone();
            }
            inner.retry_at_ms = 0;
            Self::log(
                paths,
                &format!(
                    "dns-host process exited unexpectedly (failure #{})",
                    inner.failures
                ),
            );
        }

        if !explicit && !network_changed && same_desired {
            if inner.synced && inner.retry_at_ms == 0 {
                let process_ok = if needs_process {
                    inner.child.as_mut().is_some_and(Self::alive) && inner.config_key == fp
                } else {
                    inner.child.is_none()
                };
                if process_ok {
                    return inner.status.clone();
                }
            }
            if now < inner.retry_at_ms {
                return inner.status.clone();
            }
        }

        inner.desired_key = desired_key;
        inner.synced = false;

        // Feature switched off (or AI has no rules to install): drop only that
        // feature's own NRPT rule. The shared process may stay for the other.
        let mut cleanup_error = None;
        if !ai_has_rules {
            if let Some(e) = Self::clear_if_active(paths, &mut inner, AI_OWNER, "aidns").await {
                cleanup_error = Some(e);
            }
        }
        if !meta_on {
            if let Some(e) = Self::clear_if_active(paths, &mut inner, META_OWNER, "metadns").await {
                if cleanup_error.is_none() {
                    cleanup_error = Some(e);
                }
            }
        }

        if !needs_process {
            let had_child = inner.child.is_some() || inner.status.running;
            Self::kill_child(&mut inner).await;
            inner.config_key.clear();
            inner.failures = 0;
            inner.retry_at_ms = 0;
            inner.synced = inner.ai_owned_rules == 0 && inner.meta_owned_rules == 0;
            let mut error = cleanup_error.clone();
            if ai_on && rules.is_empty() && !selected.is_empty() {
                error =
                    Some("нет рабочего DNS для выбранных сервисов — нажмите «Проверить»".into());
            } else if ai_on && cleanup_error.is_none() {
                error = None;
            }
            inner.status = AiRuntimeStatus {
                enabled: ai_on,
                running: false,
                pid: None,
                listening: false,
                bind: format!("{AI_DNS_BIND}:{AI_DNS_PORT}"),
                rules: 0,
                domains: 0,
                nrpt_rules: inner.ai_owned_rules,
                config_version: String::new(),
                error,
                warnings: Vec::new(),
                conflicts: Vec::new(),
                updated_at: now,
            };
            if had_child || had_any_rule {
                Self::log(paths, "shared dnsproxy stopped (no active feature)");
                manka_core::dns::flush_dns_cache().await;
            }
            return inner.status.clone();
        }

        let alive = inner.child.is_some();
        if alive && (inner.config_key != fp || network_changed) {
            Self::kill_child(&mut inner).await;
            inner.config_key.clear();
            Self::log(
                paths,
                if network_changed {
                    "dns-host: network changed, restarting shared dnsproxy"
                } else {
                    "dns-host: configuration changed, restarting shared dnsproxy"
                },
            );
        }
        let alive = inner.child.is_some();
        if !alive {
            if now < inner.retry_at_ms && !explicit && same_desired {
                return inner.status.clone();
            }
            Self::log(
                paths,
                &format!(
                    "dns-host starting v{DNSPROXY_VERSION} on {AI_DNS_BIND}:{AI_DNS_PORT}: ai={ai_on} meta={meta_on} rules={rule_count} domains={domain_count} cfg={fp}"
                ),
            );
            match Self::start_process(paths, &args).await {
                Ok((child, pid)) => {
                    inner.child = Some(child);
                    inner.pid = Some(pid);
                    inner.config_key = fp.clone();
                    inner.failures = 0;
                    inner.retry_at_ms = 0;
                    Self::log(paths, &format!("dns-host started pid={pid}"));
                }
                Err(e) => {
                    Self::record_failure(paths, &mut inner, e, ai_on).await;
                    return inner.status.clone();
                }
            }
        }

        // Transactional NRPT reconciliation per owner. Foreign rules and the
        // other feature's rule are read-only conflicts, never removed.
        let mut ai_warnings = Vec::new();
        let mut ai_conflicts = Vec::new();
        let mut ai_owned = 0u32;
        if ai_has_rules {
            let domains: Vec<String> = rules
                .iter()
                .flat_map(|r| r.domains.iter().cloned())
                .collect();
            match nrpt::sync_nrpt(paths, AI_OWNER, &domains).await {
                Ok(outcome) => {
                    ai_owned = outcome.owned_rules;
                    ai_warnings = outcome.warnings;
                    ai_conflicts = outcome.conflicts;
                    inner.ai_owned_rules = ai_owned;
                    inner.ai_was_active = ai_owned > 0;
                }
                Err(e) => {
                    Self::record_failure(
                        paths,
                        &mut inner,
                        format!("AI NRPT apply failed: {e}"),
                        ai_on,
                    )
                    .await;
                    return inner.status.clone();
                }
            }
        }

        let mut meta_owned = 0u32;
        if meta_on {
            let roots: Vec<String> = META_DNS_ROOTS.iter().map(|s| s.to_string()).collect();
            match nrpt::sync_nrpt(paths, META_OWNER, &roots).await {
                Ok(outcome) => {
                    meta_owned = outcome.owned_rules;
                    inner.meta_owned_rules = meta_owned;
                    inner.meta_was_active = meta_owned > 0;
                    for warning in &outcome.warnings {
                        Self::log(paths, &format!("metadns warning: {warning}"));
                    }
                }
                Err(e) => {
                    Self::record_failure(
                        paths,
                        &mut inner,
                        format!("Meta NRPT apply failed: {e}"),
                        ai_on,
                    )
                    .await;
                    return inner.status.clone();
                }
            }
        }

        // All domains of the only active feature were claimed by foreign
        // rules: do not leave a listener or an unrelated process behind.
        if ai_has_rules && ai_owned == 0 && !meta_on {
            let message = "все выбранные ИИ-домены перехвачены чужими NRPT-правилами".to_string();
            Self::record_failure(paths, &mut inner, message.clone(), ai_on).await;
            inner.status.conflicts = ai_conflicts;
            inner.status.warnings = ai_warnings;
            inner.status.error = Some(message);
            Self::log(paths, "aidns stopped: NRPT conflict for all domains");
            return inner.status.clone();
        }
        if meta_on && meta_owned == 0 && !ai_has_rules {
            let detail = "NRPT conflict for all Meta domains".to_string();
            Self::record_failure(paths, &mut inner, detail, ai_on).await;
            inner.status.enabled = ai_on;
            return inner.status.clone();
        }

        let pid = inner.pid.unwrap_or(0);
        let ai_ok_for_status = ai_has_rules && ai_owned > 0;
        let error = if ai_on && rules.is_empty() && !selected.is_empty() {
            Some("нет рабочего DNS для выбранных сервисов — нажмите «Проверить»".into())
        } else if ai_has_rules && ai_owned == 0 {
            Some("все выбранные ИИ-домены перехвачены чужими NRPT-правилами".into())
        } else {
            cleanup_error
        };
        inner.synced = true;
        inner.failures = 0;
        inner.retry_at_ms = 0;
        inner.status = AiRuntimeStatus {
            enabled: ai_on,
            running: ai_ok_for_status,
            pid: if ai_ok_for_status { Some(pid) } else { None },
            listening: ai_ok_for_status,
            bind: format!("{AI_DNS_BIND}:{AI_DNS_PORT}"),
            rules: if ai_on { rule_count } else { 0 },
            domains: if ai_on { domain_count } else { 0 },
            nrpt_rules: ai_owned,
            config_version: if ai_on { fp.clone() } else { String::new() },
            error,
            warnings: ai_warnings,
            conflicts: ai_conflicts,
            updated_at: manka_core::util::now_ms(),
        };
        if ai_on || meta_on {
            Self::log(
                paths,
                &format!(
                    "dns-host ready: pid={pid}, ai_rules={}, meta_rules={}, cfg={fp}",
                    inner.ai_owned_rules, inner.meta_owned_rules
                ),
            );
        }
        // Reaching here means the desired configuration changed or a retry is
        // due (the fast path handles idle ticks): drop resolver caches so
        // browsers stop reusing an edge from the previous provider/rule set.
        manka_core::dns::flush_dns_cache().await;
        inner.status.clone()
    }

    /// Explicit AI apply (startup/UI retry): clears the AI stop hold and crash
    /// backoff, then reconciles the shared process and both feature rules.
    pub async fn apply_ai(&self, paths: &Paths, settings: &Settings) -> AiRuntimeStatus {
        self.ai_hold.store(false, Ordering::SeqCst);
        self.reconcile(paths, settings, true, false).await
    }

    /// Explicit AI stop: remove only the AI NRPT rule at once. Meta continues
    /// on the shared listener if it is still enabled.
    pub async fn stop_ai(&self, paths: &Paths, settings: &Settings) -> AiRuntimeStatus {
        self.ai_hold.store(true, Ordering::SeqCst);
        self.reconcile(paths, settings, true, false).await
    }

    /// Explicit Meta apply (settings toggled/UI retry): releases its hold and
    /// resets crash backoff, then reconciles immediately.
    pub async fn apply_meta(&self, paths: &Paths, settings: &Settings) -> AiRuntimeStatus {
        self.meta_hold.store(false, Ordering::SeqCst);
        self.reconcile(paths, settings, true, false).await
    }

    /// Supervisor tick: cheap no-op while the process and both rules match
    /// settings; restarts on network change and recovers crashed children.
    pub async fn tick(
        &self,
        paths: &Paths,
        settings: &Settings,
        network_changed: bool,
    ) -> AiRuntimeStatus {
        self.reconcile(paths, settings, false, network_changed)
            .await
    }

    /// Service shutdown / stop_all: kill the shared resolver and remove all
    /// Manka-owned NRPT rules until an explicit apply.
    pub async fn stop_all(&self, paths: &Paths) -> Option<String> {
        let _guard = self.lock.lock().await;
        let mut inner = self.inner.lock().await;
        self.hold_all();
        let had_child = inner.child.is_some() || inner.status.running;
        let had_rules = inner.ai_owned_rules > 0 || inner.meta_owned_rules > 0;
        Self::kill_child(&mut inner).await;
        inner.config_key.clear();
        inner.desired_key = "stop".into();
        inner.synced = true;
        inner.failures = 0;
        inner.retry_at_ms = 0;
        let mut error = Self::clear_if_active(paths, &mut inner, AI_OWNER, "aidns").await;
        if let Some(meta_error) =
            Self::clear_if_active(paths, &mut inner, META_OWNER, "metadns").await
        {
            if error.is_none() {
                error = Some(meta_error);
            }
        }
        inner.status = AiRuntimeStatus {
            enabled: false,
            running: false,
            pid: None,
            listening: false,
            bind: format!("{AI_DNS_BIND}:{AI_DNS_PORT}"),
            rules: 0,
            domains: 0,
            nrpt_rules: inner.ai_owned_rules,
            config_version: String::new(),
            error: error.clone(),
            warnings: Vec::new(),
            conflicts: Vec::new(),
            updated_at: manka_core::util::now_ms(),
        };
        if had_child || had_rules || error.is_none() {
            Self::log(
                paths,
                "shared dnsproxy stopped and owned NRPT rules cleared",
            );
            manka_core::dns::flush_dns_cache().await;
        }
        error
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shared_loopback_ports_and_meta_roots_are_stable() {
        assert_eq!(AI_DNS_BIND, "127.61.0.1");
        assert_eq!(AI_DNS_PORT, 53);
        assert!(META_DNS_ROOTS.contains(&"oculus.com"));
        assert!(META_DNS_ROOTS.contains(&"meta.com"));
        assert!(META_DNS_ROOTS.contains(&"facebook.com"));
        assert!(META_DNS_ROOTS.contains(&"fbcdn.net"));
        assert!(!META_DNS_ROOTS.iter().any(|d| d.contains("whatsapp")));
    }

    #[test]
    fn shared_dnsproxy_uses_public_doh_without_extra_listener() {
        let args = ai::dnsproxy_args(AI_DNS_BIND, AI_DNS_PORT, &[]);
        assert!(args.iter().any(|a| a == "--listen=127.61.0.1"));
        assert!(!args.iter().any(|a| a == "--listen=127.61.0.2"));
        assert!(args
            .iter()
            .any(|a| a == "--upstream=https://1.1.1.1/dns-query"));
        assert!(args
            .iter()
            .any(|a| a == "--upstream=https://8.8.8.8/dns-query"));
    }

    #[test]
    fn bypass_off_disables_ai_but_keeps_meta_horizon_dns() {
        let mut settings = Settings {
            ai_enabled: true,
            enabled: false,
            meta_horizon_dns: true,
            ..Settings::default()
        };
        assert_eq!(feature_flags(&settings, false, false), (false, true));
        settings.enabled = true;
        settings.ai_enabled = true;
        assert_eq!(feature_flags(&settings, false, false), (true, true));
        assert_eq!(feature_flags(&settings, true, false), (false, true));
        assert_eq!(feature_flags(&settings, false, true), (true, false));
        settings.meta_horizon_dns = false;
        assert_eq!(feature_flags(&settings, false, false), (true, false));
    }

    #[test]
    fn backoff_is_bounded() {
        assert_eq!(DnsHost::backoff_seconds(1), 30);
        assert_eq!(DnsHost::backoff_seconds(2), 60);
        assert_eq!(DnsHost::backoff_seconds(99), 480);
    }
}
