use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

use crate::dns::DnsBackup;
use crate::model::Engine;
use crate::network::NetworkProfile;
use crate::paths::Paths;

fn default_secret() -> String {
    use rand::Rng;
    let mut bytes = [0u8; 16];
    rand::rng().fill_bytes(&mut bytes);
    hex::encode(bytes)
}

fn default_port() -> u16 {
    crate::DEFAULT_TGWS_PORT
}

fn default_ipv6_mode() -> String {
    "default".into()
}

fn default_ai_services() -> Vec<String> {
    crate::ai::default_service_ids()
}

fn default_targets() -> Vec<String> {
    // All probe groups except Telegram Web. Telegram is restored by the
    // MTProto proxy, not by a DPI desync, so selecting it by default only
    // makes every strategy look degraded.
    vec![
        "youtube".into(),
        "discord".into(),
        "general".into(),
        "instagram".into(),
        "facebook".into(),
        "tiktok".into(),
        "cdn".into(),
    ]
}

fn default_requests() -> u32 {
    2
}

fn default_timeout() -> u32 {
    8
}

fn default_perfect() -> u32 {
    2
}

fn default_interval() -> u32 {
    6
}

fn default_language() -> String {
    "ru".into()
}

fn default_theme() -> String {
    "dark".into()
}

fn default_pool() -> u32 {
    4
}

fn default_buf_kb() -> u32 {
    256
}

fn default_byedpi_port() -> u16 {
    1080
}

fn default_scope() -> String {
    "list".into()
}

fn default_watchdog_interval() -> u32 {
    15
}

fn default_true() -> bool {
    true
}

fn default_game_ports() -> String {
    "1024-65535".into()
}

fn default_game_off() -> String {
    "off".into()
}

/// A program that should keep the bypass enabled while it is running.
/// `path` is the canonical executable path; `name` is only for the UI.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq, ts_rs::TS)]
#[ts(export, export_to = "../../../app/src/lib/generated/")]
pub struct AppRule {
    pub path: String,
    pub name: String,
    #[serde(default = "default_true")]
    pub enabled: bool,
}

/// A service the user added for targeted autoselection. `targets` are the
/// URLs discovered on the service page; `domains` are the hosts used to build
/// a per-service profile in a composite strategy.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq, ts_rs::TS)]
#[ts(export, export_to = "../../../app/src/lib/generated/")]
pub struct CustomService {
    pub id: String,
    pub name: String,
    pub url: String,
    #[serde(default)]
    pub targets: Vec<String>,
    #[serde(default)]
    pub domains: Vec<String>,
    #[serde(default)]
    #[ts(type = "number")]
    pub created_at: i64,
}

/// The composite profile assigned to one service tab. `strategy_id` points to
/// a strategy in presets.json; keeping the name and percent here lets the
/// Services tab show the result even after the strategy list is refreshed.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq, ts_rs::TS)]
#[ts(export, export_to = "../../../app/src/lib/generated/")]
pub struct ServiceProfile {
    pub strategy_id: String,
    pub strategy_name: String,
    pub percent: u32,
    #[ts(type = "number")]
    pub updated_at: i64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(default)]
