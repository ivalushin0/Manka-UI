//! Network identity and per-network strategy memory.
//!
//! A DPI bypass strategy is not portable: the same Manka build that works on a
//! home ISP can be completely dead on an office ISP (different DPI vendor,
//! different block lists). Saving one global active strategy is therefore a
//! trap: after moving the laptop the app keeps reusing yesterday's home
//! strategy and YouTube dies.
//!
//! This module identifies the current network by its default gateway and
//! adapter MAC (stable across DHCP lease changes, different for home/office)
//! and lets [`crate::settings::Settings`] keep the last verified strategy per
//! network.

use serde::{Deserialize, Serialize};

use crate::util;

/// Key used when the network cannot be identified. Profiles are never applied
/// for it: guessing is worse than leaving the current strategy alone.
pub const UNKNOWN: &str = "unknown";

/// The last strategy that actually worked on one network.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct NetworkProfile {
    /// Human-readable network name (adapter name), shown in logs and Doctor.
    pub label: String,
    pub engine: String,
    pub strategy_id: String,
    pub strategy_name: String,
    /// Watchdog score at the moment the strategy was verified.
    pub percent: u32,
    pub updated_at: i64,
}

/// Current network key: `adapter|gateway|mac`.
///
/// Uses PowerShell because WinAPI route enumeration would require another
/// windows-sys feature and a lot of unsafe FFI for a value read twice a day.
/// The helper process is started through [`util::hidden_command`], so it never
/// flashes a console window (see AGENTS.md §6).
pub fn current_key() -> String {
    #[cfg(not(windows))]
    {
        return UNKNOWN.to_string();
    }

    #[cfg(windows)]
    {
        let script = concat!(
            "$ErrorActionPreference='SilentlyContinue';",
            "$r=Get-NetRoute -DestinationPrefix '0.0.0.0/0' -ErrorAction SilentlyContinue ",
            "| Sort-Object RouteMetric | Select-Object -First 1;",
            "if(-not $r){'offline';exit};",
            "$a=Get-NetAdapter -InterfaceIndex $r.ifIndex -ErrorAction SilentlyContinue;",
            "'{0}|{1}|{2}' -f $a.Name,$r.NextHop,$a.MacAddress"
        );
        let output = util::hidden_command("powershell.exe")
            .args([
                "-NoProfile",
                "-NonInteractive",
                "-ExecutionPolicy",
                "Bypass",
                "-Command",
                script,
            ])
            .output();
        let Ok(output) = output else {
            return UNKNOWN.to_string();
        };
        let key = String::from_utf8_lossy(&output.stdout).trim().to_string();
        if key.is_empty() {
            return UNKNOWN.to_string();
        }
        // Normalise casing: adapter names and MACs may vary between calls.
        key.to_lowercase()
    }
}

/// Whether a key identifies a real network. "unknown" (PowerShell failed) and
/// "offline" (no default route) are not network identities and must never
/// overwrite or activate a profile.
pub fn is_usable(key: &str) -> bool {
    !key.is_empty() && key != UNKNOWN && key != "offline"
}

/// Something printable for logs: `Ethernet (192.168.1.1)`.
pub fn label(key: &str) -> String {
    let mut parts = key.split('|');
    let name = parts.next().unwrap_or("").trim();
    let gateway = parts.next().unwrap_or("").trim();
    match (name.is_empty(), gateway.is_empty()) {
        (true, true) => "неизвестная сеть".to_string(),
        (false, true) => name.to_string(),
        (true, false) => gateway.to_string(),
        (false, false) => format!("{name} ({gateway})"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn labels_are_human_readable() {
        assert_eq!(
            label("ethernet|192.168.1.1|aa-bb"),
            "ethernet (192.168.1.1)"
        );
        assert_eq!(label("|10.0.0.1|aa"), "10.0.0.1");
        assert_eq!(label("wifi||aa"), "wifi");
        assert_eq!(label("offline"), "offline");
        assert_eq!(label(""), "неизвестная сеть");
    }

    #[test]
    fn only_real_networks_are_usable() {
        assert!(is_usable("ethernet|192.168.1.1|aa-bb"));
        assert!(!is_usable(UNKNOWN));
        assert!(!is_usable("offline"));
        assert!(!is_usable(""));
    }
}
