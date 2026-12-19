//! Service-owned AI Smart DNS runtime: AdGuard dnsproxy on a dedicated loopback
//! address plus Manka-owned NRPT rules. Never touches adapter/global DNS.

use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use manka_core::ai::{self, AiRuntimeStatus, AI_DNS_BIND, AI_DNS_PORT, DNSPROXY_VERSION};
use manka_core::paths::Paths;
use manka_core::settings::Settings;
use tokio::process::Child;
use tokio::sync::Mutex;

use crate::ai_nrpt;

struct Inner {
    child: Option<Child>,
    pid: Option<u32>,
    /// Fingerprint of the running dnsproxy config (or "off"/"empty:...").
    config_key: String,
    /// Desired state we last reconciled for; prevents repeating NRPT cleanup every tick.
    desired_key: String,
    started_at_ms: i64,
    failures: u32,
    retry_at_ms: i64,
    status: AiRuntimeStatus,
}

pub struct AiHost {
    lock: Mutex<()>,
    inner: Mutex<Inner>,
    /// Set by stop_all / explicit ai_stop so the supervisor does not resurrect it.
    pub hold: AtomicBool,
}

impl AiHost {
    pub fn new() -> Self {
        Self {
            lock: Mutex::new(()),
            inner: Mutex::new(Inner {
                child: None,
                pid: None,
                config_key: String::new(),
                desired_key: String::new(),
                started_at_ms: 0,
                failures: 0,
                retry_at_ms: 0,
                status: AiRuntimeStatus {
                    bind: format!("{AI_DNS_BIND}:{AI_DNS_PORT}"),
                    ..Default::default()
                },
            }),
            hold: AtomicBool::new(false),
        }
    }

    fn log(paths: &Paths, line: &str) {
        manka_core::util::append_log(&paths.logs().join("ai.log"), line);
    }

    pub async fn status(&self) -> AiRuntimeStatus {
        self.inner.lock().await.status.clone()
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

    /// Stop the resolver and remove only Manka-owned NRPT rules.
    pub async fn stop(
        &self,
        paths: &Paths,
        enabled_flag: bool,
        error: Option<String>,
    ) -> Option<String> {
        let _guard = self.lock.lock().await;
        self.stop_locked(paths, enabled_flag, error).await
    }

    async fn stop_locked(
        &self,
        paths: &Paths,
        enabled_flag: bool,
        error: Option<String>,
    ) -> Option<String> {
        let mut inner = self.inner.lock().await;
        let had_child = inner.child.is_some() || inner.status.running;
        Self::kill_child(&mut inner).await;
        inner.config_key.clear();
        inner.pid = None;
        let cleanup = match ai_nrpt::clear_owned(paths).await {
            Ok(_) => None,
            Err(e) => {
                Self::log(paths, &format!("aidns: NRPT cleanup failed: {e}"));
                Some(e)
            }
        };
        let final_error = cleanup.clone().or(error);
        let old_nrpt = inner.status.nrpt_rules;
        inner.status = AiRuntimeStatus {
            enabled: enabled_flag,
            running: false,
            pid: None,
            listening: false,
            bind: format!("{AI_DNS_BIND}:{AI_DNS_PORT}"),
            rules: 0,
            domains: 0,
            nrpt_rules: if cleanup.is_some() { old_nrpt } else { 0 },
            config_version: String::new(),
            error: final_error,
            warnings: Vec::new(),
            conflicts: Vec::new(),
            updated_at: manka_core::util::now_ms(),
        };
        if had_child {
            Self::log(paths, "aidns stopped");
            manka_core::dns::flush_dns_cache().await;
        }
        cleanup
    }

    async fn start_and_verify(
        &self,
        paths: &Paths,
        args: &[String],
    ) -> Result<(Child, u32), String> {
        let exe = ai::ensure_dnsproxy(paths)?;
        let log_file = paths.logs().join("aidns-process.log");
        let stdout = std::fs::File::create(&log_file).map_err(|e| format!("aidns log: {e}"))?;
        let stderr = stdout
            .try_clone()
            .map_err(|e| format!("aidns log clone: {e}"))?;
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
            .map_err(|_| "некорректный bind aidns".to_string())?;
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
            return Err("dnsproxy не ответил на контрольный запрос на 127.61.0.1:53".into());
        }
        Ok((child, pid as u32))
    }

    async fn record_failure(
        &self,
        paths: &Paths,
        inner: &mut Inner,
        error: String,
        count_failure: bool,
    ) {
        let now = manka_core::util::now_ms();
        if count_failure {
            inner.failures = inner.failures.saturating_add(1);
        }
        let exponent = inner.failures.saturating_sub(1).min(4);
        let backoff = (30i64 * 2i64.pow(exponent)).min(600);
        inner.retry_at_ms = now + backoff * 1000;
        Self::kill_child(inner).await;
        inner.config_key.clear();
        let _ = ai_nrpt::clear_owned(paths).await;
        let status = &mut inner.status;
        status.running = false;
        status.listening = false;
        status.pid = None;
        status.nrpt_rules = 0;
        status.error = Some(format!("{error} (повтор через {backoff} с)"));
        status.updated_at = now;
        Self::log(
            paths,
            &format!(
                "aidns failure #{}: {error}; retry in {backoff}s",
                inner.failures
            ),
        );
    }

