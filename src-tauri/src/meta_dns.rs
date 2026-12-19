//! Service-owned DNS path for Meta Horizon Link and the Meta frontends it uses.
//!
//! On affected providers the system resolver returns NXDOMAIN/CNAME-only answers
//! for `graph.oculus.com`, `www.facebook.com`, `edge-mqtt.facebook.com` and the
//! CDN names, while the public Meta anycast edges remain reachable. The native
//! Oculus runtime uses getaddrinfo directly (it is not a browser and does not
//! evaluate the PAC), so the PAC proxy cannot repair these requests. Chromium in
//! the desktop client also fails before it can even open a connection.
//!
//! Manka therefore runs a second, loopback-only AdGuard dnsproxy over verified
//! public DoH and publishes one Manka-owned NRPT rule for only the Meta
//! namespaces. Adapter DNS, the hosts file and foreign NRPT rules are never
//! changed. The explicit prefix and snapshot file keep this rule independent
//! from AI Smart DNS (`127.61.0.1`) and let either feature stop without touching
//! the other.

use std::process::Stdio;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use manka_core::ai::{self, DNSPROXY_VERSION};
use manka_core::paths::Paths;
use manka_core::settings::Settings;
use tokio::process::Child;

use crate::meta_nrpt;

/// Separate loopback address from AI Smart DNS (`127.61.0.1`). The whole
/// 127.0.0.0/8 range is local on Windows, so no adapter or route is created.
pub const META_DNS_BIND: &str = "127.61.0.2";
pub const META_DNS_PORT: u16 = 53;

/// Root namespaces redirected to clean DoH. These are the hosts observed in
/// Meta Horizon Link's Electron requests and native OVRServer logs, including
/// CDN names that cannot be enumerated ahead of time.
pub const META_DNS_ROOTS: &[&str] = &[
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
    owned_rules: u32,
    /// The desired switch was already handled, so an idle tick does not repeat
    /// PowerShell cleanup or log "disabled" forever.
    desired: bool,
    failures: u32,
    retry_at_ms: i64,
    started_at_ms: i64,
}

impl Inner {
    fn new() -> Self {
        Self {
            child: None,
            pid: None,
            owned_rules: 0,
            desired: false,
            failures: 0,
            retry_at_ms: 0,
            started_at_ms: 0,
        }
    }
}

pub struct MetaDnsHost {
    inner: tokio::sync::Mutex<Inner>,
    /// Set by an explicit application/service stop. The supervisor must not
    /// resurrect the resolver while the user has shut Manka down.
    pub hold: AtomicBool,
}

impl MetaDnsHost {
    pub fn new() -> Self {
        Self {
            inner: tokio::sync::Mutex::new(Inner::new()),
            hold: AtomicBool::new(false),
        }
    }