#[derive(ts_rs::TS)]
#[ts(export, export_to = "../../../app/src/lib/generated/")]
pub struct Settings {
    // ---- bypass
    pub enabled: bool,
    pub engine: Engine,
    /// engine id -> strategy id
    pub active: BTreeMap<String, String>,
    /// "<strategy id>::<variable>" -> selected index
    #[ts(type = "Record<string, number>")]
    pub option_value: BTreeMap<String, i64>,
    /// "<strategy id>::<flag>" -> value
    pub flag_value: BTreeMap<String, bool>,
    pub fake_sni: String,
    pub block_quic: bool,
    /// Extra UDP profile for Discord voice/STUN (ports 19294-19344 and
    /// 50000-50100), the same trick the Android build uses. It stabilises
    /// voice on providers that throttle Discord UDP; it cannot unblock a
    /// blackholed voice/stream IP.
    #[serde(default = "default_true")]
    pub discord_voice: bool,
    /// Local PAC/CONNECT proxy for Meta edge IP blocks (WhatsApp/Instagram).
    /// The proxy server may already be running in standby; this flag controls
    /// whether Manka is allowed to publish/activate its PAC in Windows.
    #[serde(default = "default_true")]
    pub meta_pac_enabled: bool,
    /// Which Meta services the PAC routes through the local proxy. The master
    /// switch above still controls whether the PAC is published at all.
    #[serde(default = "default_true")]
    pub meta_pac_whatsapp: bool,
    #[serde(default = "default_true")]
    pub meta_pac_instagram: bool,
    /// Clean DoH resolution for Meta Horizon Link's native runtime and UI
    /// (`oculus.com`, `meta.com`, `facebook.com` and their CDN names). The
    /// provider returns NXDOMAIN/CNAME-only answers for these subdomains even
    /// when public Meta edges are reachable. This is independent of the PAC
    /// switch: it redirects only Manka-owned NRPT namespaces to a private
    /// loopback resolver and never edits adapter DNS or the hosts file.
    #[serde(default = "default_true")]
    pub meta_horizon_dns: bool,
    /// off | tcp | udp | all. Widens WinDivert capture to the high game
    /// ports and adds the matching desync profile. Off by default: a wide
    /// UDP filter can interfere with games that do not need help.
    #[serde(default = "default_game_off")]
    pub game_filter_mode: String,
    #[serde(default = "default_game_ports")]
    pub game_filter_tcp: String,
    #[serde(default = "default_game_ports")]
    pub game_filter_udp: String,
    /// Apply the extra IP-list profiles (`--ipset`) for resources that are
    /// blocked by address rather than by domain.
    #[serde(default)]
    pub ipset_enabled: bool,
    /// Automation rules: turn the bypass on while one of these programs is
    /// running and restore the previous state afterwards.
    #[serde(default)]
    pub app_rules_enabled: bool,
    #[serde(default)]
    pub app_rules: Vec<AppRule>,
    pub autostart: bool,
    pub start_minimized: bool,
    /// "list" — обход только для доменов из manka-hostlist.txt (+ внешних
    /// списков); "all" — десинк применяется ко всему TLS/HTTP-трафику.
    pub bypass_scope: String,

    // ---- Telegram proxy
    pub tgws_enabled: bool,
    pub tgws_port: u16,
    pub tgws_secret: String,
    pub tgws_pool_size: u32,
    pub tgws_buf_kb: u32,
    pub tgws_cloudflare: bool,
    /// Comma/space/newline separated `DC:IP` entries.
    pub tgws_dc_ips: String,
    pub tgws_extra: String,

    // ---- ByeDPI (local SOCKS5 engine)
    /// Local SOCKS5 port of ciadpi.exe. Probes and the user's apps connect to
    /// `socks5h://127.0.0.1:<port>`.
    #[serde(default = "default_byedpi_port")]
    pub byedpi_port: u16,

    // ---- WARP split tunnel (selected sites/apps through WARP)
    /// Include-mode split: only these services/custom hosts go through WARP.
    #[serde(default)]
    pub warp_split_enabled: bool,
    #[serde(default)]
    pub warp_split_services: Vec<String>,
    #[serde(default)]
    pub warp_split_custom_hosts: Vec<String>,
    /// Entries Manka added to the WARP lists. Kept so disabling the feature
    /// removes only our entries and never the user's own split-tunnel rules.
    #[serde(default)]
    pub warp_split_managed_hosts: Vec<String>,
    #[serde(default)]
    pub warp_split_managed_ips: Vec<String>,
    /// Recent Discord media servers; the client uses a different IP per call.
    #[serde(default)]
    pub warp_split_voice_ips: Vec<String>,

    // ---- legacy system DNS restores (feature removed; kept for migration)
    /// Adapter DNS captured by old versions; restored and then cleared on
    /// upgrade, uninstall, or service start. New installs never populate it.
    #[serde(default)]
    pub dns_backup: Option<DnsBackup>,
    /// IPv6 policy last applied by old versions (`default` when untouched).
    #[serde(default = "default_ipv6_mode")]
    pub ipv6_mode: String,
    /// `DisabledComponents` value captured before Manka changed it.
    #[serde(default)]
    pub ipv6_backup: Option<u32>,

    // ---- AI Smart DNS (separate loopback resolver + NRPT, independent of global DNS)
    #[serde(default)]
    pub ai_enabled: bool,
    #[serde(default = "default_ai_services")]
    pub ai_services: Vec<String>,
    #[serde(default)]
    pub ai_overrides: BTreeMap<String, String>,
    #[serde(default = "default_true")]
    pub ai_auto_check: bool,
    /// Mirror of the last check result. The canonical report also lives in
    /// `user/ai/state.json` so MankaHubd can auto-heal while the GUI is closed.
    #[serde(default)]
    pub ai_state: crate::ai::AiState,
    #[serde(default)]
    pub ai_custom_name: String,
    #[serde(default)]
    pub ai_custom_doh: String,
    /// Last validated remote catalog copies (raw JSON); sanitized again on every use.
    #[serde(default)]
    pub ai_catalog_services: String,
    #[serde(default)]
    pub ai_catalog_providers: String,
    #[serde(default)]
    #[ts(type = "number")]
    pub ai_catalog_updated: i64,

