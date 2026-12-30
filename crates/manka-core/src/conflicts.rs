//! Environment scan for the first-run wizard: other DPI tools and their
//! leftovers fight Manka for the same traffic (two WinDivert consumers make
//! the network unusable), so the wizard shows them before setup and offers
//! to kill what it safely can.

use std::path::PathBuf;

use serde::Serialize;

use crate::paths::Paths;
use crate::settings::Settings;
use crate::util;

/// Processes that intercept the same traffic as Manka. Also used by the
/// Doctor and by the `kill_conflicting` command for input validation.
pub const CONFLICTING: &[&str] = &[
    "winws.exe",
    "winws2.exe",
    "ciadpi.exe",
    "byedpi.exe",
    "goodbyedpi.exe",
    "goodbyedpi-0.2.3rc1.exe",
    "spoofdpi.exe",
    "tpws.exe",
    "nfqws.exe",
    "nfqws2.exe",
    "TgWsProxy.exe",
    "tg-ws-proxy.exe",
];

/// Windows service names left behind by other bypass tools.
const CONFLICTING_SERVICES: &[&str] = &[
    "zapret",
    "winws",
    "winws2",
    "goodbyedpi",
    "byedpi",
    "spoofdpi",
    "nfqws",
];

/// OEM traffic-shaping / QoS drivers that intercept packets above WinDivert and
/// silently break DPI desync (well-known cause of 0% scores across all presets).
const CONFLICTING_QOS_SERVICES: &[(&str, &str)] = &[
    ("KillerNetworkService", "Killer Network"),
    ("KNDBWM", "Killer Bandwidth Management"),
    (
        "Killer Provider Data Helper Service",
        "Killer Network Helper",
    ),
    (
        "IntelConnectivityNetworkService",
        "Intel Connectivity Network Service",
    ),
    ("cFosSpeedS", "cFosSpeed / GameFirst"),
    ("SmartByte Network Service", "Dell SmartByte"),
];

/// Keywords that identify another bypass tool in autostart entries and in
/// folder names. Deliberately narrow: a random "DPI" in a name is not enough.
const TOOL_KEYWORDS: &[&str] = &["zapret", "goodbye", "byedpi", "spoofdpi", "ciadpi", "nfqws"];

/// Antivirus detection no longer probes or enumerates security-product
/// processes/services (`avp.exe`, `kavfs.exe`, etc.): scanning AV processes
/// from an unsigned binary triggers Endpoint Security Self-Defense heuristics.
pub fn detect_antivirus() -> Option<String> {
    None
}

#[derive(Serialize, Clone, Debug, ts_rs::TS)]
#[ts(export, export_to = "../../../app/src/lib/generated/")]
pub struct ConflictItem {
    pub id: String,
    /// "process" | "port" | "service" | "driver" | "autostart" | "files"
    pub kind: String,
    pub title: String,
    pub detail: String,
    /// "warn" | "fail"
    pub severity: String,
    /// Set for running processes: the UI offers to kill exactly this pid.
    pub pid: Option<u32>,
}

#[derive(Serialize, Clone, Debug, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../app/src/lib/generated/")]
pub struct ScanResult {
    pub conflicts: Vec<ConflictItem>,
    /// Name of the antivirus that needs exclusions before component install.
    pub antivirus: Option<String>,
}

/// Scan the system for things that would break Manka's work. Read-only:
/// nothing is killed or deleted here, the UI decides what to do with each
/// finding. `engine_running` tells the driver check apart "our WinDivert"
/// from a leftover one.
pub fn scan(paths: &Paths, settings: &Settings, engine_running: bool) -> ScanResult {
    let mut out = Vec::new();
    let components_root = paths.components().to_string_lossy().to_lowercase();

    // 1. running conflicting processes outside Manka's components directory
    for (pid, name, path) in util::find_processes(CONFLICTING) {
        let lower = path.to_lowercase();
        if !lower.is_empty() && lower.starts_with(&components_root) {
            continue; // ours, managed by the app
        }
        out.push(ConflictItem {
            id: format!("proc-{pid}"),
            kind: "process".into(),
            title: name.clone(),
            detail: if path.is_empty() {
                format!("PID {pid} — путь скрыт (процесс запущен от администратора)")
            } else {
                format!("PID {pid} — {path}")
            },
            severity: "fail".into(),
            pid: Some(pid),
        });
    }

    // 2. the Telegram proxy port occupied by a foreign process
    if let Some((pid, name)) = util::port_owner(settings.tgws_port) {
        let lower = name.to_lowercase();
        let ours = lower.contains("tg-ws-proxy") || lower.contains("tgws");
        if !ours {
            out.push(ConflictItem {
                id: format!("port-{pid}"),
                kind: "port".into(),
                title: format!("Порт {} занят", settings.tgws_port),
                detail: format!(
                    "{name} (PID {pid}) — Telegram-прокси Manka не сможет запуститься на этом порту"
                ),
                severity: "warn".into(),
                pid: None,
            });
        }
    }

    // 3. services installed by other bypass tools
    for svc in CONFLICTING_SERVICES {
        if let Some(state) = util::service_state(svc) {
            out.push(ConflictItem {
                id: format!("svc-{svc}"),
                kind: "service".into(),
                title: format!("Служба «{svc}»"),
                detail: format!(
                    "состояние: {state} — установлена другим обходом и будет конфликтовать с Manka"
                ),
                severity: "fail".into(),
                pid: None,
            });
        }
    }

    // 3b. OEM QoS/traffic-shaper services that break WinDivert packet ordering
    for (svc, label) in CONFLICTING_QOS_SERVICES {
        if let Some(state) = util::service_state(svc) {
            if state == "RUNNING" {
                out.push(ConflictItem {
                    id: format!("qos-{}", svc.to_lowercase().replace(' ', "-")),
                    kind: "service".into(),
                    title: format!("Сетевой шейпер «{label}»"),
                    detail: format!(
                        "служба {svc} запущена — конфликтует с WinDivert и часто ломает YouTube/Discord на всех стратегиях. Отключите её в службах Windows."
                    ),
                    severity: "warn".into(),
                    pid: None,
                });
            }
        }
    }

    // 4. a WinDivert driver loaded while our engine is down is a leftover of
    // another tool (ours appears only while winws runs)
    if !engine_running {
        for drv in ["windivert", "windivert2"] {
            if let Some(state) = util::service_state(drv) {
                out.push(ConflictItem {
                    id: format!("drv-{drv}"),
                    kind: "driver".into(),
                    title: format!("Драйвер {drv}"),
                    detail: format!(
                        "состояние: {state} — остался загруженным от другого обхода; два перехватчика ломают друг друга"
                    ),
                    severity: "warn".into(),
                    pid: None,
                });
            }
        }
    }

    // 5. autostart entries of other tools (Run key + scheduled tasks)
    out.extend(autostart_conflicts());

    // 6. leftover folders of other installations in the usual spots
    out.extend(disk_leftovers());

    ScanResult {
        conflicts: out,
        antivirus: detect_antivirus(),
    }
}

