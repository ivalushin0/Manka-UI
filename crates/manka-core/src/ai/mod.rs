//! AI Smart DNS: catalog, provider checks and the per-domain resolver plan.
//!
//! This module is intentionally independent from the global adapter DNS code in
//! `dns.rs`. The desktop app only ever sends the selected AI hostnames to a
//! separate loopback resolver; ordinary resolver settings stay untouched.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::{Cursor, Read};
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use ts_rs::TS;

use crate::paths::Paths;
use crate::settings::Settings;

pub const AI_CUSTOM_ID: &str = "custom";
pub const AI_DNS_BIND: &str = "127.61.0.1";
pub const AI_DNS_PORT: u16 = 53;
pub const AI_DOH_TIMEOUT_MS: u64 = 6000;
pub const AI_HTTPS_TIMEOUT_MS: u64 = 10000;
/// Several provider probes run their own DNS/TLS fan-out; six concurrent
/// checks keep latency measurements representative instead of saturating the
/// uplink and producing false timeouts during a full catalogue check.
pub const AI_PROBE_CONCURRENCY: usize = 6;
/// Version of the provider verification algorithm. Version 2 added sign-in
/// domain checks; each later bump invalidates snapshots after expanding the AI
/// domain catalogue, static-CDN probe rules and DNS provider generation.
pub const AI_CHECK_VERSION: u32 = 5;
pub const AI_DEFAULT_UPSTREAMS: [&str; 2] =
    ["https://1.1.1.1/dns-query", "https://8.8.8.8/dns-query"];

pub const BUILTIN_AI_SERVICES_JSON: &str = include_str!("../../assets/ai-services.json");
pub const BUILTIN_AI_PROVIDERS_JSON: &str = include_str!("../../assets/ai-providers.json");

pub const AI_SERVICES_URL: &str =
    "https://raw.githubusercontent.com/ivalushin0/manka/main/net/ai-services.json";
pub const AI_SERVICES_URL_MIRROR: &str =
    "https://github.com/ivalushin0/manka/raw/main/net/ai-services.json";
pub const AI_PROVIDERS_URL: &str =
    "https://raw.githubusercontent.com/ivalushin0/manka/main/net/ai-providers.json";
pub const AI_PROVIDERS_URL_MIRROR: &str =
    "https://github.com/ivalushin0/manka/raw/main/net/ai-providers.json";

pub const DNSPROXY_VERSION: &str = "0.87.2";
pub const DNSPROXY_ARCHIVE_NAME: &str = "dnsproxy-windows-amd64-v0.87.2.zip";
pub const DNSPROXY_DOWNLOAD_URL: &str = "https://github.com/AdguardTeam/dnsproxy/releases/download/v0.87.2/dnsproxy-windows-amd64-v0.87.2.zip";
pub const DNSPROXY_ARCHIVE_SHA256: &str =
    "adf3f278e33d80247008f686d25a1d886c02bd830f8b292334aecdb32e4e3c5a";
pub const DNSPROXY_EXE_SHA256: &str =
    "842d53d0312800635f773fd709cbc38d1a1c53ddfba248ea90447a7753b54d74";

pub const NRPT_DISPLAY_NAME: &str = "Manka AI Smart DNS";
pub const NRPT_COMMENT_PREFIX: &str = "Manka AI Smart DNS";

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(
    export,
    rename_all = "camelCase",
    export_to = "../../../app/src/lib/generated/"
)]
pub struct AiService {
    pub id: String,
    pub name: String,
    pub vendor: String,
    pub default: bool,
    pub domains: Vec<String>,
    pub probe_domains: Vec<String>,
    pub probe_host: String,
    pub probe_path: String,
    pub probe_mode: String,
    pub expect: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(
    export,
    rename_all = "camelCase",
    export_to = "../../../app/src/lib/generated/"
)]
pub struct AiProvider {
    pub id: String,
    pub name: String,
    pub doh: String,
    pub note: String,
    pub udp: String,
    pub skip_services: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq, TS)]