    // ---- diagnostics / autoselect
    pub targets: Vec<String>,
    pub custom_targets: String,
    /// Services saved from the "add your own site" flow. They become tabs in
    /// the combined autoselect/strategies screen and can be probed on their own
    /// without switching the global target selection.
    #[serde(default)]
    pub custom_services: Vec<CustomService>,
    pub autoselect_full: bool,
    pub autoselect_include_store: bool,
    pub autoselect_requests: u32,
    pub autoselect_timeout: u32,
    pub autoselect_stop_after_perfect: u32,
    pub autoselect_targets: Vec<String>,
    #[ts(type = "number")]
    pub last_check: i64,
    #[ts(type = "number")]
    pub last_check_rate: i64,

    // ---- per-network strategy memory
    /// Key of the network the app is running on right now (see `network.rs`).
    pub network_key: String,
    /// Verified strategies per network: a home strategy must not be reused at
    /// the office, where the DPI and block lists are different.
    pub network_profiles: BTreeMap<String, NetworkProfile>,
    /// Service tab id -> composite profile assigned to it.
    #[serde(default)]
    pub service_profiles: BTreeMap<String, ServiceProfile>,

    // ---- watchdog (self-healing)
    pub watchdog_enabled: bool,
    pub watchdog_interval_min: u32,
    /// true — при деградации сразу запускать переподбор и применять лучшую
    /// стратегию; false — только уведомлять.
    pub watchdog_auto_fix: bool,
    #[ts(type = "number")]
    pub last_watchdog_check: i64,
    /// Сколько проверок подряд показали деградацию. Авто-починка запускается
    /// только после нескольких подряд — одиночный сетевой флап не должен
    /// перекраивать конфигурацию.
    pub watchdog_fail_streak: u32,
    /// Когда в последний раз запускалась авто-починка (cooldown).
    #[ts(type = "number")]
    pub last_watchdog_fix: i64,
    /// Момент контрольной проверки после применения новой стратегии (0 — нет).
    #[ts(type = "number")]
    pub watchdog_recheck_at: i64,
    /// Стратегия, на которую откатываемся, если новая не пройдёт проверку.
    pub watchdog_prev_strategy: String,
    /// Стратегия, применённая авто-починкой (откат только если активна она).
    pub watchdog_applied_strategy: String,
    /// Последняя стратегия, подтверждённая успешной проверкой сторожа.
    pub last_known_good: String,

    // ---- external domain lists
    pub lists_auto_update: bool,
    pub lists_update_interval_hours: u32,
    /// Дополнительные https-источники списков доменов (по одному на строку).
    pub lists_sources: String,
    #[ts(type = "number")]
    pub last_lists_update: i64,

    // ---- updates and UI
    pub update_interval_hours: u32,
    #[ts(type = "number")]
    pub last_update_check: i64,
    /// GitHub repository for app self-updates, `owner/repo`.
    pub update_repo: String,
    pub auto_update_check: bool,
    pub app_update_interval_hours: u32,
    #[ts(type = "number")]
    pub last_app_update_check: i64,
    pub debug_logs: bool,
    pub language: String,
    pub theme: String,
    pub close_to_tray: bool,
    /// false until the first-run wizard is finished (or skipped). While false
    /// the main window is always shown and the wizard overlay is up. Existing
    /// installations are auto-marked completed at startup when the engine is
    /// already present.
    pub setup_completed: bool,
    /// Settings schema. Missing in pre-0.5.1 files; field-level default 0
    /// distinguishes an upgrade from a fresh install (whose Default is 1).
    #[serde(default)]
    pub settings_version: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: false,
            engine: Engine::Zapret2,
            active: BTreeMap::new(),
            option_value: BTreeMap::new(),
            flag_value: BTreeMap::new(),
            fake_sni: "www.google.com".into(),
            block_quic: true,
            discord_voice: true,
            meta_pac_enabled: true,
            meta_pac_whatsapp: true,
            meta_pac_instagram: true,
            meta_horizon_dns: true,
            game_filter_mode: "off".into(),
            game_filter_tcp: default_game_ports(),
            game_filter_udp: default_game_ports(),
            ipset_enabled: false,
            app_rules_enabled: false,
            app_rules: Vec::new(),
            autostart: false,
            start_minimized: true,
            bypass_scope: default_scope(),

            tgws_enabled: false,
            tgws_port: default_port(),
            tgws_secret: default_secret(),
            tgws_pool_size: default_pool(),
            tgws_buf_kb: default_buf_kb(),
            tgws_cloudflare: true,
            tgws_dc_ips: String::new(),
            tgws_extra: String::new(),
            byedpi_port: default_byedpi_port(),