/// Run-key and scheduled-task entries whose names/data mention known tools.
fn autostart_conflicts() -> Vec<ConflictItem> {
    let mut out = Vec::new();
    // native registry read — no console helper (AGENTS.md §6)
    for (name, data) in util::reg_enum_hkcu(r"Software\Microsoft\Windows\CurrentVersion\Run") {
        let lower = format!("{name} {data}").to_lowercase();
        if lower.contains("manka") {
            continue;
        }
        if TOOL_KEYWORDS.iter().any(|k| lower.contains(k)) {
            out.push(ConflictItem {
                id: format!("run-{name}"),
                kind: "autostart".into(),
                title: format!("Автозапуск: {name}"),
                detail: "запись в реестре Run — другой обход стартует вместе с Windows".into(),
                severity: "warn".into(),
                pid: None,
            });
        }
    }
    if let Ok(res) = util::hidden_command("schtasks")
        .args(["/query", "/fo", "LIST"])
        .output()
    {
        let text = String::from_utf8_lossy(&res.stdout);
        for line in text.lines() {
            let lower = line.to_lowercase();
            if !lower.contains("taskname") && !lower.contains("имя задачи") {
                continue;
            }
            if lower.contains("manka") {
                continue;
            }
            if TOOL_KEYWORDS.iter().any(|k| lower.contains(k)) {
                let name = line
                    .split(':')
                    .nth(1)
                    .map(str::trim)
                    .unwrap_or("?")
                    .to_string();
                out.push(ConflictItem {
                    id: format!("task-{name}"),
                    kind: "autostart".into(),
                    title: format!("Задача планировщика: {name}"),
                    detail: "другой обход запускается по расписанию/входу в систему".into(),
                    severity: "warn".into(),
                    pid: None,
                });
            }
        }
    }
    out
}

/// Folders of other bypass installations in the places guides usually put
/// them: drive roots, Program Files, Downloads, Desktop.
fn disk_leftovers() -> Vec<ConflictItem> {
    let mut out = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    let mut check = |path: PathBuf, origin: &str| {
        if !path.is_dir() {
            return;
        }
        let key = path.to_string_lossy().to_lowercase();
        if !seen.insert(key) {
            return;
        }
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        out.push(ConflictItem {
            id: format!("dir-{name}"),
            kind: "files".into(),
            title: format!("Папка «{name}»"),
            detail: format!(
                "{} — остатки другой установки обхода; Manka ими не управляет, папку можно удалить",
                origin
            ),
            severity: "warn".into(),
            pid: None,
        });
    };

    for root in [r"C:\", r"D:\"] {
        for name in ["zapret", "zapret2", "zapret-winws", "GoodbyeDPI"] {
            check(std::path::Path::new(root).join(name), root);
        }
    }
    for var in ["ProgramFiles", "ProgramFiles(x86)", "LOCALAPPDATA"] {
        let Ok(base) = std::env::var(var) else {
            continue;
        };
        let base = std::path::Path::new(&base);
        let sub = if var == "LOCALAPPDATA" {
            base.join("Programs")
        } else {
            base.to_path_buf()
        };
        check(sub.join("zapret"), &sub.to_string_lossy());
        check(sub.join("zapret2"), &sub.to_string_lossy());
        check(sub.join("GoodbyeDPI"), &sub.to_string_lossy());
    }
    // first level of Downloads/Desktop: folders whose names mention a tool
    if let Ok(profile) = std::env::var("USERPROFILE") {
        for sub in ["Downloads", "Desktop"] {
            let dir = std::path::Path::new(&profile).join(sub);
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if !path.is_dir() {
                    continue;
                }
                let name = entry.file_name().to_string_lossy().to_lowercase();
                if TOOL_KEYWORDS.iter().any(|k| name.contains(k)) {
                    check(path, &dir.to_string_lossy());
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scan_is_read_only_and_returns_items() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new(dir.path());
        let settings = Settings::default();
        // must not panic on any machine and must return a result
        let result = scan(&paths, &settings, false);
        let _ = result.conflicts.len();
        let _ = result.antivirus;
    }

    #[test]
    fn conflicting_list_covers_known_tools() {
        for name in ["winws2.exe", "goodbyedpi.exe", "ciadpi.exe"] {
            assert!(CONFLICTING.contains(&name));
        }
    }
}
