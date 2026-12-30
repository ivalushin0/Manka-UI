//! «Доктор» — диагностика в один клик.
//!
//! Собирает состояние системы, которое в аналогичных проектах составляет 90%
//! issues («не работает», «антивирус ругается», «после обновления сломалось»):
//! права, конфликтующие обходы, драйвер WinDivert, целостность бинарников,
//! занятые порты, автозапуск, облачные папки. Умеет экспортировать всё в zip
//! для прикрепления к issue.

use std::fmt::Write as _;
use std::io::Write as _;
use std::path::PathBuf;

use serde::Serialize;

use crate::paths::Paths;
use crate::settings::Settings;
use crate::util;

#[derive(Serialize, Clone, Debug, ts_rs::TS)]
#[ts(export, export_to = "../../../app/src/lib/generated/")]
pub struct DoctorCheck {
    pub id: String,
    pub title: String,
    /// "ok" | "warn" | "fail"
    pub status: String,
    pub detail: String,
}

#[derive(Serialize, Clone, Debug, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../app/src/lib/generated/")]
pub struct DoctorReport {
    pub checks: Vec<DoctorCheck>,
    #[ts(type = "number")]
    pub generated_at: i64,
    pub ok: u32,
    pub warn: u32,
    pub fail: u32,
}

impl DoctorReport {
    fn push(&mut self, id: &str, title: &str, status: &str, detail: impl Into<String>) {
        match status {
            "ok" => self.ok += 1,
            "warn" => self.warn += 1,
            _ => self.fail += 1,
        }
        self.checks.push(DoctorCheck {
            id: id.into(),
            title: title.into(),
            status: status.into(),
            detail: detail.into(),
        });
    }

    pub fn to_text(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(
            out,
            "Manka Doctor — {} (ok: {}, warn: {}, fail: {})",
            chrono::Local::now().format("%Y-%m-%d %H:%M:%S"),
            self.ok,
            self.warn,
            self.fail
        );
        for c in &self.checks {
            let _ = writeln!(
                out,
                "[{:<4}] {}: {}",
                c.status.to_uppercase(),
                c.title,
                c.detail
            );
        }
        out
    }
}

/// DPI-инструменты, которые перехватывают тот же трафик и конфликтуют с Manka.
/// Единый список живёт в `conflicts` (там же сканер для мастера установки).
use crate::conflicts::CONFLICTING;

fn cloud_sync_path(path: &str) -> Option<&'static str> {
    let p = path.to_lowercase();
    for (needle, name) in [
        ("onedrive", "OneDrive"),
        ("dropbox", "Dropbox"),
        ("google drive", "Google Drive"),
        ("googledrive", "Google Drive"),
        ("yandexdisk", "Яндекс.Диск"),
        ("yandex disk", "Яндекс.Диск"),
        ("pcloud", "pCloud"),
        ("nextcloud", "Nextcloud"),
    ] {
        if p.contains(needle) {
            return Some(name);
        }
    }
    None
}

/// Enabled Chrome extensions with the `proxy` permission override the system
/// proxy, including Manka's local PAC. They are a common reason for "Manka says
/// everything is fine, but this one site still fails".
fn enabled_chrome_proxy_extensions() -> Vec<String> {
    let Some(local) = std::env::var_os("LOCALAPPDATA") else {
        return Vec::new();
    };
    let root = PathBuf::from(local)
        .join("Google")
        .join("Chrome")
        .join("User Data");
    let Ok(entries) = std::fs::read_dir(&root) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let profile = entry.file_name().to_string_lossy().to_string();
        if profile != "Default" && !profile.starts_with("Profile ") {
            continue;
        }
        let Ok(text) = std::fs::read_to_string(entry.path().join("Secure Preferences")) else {
            continue;
        };
        let Ok(json) = serde_json::from_str::<serde_json::Value>(&text) else {
            continue;
        };
        let Some(settings) = json
            .pointer("/extensions/settings")
            .and_then(|v| v.as_object())
        else {
            continue;
        };
        for value in settings.values() {
            let disabled = value
                .get("disable_reasons")
                .and_then(|v| v.as_array())
                .map(|a| !a.is_empty())
                .unwrap_or(false);
            if disabled {
                continue;
            }
            let has_proxy = value
                .pointer("/manifest/permissions")
                .and_then(|v| v.as_array())
                .map(|a| a.iter().any(|p| p.as_str() == Some("proxy")))
                .unwrap_or(false);
            if !has_proxy {
                continue;
            }
            let name = value
                .pointer("/manifest/name")
                .and_then(|v| v.as_str())
                .unwrap_or("?");
            out.push(format!("{name} [{profile}]"));
        }
    }
    out.sort();
    out.dedup();
    out
}