            warp_split_enabled: false,
            warp_split_services: Vec::new(),
            warp_split_custom_hosts: Vec::new(),
            warp_split_managed_hosts: Vec::new(),
            warp_split_managed_ips: Vec::new(),
            warp_split_voice_ips: Vec::new(),

            dns_backup: None,
            ipv6_mode: "default".into(),
            ipv6_backup: None,

            ai_enabled: false,
            ai_services: default_ai_services(),
            ai_overrides: BTreeMap::new(),
            ai_auto_check: true,
            ai_state: crate::ai::AiState::default(),
            ai_custom_name: String::new(),
            ai_custom_doh: String::new(),
            ai_catalog_services: String::new(),
            ai_catalog_providers: String::new(),
            ai_catalog_updated: 0,

            targets: default_targets(),
            custom_targets: String::new(),
            custom_services: Vec::new(),
            autoselect_full: false,
            autoselect_include_store: true,
            autoselect_requests: default_requests(),
            autoselect_timeout: default_timeout(),
            autoselect_stop_after_perfect: default_perfect(),
            autoselect_targets: default_targets(),
            last_check: 0,
            last_check_rate: -1,

            network_key: String::new(),
            network_profiles: BTreeMap::new(),
            service_profiles: BTreeMap::new(),

            watchdog_enabled: true,
            watchdog_interval_min: default_watchdog_interval(),
            watchdog_auto_fix: true,
            last_watchdog_check: 0,
            watchdog_fail_streak: 0,
            last_watchdog_fix: 0,
            watchdog_recheck_at: 0,
            watchdog_prev_strategy: String::new(),
            watchdog_applied_strategy: String::new(),
            last_known_good: String::new(),

            lists_auto_update: false,
            lists_update_interval_hours: 24,
            lists_sources: String::new(),
            last_lists_update: 0,

            update_interval_hours: default_interval(),
            last_update_check: 0,
            update_repo: "ivalushin0/Manka-UI".into(),
            auto_update_check: true,
            app_update_interval_hours: 24,
            last_app_update_check: 0,
            debug_logs: false,
            language: default_language(),
            theme: default_theme(),
            close_to_tray: true,
            setup_completed: false,
            settings_version: SETTINGS_SCHEMA,
        }
    }
}

/// Pending manual decision after settings could not be parsed or read.
/// While present, persistence is blocked and the original file is untouched.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq, ts_rs::TS)]
#[ts(export, export_to = "../../../app/src/lib/generated/")]
pub struct SettingsRecovery {
    pub backup_path: Option<String>,
    pub error: String,
}

pub struct LoadedSettings {
    pub settings: Settings,
    pub recovery: Option<SettingsRecovery>,
}

fn backup_file(paths: &Paths) -> std::path::PathBuf {
    let mut name = paths.settings_file().into_os_string();
    name.push(".bak");
    std::path::PathBuf::from(name)
}

/// Bump when `Settings::migrate` needs to run for the new build.
const SETTINGS_SCHEMA: u32 = 1;

/// Old builds shipped a narrow target set. An existing settings file that
/// still uses it should get the new "all except Telegram" default; a custom
/// selection is left alone.
fn is_legacy_target_set(ids: &[String]) -> bool {
    !ids.is_empty()
        && ids
            .iter()
            .all(|id| matches!(id.as_str(), "youtube" | "discord" | "general"))
}

impl Settings {
    /// Validation applied by the LocalSystem service (and the direct engine
    /// path) before launching a child process. Settings now live in a
    /// user-writable folder, so anything that turns into a command-line
    /// argument must be checked as untrusted input.
    pub fn validate_for_service(&self) -> Result<(), String> {
        let sni = self.fake_sni.trim().trim_end_matches('.');
        if sni.is_empty()
            || sni.len() > 253
            || !sni.contains('.')
            || !sni
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.')
        {
            return Err(
                "Некорректный fake_sni: ожидается домен без пробелов и дополнительных аргументов"
                    .into(),
            );
        }
        if !self.tgws_secret.trim().is_empty()
            && !self.tgws_secret.chars().all(|c| c.is_ascii_hexdigit())
        {
            return Err("Некорректный secret Telegram-прокси: ожидается hex".into());
        }
        if !(1024..=65535).contains(&self.byedpi_port) {
            return Err("Порт ByeDPI должен быть в диапазоне 1024–65535".into());
        }
        for token in self.tgws_extra.split_whitespace() {
            let lower = token.to_ascii_lowercase();
            if lower.starts_with("--host")
                || lower.starts_with("--port")
                || lower.starts_with("--secret")
            {
                return Err(format!(
                    "tgws_extra не может переопределять {token} при работе из службы"
                ));
            }
            if token.contains(['"', '\'', '\n', '\r']) {
                return Err("Некорректный tgws_extra".into());
            }
        }
        Ok(())
    }