    /// Apply current settings, optionally forcing a restart (network change) or
    /// resetting crash backoff after an explicit user action.
    pub async fn apply_from_settings(
        &self,
        paths: &Paths,
        settings: &Settings,
        force_restart: bool,
        explicit: bool,
    ) -> AiRuntimeStatus {
        let _guard = self.lock.lock().await;
        if explicit {
            self.hold.store(false, Ordering::SeqCst);
        }
        let effective_enabled = settings.enabled && settings.ai_enabled;
        if !effective_enabled {
            let inner = self.inner.lock().await;
            if inner.desired_key == "off" && !explicit && !force_restart {
                return inner.status.clone();
            }
            drop(inner);
            let _ = self.stop_locked(paths, false, None).await;
            let mut inner = self.inner.lock().await;
            inner.desired_key = "off".into();
            inner.failures = 0;
            inner.retry_at_ms = 0;
            return inner.status.clone();
        }
        let catalog = ai::catalog_from_settings(settings);
        let state = ai::effective_state(paths, settings);
        let selected = ai::selected_services(settings, &catalog);
        let rules = ai::build_rules(settings, &state, &catalog);
        if rules.is_empty() {
            let desired = format!(
                "empty:{:?}:{:?}",
                settings.ai_services, settings.ai_overrides
            );
            let inner = self.inner.lock().await;
            if inner.desired_key == desired && !explicit && !force_restart {
                return inner.status.clone();
            }
            drop(inner);
            let error = if selected.is_empty() {
                None
            } else {
                Some("нет рабочего DNS для выбранных сервисов — нажмите «Проверить»".into())
            };
            let _ = self.stop_locked(paths, true, error).await;
            let mut inner = self.inner.lock().await;
            inner.desired_key = desired;
            return inner.status.clone();
        }
        let args = ai::dnsproxy_args(AI_DNS_BIND, AI_DNS_PORT, &rules);
        let fp = ai::rules_fingerprint(&args);
        let (rule_count, domain_count) = ai::rules_summary(&rules);
        let mut inner = self.inner.lock().await;
        let now = manka_core::util::now_ms();
        if explicit {
            inner.failures = 0;
            inner.retry_at_ms = 0;
        }
        let alive = inner.child.as_mut().is_some_and(Self::alive);
        if !explicit && !force_restart && inner.desired_key == fp {
            if alive && inner.status.running && inner.status.error.is_none() {
                if inner.failures > 0 && now.saturating_sub(inner.started_at_ms) > 60_000 {
                    inner.failures = 0;
                    inner.retry_at_ms = 0;
                }
                return inner.status.clone();
            }
            if now < inner.retry_at_ms {
                return inner.status.clone();
            }
        }
        inner.desired_key = fp.clone();
        let keep_running =
            alive && !force_restart && inner.config_key == fp && inner.status.running;
        if !keep_running {
            if inner.child.is_some() && !alive {
                // A crash left old Manka rules pointing at a dead port.
                let _ = ai_nrpt::clear_owned(paths).await;
                Self::log(
                    paths,
                    "aidns: процесс завершился, NRPT-правила Manka временно сняты",
                );
            }
            Self::kill_child(&mut inner).await;
            inner.config_key.clear();
            Self::log(
                paths,
                &format!(
                    "aidns starting v{DNSPROXY_VERSION} on {AI_DNS_BIND}:{AI_DNS_PORT}: {rule_count} rule(s), {domain_count} domain(s), cfg={fp}"
                ),
            );
            match self.start_and_verify(paths, &args).await {
                Ok((child, pid)) => {
                    inner.child = Some(child);
                    inner.pid = Some(pid);
                    inner.config_key = fp.clone();
                    inner.started_at_ms = now;
                    inner.status.enabled = true;
                    inner.status.running = true;
                    inner.status.pid = Some(pid);
                    inner.status.listening = true;
                    inner.status.bind = format!("{AI_DNS_BIND}:{AI_DNS_PORT}");
                    inner.status.rules = rule_count;
                    inner.status.domains = domain_count;
                    inner.status.config_version = fp.clone();
                    inner.status.error = None;
                    inner.status.warnings.clear();
                    inner.status.conflicts.clear();
                    Self::log(paths, &format!("aidns started pid={pid}"));
                }
                Err(e) => {
                    let already_dead = !alive && !inner.status.running && inner.failures > 0;
                    let count = !already_dead;
                    self.record_failure(paths, &mut inner, e, count).await;
                    inner.status.enabled = true;
                    return inner.status.clone();
                }
            }
        }
        // Resolver is up; now transactionally reconcile only our NRPT rule(s).
        let domains: Vec<String> = rules
            .iter()
            .flat_map(|r| r.domains.iter().cloned())
            .collect();
        match ai_nrpt::sync_nrpt(paths, &domains).await {
            Ok(outcome) if outcome.owned_rules == 0 => {
                // Every service domain conflicted with a foreign more-specific rule.
                Self::kill_child(&mut inner).await;
                inner.config_key.clear();
                inner.failures = inner.failures.saturating_add(1);
                let backoff = (30i64 * 2i64.pow(inner.failures.saturating_sub(1).min(4))).min(600);
                inner.retry_at_ms = now + backoff * 1000;
                inner.status.enabled = true;
                inner.status.running = false;
                inner.status.listening = false;
                inner.status.pid = None;
                inner.status.rules = 0;
                inner.status.domains = 0;
                inner.status.nrpt_rules = 0;
                inner.status.conflicts = outcome.conflicts.clone();
                inner.status.warnings = outcome.warnings.clone();
                inner.status.error =
                    Some("все выбранные ИИ-домены перехвачены чужими NRPT-правилами".into());
                inner.status.updated_at = now;
                Self::log(paths, "aidns stopped: NRPT conflict for all domains");
            }
            Ok(outcome) => {
                inner.status.enabled = true;
                inner.status.nrpt_rules = outcome.owned_rules;
                inner.status.warnings = outcome.warnings;
                inner.status.conflicts = outcome.conflicts;
                inner.status.error = None;
                inner.status.updated_at = manka_core::util::now_ms();
                if inner.failures > 0 && now.saturating_sub(inner.started_at_ms) > 60_000 {
                    inner.failures = 0;
                    inner.retry_at_ms = 0;
                }
                let pid = inner.status.pid.unwrap_or(0);
                Self::log(
                    paths,
                    &format!(
                        "aidns ready: pid={pid}, NRPT rules owned={}",
                        outcome.owned_rules
                    ),
                );
                // The provider/rule set may have changed in this call; cached
                // answers or DNS-over-HTTPS connection pools must not pin the
                // browser to the previous edge/certificate.
                manka_core::dns::flush_dns_cache().await;
            }
            Err(e) => {
                self.record_failure(paths, &mut inner, format!("NRPT apply failed: {e}"), true)
                    .await;
                inner.status.enabled = true;
            }
        }
        inner.status.clone()
    }