    fn log(paths: &Paths, line: &str) {
        manka_core::util::append_log(&paths.logs().join("meta-dns.log"), line);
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

    /// Kill dnsproxy, remove only Manka Meta DNS NRPT rules, and flush the
    /// Windows cache so clients cannot keep using a loopback answer after the
    /// listener is gone.
    async fn stop_locked(paths: &Paths, inner: &mut Inner) -> Option<String> {
        let had_child = inner.child.is_some();
        let had_rules = inner.owned_rules > 0;
        Self::kill_child(inner).await;
        let mut error = None;
        match meta_nrpt::clear_owned(paths).await {
            Ok(_) => inner.owned_rules = 0,
            Err(e) => {
                // Keep the previous count visible to the next tick so cleanup
                // is retried instead of pretending the system is clean.
                Self::log(paths, &format!("metadns: NRPT cleanup failed: {e}"));
                error = Some(e);
            }
        }
        inner.desired = false;
        inner.failures = 0;
        inner.retry_at_ms = 0;
        inner.started_at_ms = 0;
        if had_child || had_rules {
            Self::log(paths, "metadns stopped");
            manka_core::dns::flush_dns_cache().await;
        }
        error
    }

    async fn start_process(paths: &Paths) -> Result<(Child, u32), String> {
        let exe = ai::ensure_dnsproxy(paths)?;
        let args = ai::dnsproxy_args(META_DNS_BIND, META_DNS_PORT, &[]);
        let log_file = paths.logs().join("meta-dns-process.log");
        let stdout = std::fs::File::create(&log_file).map_err(|e| format!("metadns log: {e}"))?;
        let stderr = stdout
            .try_clone()
            .map_err(|e| format!("metadns log clone: {e}"))?;
        let mut cmd = manka_core::util::hidden_tokio_command(&exe);
        cmd.args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::from(stdout))
            .stderr(Stdio::from(stderr))
            .kill_on_drop(true);
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("dnsproxy could not start: {e}"))?;
        let pid = child.id().unwrap_or(0);
        let bind: std::net::SocketAddr = format!("{META_DNS_BIND}:{META_DNS_PORT}")
            .parse()
            .map_err(|_| "invalid metadns bind address".to_string())?;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(6);
        let mut listening = false;
        while tokio::time::Instant::now() < deadline {
            tokio::time::sleep(Duration::from_millis(120)).await;
            if let Ok(Some(status)) = child.try_wait() {
                return Err(format!("dnsproxy exited during startup ({status})"));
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
                "dnsproxy did not answer on {META_DNS_BIND}:{META_DNS_PORT}"
            ));
        }
        Ok((child, pid as u32))
    }

    async fn record_failure(paths: &Paths, inner: &mut Inner, error: String) {
        let now = manka_core::util::now_ms();
        inner.failures = inner.failures.saturating_add(1);
        let backoff = Self::backoff_seconds(inner.failures);
        inner.retry_at_ms = now + backoff * 1000;
        inner.desired = true;
        Self::kill_child(inner).await;
        inner.started_at_ms = 0;
        match meta_nrpt::clear_owned(paths).await {
            Ok(_) => inner.owned_rules = 0,
            Err(e) => {
                // Keep the old count nonzero so a later idle/disabled tick
                // retries cleanup instead of leaving a rule to a dead port.
                Self::log(paths, &format!("metadns: NRPT cleanup failed: {e}"));
            }
        }
        Self::log(
            paths,
            &format!(
                "metadns failure #{}: {error}; retry in {backoff}s",
                inner.failures
            ),
        );
    }

    /// Apply the current setting. Safe to call every few seconds: it is a
    /// no-op while the same dnsproxy is alive and its NRPT rule is in place.
    /// `network_changed` restarts the resolver to drop cached GeoDNS answers.
    pub async fn tick(&self, paths: &Paths, settings: &Settings, network_changed: bool) {
        if self.hold.load(Ordering::SeqCst) {
            return;
        }
        let want = settings.meta_horizon_dns;
        let mut inner = self.inner.lock().await;
        if !want {
            if inner.desired || inner.child.is_some() || inner.owned_rules > 0 {
                let _ = Self::stop_locked(paths, &mut inner).await;
                Self::log(paths, "metadns disabled by setting");
            }
            return;
        }

        let now = manka_core::util::now_ms();
        let alive = inner.child.as_mut().is_some_and(Self::alive);
        if inner.desired && alive && inner.owned_rules > 0 && !network_changed {
            // The setting is unchanged and the resolver is healthy. Re-read
            // the NRPT rule only after the system has had time to remove it or
            // after a restart, not on every tick.
            return;
        }
        if inner.child.is_some() && !alive {
            // A crashed resolver must never leave NRPT pointing at a dead
            // loopback address. Remove our rule before any backoff sleep.
            inner.desired = true;
            Self::kill_child(&mut inner).await;
            let _ = meta_nrpt::clear_owned(paths).await;
            inner.owned_rules = 0;
            inner.failures = inner.failures.saturating_add(1);
            let backoff = Self::backoff_seconds(inner.failures);
            inner.retry_at_ms = now + backoff * 1000;
            Self::log(
                paths,
                &format!(
                    "metadns process exited unexpectedly (failure #{}); rules removed, retry in {backoff}s",
                    inner.failures
                ),
            );
        }
        if now < inner.retry_at_ms {
            return;
        }

        if network_changed && alive {
            Self::kill_child(&mut inner).await;
        }
        inner.desired = true;
        if inner.child.is_none() {
            Self::log(
                paths,
                &format!("metadns starting v{DNSPROXY_VERSION} on {META_DNS_BIND}:{META_DNS_PORT}"),
            );
            let started = Self::start_process(paths).await;
            let (child, pid) = match started {
                Ok(value) => value,
                Err(e) => {
                    Self::record_failure(paths, &mut inner, e).await;
                    return;
                }
            };
            inner.pid = Some(pid);
            inner.started_at_ms = now;
            inner.child = Some(child);
            Self::log(paths, &format!("metadns started pid={pid}"));
        }

        let roots: Vec<String> = META_DNS_ROOTS.iter().map(|s| s.to_string()).collect();
        match meta_nrpt::sync_nrpt(paths, &roots).await {
            Ok(outcome) if outcome.owned_rules == 0 => {
                let detail = if outcome.conflicts.is_empty() {
                    "no usable namespaces".to_string()
                } else {
                    format!(
                        "NRPT conflict for all domains: {}",
                        outcome.conflicts.join("; ")
                    )
                };
                Self::kill_child(&mut inner).await;
                inner.desired = true;
                Self::record_failure(paths, &mut inner, detail).await;
            }
            Ok(outcome) => {
                inner.owned_rules = outcome.owned_rules;
                inner.failures = 0;
                inner.retry_at_ms = 0;
                let pid = inner.pid.unwrap_or(0);
                Self::log(
                    paths,
                    &format!(
                        "metadns ready: pid={pid}, NRPT rules owned={}, namespaces={}",
                        outcome.owned_rules,
                        META_DNS_ROOTS.join(",")
                    ),
                );
                for warning in &outcome.warnings {
                    Self::log(paths, &format!("metadns warning: {warning}"));
                }
                // Both browser and native runtime may have cached the filtered
                // answer before the rule appeared.
                manka_core::dns::flush_dns_cache().await;
            }
            Err(e) => {
                Self::record_failure(paths, &mut inner, format!("NRPT apply failed: {e}")).await;
            }
        }
    }

    /// Explicit user-driven apply (startup/retry). Clears crash backoff and a
    /// previous `stop_all` hold, then reconciles immediately.
    pub async fn apply(&self, paths: &Paths, settings: &Settings) {
        self.hold.store(false, Ordering::SeqCst);
        {
            let mut inner = self.inner.lock().await;
            inner.failures = 0;
            inner.retry_at_ms = 0;
        }
        self.tick(paths, settings, false).await;
    }

    /// Stop the resolver and remove only its own NRPT rule. Used on service
    /// shutdown and before an update/uninstall.
    pub async fn stop(&self, paths: &Paths) -> Option<String> {
        self.hold.store(true, Ordering::SeqCst);
        let mut inner = self.inner.lock().await;
        if inner.child.is_some() || inner.owned_rules > 0 || inner.desired {
            Self::stop_locked(paths, &mut inner).await
        } else {
            // A previous process may have crashed before recording the rule;
            // clear_owned removes only rules carrying our ownership markers.
            match meta_nrpt::clear_owned(paths).await {
                Ok(_) => inner.owned_rules = 0,
                Err(e) => {
                    Self::log(paths, &format!("metadns: NRPT cleanup failed: {e}"));
                    return Some(e);
                }
            }
            inner.desired = false;
            inner.failures = 0;
            inner.retry_at_ms = 0;
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dedicated_loopback_and_roots_do_not_overlap_ai() {
        assert_eq!(META_DNS_BIND, "127.61.0.2");
        assert_ne!(META_DNS_BIND, manka_core::ai::AI_DNS_BIND);
        assert!(META_DNS_ROOTS.contains(&"oculus.com"));
        assert!(META_DNS_ROOTS.contains(&"meta.com"));
        assert!(META_DNS_ROOTS.contains(&"facebook.com"));
        assert!(META_DNS_ROOTS.contains(&"fbcdn.net"));
        assert!(!META_DNS_ROOTS.iter().any(|d| d.contains("whatsapp")));
    }

    #[test]
    fn dnsproxy_uses_public_doh_on_meta_loopback() {
        let args = ai::dnsproxy_args(META_DNS_BIND, META_DNS_PORT, &[]);
        assert!(args.iter().any(|a| a == "--listen=127.61.0.2"));
        assert!(args
            .iter()
            .any(|a| a == "--upstream=https://1.1.1.1/dns-query"));
        assert!(args
            .iter()
            .any(|a| a == "--upstream=https://8.8.8.8/dns-query"));
        // Explicit scoped rules are not needed: only the Meta NRPT namespace
        // can reach this private listener.
        assert!(!args.iter().any(|a| a.contains("[chatgpt.com")));
    }

    #[test]
    fn backoff_is_bounded() {
        assert_eq!(MetaDnsHost::backoff_seconds(1), 30);
        assert_eq!(MetaDnsHost::backoff_seconds(2), 60);
        assert_eq!(MetaDnsHost::backoff_seconds(99), 480);
    }
}