    /// Load settings and report a parse/read failure separately. A corrupt
    /// file is copied for recovery, but stays in place and is never overwritten
    /// with defaults until the user explicitly chooses what to do.
    pub fn load(paths: &Paths) -> LoadedSettings {
        Self::load_inner(paths, true)
    }

    /// Read settings without writing the file.
    ///
    /// The LocalSystem service uses this: the GUI stays the only writer of
    /// `settings.json`, so a schema migration started by two processes cannot
    /// race a normal GUI save.
    pub fn load_read_only(paths: &Paths) -> Self {
        Self::load_inner(paths, false).settings
    }

    fn load_inner(paths: &Paths, persist_migration: bool) -> LoadedSettings {
        let file = paths.settings_file();
        if file.exists() {
            match std::fs::read_to_string(&file) {
                Ok(text) => match serde_json::from_str::<Settings>(&text) {
                    Ok(mut settings) => {
                        if settings.migrate() && persist_migration {
                            let _ = settings.save(paths);
                        }
                        return LoadedSettings {
                            settings,
                            recovery: None,
                        };
                    }
                    Err(e) => {
                        let error = e.to_string();
                        if persist_migration {
                            let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
                            let mut backup = file.with_extension(format!("corrupt-{stamp}.json"));
                            let mut n = 1u32;
                            while backup.exists() {
                                backup = file.with_extension(format!("corrupt-{stamp}-{n}.json"));
                                n += 1;
                            }
                            let copied = std::fs::copy(&file, &backup).is_ok();
                            // The timestamped copy is evidence only: it is the
                            // corrupt bytes. Offer an actual restore only when
                            // the rolling last-good copy parses cleanly.
                            let last_good = backup_file(paths);
                            let restorable = std::fs::read_to_string(&last_good)
                                .ok()
                                .and_then(|text| serde_json::from_str::<Settings>(&text).ok())
                                .is_some();
                            crate::util::append_log(
                                &paths.logs().join("app.log"),
                                &format!(
                                    "settings.json не разобран ({error}); исходный файл сохранён, ожидается восстановление{}",
                                    if copied {
                                        format!(" (копия {})", backup.display())
                                    } else {
                                        String::new()
                                    }
                                ),
                            );
                            return LoadedSettings {
                                settings: Self::default(),
                                recovery: Some(SettingsRecovery {
                                    backup_path: restorable
                                        .then(|| last_good.to_string_lossy().to_string()),
                                    error,
                                }),
                            };
                        }
                    }
                },
                Err(e) => {
                    let error = e.to_string();
                    if persist_migration {
                        crate::util::append_log(
                            &paths.logs().join("app.log"),
                            &format!("settings.json не прочитан: {error}"),
                        );
                        return LoadedSettings {
                            settings: Self::default(),
                            recovery: Some(SettingsRecovery {
                                backup_path: None,
                                error,
                            }),
                        };
                    }
                }
            }
        }
        LoadedSettings {
            settings: Self::default(),
            recovery: None,
        }
    }

    pub fn save(&self, paths: &Paths) -> std::io::Result<()> {
        let file = paths.settings_file();
        let text = serde_json::to_vec_pretty(self).map_err(std::io::Error::other)?;
        // Keep the previous known-good file as `settings.json.bak`. Recovery
        // stays explicit: a corrupted current file is never auto-replaced.
        if let Ok(previous) = std::fs::read(&file) {
            if previous != text && serde_json::from_slice::<Settings>(&previous).is_ok() {
                let _ = crate::util::atomic_write(&backup_file(paths), &previous);
            }
        }
        crate::util::write_json(&file, self)
    }

    /// Apply one-time migrations and keep the legacy `autoselect_targets`
    /// field in sync with `targets`. There is one target list in the UI now:
    /// the watchdog and autoselect must not measure different groups.
    pub fn migrate(&mut self) -> bool {
        let mut changed = false;
        if self.settings_version < SETTINGS_SCHEMA {
            if self.targets.is_empty() || is_legacy_target_set(&self.targets) {
                self.targets = default_targets();
            }
            if self.autoselect_targets.is_empty() || is_legacy_target_set(&self.autoselect_targets)
            {
                self.autoselect_targets = self.targets.clone();
            }
            self.settings_version = SETTINGS_SCHEMA;
            changed = true;
        }
        if self.autoselect_targets != self.targets {
            self.autoselect_targets = self.targets.clone();
            changed = true;
        }
        changed
    }