    /// Supervisor tick: detect dead process, recover with backoff, and never
    /// leave Manka NRPT rules pointing at a dead loopback port.
    pub async fn tick(
        &self,
        paths: &Paths,
        settings: &Settings,
        network_changed: bool,
    ) -> AiRuntimeStatus {
        if self.hold.load(Ordering::SeqCst) {
            return self.status().await;
        }
        let dead = {
            let mut inner = self.inner.lock().await;
            let Some(child) = inner.child.as_mut() else {
                drop(inner);
                return self
                    .apply_from_settings(paths, settings, network_changed, false)
                    .await;
            };
            if Self::alive(child) {
                if network_changed {
                    drop(inner);
                    return self.apply_from_settings(paths, settings, true, false).await;
                }
                let now = manka_core::util::now_ms();
                if inner.failures > 0 && now.saturating_sub(inner.started_at_ms) > 60_000 {
                    inner.failures = 0;
                    inner.retry_at_ms = 0;
                }
                return inner.status.clone();
            }
            true
        };
        if dead {
            let _guard = self.lock.lock().await;
            let now = manka_core::util::now_ms();
            {
                let mut inner = self.inner.lock().await;
                if inner.child.as_mut().is_some_and(Self::alive) {
                    return inner.status.clone();
                }
                Self::kill_child(&mut inner).await;
                let _ = ai_nrpt::clear_owned(paths).await;
                inner.status.running = false;
                inner.status.listening = false;
                inner.status.pid = None;
                inner.status.nrpt_rules = 0;
                inner.failures = inner.failures.saturating_add(1);
                inner.started_at_ms = 0;
                inner.config_key.clear();
                if inner.failures >= 3 {
                    let backoff = (60i64 * 2i64.pow((inner.failures - 3).min(3))).min(600);
                    inner.retry_at_ms = now + backoff * 1000;
                    inner.status.error = Some(format!(
                        "aidns несколько раз подряд завершился; Smart DNS остановлен, обычный DNS не тронут (повтор через {backoff} с)"
                    ));
                    inner.status.updated_at = now;
                    Self::log(
                        paths,
                        &format!(
                            "aidns crashed repeatedly ({}), rules removed, retry in {backoff}s",
                            inner.failures
                        ),
                    );
                    return inner.status.clone();
                }
                inner.retry_at_ms = 0;
                Self::log(
                    paths,
                    &format!(
                        "aidns process exited unexpectedly (failure #{})",
                        inner.failures
                    ),
                );
            }
            drop(_guard);
            // Recover immediately for the first two crashes; if it keeps dying,
            // the counter above will suspend it and leave ordinary DNS working.
            return self
                .apply_from_settings(paths, settings, false, false)
                .await;
        }
        self.status().await
    }
}
