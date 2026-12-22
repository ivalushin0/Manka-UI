use std::path::{Path, PathBuf};

use regex::Regex;

use crate::model::Engine;
use crate::paths::Paths;
use crate::settings::Settings;
use crate::Strategy;

/// Split a command line the way Windows tools expect: quotes group tokens,
/// backslash escapes the next character outside single quotes.
pub fn split(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut started = false;
    let chars = line.chars().peekable();
    let mut in_single = false;
    let mut in_double = false;

    for c in chars {
        match c {
            '\'' if !in_double => {
                in_single = !in_single;
                started = true;
            }
            '"' if !in_single => {
                in_double = !in_double;
                started = true;
            }
            c if c.is_whitespace() && !in_single && !in_double => {
                if started {
                    out.push(std::mem::take(&mut cur));
                    started = false;
                }
            }
            other => {
                cur.push(other);
                started = true;
            }
        }
    }
    if started {
        out.push(cur);
    }
    out
}

pub fn join(args: &[String]) -> String {
    args.iter()
        .map(|a| {
            if a.is_empty() || a.chars().any(|c| c.is_whitespace() || c == '"') {
                format!("\"{}\"", a.replace('"', "'"))
            } else {
                a.clone()
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Normalise a port list: "80, 443,50000-50100" -> "80,443,50000-50100".
fn clean_port_range(value: &str) -> Option<String> {
    let normalized = ports(value);
    if normalized.is_empty() {
        None
    } else {
        Some(normalized)
    }
}

pub fn ports(value: &str) -> String {
    let mut out: Vec<String> = Vec::new();
    for item in value.split([',', ' ', ';']) {
        let item = item.trim();
        if item.is_empty() {
            continue;
        }
        let valid = item
            .chars()
            .all(|c| c.is_ascii_digit() || c == '-' || c == ':')
            && item
                .chars()
                .next()
                .map(|c| c.is_ascii_digit())
                .unwrap_or(false);
        if valid && !out.iter().any(|p| p == item) {
            let mut p = item.replace(':', "-");
            while p.contains("--") {
                p = p.replace("--", "-");
            }
            out.push(p);
        }
    }
    out.join(",")
}

#[derive(Clone, Debug)]
pub struct Rendered {
    pub args: Vec<String>,
    pub exe: Option<PathBuf>,
    pub working_dir: Option<PathBuf>,
    pub command_line: String,
}

fn norm_dir(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

/// Paths substituted into a template may contain spaces (the default install
/// folder is `C:\Program Files\Manka`). A plain `split` would cut
/// `--lua-init=@C:/Program Files/...` at the first space and winws2 then looks
/// for `/cygdrive/c/Program`. Replace spaces in substituted paths with a
/// private sentinel, split the command line, and restore them inside the
/// resulting argv tokens. Winws2 accepts an argument that contains spaces when
/// it arrives as one token; it cannot reconstruct a token split in two.
const PATH_SPACE: char = '\u{1}';

fn guard_path_spaces(value: &str) -> String {
    value.replace(' ', "\u{1}")
}

fn condition_regex() -> &'static Regex {
    static RE: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(
            r"\$LOCALCONDITION\(\s*([A-Za-z0-9_]+)\s*==\s*(true|false)\s*\?\s*([^:)]*?)\s*:\s*([^)]*?)\s*\)",
        )
        .expect("condition regex")
    })
}

fn variable_regex() -> &'static Regex {
    static RE: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    RE.get_or_init(|| Regex::new(r"%([A-Za-z0-9_]+)%").expect("variable regex"))
}

fn eval_conditions(text: &str, flags: &std::collections::BTreeMap<String, bool>) -> String {
    condition_regex()
        .replace_all(text, |caps: &regex::Captures| {
            let key = &caps[1];
            let expected = &caps[2] == "true";
            let actual = flags.get(key).copied().unwrap_or(false);
            if actual == expected {
                caps[3].to_string()
            } else {
                caps[4].to_string()
            }
        })
        .to_string()
}

fn has_arg(profile: &[String], prefix: &str) -> bool {
    profile.iter().any(|a| a.starts_with(prefix))
}

/// Restrict desync to the blocked-hosts list and, optionally, drop QUIC so
/// browsers fall back to TCP where the hostlist can be applied. When
/// `hostlist` is None (bypass scope "all") the desync applies to everything
/// and only the QUIC drop is left.
fn inject_hostlist(
    args: Vec<String>,
    hostlist: Option<&Path>,
    block_quic: bool,
    engine: Engine,
) -> Vec<String> {
    let usable = hostlist
        .map(|p| p.exists() && std::fs::metadata(p).map(|m| m.len() > 0).unwrap_or(false))
        .unwrap_or(false);
    if !usable && !block_quic {
        return args;
    }
    let hostlist_arg = hostlist
        .map(|p| format!("--hostlist={}", norm_dir(p)))
        .unwrap_or_default();
    let mut out: Vec<String> = Vec::with_capacity(args.len() + 4);
    let mut profile: Vec<String> = Vec::new();

    let flush = |profile: &mut Vec<String>, out: &mut Vec<String>| {
        if profile.is_empty() {
            return;
        }
        let is_quic = profile.iter().any(|a| a.starts_with("--filter-l7=quic"));
        let is_http_tls = profile.iter().any(|a| {
            a.starts_with("--filter-l7=http")
                || a.starts_with("--filter-l7=tls")
                || a == "--payload=http_req"
                || a.starts_with("--payload=tls_client_hello")
        });
        let has_host_filter =
            has_arg(profile, "--hostlist=") || has_arg(profile, "--hostlist-domains=");
        // In "list" scope both TCP desync and the QUIC drop must be limited to
        // the hostlist. Dropping QUIC for the whole system makes normal sites
        // (Google sign-in, browsers using HTTP/3) hang until the TCP fallback.
        if usable && (is_http_tls || is_quic) && !has_host_filter {
            let pos = profile
                .iter()
                .position(|a| {
                    a.starts_with("--payload=")
                        || a.starts_with("--lua-desync=")
                        || a.starts_with("--dpi-desync=")
                })
                .unwrap_or(profile.len());
            profile.insert(pos, hostlist_arg.clone());
        }
        if block_quic && is_quic && (hostlist.is_none() || usable) {
            profile.retain(|a| !a.starts_with("--lua-desync=") && !a.starts_with("--dpi-desync="));
            profile.push(if engine == Engine::Zapret2 {
                "--lua-desync=drop".into()
            } else {
                "--dpi-desync=drop".into()
            });
        }
        out.append(profile);
    };

    for arg in args {
        if arg == "--new" {
            flush(&mut profile, &mut out);
            out.push(arg);
        } else {
            profile.push(arg);
        }
    }
    flush(&mut profile, &mut out);
    out
}

/// Upgrade an existing Discord UDP voice profile in place: drop `--filter-l7`
/// (which skips DTLS), ensure `dtls_client_hello` is in `--payload`, and
/// replace any all-zero decoy blob with `manka_voice`.
fn upgrade_discord_voice_profile(args: &mut Vec<String>, decoy: &[u8]) {
    let mut needs_blob = false;
    let mut in_voice = false;
    let mut out: Vec<String> = Vec::with_capacity(args.len() + 2);
    for mut arg in args.drain(..) {
        if arg == "--new" {
            in_voice = false;
            out.push(arg);
            continue;
        }
        if arg == "--filter-udp=19294-19344,50000-50100" {
            in_voice = true;
            out.push(arg);
            continue;
        }
        if in_voice {
            if arg.starts_with("--filter-l7=") && (arg.contains("discord") || arg.contains("stun"))
            {
                continue;
            }
            if let Some(rest) = arg.strip_prefix("--payload=") {
                if !rest.split(',').any(|p| p == "dtls_client_hello") {
                    arg = format!("{arg},dtls_client_hello");
                }
            } else if arg.starts_with("--lua-desync=") {
                if let Some(updated) = replace_zero_blob(&arg) {
                    arg = updated;
                    needs_blob = true;
                }
            }
        }
        out.push(arg);
    }
    if needs_blob && !out.iter().any(|a| a.starts_with("--blob=manka_voice:")) {
        out.insert(0, format!("--blob=manka_voice:0x{}", hex::encode(decoy)));
    }
    *args = out;
}

fn replace_zero_blob(arg: &str) -> Option<String> {
    let mut changed = false;
    let parts: Vec<String> = arg
        .split(':')
        .map(|part| {
            if let Some(hex_val) = part.strip_prefix("blob=0x") {
                if !hex_val.is_empty() && hex_val.chars().all(|c| c == '0') {
                    changed = true;
                    return "blob=manka_voice".to_string();
                }
            }
            part.to_string()
        })
        .collect();
    changed.then(|| parts.join(":"))
}

/// ByeDPI (`ciadpi.exe`) is always a loopback SOCKS5 proxy. The user's port
/// setting is authoritative: a strategy/kit template may not move it to
/// `0.0.0.0` or another port, otherwise probes and the documented SOCKS
/// address would disagree with the process.
fn normalize_byedpi_args(args: Vec<String>, settings: &Settings) -> Vec<String> {
    let mut out = Vec::with_capacity(args.len() + 4);
    let mut iter = args.into_iter().peekable();
    while let Some(arg) = iter.next() {
        match arg.as_str() {
            "-i" | "--ip" | "-p" | "--port" => {
                let _ = iter.next();
            }
            a if a.starts_with("--ip=") || a.starts_with("--port=") => {}
            _ => out.push(arg),
        }
    }
    let mut final_args = vec![
        "-i".to_string(),
        "127.0.0.1".to_string(),
        "-p".to_string(),
        settings.byedpi_port.to_string(),
    ];
    final_args.extend(out);
    final_args
}

/// Expand `$LOCALCONDITION(...)` flags and `%VAR%` variables/options in a
/// strategy template while keeping path placeholders (`$KIT`, `$EXCLUDE`, …)
/// intact so the result stays portable as a reusable template.
pub fn expand_variables(strategy: &Strategy, settings: &Settings) -> String {
    let mut flags = std::collections::BTreeMap::new();
    for f in &strategy.flags {
        flags.insert(
            f.key.clone(),
            settings.flag(&strategy.id, &f.key, f.default),
        );
    }

    let mut values: std::collections::BTreeMap<String, String> = std::collections::BTreeMap::new();
    for (k, v) in &strategy.variables {
        values.insert(k.to_uppercase(), eval_conditions(v, &flags));
    }
    for opt in &strategy.options {
        let chosen = settings
            .option(&strategy.id, &opt.variable)
            .and_then(|idx| opt.values.get(idx).cloned())
            .unwrap_or_else(|| opt.default_value.clone());
        values.insert(opt.variable.to_uppercase(), chosen);
    }

    let mut line = eval_conditions(&strategy.template, &flags);
    let var_re = variable_regex();
    for _ in 0..5 {
        let next = var_re
            .replace_all(&line, |caps: &regex::Captures| {
                values
                    .get(&caps[1].to_uppercase())
                    .cloned()
                    .unwrap_or_else(|| caps[0].to_string())
            })
            .to_string();
        if next == line {
            break;
        }
        line = next;
    }
    line
}

/// Substitute variables, options and conditions, then split into argv.
pub fn render(
    strategy: &Strategy,
    settings: &Settings,
    paths: &Paths,
    engine_dir: Option<&Path>,
    kit_dir: Option<&Path>,
) -> Result<Rendered, String> {
    let mut line = expand_variables(strategy, settings);

    let kit = kit_dir
        .map(norm_dir)
        .unwrap_or_else(|| norm_dir(&paths.kits()));
    let engine = engine_dir.map(norm_dir).unwrap_or_default();
    let engine_path = if engine.is_empty() {
        paths.engine_dir().map(|p| norm_dir(&p)).unwrap_or_default()
    } else {
        engine
    };

    let kit_guarded = guard_path_spaces(&kit);
    let engine_guarded = guard_path_spaces(&engine_path);
    let lua_guarded = guard_path_spaces(&format!("{engine_path}/lua"));
    let fake_guarded = guard_path_spaces(&format!("{engine_path}/files"));
    let lists_guarded = guard_path_spaces(&norm_dir(&paths.lists()));
    let exclude_guarded = guard_path_spaces(&norm_dir(&paths.exclude_list()));

    line = line
        .replace("$GETCURRENTDIR()", &kit_guarded)
        .replace("%~dp0", &format!("{kit_guarded}/"))
        .replace("$KIT", &kit_guarded)
        .replace("$ENGINE", &engine_guarded)
        .replace("$LUA", &lua_guarded)
        .replace("$FAKE", &fake_guarded)
        .replace("$LISTS", &lists_guarded)
        .replace("$EXCLUDE", &exclude_guarded)
        .replace("{sni}", &settings.fake_sni)
        .replace("$EMPTY", "");

    let mut args = split(&line);
    // Put the real spaces back now that the token boundaries are fixed.
    for arg in &mut args {
        if arg.contains(PATH_SPACE) {
            *arg = arg.replace(PATH_SPACE, " ");
        }
    }
    args.retain(|a| {
        !a.is_empty() && !a.starts_with("--ssid-filter") && !a.starts_with("--nlm-filter")
    });

    // ByeDPI is a local SOCKS5 server, not a WinDivert engine: winws-only
    // options (`--hostlist`, `--lua-init`, `--wf-tcp`, ...) must not be
    // injected, and a missing effective hostlist is irrelevant to it.
    if strategy.engine == Engine::Byedpi {
        let args = normalize_byedpi_args(args, settings);
        let exe = paths
            .byedpi_exe()
            .or_else(|| kit_dir.and_then(|dir| crate::paths::find_exe(dir, "ciadpi")));
        let working_dir = exe
            .as_ref()
            .and_then(|p| p.parent().map(|p| p.to_path_buf()))
            .or_else(|| kit_dir.map(|p| p.to_path_buf()));
        return Ok(Rendered {
            command_line: join(&args),
            args,
            exe,
            working_dir,
        });
    }

    // winws2 needs its Lua library; add it when a preset does not bring its own.
    if strategy.engine == Engine::Zapret2
        && !args.iter().any(|a| a.starts_with("--lua-init="))
        && !engine_path.is_empty()
    {
        let lib = format!("{engine_path}/lua/zapret-lib.lua");
        let antidpi = format!("{engine_path}/lua/zapret-antidpi.lua");
        if Path::new(&lib).exists() {
            args.insert(0, format!("--lua-init=@{lib}"));
            if Path::new(&antidpi).exists() {
                args.insert(1, format!("--lua-init=@{antidpi}"));
            }
        }
    }

    // winws2 uses directional WinDivert filters; kit presets converted from
    // legacy often still carry --wf-tcp/--wf-udp, which winws2 rejects.
    if strategy.engine == Engine::Zapret2 {
        for a in &mut args {
            if let Some(rest) = a.strip_prefix("--wf-tcp=") {
                *a = format!("--wf-tcp-out={rest}");
            } else if let Some(rest) = a.strip_prefix("--wf-udp=") {
                *a = format!("--wf-udp-out={rest}");
            }
        }
    }

    // WinDivert filter is mandatory for winws: add a default one when the
    // preset only has --filter-tcp/--filter-udp blocks.
    let has_tcp_wf = args.iter().any(|a| {
        a.starts_with("--wf-tcp=")
            || a.starts_with("--wf-tcp-out=")
            || a.starts_with("--wf-tcp-in=")
    });
    let has_udp_wf = args.iter().any(|a| {
        a.starts_with("--wf-udp=")
            || a.starts_with("--wf-udp-out=")
            || a.starts_with("--wf-udp-in=")
    });
    let (tcp_key, udp_key) = if strategy.engine == Engine::Zapret2 {
        ("--wf-tcp-out", "--wf-udp-out")
    } else {
        ("--wf-tcp", "--wf-udp")
    };
    if !has_tcp_wf {
        let tcp = strategy
            .tcp_ports
            .as_deref()
            .map(ports)
            .filter(|p| !p.is_empty())
            .unwrap_or_else(|| "80,443".to_string());
        args.insert(0, format!("{tcp_key}={tcp}"));
    }
    if !has_udp_wf {
        if let Some(udp) = strategy
            .udp_ports
            .as_deref()
            .map(ports)
            .filter(|p| !p.is_empty())
        {
            args.insert(0, format!("{udp_key}={udp}"));
        }
    }

    // Discord voice/STUN: the Android build adds this profile when its
    // "Discord voice" option is on. It filters only the voice UDP ports and
    // leaves games and ordinary UDP alone. The WinDivert port filter must
    // include the same ports or winws never sees the packets.
    //
    // The decoy payload matters. 16 zero bytes are ignored by the DPI and the
    // real DTLS handshake is still classified; the voice flow is then blackholed
    // (a live call: first ping answered, every next one timed out, inbound audio
    // 0, while a replayed Discord ping from a fresh socket worked). Flowseal's
    // ACTIVE_DISCORD_UDP.bin decoy made the same call work: pings every 5 s and
    // growing inbound audio. MIT, from Flowseal/zapret-discord-youtube.
    const DISCORD_VOICE_FAKE: &[u8] = include_bytes!("../assets/discord-voice.bin");
    if settings.discord_voice && strategy.engine.supports_windows() {
        const VOICE_PORTS: &str = "19294-19344,50000-50100";
        let voice_filter = "--filter-udp=19294-19344,50000-50100";
        let wf_key = format!("{udp_key}=");
        if let Some(arg) = args.iter_mut().find(|a| a.starts_with(&wf_key)) {
            let rest = arg.strip_prefix(&wf_key).unwrap_or("");
            let has_voice_wf = rest
                .split(',')
                .any(|p| p == "19294-19344" || p == "50000-50100");
            if !has_voice_wf {
                if rest.is_empty() {
                    *arg = format!("{wf_key}{VOICE_PORTS}");
                } else {
                    *arg = format!("{wf_key}{rest},{VOICE_PORTS}");
                }
            }
        } else {
            args.insert(0, format!("{wf_key}443,{VOICE_PORTS}"));
        }
        if !args.iter().any(|a| a == voice_filter) {
            args.push("--new".into());
            args.push(voice_filter.into());
            // No --filter-l7 here on purpose. With `--filter-l7=discord,stun` the profile only
            // matched the old IP-discovery packet: pcap on the 2026-12 Discord backend (Cloudflare,
            // c-arnNN.discord.media:8443, media on :19341) showed zero fake packets, so the voice
            // flow went unprotected and the provider blackholed it after a second (text stayed up,
            // pings timed out while a replayed Discord ping from a fresh socket got replies).
            // `dtls_client_hello` is what the new handshake sends; matching the ping too keeps the
            // old behaviour for the legacy flow.
            if strategy.engine == Engine::Zapret2 {
                args.push("--payload=discord_ip_discovery,stun,dtls_client_hello".into());
                // A realistic Discord voice datagram as the decoy, not zero bytes:
                // the DPI skipped the zeros and still blocked the DTLS/RTP flow.
                let blob = format!("--blob=manka_voice:0x{}", hex::encode(DISCORD_VOICE_FAKE));
                if !args.iter().any(|a| a.starts_with("--blob=manka_voice:")) {
                    args.insert(0, blob);
                }
                args.push("--lua-desync=fake:blob=manka_voice:repeats=6".into());
            } else {
                // winws.exe has no --payload option; the port filter is the
                // only selector it understands. Passing --payload makes the
                // whole legacy strategy fail with "unknown option".
                args.push("--dpi-desync=fake".into());
                args.push("--dpi-desync-repeats=6".into());
            }
        } else if strategy.engine == Engine::Zapret2 {
            // Store kits (e.g. Flowseal 2.0.0) still ship the legacy voice
            // profile (`--filter-l7=discord,stun` + zero blob), which leaves
            // DTLS voice traffic unprotected. Upgrade that profile in place.
            upgrade_discord_voice_profile(&mut args, DISCORD_VOICE_FAKE);
        }
    }

    // In "list" scope an empty/missing hostlist must fail loudly. Otherwise
    // inject_hostlist silently degrades to desyncing ALL traffic except the
    // exclude list, which the user experiences as "the whole internet broke".
    // Templates with their own `--hostlist=<file>` carry their own lists.
    if settings.bypass_scope != "all" && !args.iter().any(|a| a.starts_with("--hostlist=")) {
        let usable = crate::lists::effective_hostlist(paths)
            .metadata()
            .map(|m| m.len() > 0)
            .unwrap_or(false);
        if !usable {
            return Err(
                "Список доменов пуст. Обновите списки (Настройки → Списки) или переключите режим обхода на «весь трафик»."
                    .into(),
            );
        }
    }

    // drop empty profiles and stray --new; bypass scope "all" applies desync
    // to the whole TLS/HTTP traffic without a hostlist
    let hostlist = if settings.bypass_scope == "all" {
        None
    } else {
        Some(crate::lists::effective_hostlist(paths))
    };
    let mut args = inject_hostlist(
        args,
        hostlist.as_deref(),
        settings.block_quic,
        strategy.engine,
    );
    // Game filter and IPSet are overlay profiles. They are appended after
    // hostlist injection on purpose: an IP-range profile must not receive a
    // domain hostlist, otherwise the IP bypass stops working.
    if strategy.engine == Engine::Zapret2 {
        let ipset = crate::lists::ipset_file(paths);
        let ipset_usable =
            settings.ipset_enabled && ipset.metadata().map(|m| m.len() > 0).unwrap_or(false);
        let strategy_has_ipset = args.iter().any(|a| a.starts_with("--ipset="));
        let ipset_arg = ipset_usable.then(|| format!("--ipset={}", norm_dir(&ipset)));

        let game_tcp = clean_port_range(&settings.game_filter_tcp);
        let game_udp = clean_port_range(&settings.game_filter_udp);
        let game_mode = settings.game_filter_mode.as_str();
        let game_tcp_on = matches!(game_mode, "tcp" | "all") && game_tcp.is_some();
        let game_udp_on = matches!(game_mode, "udp" | "all") && game_udp.is_some();

        if game_tcp_on || game_udp_on {
            let mut widen = |key: &str, extra: Option<&String>| {
                let Some(extra) = extra else { return };
                let prefix = format!("{key}=");
                if let Some(arg) = args.iter_mut().find(|a| a.starts_with(&prefix)) {
                    let rest = arg.strip_prefix(&prefix).unwrap_or("");
                    if !rest.split(',').any(|p| p == extra) {
                        *arg = if rest.is_empty() {
                            format!("{prefix}{extra}")
                        } else {
                            format!("{prefix}{rest},{extra}")
                        };
                    }
                } else {
                    args.push(format!("{prefix}{extra}"));
                }
            };
            widen(tcp_key, game_tcp_on.then(|| game_tcp.as_ref().unwrap()));
            widen(udp_key, game_udp_on.then(|| game_udp.as_ref().unwrap()));
        }

        if game_tcp_on {
            let range = game_tcp.as_deref().unwrap_or_default();
            args.push("--new".into());
            args.push(format!("--filter-tcp={range}"));
            if let Some(ipset) = &ipset_arg {
                args.push(ipset.clone());
            }
            args.push("--payload=all".into());
            args.push(
                "--lua-desync=multisplit:pos=1:seqovl=568:seqovl_pattern=fake_default_tls".into(),
            );
        }
        if game_udp_on {
            let range = game_udp.as_deref().unwrap_or_default();
            args.push("--new".into());
            args.push(format!("--filter-udp={range}"));
            if let Some(ipset) = &ipset_arg {
                args.push(ipset.clone());
            }
            args.push("--payload=all".into());
            args.push(
                "--lua-desync=fake:blob=0x00000000000000000000000000000000:repeats=12:payload=all"
                    .into(),
            );
        }

        if let Some(ipset) = ipset_arg {
            // Only add the IP profiles when the strategy itself does not
            // already carry its own --ipset (some CDPI kits do). The game
            // profiles above also use --ipset, so check the original args.
            if !strategy_has_ipset {
                args.push("--new".into());
                args.push("--filter-udp=443".into());
                args.push(ipset.clone());
                args.push("--payload=quic_initial".into());
                args.push("--lua-desync=fake:blob=fake_default_quic:repeats=6".into());
                args.push("--new".into());
                args.push("--filter-tcp=80,443,8443".into());
                args.push(ipset);
                args.push("--payload=tls_client_hello,http_req".into());
                args.push(
                    "--lua-desync=multisplit:pos=1:seqovl=568:seqovl_pattern=fake_default_tls"
                        .into(),
                );
            }
        }
    }
    let mut cleaned: Vec<String> = Vec::with_capacity(args.len());
    for a in args {
        if a == "--new"
            && (cleaned.is_empty() || cleaned.last().map(|x| x == "--new").unwrap_or(false))
        {
            continue;
        }
        cleaned.push(a);
    }
    while cleaned.last().map(|a| a == "--new").unwrap_or(false) {
        cleaned.pop();
    }

    let exe = if strategy.engine.supports_windows() {
        paths
            .engine_dir()
            .map(|dir| dir.join(strategy.engine.exe()))
            .filter(|p| p.exists())
    } else {
        None
    };
    let working_dir = paths.engine_dir();

    Ok(Rendered {
        command_line: join(&cleaned),
        args: cleaned,
        exe,
        working_dir,
    })
}

/// Arguments for the Telegram proxy, built from settings.
pub fn tgws_args(settings: &Settings) -> Vec<String> {
    let mut args = vec![
        "--host".into(),
        "127.0.0.1".into(),
        "--port".into(),
        settings.tgws_port.to_string(),
        "--secret".into(),
        settings.tgws_secret.clone(),
        "--pool-size".into(),
        settings.tgws_pool_size.max(1).to_string(),
        "--buf-kb".into(),
        settings.tgws_buf_kb.max(64).to_string(),
    ];
    if settings.tgws_cloudflare {
        args.push("--default-domains".into());
        // Cloudflare's HTTP/2 `/api` media multiplexing dies under the same
        // DPI desync that makes the CF route work at all: text (WebSocket)
        // stays alive, photos/videos get "HTTP/2 session closed". WebSocket
        // media is slower per stream but actually loads.
        if !settings.tgws_extra.contains("--no-h2") {
            args.push("--no-h2".into());
        }
    }
    let user_dcs: Vec<String> = settings
        .tgws_dc_ips
        .split([',', ' ', '\n', ';'])
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    // Direct WebSocket to Telegram is several times faster than the
    // Cloudflare fronting route, which is rate-limited. `--default-domains`
    // alone made the proxy skip direct WS entirely ("DC2 not in --dc-ip
    // config"), so Telegram crawled. Always give it direct targets; Cloudflare
    // remains the fallback when a direct IP is blocked.
    // Only DC2/DC4 direct targets are reliable here. The other DC IPs are
    // blocked on this ISP and cost an 8-second TCP timeout during pool
    // warm-up; those DCs fall back to Cloudflare immediately instead.
    let dcs: Vec<String> = if user_dcs.is_empty() {
        vec!["2:149.154.167.220".into(), "4:149.154.167.220".into()]
    } else {
        user_dcs
    };
    for dc in dcs {
        args.push("--dc-ip".into());
        args.push(dc);
    }
    args.push("--ws-connect-timeout".into());
    args.push("3".into());
    args.push("--ip-fail-cooldown".into());
    args.push("60".into());
    if !settings.debug_logs {
        args.push("-q".into());
    }
    args.extend(sanitize_tgws_extra(&settings.tgws_extra));
    args
}

/// Filter user-supplied extra `tg-ws-proxy` flags against an explicit allowlist.
/// `settings.json` lives in `data/user` (user-writable), while the proxy can be
/// spawned by the LocalSystem service, so arbitrary flags or `--host` overrides
/// must never pass through unchecked.
fn sanitize_tgws_extra(raw: &str) -> Vec<String> {
    const BOOL_FLAGS: &[&str] = &[
        "--no-h2",
        "--default-domains",
        "--no-ipv6",
        "--ipv4",
        "--ipv6",
        "-v",
        "--verbose",
        "-q",
        "--quiet",
    ];
    const VALUE_FLAGS: &[&str] = &[
        "--fronting-domain",
        "--dc-ip",
        "--ws-connect-timeout",
        "--ip-fail-cooldown",
        "--pool-size",
        "--buf-kb",
        "--keepalive",
        "--max-conns",
        "--log-level",
    ];
    let tokens = split(raw);
    let mut out = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        let tok = &tokens[i];
        if BOOL_FLAGS.contains(&tok.as_str()) {
            out.push(tok.clone());
            i += 1;
            continue;
        }
        if let Some((flag, val)) = tok.split_once('=') {
            if VALUE_FLAGS.contains(&flag) && !val.is_empty() && !val.starts_with('-') {
                out.push(tok.clone());
            }
            i += 1;
            continue;
        }
        if VALUE_FLAGS.contains(&tok.as_str()) {
            if let Some(val) = tokens.get(i + 1) {
                if !val.is_empty() && !val.starts_with('-') {
                    out.push(tok.clone());
                    out.push(val.clone());
                    i += 2;
                    continue;
                }
            }
        }
        i += 1;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Engine, StrategyFlag, StrategyOption};

    #[test]
    fn splits_quotes() {
        let args = split(r#"--filter-tcp=443 --hostlist="C:\my lists\yt.txt" --new"#);
        assert_eq!(args[0], "--filter-tcp=443");
        assert_eq!(args[1], r"--hostlist=C:\my lists\yt.txt");
        assert_eq!(args[2], "--new");
    }

    #[test]
    fn normalises_ports() {
        assert_eq!(ports("80, 443,50000-50100"), "80,443,50000-50100");
        assert_eq!(ports("a,80::90"), "80-90");
    }

    #[test]
    fn join_quotes_whitespace() {
        let joined = join(&["--a".to_string(), "b c".to_string()]);
        assert_eq!(joined, "--a \"b c\"");
    }

    /// A tempdir with a non-empty hostlist, so `inject_hostlist` is active.
    fn fixture() -> (tempfile::TempDir, Paths) {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new(dir.path());
        std::fs::create_dir_all(paths.lists()).unwrap();
        std::fs::write(paths.hostlist_file(), "youtube.com\n").unwrap();
        (dir, paths)
    }

    #[test]
    fn render_substitutes_variables_and_sni() {
        let (_dir, paths) = fixture();
        let mut s = Strategy::new(
            "t1",
            Engine::Zapret,
            "t",
            "--wf-tcp=%PORTS% --filter-tcp=443 --hostlist=$LISTS/x.txt --fake-sni={sni} --payload=%PAYLOAD%",
        );
        s.variables.insert("PORTS".into(), "443".into());
        s.options.push(StrategyOption {
            variable: "PAYLOAD".into(),
            title: "p".into(),
            default_value: "tls_client_hello".into(),
            values: vec!["tls_client_hello".into(), "http_req".into()],
        });
        let settings = Settings::default();
        let r = render(&s, &settings, &paths, None, None).unwrap();
        assert!(r.args.iter().any(|a| a == "--wf-tcp=443"));
        assert!(r.args.iter().any(|a| a == "--fake-sni=www.google.com"));
        assert!(r.args.iter().any(|a| a == "--payload=tls_client_hello"));
        // no unresolved placeholders left
        assert!(!r.args.iter().any(|a| a.contains('%') && a.contains("%")));
    }

    #[test]
    fn render_keeps_paths_with_spaces_in_one_token() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new(dir.path().join("Manka Data"));
        std::fs::create_dir_all(paths.lists()).unwrap();
        std::fs::write(paths.hostlist_file(), "youtube.com\n").unwrap();
        let engine = paths.root().join("Program Files/Manka/zapret");
        let strategy = Strategy::new(
            "spaces",
            Engine::Zapret2,
            "spaces",
            "--lua-init=@$LUA/zapret-lib.lua --hostlist=$LISTS/effective-hostlist.txt",
        );
        let settings = Settings {
            bypass_scope: "all".into(),
            block_quic: false,
            ..Default::default()
        };
        let rendered = render(&strategy, &settings, &paths, Some(&engine), None).unwrap();
        // The whole path stayed one argv token. Before the fix it was split at
        // "Program", and winws2 failed with "LUA file '/cygdrive/c/Program'".
        assert!(rendered.args.iter().any(|a| {
            a.starts_with("--lua-init=@")
                && a.contains("Program Files")
                && a.ends_with("/lua/zapret-lib.lua")
        }));
        assert!(rendered.args.iter().any(|a| {
            a.starts_with("--hostlist=")
                && a.contains("Manka Data")
                && a.ends_with("/effective-hostlist.txt")
        }));
        // The log/command-line rendering quotes a token with spaces.
        assert!(rendered.command_line.contains("\"--lua-init=@"));
    }

    #[test]
    fn render_evaluates_conditions_with_flags() {
        let (_dir, paths) = fixture();
        let mut s = Strategy::new(
            "t2",
            Engine::Zapret,
            "t",
            "$LOCALCONDITION(game==true ? --game-on : --game-off) --wf-tcp=443",
        );
        s.flags.push(StrategyFlag {
            key: "game".into(),
            title: "g".into(),
            default: false,
        });
        let mut settings = Settings::default();
        let r = render(&s, &settings, &paths, None, None).unwrap();
        assert!(r.args.iter().any(|a| a == "--game-off"));
        settings.set_flag("t2", "game", true);
        let r = render(&s, &settings, &paths, None, None).unwrap();
        assert!(r.args.iter().any(|a| a == "--game-on"));
    }

    #[test]
    fn render_injects_hostlist_into_tls_profiles_only() {
        let (_dir, paths) = fixture();
        let s = Strategy::new(
            "t3",
            Engine::Zapret,
            "t",
            "--wf-tcp=80,443 --filter-tcp=443 --hostlist=own.txt --payload=tls_client_hello --dpi-desync=fake --new \
             --filter-tcp=443 --payload=tls_client_hello --dpi-desync=fake --new --filter-udp=443 --dpi-desync=fake",
        );
        let settings = Settings {
            block_quic: false,
            ..Default::default()
        };
        let r = render(&s, &settings, &paths, None, None).unwrap();
        let hostlist = format!(
            "--hostlist={}",
            paths.hostlist_file().to_string_lossy().replace('\\', "/")
        );
        // profile 1 already has its own hostlist: untouched
        assert!(r.args.iter().any(|a| a == "--hostlist=own.txt"));
        // profile 2 (TLS, no hostlist) got the injected one
        assert!(r.args.contains(&hostlist));
        // profile 3 is UDP: no injection there
        let udp_pos = r.args.iter().position(|a| a == "--filter-udp=443").unwrap();
        assert!(!r.args[udp_pos..].contains(&hostlist));
    }

    #[test]
    fn render_drops_quic_when_requested() {
        let (_dir, paths) = fixture();
        let s = Strategy::new(
            "t4",
            Engine::Zapret2,
            "t",
            "--wf-udp=443 --filter-l7=quic --lua-desync=fake",
        );
        let settings = Settings::default(); // block_quic = true
        let r = render(&s, &settings, &paths, None, None).unwrap();
        assert!(r.args.iter().any(|a| a == "--lua-desync=drop"));
        assert!(!r.args.iter().any(|a| a == "--lua-desync=fake"));
        // scope=list: the QUIC drop must be limited to the hostlist too
        let hostlist = format!(
            "--hostlist={}",
            paths.hostlist_file().to_string_lossy().replace('\\', "/")
        );
        assert!(
            r.args.contains(&hostlist),
            "QUIC drop must be hostlist-scoped: {:?}",
            r.args
        );
    }

    #[test]
    fn render_scope_all_drops_quic_everywhere() {
        let (_dir, paths) = fixture();
        let s = Strategy::new(
            "t4b",
            Engine::Zapret2,
            "t",
            "--wf-udp=443 --filter-l7=quic --lua-desync=fake",
        );
        let settings = Settings {
            bypass_scope: "all".into(),
            ..Default::default()
        };
        let r = render(&s, &settings, &paths, None, None).unwrap();
        assert!(r.args.iter().any(|a| a == "--lua-desync=drop"));
        assert!(!r.args.iter().any(|a| a.starts_with("--hostlist=")));
    }

    #[test]
    fn render_converts_wf_filters_for_zapret2() {
        let (_dir, paths) = fixture();
        let s = Strategy::new(
            "t5",
            Engine::Zapret2,
            "t",
            "--wf-tcp=80,443 --wf-udp=443 --filter-tcp=443 --lua-desync=fake",
        );
        let settings = Settings {
            discord_voice: false,
            ..Default::default()
        };
        let r = render(&s, &settings, &paths, None, None).unwrap();
        assert!(r.args.iter().any(|a| a == "--wf-tcp-out=80,443"));
        assert!(r.args.iter().any(|a| a == "--wf-udp-out=443"));
        assert!(!r.args.iter().any(|a| a.starts_with("--wf-tcp=")));
        assert!(!r.args.iter().any(|a| a.starts_with("--wf-udp=")));
    }

    #[test]
    fn legacy_voice_profile_has_no_payload_option() {
        let (_dir, paths) = fixture();
        let strategy = Strategy::new(
            "voice-legacy",
            Engine::Zapret,
            "voice-legacy",
            "--wf-tcp=80,443 --wf-udp=443 --filter-tcp=443 --dpi-desync=fake",
        );
        let settings = Settings {
            bypass_scope: "all".into(),
            block_quic: false,
            ..Default::default()
        };
        let rendered = render(&strategy, &settings, &paths, None, None).unwrap();
        assert!(rendered
            .args
            .iter()
            .any(|a| a == "--filter-udp=19294-19344,50000-50100"));
        // winws.exe rejects --payload; the port-only legacy voice rule must not
        // make the whole strategy fail to start.
        assert!(!rendered.args.iter().any(|a| a.starts_with("--payload=")));
        assert!(rendered.args.iter().any(|a| a == "--dpi-desync-repeats=6"));
    }

    #[test]
    fn render_adds_discord_voice_udp_profile() {
        let (_dir, paths) = fixture();
        let strategy = Strategy::new(
            "voice",
            Engine::Zapret2,
            "voice",
            "--wf-tcp-out=443 --wf-udp-out=443 --filter-tcp=443 --filter-l7=tls --payload=tls_client_hello --lua-desync=fake",
        );
        let settings = Settings {
            bypass_scope: "all".into(),
            block_quic: false,
            ..Default::default()
        };
        assert!(settings.discord_voice);
        let rendered = render(&strategy, &settings, &paths, None, None).unwrap();
        assert!(rendered
            .args
            .iter()
            .any(|a| a == "--wf-udp-out=443,19294-19344,50000-50100"));
        assert!(rendered
            .args
            .iter()
            .any(|a| a == "--filter-udp=19294-19344,50000-50100"));
        // The 2026 Discord backend authenticated with DTLS and the old filter-l7
        // matched nothing at all (pcap showed zero fakes). The profile must stay
        // port-based and cover the DTLS handshake.
        assert!(!rendered
            .args
            .iter()
            .any(|a| a == "--filter-l7=discord,stun"));
        assert!(rendered
            .args
            .iter()
            .any(|a| a == "--payload=discord_ip_discovery,stun,dtls_client_hello"));
        assert!(rendered
            .args
            .iter()
            .any(|a| a.starts_with("--blob=manka_voice:0x")));
        assert!(rendered
            .args
            .iter()
            .any(|a| a == "--lua-desync=fake:blob=manka_voice:repeats=6"));
        // the zero blob was ignored by the DPI; keep the realistic decoy
        assert!(!rendered
            .args
            .iter()
            .any(|a| a.contains("blob=0x00000000000000000000000000000000")));
    }

    #[test]
    fn render_adds_game_filter_and_ipset_profiles() {
        let (_dir, paths) = fixture();
        std::fs::write(crate::lists::ipset_file(&paths), "203.0.113.0/24\n").unwrap();
        let strategy = Strategy::new(
            "game",
            Engine::Zapret2,
            "game",
            "--wf-tcp-out=443 --wf-udp-out=443 --filter-tcp=443 --filter-l7=tls --payload=tls_client_hello --lua-desync=fake",
        );
        let settings = Settings {
            bypass_scope: "all".into(),
            block_quic: false,
            discord_voice: false,
            game_filter_mode: "all".into(),
            game_filter_tcp: "1024-65535".into(),
            game_filter_udp: "1024-65535".into(),
            ipset_enabled: true,
            ..Default::default()
        };
        let rendered = render(&strategy, &settings, &paths, None, None).unwrap();
        assert!(rendered
            .args
            .iter()
            .any(|a| a == "--wf-tcp-out=443,1024-65535"));
        assert!(rendered
            .args
            .iter()
            .any(|a| a == "--wf-udp-out=443,1024-65535"));
        assert!(rendered.args.iter().any(|a| a == "--filter-tcp=1024-65535"));
        assert!(rendered.args.iter().any(|a| a == "--filter-udp=1024-65535"));
        assert!(
            rendered
                .args
                .iter()
                .filter(|a| a.starts_with("--ipset="))
                .count()
                >= 3
        );
        assert!(rendered
            .args
            .iter()
            .any(|a| a == "--filter-tcp=80,443,8443"));
    }

    #[test]
    fn every_flowseal_strategy_renders() {
        let (_dir, paths) = fixture();
        let settings = Settings::default();
        for strategy in crate::builtin::builtin()
            .into_iter()
            .filter(|s| s.id.starts_with("flowseal-"))
        {
            let rendered = render(&strategy, &settings, &paths, None, None)
                .unwrap_or_else(|e| panic!("{}: {e}", strategy.name));
            assert!(rendered.args.iter().any(|a| a.starts_with("--wf-tcp-out=")));
            assert!(rendered.args.iter().any(|a| a.starts_with("--wf-udp-out=")));
        }
    }

    #[test]
    fn render_adds_default_wf_when_missing() {
        let (_dir, paths) = fixture();
        let s = Strategy::new(
            "t6",
            Engine::Zapret,
            "t",
            "--filter-tcp=443 --dpi-desync=fake",
        );
        let settings = Settings {
            discord_voice: false,
            ..Default::default()
        };
        let r = render(&s, &settings, &paths, None, None).unwrap();
        assert_eq!(r.args.first().map(|s| s.as_str()), Some("--wf-tcp=80,443"));
    }

    #[test]
    fn render_never_leaves_dangling_new() {
        let (_dir, paths) = fixture();
        let s = Strategy::new("t7", Engine::Zapret, "t", "--new --new --wf-tcp=443 --new");
        let settings = Settings::default();
        let r = render(&s, &settings, &paths, None, None).unwrap();
        assert_ne!(r.args.last().map(|s| s.as_str()), Some("--new"));
        assert!(!r
            .args
            .windows(2)
            .any(|w| w[0] == "--new" && w[1] == "--new"));
    }

    #[test]
    fn render_strips_ssid_filters() {
        let (_dir, paths) = fixture();
        let s = Strategy::new(
            "t8",
            Engine::Zapret,
            "t",
            "--wf-tcp=443 --ssid-filter=home --nlm-filter=any --dpi-desync=fake",
        );
        let settings = Settings::default();
        let r = render(&s, &settings, &paths, None, None).unwrap();
        assert!(!r.args.iter().any(|a| a.starts_with("--ssid-filter")));
        assert!(!r.args.iter().any(|a| a.starts_with("--nlm-filter")));
    }

    #[test]
    fn render_fails_loudly_on_empty_hostlist_in_list_scope() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new(dir.path());
        std::fs::create_dir_all(paths.lists()).unwrap();
        // no hostlist file at all → hard error instead of silent scope=all
        let s = Strategy::new(
            "t10",
            Engine::Zapret,
            "t",
            "--wf-tcp=443 --filter-tcp=443 --payload=tls_client_hello --dpi-desync=fake",
        );
        let settings = Settings::default();
        assert!(render(&s, &settings, &paths, None, None).is_err());
        // scope=all is fine without a hostlist
        let settings_all = Settings {
            bypass_scope: "all".into(),
            ..Default::default()
        };
        assert!(render(&s, &settings_all, &paths, None, None).is_ok());
        // a template carrying its own hostlist is fine too
        let s_own = Strategy::new(
            "t11",
            Engine::Zapret,
            "t",
            "--wf-tcp=443 --filter-tcp=443 --hostlist=own.txt --dpi-desync=fake",
        );
        assert!(render(&s_own, &settings, &paths, None, None).is_ok());
        // an empty hostlist file (0 bytes) is an error as well
        std::fs::write(paths.hostlist_file(), "").unwrap();
        assert!(render(&s, &settings, &paths, None, None).is_err());
    }

    #[test]
    fn render_scope_all_skips_hostlist() {
        let (_dir, paths) = fixture();
        let s = Strategy::new(
            "t9",
            Engine::Zapret,
            "t",
            "--wf-tcp=443 --filter-tcp=443 --payload=tls_client_hello --dpi-desync=fake",
        );
        let settings = Settings {
            bypass_scope: "all".into(),
            block_quic: false,
            ..Default::default()
        };
        let r = render(&s, &settings, &paths, None, None).unwrap();
        assert!(
            !r.args.iter().any(|a| a.starts_with("--hostlist=")),
            "scope=all must not inject a hostlist: {:?}",
            r.args
        );
    }

    #[test]
    fn tgws_args_are_stable() {
        let settings = Settings::default();
        let args = tgws_args(&settings);
        assert!(args
            .windows(2)
            .any(|w| w[0] == "--host" && w[1] == "127.0.0.1"));
        assert!(args
            .windows(2)
            .any(|w| w[0] == "--secret" && w[1] == settings.tgws_secret));
        assert!(args.iter().any(|a| a == "--default-domains"));
        // Direct WS targets are always present; Cloudflare is only fallback.
        assert!(args
            .windows(2)
            .any(|w| w[0] == "--dc-ip" && w[1] == "2:149.154.167.220"));
        assert!(args
            .windows(2)
            .any(|w| w[0] == "--dc-ip" && w[1] == "4:149.154.167.220"));
        // Media must not use the HTTP/2 /api path that dies under desync.
        assert!(args.iter().any(|a| a == "--no-h2"));
        assert!(args.iter().any(|a| a == "-q"));
    }

    #[test]
    fn flowseal_uses_real_voice_decoy_and_youtube_before_generic() {
        let (_dir, paths) = fixture();
        let settings = Settings::default();
        let alt12 = crate::builtin::builtin()
            .into_iter()
            .find(|s| s.id == "flowseal-alt12")
            .unwrap();
        let rendered = render(&alt12, &settings, &paths, None, None).unwrap();
        assert!(rendered
            .args
            .iter()
            .any(|a| a.starts_with("--blob=manka_voice:0x")));
        assert!(rendered
            .args
            .iter()
            .any(|a| a == "--payload=discord_ip_discovery,stun,dtls_client_hello"));
        assert!(!rendered
            .args
            .iter()
            .any(|a| a.contains("0x00000000000000000000000000000000")));
        let yt_pos = rendered
            .args
            .iter()
            .position(|a| a.starts_with("--hostlist-domains=youtube.com"))
            .unwrap();
        let tls_pos = rendered
            .args
            .iter()
            .position(|a| a == "--filter-l7=tls")
            .unwrap();
        assert!(
            yt_pos < tls_pos,
            "YouTube profile must run before generic catch-all TLS"
        );
    }

    #[test]
    fn byedpi_always_binds_loopback_and_configured_port() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new(dir.path());
        let settings = Settings {
            byedpi_port: 1180,
            ..Default::default()
        };
        let strategy = Strategy::new(
            "byedpi-test",
            Engine::Byedpi,
            "ByeDPI test",
            "--ip 0.0.0.0 -p 9999 --split 1 --disorder 3+s --auto=torst",
        );
        // No effective hostlist and no Zapret engine are required for ByeDPI.
        let rendered = render(&strategy, &settings, &paths, None, None).unwrap();
        assert_eq!(&rendered.args[..4], ["-i", "127.0.0.1", "-p", "1180"]);
        assert!(!rendered.args.iter().any(|a| a == "9999" || a == "0.0.0.0"));
        assert!(rendered.args.iter().any(|a| a == "--split"));
        assert!(!rendered.args.iter().any(|a| a.starts_with("--hostlist")));
    }

    #[test]
    fn upgrades_legacy_store_discord_voice_profile() {
        let (_dir, paths) = fixture();
        let settings = Settings::default();
        let kit_strategy = Strategy::new(
            "store-voice",
            Engine::Zapret2,
            "store-voice",
            "--wf-tcp-out=443 --wf-udp-out=443,19294-19344,50000-50100 \
--filter-tcp=443 --filter-l7=tls --payload=tls_client_hello --lua-desync=fake \
--new \
--filter-udp=19294-19344,50000-50100 --filter-l7=discord,stun --payload=discord_ip_discovery,stun \
--lua-desync=fake:blob=0x00000000000000000000000000000000:repeats=6",
        );
        let rendered = render(&kit_strategy, &settings, &paths, None, None).unwrap();
        assert!(!rendered
            .args
            .iter()
            .any(|a| a == "--filter-l7=discord,stun"));
        assert!(rendered
            .args
            .iter()
            .any(|a| a == "--payload=discord_ip_discovery,stun,dtls_client_hello"));
        assert!(rendered
            .args
            .iter()
            .any(|a| a == "--lua-desync=fake:blob=manka_voice:repeats=6"));
        assert!(rendered
            .args
            .iter()
            .any(|a| a.starts_with("--blob=manka_voice:0x")));
    }
}