    /// Local SOCKS5 URL used by probes when ByeDPI is the active engine.
    pub fn byedpi_socks_url(&self) -> String {
        format!("socks5h://127.0.0.1:{}", self.byedpi_port)
    }

    pub fn active_strategy(&self, engine: Engine) -> Option<&String> {
        self.active.get(engine.id())
    }

    pub fn set_active(&mut self, engine: Engine, id: impl Into<String>) {
        self.active.insert(engine.id().to_string(), id.into());
    }

    pub fn option(&self, strategy_id: &str, variable: &str) -> Option<usize> {
        self.option_value
            .get(&format!("{strategy_id}::{variable}"))
            .copied()
            .filter(|v| *v >= 0)
            .map(|v| v as usize)
    }

    pub fn set_option(&mut self, strategy_id: &str, variable: &str, index: i64) {
        self.option_value
            .insert(format!("{strategy_id}::{variable}"), index);
    }

    pub fn flag(&self, strategy_id: &str, key: &str, default: bool) -> bool {
        self.flag_value
            .get(&format!("{strategy_id}::{key}"))
            .copied()
            .unwrap_or(default)
    }

    pub fn set_flag(&mut self, strategy_id: &str, key: &str, value: bool) {
        self.flag_value
            .insert(format!("{strategy_id}::{key}"), value);
    }

    /// The user's own URLs (one per line, `#` comments allowed).
    pub fn custom_target_urls(&self) -> Vec<String> {
        let mut out = Vec::new();
        for line in self.custom_targets.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let url = if line.starts_with("http://") || line.starts_with("https://") {
                line.to_string()
            } else {
                format!("https://{line}/")
            };
            out.push(url);
        }
        out
    }

    /// Selected targets plus the user's own URLs.
    pub fn all_targets(&self) -> Vec<String> {
        let mut out = crate::group_urls(&self.targets);
        out.extend(self.custom_target_urls());
        out.sort();
        out.dedup();
        out
    }

    /// Verified strategy for a network, if one was recorded before.
    pub fn profile_for(&self, key: &str) -> Option<&NetworkProfile> {
        if !crate::network::is_usable(key) {
            return None;
        }
        self.network_profiles.get(key)
    }

    /// Remember a strategy for the network the app is running on. No-op when
    /// the network was not identified, so a guess never overwrites a profile.
    pub fn remember_network_strategy(
        &mut self,
        strategy_id: &str,
        strategy_name: &str,
        engine: Engine,
        percent: u32,
    ) {
        if !crate::network::is_usable(&self.network_key) {
            return;
        }
        self.network_profiles.insert(
            self.network_key.clone(),
            NetworkProfile {
                label: crate::network::label(&self.network_key),
                engine: engine.id().to_string(),
                strategy_id: strategy_id.to_string(),
                strategy_name: strategy_name.to_string(),
                percent,
                updated_at: crate::util::now_ms(),
            },
        );
    }
}

/// Create `lists/manka-exclude.txt` once. Banks, government services, Russian
/// CDNs and AI services do not need bypass and can break when TLS is altered.
const DEFAULT_EXCLUDE: &str = include_str!("../assets/manka-exclude.txt");
/// Hosts that should be desynced. The rest of the traffic is left untouched.
const DEFAULT_HOSTLIST: &str = include_str!("../assets/manka-hostlist.txt");