/// Whether Windows actually has an IPv6 default route. Without it, the AAAA
/// lookup simply means IPv6 is off (or the adapter has no IPv6 gateway), not
/// that the provider blackholes a working address. Warning in that case would
/// punish users who disabled IPv6 on purpose.
fn has_ipv6_default_route() -> bool {
    let Ok(out) = util::hidden_command("netsh")
        .args(["interface", "ipv6", "show", "route"])
        .output()
    else {
        return false;
    };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .any(|line| line.split_whitespace().any(|part| part == "::/0"))
}

/// Windows prefers IPv6, but a provider can announce an AAAA record and
/// blackhole the route. Apps then stall on IPv6 while IPv4 works, and every
/// strategy looks broken. Report only the clear split: a configured IPv6
/// default route, IPv6 TCP failing, and IPv4 TCP to the same host connecting.
fn ipv6_blackholed() -> bool {
    use std::net::{TcpStream, ToSocketAddrs};

    if !has_ipv6_default_route() {
        return false;
    }
    let Ok(addrs) = ("www.youtube.com", 443).to_socket_addrs() else {
        return false;
    };
    let (v6, v4): (Vec<_>, Vec<_>) = addrs.partition(|a| a.is_ipv6());
    if v6.is_empty() || v4.is_empty() {
        return false;
    }
    let one = std::time::Duration::from_secs(2);
    let v6_ok = v6
        .iter()
        .take(2)
        .any(|a| TcpStream::connect_timeout(a, one).is_ok());
    if v6_ok {
        return false;
    }
    v4.iter()
        .take(2)
        .any(|a| TcpStream::connect_timeout(a, one).is_ok())
}

/// DNS that answers 0.0.0.0/127.0.0.1 for a blocked service makes every
/// strategy look broken: the TLS handshake never leaves the machine. Detect the
/// sinkhole instead of blaming the bypass.
fn dns_sinkhole() -> Option<String> {
    use std::net::ToSocketAddrs;

    for host in ["www.youtube.com", "discord.com"] {
        let Ok(addrs) = (host, 443).to_socket_addrs() else {
            continue;
        };
        for addr in addrs {
            let ip = addr.ip();
            if ip.is_unspecified() || ip.is_loopback() {
                return Some(format!("{host} → {ip}"));
            }
        }
    }
    None
}