#[serde(default)]
#[ts(export, export_to = "../../../app/src/lib/generated/")]
pub struct AiCatalog {
    pub services: Vec<AiService>,
    pub providers: Vec<AiProvider>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase")]
#[ts(
    export,
    rename_all = "camelCase",
    export_to = "../../../app/src/lib/generated/"
)]
pub struct AiProviderResult {
    pub provider_id: String,
    pub ok: bool,
    #[ts(type = "number")]
    pub latency_ms: u64,
    pub coverage: u32,
    pub total: u32,
    pub exit_country: String,
    pub error: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(
    export,
    rename_all = "camelCase",
    export_to = "../../../app/src/lib/generated/"
)]
pub struct AiServiceResult {
    pub service_id: String,
    pub results: Vec<AiProviderResult>,
    pub chosen: Option<String>,
    pub manual: bool,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(
    export,
    rename_all = "camelCase",
    export_to = "../../../app/src/lib/generated/"
)]
pub struct AiState {
    /// Verification algorithm version; zero/missing means a legacy snapshot.
    pub check_version: u32,
    #[ts(type = "number")]
    pub checked_at: i64,
    pub services: Vec<AiServiceResult>,
}

/// Service-side status of the dedicated Aidns resolver and its NRPT ownership.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq, TS)]
#[serde(rename_all = "camelCase", default)]
#[ts(
    export,
    rename_all = "camelCase",
    export_to = "../../../app/src/lib/generated/"
)]
pub struct AiRuntimeStatus {
    /// Smart DNS was requested in settings and the bypass is switched on.
    pub enabled: bool,
    pub running: bool,
    pub pid: Option<u32>,
    pub listening: bool,
    pub bind: String,
    #[ts(type = "number")]
    pub rules: u32,
    #[ts(type = "number")]
    pub domains: u32,
    #[ts(type = "number")]
    pub nrpt_rules: u32,
    pub config_version: String,
    pub error: Option<String>,
    pub warnings: Vec<String>,
    pub conflicts: Vec<String>,
    #[ts(type = "number")]
    pub updated_at: i64,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct AiRule {
    pub provider_id: String,
    pub endpoint: String,
    /// "doh" or "udp"
    pub kind: String,
    pub domains: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
struct AiServicesFile {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    services: Vec<AiService>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
struct AiProvidersFile {
    #[serde(default)]
    version: u32,
    #[serde(default)]
    providers: Vec<AiProvider>,
}

#[derive(Deserialize, Serialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct NrptRule {
    pub name: String,
    #[serde(default)]
    pub display_name: String,
    #[serde(default)]
    pub comment: String,
    #[serde(default)]
    pub namespaces: Vec<String>,
    #[serde(default)]
    pub name_servers: Vec<String>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
pub struct NrptOwnedState {
    pub rules: Vec<NrptRule>,
    #[serde(default)]
    pub updated_at: i64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NrptCreate {
    pub display_name: String,
    pub comment: String,
    pub namespaces: Vec<String>,
    pub name_servers: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NrptPlan {
    pub remove_rule_names: Vec<String>,
    pub create: Option<NrptCreate>,
    pub skipped_domains: Vec<String>,
    pub conflicts: Vec<String>,
    pub unchanged: bool,
}

mod catalog;
mod dns_wire;
mod nrpt_plan;
mod probe;
mod rules;

pub use self::catalog::*;
pub use self::dns_wire::*;
pub use self::nrpt_plan::*;
pub use self::probe::*;
pub use self::rules::*;

#[cfg(test)]
mod tests {
    use super::catalog::{sanitize_providers, sanitize_services};
    use super::*;

    fn catalog() -> AiCatalog {
        builtin_catalog()
    }

    #[test]
    fn builtin_catalog_valid_and_complete() {
        let c = catalog();
        assert_eq!(c.services.len(), 15);
        assert_eq!(c.providers.len(), 16);
        for (id, endpoint) in [
            ("magicinfo", "https://api.magicinfo.art/dns-query"),
            ("magicinfo_8443", "https://api.magicinfo.art:8443/dns-query"),
            ("dagami_luma", "https://luma.dagami.ru/dns-query"),
            ("lunemi", "https://lunemi.ru/dns-query"),
            ("xrock_de", "https://dns2.xrock.cc/dns-query"),
            ("weave", "https://dns.weavevpn.com/dns-query"),
            ("bezmezhau_sync", "https://sync.bezmezhau.com/dns-query"),
        ] {
            let p = c
                .providers
                .iter()
                .find(|p| p.id == id)
                .unwrap_or_else(|| panic!("missing provider {id}"));
            assert_eq!(p.doh, endpoint);
        }
        let ids: Vec<&str> = c.services.iter().map(|s| s.id.as_str()).collect();
        for id in [
            "chatgpt",
            "gemini",
            "claude",
            "grok",
            "copilot",
            "perplexity",
            "openrouter",
            "qwen",
            "cursor",
            "github_copilot",
            "adobe_firefly",
            "midjourney",
            "suno",
            "elevenlabs",
            "notion",
        ] {
            assert!(ids.contains(&id), "missing {id}");
        }
        let gemini = c.services.iter().find(|s| s.id == "gemini").unwrap();
        assert_eq!(gemini.domains.len(), 63);
        for key in [
            "ai.studio",
            "alkalicore-pa.clients6.google.com",
            "notebooklm.googleapis.com",
            "notebook.google.com",
            "opal.withgoogle.com",
            "flowmusic.app",
            "signaler-pa.clients6.google.com",
            "antigravity-pa.googleapis.com",
        ] {
            assert!(
                gemini.domains.contains(&key.to_string()),
                "missing domain {key}"
            );
        }
        let chatgpt = c.services.iter().find(|s| s.id == "chatgpt").unwrap();
        assert_eq!(chatgpt.domains.len(), 30);
        for key in [
            "webrtc.chatgpt.com",
            "operator.chatgpt.com",
            "sora.chatgpt.com",
            "tcr9i.chat.openai.com",
            "sora.com",
            "videos.openai.com",
            "cdn.auth0.com",
            "android.apis.google.com",
        ] {
            assert!(
                chatgpt.domains.contains(&key.to_string()),
                "missing domain {key}"
            );
        }
        assert!(
            !probe_domains(chatgpt).contains(&"cdn.auth0.com".to_string()),
            "static auth0 CDN reachable directly must not be an auth-endpoint probe"
        );
        assert!(!is_auth_domain("cdn.auth0.com"));
        assert!(!is_auth_domain("static.login.example.com"));
        for key in [
            "gemini.google.com",
            "robinfrontend-pa.googleapis.com",
            "signaler-pa.googleapis.com",
            "proactivebackend-pa.googleapis.com",
            "geminiweb-pa.clients6.google.com",
            "appsgenaiserver-pa.clients6.google.com",
            "generativelanguage.googleapis.com",
        ] {
            assert!(
                gemini.probe_domains.contains(&key.to_string()),
                "missing probe {key}"
            );
            assert!(
                gemini.domains.contains(&key.to_string()),
                "missing domain {key}"
            );
        }
        for broad in [
            "google.com",
            "googleapis.com",
            "accounts.google.com",
            "gstatic.com",
        ] {
            assert!(!gemini.domains.contains(&broad.to_string()));
        }
        let zombiez = c.providers.iter().find(|p| p.id == "zombiez").unwrap();
        assert_eq!(zombiez.skip_services, vec!["gemini"]);
        assert_eq!(zombiez.udp, "186.243.168.31");
        let magic = c.providers.iter().find(|p| p.id == "magicdns").unwrap();
        assert_eq!(magic.doh, "https://dns.magicdns.ru/dns-query");
    }

    #[test]
    fn older_cached_catalog_does_not_hide_new_builtin_providers() {
        let mut settings = Settings {
            // v1/v3 caches from the old remote repository must not hide the
            // bundled v2/v4 catalogues.
            ai_catalog_services: r#"{"version":1,"services":[{"id":"old_only","domains":["old.example"]}]}"#.into(),
            ai_catalog_providers: r#"{"version":3,"providers":[{"id":"old_only","doh":"https://old.example/dns-query"}]}"#.into(),
            ..Default::default()
        };
        let c = catalog_from_settings(&settings);
        assert!(c.providers.iter().any(|p| p.id == "lunemi"));
        assert!(c.providers.iter().any(|p| p.id == "magicinfo"));
        assert!(!c.providers.iter().any(|p| p.id == "old_only"));
        assert!(c.services.iter().any(|s| s.id == "gemini"));
        assert!(!c.services.iter().any(|s| s.id == "old_only"));
        // A cache with an equal/newer schema version still wins so remote
        // provider updates and retirements continue to work.
        settings.ai_catalog_providers =
            r#"{"version":4,"providers":[{"id":"remote_only","doh":"https://new.example/dns-query"}]}"#
                .into();
        let c = catalog_from_settings(&settings);
        assert_eq!(c.providers.len(), 1);
        assert_eq!(c.providers[0].id, "remote_only");
    }

    #[test]
    fn catalog_sanitization_rejects_bad_values() {
        let bad_services = r#"{
          "version": 1,
          "services": [
            {"id":"Good_1","name":"","domains":["Example.COM.","bad domain","*.wild.com","1.2.3.4","-x.com","a..b.com"],"probeHost":"example.com","probeMode":"BAD","probePath":"no-slash"},
            {"id":"Good_1","domains":["dupe.example.com"]},
            {"id":"bad-id","domains":["x.example.com"]},
            {"id":"empty","domains":["bad domain"]}
          ]
        }"#;
        let parsed: AiServicesFile = serde_json::from_str(bad_services).unwrap();
        let out = sanitize_services(&parsed);
        // Upper-case id is not normalized silently; only canonical lower-case ids are accepted.
        assert!(out.is_empty());
        let good = r#"{"version":1,"services":[{"id":"good_1","domains":["Example.COM.","example.com","bad domain","1.2.3.4","*.wild.com"],"probeHost":"example.com"}]}"#;
        let parsed: AiServicesFile = serde_json::from_str(good).unwrap();
        let out = sanitize_services(&parsed);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].domains, vec!["example.com"]);
        assert_eq!(out[0].probe_mode, "status");
        assert_eq!(out[0].probe_path, "/");
        let bad_providers = r#"{"version":3,"providers":[
          {"id":"custom","doh":"https://a.example/dns-query"},
          {"id":"UPPER","doh":"https://a.example/dns-query"},
          {"id":"userinfo","doh":"https://u:p@a.example/dns-query"},
          {"id":"query","doh":"https://a.example/dns-query?x=1"},
          {"id":"http","doh":"http://a.example/dns-query"},
          {"id":"port0","doh":"https://a.example:0/dns-query"},
          {"id":"badudp","udp":"999.1.1.1"},
          {"id":"good","doh":"https://a.example:8443/dns-query","skipServices":["GEMINI","bad-id","gemini"]},
          {"id":"good","doh":"https://dupe.example/dns-query"}
        ]}"#;
        let parsed: AiProvidersFile = serde_json::from_str(bad_providers).unwrap();
        let out = sanitize_providers(&parsed);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].id, "good");
        assert_eq!(out[0].skip_services, vec!["gemini"]);
    }

    #[test]
    fn valid_endpoints_rules() {
        assert!(valid_doh_url("https://dns.magicdns.ru/dns-query"));
        assert!(valid_doh_url("https://a.example:8443/q"));
        assert!(!valid_doh_url("https://a.example/dns-query?q=1"));
        assert!(!valid_doh_url("http://a.example/dns-query"));
        assert!(!valid_doh_url("https://u:p@a.example/dns-query"));
        assert!(valid_udp_endpoint("186.243.168.31"));
        assert!(valid_udp_endpoint("186.243.168.31:5353"));
        assert!(!valid_udp_endpoint("186.243.168.31:0"));
        assert!(!valid_udp_endpoint("dns.example"));
        assert!(!valid_udp_endpoint("999.243.168.31"));
    }

    #[test]
    fn dns_wire_build_parse_and_flags() {
        let q = build_dns_query("chatgpt.com", 0x1234).unwrap();
        assert_eq!(&q[..2], &[0x12, 0x34]);
        assert_eq!(q[2], 0x01);
        // response: header + question + CNAME (skipped) + A record + AAAA (ignored)
        let mut r = vec![0x12, 0x34, 0x81, 0x80, 0, 1, 0, 3, 0, 0, 0, 0];
        r.extend_from_slice(&q[12..]);
        // CNAME answer with compressed name and rdata pointer
        r.extend_from_slice(&[0xc0, 0x0c, 0, 5, 0, 1, 0, 0, 0, 60, 0, 2, 0xc0, 0x0c]);
        // A 1.2.3.4
        r.extend_from_slice(&[0xc0, 0x0c, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4, 1, 2, 3, 4]);
        // AAAA
        r.extend_from_slice(&[
            0xc0, 0x0c, 0, 28, 0, 1, 0, 0, 0, 60, 0, 16, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
            0, 1,
        ]);
        let p = parse_dns_response(&r, Some(0x1234)).unwrap();
        assert_eq!(p.rcode, 0);
        assert_eq!(p.addresses, vec!["1.2.3.4"]);
        assert!(parse_dns_response(&r, Some(0x9999))
            .unwrap_err()
            .contains("mismatch"));
        let nx = [0x12, 0x34, 0x81, 0x83, 0, 0, 0, 0, 0, 0, 0, 0];
        assert_eq!(parse_dns_response(&nx, Some(0x1234)).unwrap().rcode, 3);
        assert!(parse_dns_response(&r[..10], None).is_err());
        assert!(build_dns_query("bad domain", 1).is_err());
        let mut trunc = r.clone();
        trunc.truncate(r.len() - 2);
        assert!(parse_dns_response(&trunc, Some(0x1234)).is_err());
    }

    #[test]
    fn proxy_answer_rejects_sinkholes_and_baseline() {
        let base = vec!["1.1.1.1".to_string()];
        assert!(is_proxy_answer(&["2.2.2.2".into()], &base));
        assert!(!is_proxy_answer(&["1.1.1.1".into()], &base));
        assert!(!is_proxy_answer(&["0.0.0.0".into()], &base));
        assert!(!is_proxy_answer(&[], &base));
        assert!(!is_proxy_answer(&["2.2.2.2".into()], &[]));
        assert!(!is_proxy_answer(&["::".into()], &base));
    }

    #[test]
    fn selection_only_ok_full_coverage_min_latency_and_provider_order() {
        let r = |id: &str, ok: bool, latency: u64, cov: u32, total: u32| AiProviderResult {
            provider_id: id.into(),
            ok,
            latency_ms: latency,
            coverage: cov,
            total,
            ..Default::default()
        };
        let list = vec![
            r("slow", true, 900, 3, 3),
            r("fast_fail", false, 1, 3, 3),
            r("fast_ok", true, 200, 3, 3),
            r("tie_later", true, 200, 3, 3),
        ];
        assert_eq!(choose_provider(&list, None).as_deref(), Some("fast_ok"));
        assert_eq!(
            choose_provider(&list, Some("slow")).as_deref(),
            Some("slow")
        );
        assert_eq!(choose_provider(&list, Some("fast_fail")), None);
        assert_eq!(choose_provider(&list, Some("unknown")), None);

        // Stickiness: keep current working provider on normal jitter, switch
        // only when challenger is >=35% and >=350ms faster or current fails.
        let jitter = vec![
            r("cur", true, 900, 3, 3),
            r("slightly_faster", true, 650, 3, 3),
        ];
        assert_eq!(
            choose_provider_sticky(&jitter, None, Some("cur")).as_deref(),
            Some("cur")
        );
        let much_faster = vec![r("cur", true, 1200, 3, 3), r("fast", true, 500, 3, 3)];
        assert_eq!(
            choose_provider_sticky(&much_faster, None, Some("cur")).as_deref(),
            Some("fast")
        );
        let cur_failed = vec![r("cur", false, 0, 0, 3), r("backup", true, 900, 3, 3)];
        assert_eq!(
            choose_provider_sticky(&cur_failed, None, Some("cur")).as_deref(),
            Some("backup")
        );
    }

    #[test]
    fn rules_skip_zombiez_for_gemini_and_group_domains() {
        let c = catalog();
        let mut settings = Settings {
            enabled: true,
            ai_enabled: true,
            ai_services: vec!["gemini".into(), "chatgpt".into(), "claude".into()],
            ..Default::default()
        };
        // Forge a state where Zombiez has latency 0 for everything, including Gemini.
        let mut services = Vec::new();
        for s in &c.services {
            if !settings.ai_services.contains(&s.id) {
                continue;
            }
            let mut results = Vec::new();
            for p in &c.providers {
                let ok = p.id == "magicdns" || (p.id == "zombiez" && s.id != "gemini");
                results.push(AiProviderResult {
                    provider_id: p.id.clone(),
                    ok,
                    latency_ms: if p.id == "zombiez" { 0 } else { 1000 },
                    coverage: 1,
                    total: 1,
                    ..Default::default()
                });
            }
            services.push(AiServiceResult {
                service_id: s.id.clone(),
                chosen: choose_provider(&results, None),
                results,
                manual: false,
            });
        }
        let state = AiState {
            check_version: AI_CHECK_VERSION,
            checked_at: 1,
            services,
        };
        assert_eq!(
            chosen_for(&settings, &state, &c, "gemini").as_deref(),
            Some("magicdns")
        );
        assert_eq!(
            chosen_for(&settings, &state, &c, "chatgpt").as_deref(),
            Some("zombiez")
        );
        let rules = build_rules(&settings, &state, &c);
        assert_eq!(rules.len(), 2);
        let magic = rules.iter().find(|r| r.provider_id == "magicdns").unwrap();
        assert_eq!(magic.kind, "doh");
        assert_eq!(magic.domains.len(), 63);
        assert!(magic
            .domains
            .contains(&"appsgenaiserver-pa.clients6.google.com".to_string()));
        assert!(!magic.domains.contains(&"accounts.google.com".to_string()));
        let zombie = rules.iter().find(|r| r.provider_id == "zombiez").unwrap();
        assert_eq!(zombie.kind, "udp");
        let all: Vec<&String> = rules.iter().flat_map(|r| r.domains.iter()).collect();
        let unique: HashSet<&&String> = all.iter().collect();
        assert_eq!(all.len(), unique.len(), "domains must not be duplicated");
        assert_eq!(magic.domains.len() + zombie.domains.len(), all.len());
        let args = dnsproxy_args("127.61.0.1", 53, &rules);
        assert!(args.contains(&"--listen=127.61.0.1".to_string()));
        assert!(args.contains(&"--port=53".to_string()));
        let magic_arg = args
            .iter()
            .find(|a| a.contains("https://dns.magicdns.ru/dns-query"))
            .expect("MagicDNS upstream rule");
        assert!(magic_arg.starts_with("--upstream=[/"));
        assert!(
            magic_arg.contains("/]https://dns.magicdns.ru/dns-query"),
            "dnsproxy requires trailing slash before ]: {magic_arg}"
        );
        assert!(args
            .iter()
            .any(|a| a.starts_with("--upstream=[/") && a.contains("dns.magicdns.ru")));
        assert!(args.iter().all(|a| !a.contains("accounts.google.com")));
        assert!(plain_resolver_ips(&rules) == vec!["186.243.168.31".to_string()]);
        // A dead manual pin is not silently replaced.
        settings
            .ai_overrides
            .insert("gemini".into(), "zombiez".into());
        assert_eq!(chosen_for(&settings, &state, &c, "gemini"), None);
        let rules = build_rules(&settings, &state, &c);
        assert!(rules.iter().all(|r| r.provider_id != "magicdns"));
        assert!(rules.iter().any(|r| r
            .domains
            .iter()
            .all(|d| d != "accounts.google.com" && d != "myaccount.google.com")));
        // Disabled mode produces no rules.
        settings.ai_enabled = false;
        assert!(build_rules(&settings, &state, &c).is_empty());
    }

    #[test]
    fn auth_domains_are_included_and_verified_beyond_landing_page() {
        let c = catalog();
        let chatgpt = c.services.iter().find(|s| s.id == "chatgpt").unwrap();
        let probes = probe_domains(chatgpt);
        for key in [
            "chatgpt.com",
            "api.openai.com",
            "auth.openai.com",
            "auth0.openai.com",
        ] {
            assert!(probes.contains(&key.to_string()), "missing probe {key}");
        }
        assert_eq!(probes.iter().filter(|d| *d == "chatgpt.com").count(), 1);
        let grok = c.services.iter().find(|s| s.id == "grok").unwrap();
        assert!(probe_domains(grok).contains(&"auth.grok.com".to_string()));
        let cursor = c.services.iter().find(|s| s.id == "cursor").unwrap();
        assert!(probe_domains(cursor).contains(&"prod.authentication.cursor.sh".to_string()));
        assert!(is_auth_domain("accounts.x.ai"));
        assert!(is_auth_domain("login.microsoftonline.com"));
        assert!(!is_auth_domain("files.oaiusercontent.com"));
        assert!(!is_auth_domain("cdn.oaistatic.com"));
    }

    #[test]
    fn legacy_state_without_auth_verification_is_ignored() {
        let c = catalog();
        let settings = Settings {
            enabled: true,
            ai_enabled: true,
            ai_services: vec!["chatgpt".into()],
            ..Default::default()
        };
        let mut results = Vec::new();
        for p in &c.providers {
            results.push(AiProviderResult {
                provider_id: p.id.clone(),
                ok: p.id == "zombiez",
                latency_ms: if p.id == "zombiez" { 1 } else { 0 },
                coverage: 3,
                total: 3,
                ..Default::default()
            });
        }
        // Serialised in the old shape (no checkVersion) — e.g. the state that
        // selected Zombiez before sign-in edges were verified.
        let legacy: AiState = serde_json::from_str(&format!(
            r#"{{"checkedAt":1,"services":[{{"serviceId":"chatgpt","results":{},"chosen":"zombiez","manual":false}}]}}"#,
            serde_json::to_string(&results).unwrap()
        ))
        .unwrap();
        assert_eq!(legacy.check_version, 0);
        assert!(!state_is_current(&legacy));
        assert_eq!(chosen_for(&settings, &legacy, &c, "chatgpt"), None);
        assert!(build_rules(&settings, &legacy, &c).is_empty());
        let current = AiState {
            check_version: AI_CHECK_VERSION,
            ..legacy
        };
        assert_eq!(
            chosen_for(&settings, &current, &c, "chatgpt").as_deref(),
            Some("zombiez")
        );
        assert!(!build_rules(&settings, &current, &c).is_empty());
    }

    #[test]
    fn rules_empty_when_no_working_or_selection_empty() {
        let c = catalog();
        let mut settings = Settings {
            ai_enabled: true,
            enabled: true,
            ai_services: vec!["gemini".into()],
            ..Default::default()
        };
        let state = AiState {
            check_version: AI_CHECK_VERSION,
            checked_at: 1,
            services: vec![AiServiceResult {
                service_id: "gemini".into(),
                chosen: Some("magicdns".into()),
                ..Default::default()
            }],
        };
        // chosen without a successful result is not trusted
        assert!(build_rules(&settings, &state, &c).is_empty());
        settings.ai_services.clear();
        assert!(build_rules(&settings, &state, &c).is_empty());
    }

    #[test]
    fn custom_doh_is_validated_and_removed_override_ignored() {
        let c = catalog();
        let mut settings = Settings {
            ai_enabled: true,
            enabled: true,
            ai_custom_name: " My DoH ".into(),
            ai_custom_doh: "https://dns.example/dns-query".into(),
            ..Default::default()
        };
        let p = custom_provider(&settings).unwrap();
        assert_eq!(p.id, "custom");
        assert_eq!(p.name, "My DoH");
        settings.ai_custom_doh = "http://bad/dns-query".into();
        assert!(custom_provider(&settings).is_none());
        assert_eq!(
            providers_with_custom(&c, &settings).len(),
            c.providers.len()
        );
    }

    #[test]
    fn settings_defaults_and_serde_backcompat() {
        let s = Settings::default();
        assert!(!s.ai_enabled);
        assert_eq!(s.ai_services, vec!["chatgpt", "gemini", "claude"]);
        assert!(s.ai_auto_check);
        assert!(s.ai_overrides.is_empty());
        let old = r#"{"enabled":true,"engine":"zapret2","active":{},"option_value":{},"flag_value":{},"fake_sni":"www.google.com","block_quic":true,"autostart":false,"start_minimized":true,"bypass_scope":"list","tgws_enabled":false,"tgws_port":1443,"tgws_secret":"abcd","tgws_pool_size":4,"tgws_buf_kb":256,"tgws_cloudflare":true,"tgws_dc_ips":"","tgws_extra":"","targets":[],"custom_targets":"","autoselect_full":false,"autoselect_include_store":true,"autoselect_requests":2,"autoselect_timeout":8,"autoselect_stop_after_perfect":2,"autoselect_targets":[],"last_check":0,"last_check_rate":0,"network_key":"","network_profiles":{},"watchdog_enabled":true,"watchdog_interval_min":15,"watchdog_auto_fix":true,"last_watchdog_check":0,"watchdog_fail_streak":0,"last_watchdog_fix":0,"watchdog_recheck_at":0,"watchdog_prev_strategy":"","watchdog_applied_strategy":"","last_known_good":"","lists_auto_update":false,"lists_update_interval_hours":24,"lists_sources":"","last_lists_update":0,"update_interval_hours":6,"last_update_check":0,"update_repo":"ivalushin0/Manka-UI","auto_update_check":true,"app_update_interval_hours":24,"last_app_update_check":0,"debug_logs":false,"language":"ru","theme":"dark","close_to_tray":true,"setup_completed":true}"#;
        let parsed: Settings = serde_json::from_str(old).unwrap();
        assert!(!parsed.ai_enabled);
        assert_eq!(parsed.ai_services, vec!["chatgpt", "gemini", "claude"]);
        assert!(parsed.ai_auto_check);
        assert_eq!(parsed.ai_state, AiState::default());
        assert!(parsed.ai_custom_doh.is_empty());
    }

    #[test]
    fn nrpt_plan_ownership_conflicts_idempotent_and_removal() {
        let foreign = NrptRule {
            name: "{11111111-1111-1111-1111-111111111111}".into(),
            display_name: "Corp VPN".into(),
            comment: String::new(),
            namespaces: vec![".google.com".into()],
            name_servers: vec!["10.0.0.1".into()],
        };
        let domains: Vec<String> = vec![
            "gemini.google.com".into(),
            "robinfrontend-pa.googleapis.com".into(),
        ];
        // Foreign .google.com conflicts with gemini only; sibling googleapis domain is allowed.
        let plan = plan_nrpt(std::slice::from_ref(&foreign), &[], &domains, "127.61.0.1");
        assert_eq!(plan.skipped_domains, vec!["gemini.google.com"]);
        assert!(plan.conflicts[0].contains("Corp VPN"));
        let create = plan.create.as_ref().unwrap();
        assert!(create
            .namespaces
            .contains(&"robinfrontend-pa.googleapis.com".to_string()));
        assert!(create
            .namespaces
            .contains(&".robinfrontend-pa.googleapis.com".to_string()));
        assert!(!create
            .namespaces
            .iter()
            .any(|n| n.trim_start_matches('.') == "googleapis.com"));
        assert_eq!(plan.remove_rule_names.len(), 0);
        // Apply yields own rule; repeat is idempotent and leaves foreign untouched.
        let own = NrptRule {
            name: "{22222222-2222-2222-2222-222222222222}".into(),
            display_name: create.display_name.clone(),
            comment: create.comment.clone(),
            namespaces: create.namespaces.clone(),
            name_servers: create.name_servers.clone(),
        };
        let existing = vec![foreign.clone(), own.clone()];
        let again = plan_nrpt(&existing, &[], &domains, "127.61.0.1");
        assert!(again.unchanged);
        assert!(again.remove_rule_names.is_empty());
        assert!(again.create.is_none());
        // Removal when disabled (empty domains) removes own only.
        let off = plan_nrpt(&existing, &[], &[], "127.61.0.1");
        assert_eq!(off.remove_rule_names, vec![own.name.clone()]);
        assert!(off.create.is_none());
        assert!(!off.remove_rule_names.contains(&foreign.name));
        // Orphan own rule without snapshot is cleaned; another foreign stays.
        let orphan = NrptRule {
            name: "{33333333-3333-3333-3333-333333333333}".into(),
            display_name: NRPT_DISPLAY_NAME.into(),
            comment: String::new(),
            namespaces: vec![".old.example.com".into()],
            name_servers: vec!["127.61.0.1".into()],
        };
        let cleanup = plan_nrpt(&[foreign.clone(), orphan.clone()], &[], &[], "127.65.0.1");
        assert_eq!(cleanup.remove_rule_names, vec![orphan.name]);
        assert!(!cleanup.remove_rule_names.contains(&foreign.name));
        // Pinned owned snapshot recognized even if labels were edited by the user.
        let edited = NrptRule {
            display_name: "renamed".into(),
            ..own.clone()
        };
        let pinned_plan = plan_nrpt(
            std::slice::from_ref(&edited),
            std::slice::from_ref(&edited.name),
            &domains[1..],
            "127.61.0.1",
        );
        assert_eq!(pinned_plan.remove_rule_names, vec![edited.name.clone()]);
        assert!(pinned_plan.create.is_some());
        assert!(valid_nrpt_rule_name(&edited.name));
        assert!(!valid_nrpt_rule_name("not-a-guid"));
        assert!(!valid_nrpt_rule_name(
            "{22222222-2222-2222-2222-222222222222}; calc"
        ));
    }

    #[test]
    fn bundled_dnsproxy_verifies_and_extracts() {
        let archive_path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("assets")
            .join("aidns")
            .join(DNSPROXY_ARCHIVE_NAME);
        let archive_hash = hex::encode(Sha256::digest(std::fs::read(&archive_path).unwrap()));
        assert_eq!(archive_hash, DNSPROXY_ARCHIVE_SHA256);
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new(dir.path());
        std::fs::create_dir_all(paths.components()).unwrap();
        let exe = ensure_dnsproxy(&paths).unwrap();
        assert!(exe.exists());
        assert_eq!(
            hex::encode(Sha256::digest(std::fs::read(&exe).unwrap())),
            DNSPROXY_EXE_SHA256
        );
        assert!(exe.parent().unwrap().join("LICENSE").exists());
        // Second call reuses verified binary.
        assert_eq!(ensure_dnsproxy(&paths).unwrap(), exe);
    }

    #[test]
    fn title_clean_handles_ltr_and_entities() {
        let t = clean_title("<title>\u{200e}Google &amp; Gemini</title>");
        assert_eq!(t, "\u{200e}Google & Gemini");
        assert!(t.to_lowercase().contains("google & gemini"));
        assert!(contains_ascii_case_insensitive(
            b"xxxx</TITLE>",
            b"</title>"
        ));
    }

    #[test]
    fn https_probe_rejects_invalid_inputs_without_panicking() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let reply = rt.block_on(https_probe(
            "bad domain",
            "127.0.0.1",
            "/",
            "status",
            "",
            50,
        ));
        assert!(!reply.ok);
        let reply = rt.block_on(https_probe("example.com", "0.0.0.0", "/", "status", "", 50));
        assert!(!reply.ok);
        let reply = rt.block_on(https_probe(
            "example.com",
            "not-an-ip",
            "/",
            "status",
            "",
            50,
        ));
        assert!(!reply.ok);
    }

    #[test]
    fn loopback_query_reports_timeout_fast() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let res = rt.block_on(loopback_query(
            "127.0.0.1:9".parse().unwrap(),
            "example.com",
            120,
        ));
        assert!(res.is_err());
    }
}