pub fn ensure_exclude_list(paths: &Paths) -> std::io::Result<()> {
    let file = paths.exclude_list();
    if !file.exists() {
        return std::fs::write(file, DEFAULT_EXCLUDE);
    }
    // Keep critical exceptions even in an existing, user-edited list. Google
    // sign-in breaks when its static assets are desynced; these hosts work
    // without bypass on the target networks.
    const REQUIRED: &[&str] = &[
        "accounts.google.com",
        "myaccount.google.com",
        "ssl.gstatic.com",
        "www.gstatic.com",
        "fonts.googleapis.com",
        "fonts.gstatic.com",
        "google.ru",
        // Support/creator pages that are not blocked and must not be altered.
        "zendesk.com",
        "ko-fi.com",
        "buymeacoffee.com",
        "5ka.ru",
    ];
    // Hosts that older builds forced into the exclusion list but that are in
    // fact blocked by providers. `accounts.youtube.com` finishes the YouTube
    // sign-in handshake: excluding it leaves the request hanging, so it must
    // be bypassed like `youtube.com`. Strip it from existing user lists.
    const OBSOLETE: &[&str] = &["accounts.youtube.com"];

    let text = std::fs::read_to_string(&file)?;
    let mut changed = false;
    let mut kept: Vec<&str> = Vec::new();
    for line in text.lines() {
        let key = line.trim().trim_start_matches('^').to_lowercase();
        if OBSOLETE.iter().any(|o| *o == key) {
            changed = true;
            continue;
        }
        kept.push(line);
    }
    let existing: std::collections::HashSet<String> = kept
        .iter()
        .map(|l| l.trim().trim_start_matches('^').to_lowercase())
        .collect();
    // Upgrades must actually reach existing installations. Before this merge
    // the exclusion list was created once and never extended, so a critical
    // fix such as "accounts.youtube.com must be bypassed" stayed missing on
    // every machine that had already run Manka.
    let defaults = DEFAULT_EXCLUDE.lines().filter_map(|line| {
        let line = line.trim();
        let key = line.trim_start_matches('^').to_lowercase();
        if line.is_empty()
            || line.starts_with('#')
            || line.starts_with('!')
            || OBSOLETE.iter().any(|o| *o == key)
        {
            None
        } else {
            Some(line)
        }
    });
    let mut missing: Vec<&str> = REQUIRED
        .iter()
        .copied()
        .filter(|d| !existing.contains(*d))
        .collect();
    for entry in defaults {
        let key = entry.trim_start_matches('^').to_lowercase();
        if !existing.contains(&key) && !missing.contains(&entry) {
            missing.push(entry);
        }
    }
    if !missing.is_empty() {
        changed = true;
        kept.extend(missing.iter().copied());
    }
    if !changed {
        return Ok(());
    }
    let mut body = kept.join("\n");
    if !body.is_empty() {
        body.push('\n');
    }
    crate::util::atomic_write(&file, body.as_bytes())
}