/// Count configured DNS-over-HTTPS templates. `netsh dns show encryption`
/// lists templates per resolver, but Windows does not expose a single
/// "enabled" flag; reporting the templates is honest and still tells the user
/// whether DoH was ever configured.
fn doh_templates() -> Option<usize> {
    let out = util::hidden_command("netsh")
        .args(["dns", "show", "encryption"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    Some(text.matches("https://").count())
}

pub fn run(paths: &Paths, settings: &Settings) -> DoctorReport {
    run_with_service(paths, settings, false)
}

pub fn run_with_service(paths: &Paths, settings: &Settings, service_active: bool) -> DoctorReport {
    let mut r = DoctorReport {
        generated_at: util::now_ms(),
        ..Default::default()
    };

    // 1. права доступа / служба MankaHubd
    if service_active {
        r.push(
            "elevated",
            "Права доступа",
            "ok",
            "активна системная служба MankaHubd — права администратора для GUI не требуются",
        );
    } else if util::is_elevated() {
        r.push(
            "elevated",
            "Права администратора",
            "ok",
            "Manka запущена от имени администратора",
        );
    } else {
        r.push(
            "elevated",
            "Права администратора",
            "fail",
            "Manka запущена без службы MankaHubd и без прав администратора — WinDivert не сможет перехватывать трафик.",
        );
    }

    // 2. компоненты установлены
    match paths.engine_dir() {
        Some(dir) => {
            let version = crate::paths::read_current(paths, "zapret")
                .map(|c| c.version)
                .unwrap_or_else(|| "?".into());
            r.push(
                "engine",
                "Движок Zapret",
                "ok",
                format!("установлен ({version}), {}", dir.display()),
            );
        }
        None => r.push(
            "engine",
            "Движок Zapret",
            "fail",
            "не установлен — откройте «Компоненты» и установите Zapret 2",
        ),
    }

    // 3. целостность бинарников (не подменены после установки?)
    for check in crate::components::verify_installed(paths) {
        let status = match check.ok {
            Some(true) => "ok",
            Some(false) => "fail",
            None => "warn",
        };
        r.push(
            &format!("integrity-{}", check.id),
            "Целостность файлов",
            status,
            check.detail,
        );
    }

    // 4. конфликтующие процессы (чужие обходы и дубликаты)
    let components_root = paths.components().to_string_lossy().to_lowercase();
    let mut foreign: Vec<String> = Vec::new();
    let mut ours = 0u32;
    for (pid, name, path) in util::find_processes(CONFLICTING) {
        let ours_proc = !path.is_empty() && path.to_lowercase().starts_with(&components_root);
        if ours_proc {
            ours += 1;
        } else {
            foreign.push(format!("{name} (PID {pid})"));
        }
    }
    if foreign.is_empty() {
        r.push(
            "conflicts",
            "Конфликтующие программы",
            "ok",
            format!("чужих обходов не найдено; процессов Manka: {ours}"),
        );
    } else {
        r.push(
            "conflicts",
            "Конфликтующие программы",
            "warn",
            format!(
                "найдены другие DPI-инструменты: {}. Два перехватчика одновременно ломают друг друга — закройте лишние.",
                foreign.join(", ")
            ),
        );
    }

    // 4b. Browser proxy/VPN extensions override Manka's system PAC.
    let proxy_ext = enabled_chrome_proxy_extensions();
    if proxy_ext.is_empty() {
        r.push(
            "browser-proxy",
            "Прокси в браузере",
            "ok",
            "включённых прокси-расширений Chrome не найдено",
        );
    } else {
        r.push(
            "browser-proxy",
            "Прокси в браузере",
            "warn",
            format!(
                "в Chrome включены прокси/VPN-расширения: {}. Они перехватывают трафик и мешают Manka — отключите их в chrome://extensions.",
                proxy_ext.join(", ")
            ),
        );
    }

    // 4d. IPv6 route: a blackholed AAAA record makes every strategy red.
    if ipv6_blackholed() {
        r.push(
            "ipv6",
            "IPv6",
            "warn",
            "IPv6-адрес получен, но соединение по нему не устанавливается, а по IPv4 работает. Windows и приложения сначала пробуют IPv6 — отсюда «все стратегии красные» и зависания. Отключите IPv6 у активного адаптера: Win+R → ncpa.cpl → свойства → снимите «IP версии 6 (TCP/IPv6)», затем переподключитесь к сети.",
        );
    } else {
        r.push(
            "ipv6",
            "IPv6",
            "ok",
            "IPv6 либо не используется, либо отвечает",
        );
    }

    // 4e. Global scope: desyncing every TLS connection breaks protocols and
    // apps whose traffic is not in the curated list (ByeDPI #424: SSH, RDP,
    // banking apps). List scope is the safe default.
    if settings.bypass_scope == "all" {
        r.push(
            "scope",
            "Охват обхода",
            "warn",
            "включён режим «весь трафик»: обход применяется ко всем TLS/HTTP-соединениям, включая банки, SSH/RDP и игры. Если они перестали работать — верните «только список».",
        );
    } else {
        r.push(
            "scope",
            "Охват обхода",
            "ok",
            "обход применяется только к доменам из списка",
        );
    }

    // 4f. DNS sinkhole: the provider resolves blocked services to 0.0.0.0.
    match dns_sinkhole() {
        Some(detail) => r.push(
            "dns",
            "DNS",
            "warn",
            format!(
                "DNS возвращает непубличный адрес ({detail}) — провайдер подменяет ответы. С обходом DPI это не лечится: включите DNS-over-HTTPS в браузере/системе или смените DNS на 1.1.1.1 / 8.8.8.8."
            ),
        ),
        None => r.push("dns", "DNS", "ok", "DNS возвращает публичные адреса"),
    }

    // 4h. DoH templates: plain DNS is the most common silent failure mode when
    // the provider rewrites answers. Windows stores templates per resolver;
    // report how many exist instead of pretending there is one global switch.
    match doh_templates() {
        Some(0) => r.push(
            "doh",
            "DNS-over-HTTPS",
            "warn",
            "DoH-шаблоны не настроены. Если провайдер подменяет DNS, включите DoH в свойствах DNS-сервера (Windows 11) или в браузере.",
        ),
        Some(n) => r.push(
            "doh",
            "DNS-over-HTTPS",
            "ok",
            format!("настроено DoH-шаблонов: {n}; включение проверяется в свойствах DNS-сервера"),
        ),
        None => r.push(
            "doh",
            "DNS-over-HTTPS",
            "warn",
            "не удалось прочитать DoH-шаблоны (`netsh dns show encryption`); проверьте DNS вручную.",
        ),
    }

    // 5. драйвер WinDivert
    match util::service_state("windivert").or_else(|| util::service_state("windivert2")) {
        Some(state) => {
            // A driver running while no winws exists is stuck: it keeps its
            // .sys locked (component reinstall fails with os error 32) and
            // blocks a fresh engine start. Only a reboot releases it. Check
            // process existence regardless of path visibility: an elevated
            // winws2 hides its image path from a non-elevated Doctor query.
            let busy = !util::find_processes(&["winws.exe", "winws2.exe"]).is_empty();
            let (status, detail) = match state.as_str() {
                "RUNNING" if busy => ("ok", format!("состояние: {state}")),
                "RUNNING" => (
                    "warn",
                    "драйвер запущен, но обход не работает — похоже, завис после сбоя; перезагрузите ПК"
                        .to_string(),
                ),
                other => ("warn", format!("состояние: {other}")),
            };
            r.push("windivert", "Драйвер WinDivert", status, detail);
        }
        None => r.push(
            "windivert",
            "Драйвер WinDivert",
            "ok",
            "драйвер не загружен (появится при запуске обхода)",
        ),
    }

    // 5b. Base Filtering Engine (BFE) — required for WinDivert packet capture
    match util::service_state("BFE") {
        Some(ref state) if state == "RUNNING" => {
            r.push("bfe", "Служба BFE (WinDivert)", "ok", "запущена");
        }
        Some(state) => {
            r.push(
                "bfe",
                "Служба BFE (WinDivert)",
                "fail",
                format!(
                    "состояние: {state} — без Base Filtering Engine драйвер WinDivert не сможет перехватывать трафик"
                ),
            );
        }
        None => {
            r.push(
                "bfe",
                "Служба BFE (WinDivert)",
                "warn",
                "не удалось проверить службу Base Filtering Engine",
            );
        }
    }

    // 5c. RFC 1323 TCP Timestamps — required for tcp_ts desync fooling (hostfakesplit, etc.)
    match check_tcp_timestamps() {
        Some(true) => r.push("timestamps", "TCP Timestamps (RFC 1323)", "ok", "включены"),
        Some(false) => r.push(
            "timestamps",
            "TCP Timestamps (RFC 1323)",
            "warn",
            "отключены — стратегии с tcp_ts (hostfakesplit и др.) не будут работать. Включите командой администратора: netsh interface tcp set global timestamps=enabled",
        ),
        None => {}
    }

    // 6. порт Telegram-прокси
    if settings.tgws_enabled {
        match util::port_owner(settings.tgws_port) {
            Some((pid, name)) => {
                let lower = name.to_lowercase();
                if lower.contains("tg-ws-proxy") || lower.contains("tgws") {
                    r.push(
                        "tgport",
                        "Порт Telegram-прокси",
                        "ok",
                        format!("{} слушает {name} (PID {pid})", settings.tgws_port),
                    );
                } else {
                    r.push(
                        "tgport",
                        "Порт Telegram-прокси",
                        "fail",
                        format!(
                            "порт {} занят программой {name} (PID {pid}) — прокси не сможет запуститься. Смените порт в настройках Telegram.",
                            settings.tgws_port
                        ),
                    );
                }
            }
            None => r.push(
                "tgport",
                "Порт Telegram-прокси",
                "warn",
                format!(
                    "прокси включён, но порт {} никем не слушается — похоже, прокси упал",
                    settings.tgws_port
                ),
            ),
        }
    }

    // 7. данные в облачной синхронизации
    let data_dir = paths.root().to_string_lossy().to_string();
    if let Some(cloud) = cloud_sync_path(&data_dir) {
        r.push(
            "clouddir",
            "Папка данных",
            "warn",
            format!(
                "данные лежат в синхронизируемой папке {cloud}: {data_dir}. Облако может блокировать файлы при обновлении. Перенесите данные (MANKA_DATA_DIR) в локальную папку."
            ),
        );
    } else {
        r.push("clouddir", "Папка данных", "ok", data_dir);
    }

    // 8. автозапуск
    if settings.autostart {
        let task = crate::util::hidden_command("schtasks")
            .args(["/Query", "/TN", "Manka"])
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);
        let reg =
            crate::util::reg_get_hkcu(r"Software\Microsoft\Windows\CurrentVersion\Run", "Manka")
                .is_some();
        if task || reg {
            r.push(
                "autostart",
                "Автозапуск",
                "ok",
                if task {
                    "задача планировщика «Manka» создана"
                } else {
                    "запись в реестре Run создана"
                },
            );
        } else {
            r.push(
                "autostart",
                "Автозапуск",
                "warn",
                "автозапуск включён в настройках, но ни задачи планировщика, ни записи в реестре не найдено — выключите и включите его заново",
            );
        }
    }

    // 9. списки
    let hostlist = crate::lists::effective_hostlist(paths);
    let domains = std::fs::read_to_string(&hostlist)
        .map(|t| t.lines().filter(|l| !l.trim().is_empty()).count())
        .unwrap_or(0);
    if domains > 0 {
        r.push(
            "hostlist",
            "Списки доменов",
            "ok",
            format!("{domains} доменов в {hostlist:?}"),
        );
    } else {
        r.push(
            "hostlist",
            "Списки доменов",
            "warn",
            "hostlist пуст — в режиме «по списку» обход не будет применяться ни к чему",
        );
    }

    // 10. Критичные домены YouTube: без API видео не запускается, даже если
    // главная страница открывается.
    let text = std::fs::read_to_string(&hostlist).unwrap_or_default();
    let missing: Vec<&str> = [
        "accounts.youtube.com",
        "youtubei.googleapis.com",
        "googlevideo.com",
    ]
    .into_iter()
    .filter(|d| !text.lines().any(|l| l.trim().eq_ignore_ascii_case(d)))
    .collect();
    if missing.is_empty() {
        r.push(
            "youtube-hosts",
            "Домены YouTube",
            "ok",
            "главная, вход и API YouTube в списке обхода",
        );
    } else {
        r.push(
            "youtube-hosts",
            "Домены YouTube",
            "warn",
            format!(
                "в списке обхода нет: {}. Обновите списки (они дополняются при запуске) или добавьте вручную.",
                missing.join(", ")
            ),
        );
    }

    // 11. Сеть: одна и та же стратегия не работает у разных провайдеров.
    let key = crate::network::current_key();
    let label = crate::network::label(&key);
    if crate::network::is_usable(&key) {
        match settings.profile_for(&key) {
            Some(p) => r.push(
                "network",
                "Сеть и стратегия",
                "ok",
                format!(
                    "{label}: проверена стратегия «{}» ({}%)",
                    p.strategy_name, p.percent
                ),
            ),
            None => r.push(
                "network",
                "Сеть и стратегия",
                "warn",
                format!(
                    "{label}: для этой сети ещё нет проверенной стратегии — сторож подберёт её автоматически, если текущая перестанет работать"
                ),
            ),
        }
    } else {
        r.push(
            "network",
            "Сеть и стратегия",
            "warn",
            format!("{label}: не удалось определить сеть, профиль не применяется"),
        );
    }

    r
}

/// Zip everything needed for a bug report: doctor text, logs, versions and a
/// redacted copy of the settings. Returns the archive path.
pub fn export(paths: &Paths, settings: &Settings) -> Result<PathBuf, String> {
    let report = run(paths, settings);
    let dir = paths.results();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let stamp = chrono::Local::now().format("%Y%m%d-%H%M%S");
    let zip_path = dir.join(format!("manka-diagnostics-{stamp}.zip"));
    let file = std::fs::File::create(&zip_path).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipWriter::new(file);
    let opts = zip::write::SimpleFileOptions::default();

    let add =
        |zip: &mut zip::ZipWriter<std::fs::File>, name: &str, data: &[u8]| -> Result<(), String> {
            zip.start_file(name, opts).map_err(|e| e.to_string())?;
            zip.write_all(data).map_err(|e| e.to_string())
        };

    let mut header = String::new();
    let _ = writeln!(header, "Manka {}", crate::VERSION);
    let _ = writeln!(header, "OS: {}", std::env::consts::OS);
    let _ = writeln!(header, "data dir: {}", paths.root().display());
    add(&mut zip, "about.txt", header.as_bytes())?;
    add(&mut zip, "doctor.txt", report.to_text().as_bytes())?;

    // settings with the proxy secret redacted
    let mut redacted = settings.clone();
    redacted.tgws_secret = "***".into();
    let settings_json = serde_json::to_vec_pretty(&redacted).map_err(|e| e.to_string())?;
    add(&mut zip, "settings.json", &settings_json)?;

    for (name, file) in [
        ("logs/app.log", paths.logs().join("app.log")),
        ("logs/engine.log", paths.logs().join("engine.log")),
        ("logs/tgws.log", paths.logs().join("tgws.log")),
        ("logs/hubd.log", paths.logs().join("hubd.log")),
        ("logs/dns-host.log", paths.logs().join("dns-host.log")),
        (
            "logs/dns-host-process.log",
            paths.logs().join("dns-host-process.log"),
        ),
        ("ai-state.json", crate::ai::state_file(paths)),
    ] {
        if let Ok(data) = std::fs::read(&file) {
            // logs are capped so the archive stays small
            let tail = if data.len() > 512 * 1024 {
                &data[data.len() - 512 * 1024..]
            } else {
                &data[..]
            };
            add(&mut zip, name, tail)?;
        }
    }
    for id in ["zapret", "tgws", "byedpi"] {
        let current = paths.current_file(id);
        if let Ok(data) = std::fs::read(&current) {
            add(&mut zip, &format!("components/{id}-current.json"), &data)?;
        }
    }
    zip.finish().map_err(|e| e.to_string())?;
    Ok(zip_path)
}

/// Parse the RFC 1323 Timestamps state from `netsh interface tcp show global`
/// output across English and Russian Windows locales.
fn parse_tcp_timestamps(output: &str) -> Option<bool> {
    for line in output.lines() {
        if !line.contains("1323") {
            continue;
        }
        let val = line.split(':').nth(1)?.trim().to_ascii_lowercase();
        if val.starts_with("enabled") || val.starts_with("allowed") || val.contains("вкл") {
            return Some(true);
        }
        if val.starts_with("disabled") || val.contains("откл") || val.contains("выкл") {
            return Some(false);
        }
    }
    None
}

fn check_tcp_timestamps() -> Option<bool> {
    let out = crate::util::hidden_command("netsh")
        .args(["interface", "tcp", "show", "global"])
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&out.stdout);
    parse_tcp_timestamps(&text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_tcp_timestamps_en_and_ru() {
        assert_eq!(
            parse_tcp_timestamps("RFC 1323 Timestamps                 : enabled \n"),
            Some(true)
        );
        assert_eq!(
            parse_tcp_timestamps("RFC 1323 Timestamps                 : disabled\n"),
            Some(false)
        );
        assert_eq!(
            parse_tcp_timestamps("Метки времени RFC 1323              : включено\n"),
            Some(true)
        );
        assert_eq!(
            parse_tcp_timestamps("Метки времени RFC 1323              : отключено\n"),
            Some(false)
        );
    }

    #[test]
    fn cloud_paths_are_detected() {
        assert_eq!(
            cloud_sync_path(r"C:\Users\x\OneDrive\Manka"),
            Some("OneDrive")
        );
        assert_eq!(cloud_sync_path(r"D:\Dropbox\apps"), Some("Dropbox"));
        assert_eq!(cloud_sync_path(r"C:\Users\x\AppData\Local\MankaData"), None);
    }

    #[test]
    fn report_text_lists_all_checks() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new(dir.path());
        let settings = Settings::default();
        let report = run(&paths, &settings);
        assert!(!report.checks.is_empty());
        let text = report.to_text();
        assert!(text.contains("Manka Doctor"));
        // engine is not installed in the temp dir → at least one fail
        assert!(report.fail >= 1);
    }

    #[test]
    fn export_redacts_secret() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new(dir.path());
        paths.ensure().unwrap();
        let settings = Settings::default();
        let secret = settings.tgws_secret.clone();
        let zip_path = export(&paths, &settings).unwrap();
        assert!(zip_path.exists());
        let data = std::fs::read(&zip_path).unwrap();
        // the secret must not appear anywhere in the archive
        assert!(!String::from_utf8_lossy(&data).contains(&secret));
    }
}