/// Create `lists/manka-hostlist.txt` once. Contains the resources that are
/// actually blocked and therefore require the DPI bypass.
pub fn ensure_hostlist(paths: &Paths) -> std::io::Result<()> {
    let file = paths.hostlist_file();
    if !file.exists() {
        return std::fs::write(file, DEFAULT_HOSTLIST);
    }
    // Merge newly added built-in domains into an existing list. The 0.4.2 fix
    // for YouTube sign-in added `accounts.youtube.com` here; without a merge
    // every existing installation kept the old file and stayed broken.
    let text = std::fs::read_to_string(&file)?;
    let existing: std::collections::HashSet<String> = text
        .lines()
        .map(|l| l.trim().trim_start_matches('^').to_lowercase())
        .collect();
    let missing: Vec<&str> = DEFAULT_HOSTLIST
        .lines()
        .filter_map(|line| {
            let line = line.trim();
            let key = line.trim_start_matches('^').to_lowercase();
            if line.is_empty()
                || line.starts_with('#')
                || line.starts_with('!')
                || existing.contains(&key)
            {
                None
            } else {
                Some(line)
            }
        })
        .collect();
    if missing.is_empty() {
        return Ok(());
    }
    let mut body = text.trim_end().to_string();
    if !body.is_empty() {
        body.push('\n');
    }
    for domain in missing {
        body.push_str(domain);
        body.push('\n');
    }
    crate::util::atomic_write(&file, body.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exclude_list_drops_accounts_youtube() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new(dir.path());
        std::fs::create_dir_all(paths.lists()).unwrap();
        std::fs::write(
            paths.exclude_list(),
            "youtube.com\naccounts.youtube.com\n# kept\n",
        )
        .unwrap();

        ensure_exclude_list(&paths).unwrap();

        let text = std::fs::read_to_string(paths.exclude_list()).unwrap();
        assert!(!text.lines().any(|l| l.trim() == "accounts.youtube.com"));
        assert!(text.contains("accounts.google.com"));
        assert!(text.contains("# kept"));
    }

    #[test]
    fn hostlist_merge_adds_domains_from_newer_builds() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new(dir.path());
        std::fs::create_dir_all(paths.lists()).unwrap();
        std::fs::write(paths.hostlist_file(), "youtube.com\ncustom.example\n").unwrap();

        ensure_hostlist(&paths).unwrap();

        let text = std::fs::read_to_string(paths.hostlist_file()).unwrap();
        // A domain added by a newer build reaches an existing installation.
        assert!(text.lines().any(|l| l.trim() == "accounts.youtube.com"));
        // User entries are preserved and not duplicated.
        assert!(text.lines().any(|l| l.trim() == "custom.example"));
        assert_eq!(
            text.lines().filter(|l| l.trim() == "youtube.com").count(),
            1
        );
    }

    #[test]
    fn default_targets_cover_all_groups_except_telegram() {
        let s = Settings::default();
        assert!(s.targets.contains(&"youtube".into()));
        assert!(s.targets.contains(&"discord".into()));
        assert!(s.targets.contains(&"instagram".into()));
        assert!(s.targets.contains(&"facebook".into()));
        assert!(s.targets.contains(&"tiktok".into()));
        assert!(s.targets.contains(&"cdn".into()));
        assert!(!s.targets.contains(&"telegram".into()));
        assert_eq!(s.targets, s.autoselect_targets);
    }

    #[test]
    fn missing_schema_deserializes_as_old() {
        let mut value = serde_json::to_value(Settings::default()).unwrap();
        value.as_object_mut().unwrap().remove("settings_version");
        let s: Settings = serde_json::from_value(value).unwrap();
        assert_eq!(s.settings_version, 0);
    }

    #[test]
    fn migration_expands_legacy_target_subset() {
        let mut s = Settings {
            settings_version: 0,
            targets: vec!["youtube".into(), "discord".into()],
            autoselect_targets: vec!["youtube".into(), "discord".into()],
            ..Default::default()
        };
        assert!(s.migrate());
        assert!(s.targets.contains(&"tiktok".into()));
        assert!(!s.targets.contains(&"telegram".into()));
        assert_eq!(s.targets, s.autoselect_targets);
        assert_eq!(s.settings_version, SETTINGS_SCHEMA);
        // A second run is a no-op.
        assert!(!s.migrate());
    }

    #[test]
    fn migration_keeps_custom_target_selection() {
        let mut s = Settings {
            settings_version: 0,
            targets: vec!["youtube".into(), "tiktok".into()],
            ..Default::default()
        };
        s.migrate();
        assert_eq!(s.targets, vec!["youtube", "tiktok"]);
        assert_eq!(s.autoselect_targets, s.targets);
    }

    #[test]
    fn corrupt_settings_are_preserved_for_explicit_recovery() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new(dir.path());
        paths.ensure().unwrap();
        // First save writes the file. Second save with different content
        // leaves the previous valid version in settings.json.bak.
        Settings::default().save(&paths).unwrap();
        let newer = Settings {
            enabled: true,
            ..Settings::default()
        };
        newer.save(&paths).unwrap();

        let original = b"{\"enabled\":true,\"broken\":";
        std::fs::write(paths.settings_file(), original).unwrap();
        let loaded = Settings::load(&paths);
        let recovery = loaded.recovery.expect("parse error must be reported");
        assert!(!loaded.settings.enabled);
        assert_eq!(std::fs::read(paths.settings_file()).unwrap(), original);
        let backup = recovery
            .backup_path
            .expect("last-good backup should be offered");
        let restored: Settings = serde_json::from_slice(&std::fs::read(&backup).unwrap()).unwrap();
        assert!(!restored.enabled, "backup is the previous valid version");
        assert!(!Settings::load_read_only(&paths).enabled);

        // A corrupt file without any last-good copy must not advertise a
        // restore path pointing at its own corrupt bytes.
        let dir2 = tempfile::tempdir().unwrap();
        let paths2 = Paths::new(dir2.path());
        paths2.ensure().unwrap();
        std::fs::write(paths2.settings_file(), original).unwrap();
        let loaded2 = Settings::load(&paths2);
        assert!(loaded2.recovery.unwrap().backup_path.is_none());
    }

    #[test]
    fn meta_horizon_dns_defaults_on_for_existing_settings() {
        let mut value = serde_json::to_value(Settings::default()).unwrap();
        value.as_object_mut().unwrap().remove("meta_horizon_dns");
        let old: Settings = serde_json::from_value(value).unwrap();
        assert!(old.meta_horizon_dns);
        let mut off = serde_json::to_value(Settings::default()).unwrap();
        off["meta_horizon_dns"] = serde_json::json!(false);
        let explicit: Settings = serde_json::from_value(off).unwrap();
        assert!(!explicit.meta_horizon_dns);
    }

    #[test]
    fn network_profiles_remember_strategy_per_network() {
        let mut s = Settings {
            network_key: "ethernet|192.168.1.1|aa".into(),
            ..Default::default()
        };
        s.remember_network_strategy("auto-1", "strategy one", Engine::Zapret2, 91);
        let p = s.profile_for("ethernet|192.168.1.1|aa").unwrap();
        assert_eq!(p.strategy_id, "auto-1");
        assert_eq!(p.percent, 91);

        // Unknown networks never get a profile.
        s.network_key = crate::network::UNKNOWN.into();
        s.remember_network_strategy("auto-2", "strategy two", Engine::Zapret2, 50);
        assert!(s.profile_for(crate::network::UNKNOWN).is_none());
    }
}
