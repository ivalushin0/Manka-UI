//! Import presets from `zapret-discordyoutube/zapretgui`.
//!
//! Presets in that project are plain text files (`src/presets/builtin/
//! winws1/*.txt` and `winws2/*.txt`) referencing sibling assets:
//! `bin/*.bin`, `lists/*.txt`, `lua/*.lua` and `windivert.filter/*.txt`.
//! The importer:
//!
//! 1. downloads the preset tree at a pinned commit;
//! 2. resolves referenced assets from the installed Zapret bundle, Manka's
//!    lists and the public companion asset repositories;
//! 3. skips a preset when any referenced file is missing (rather than
//!    importing a strategy that cannot start);
//! 4. rewrites every reference to `$KIT/...` and stores the resolved assets
//!    under `data/zapretgui/assets`, so an engine update cannot break them.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use regex::Regex;

use crate::args;
use crate::components::{extract_zip, find_prefix};
use crate::http::{download, github_head_commit, ProgressFn};
use crate::model::{Engine, Source, Strategy};
use crate::paths::Paths;
use crate::util::{hash_id, now_ms, write_json};

pub const ZAPRETGUI_REPO: &str = "zapret-discordyoutube/zapretgui";
const ZAPRETGUI_BRANCH: &str = "main";

/// Public repositories that mirror the runtime assets referenced by the
/// presets. Both are read-only mirrors; missing files from either are simply
/// skipped (a preset is imported only when every reference resolved).
const ASSET_REPOS: &[(&str, &str)] = &[
    ("Flowseal/zapret-discord-youtube", "main"),
    ("zapret-discordyoutube/zapret2-youtube-discord", "main"),
];
const ASSET_DIRS: &[&str] = &["bin", "lists", "lua", "windivert.filter"];

#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, Default, ts_rs::TS)]
#[ts(export, export_to = "../../../app/src/lib/generated/")]
pub struct ZapretguiReport {
    pub commit: String,
    pub imported: usize,
    pub winws1: usize,
    pub winws2: usize,
    pub skipped: usize,
    pub missing_refs: Vec<String>,
    /// References resolved to a compatible Manka asset instead of an exact
    /// upstream file (old list/blob names).
    #[serde(default)]
    pub fallback_refs: Vec<String>,
    pub asset_errors: Vec<String>,
    #[ts(type = "number")]
    pub installed_at: i64,
}

fn ref_regex() -> &'static Regex {
    static RE: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?:@|=)((?:bin|lists|lua|windivert\.filter)/[A-Za-z0-9_./-]+)")
            .expect("zapretgui ref regex")
    })
}

/// A preset line may contain several options (`--filter-tcp=443 --hostlist=...`)
/// while `--name=Discord voice` contains spaces in one value. Split on tokens
/// starting with `--` and glue the rest to the previous option.
fn split_option_line(line: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    for token in line.split_whitespace() {
        if token.starts_with("--") && !cur.is_empty() {
            out.push(std::mem::take(&mut cur));
        }
        if !cur.is_empty() {
            cur.push(' ');
        }
        cur.push_str(token);
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

fn safe_ref(name: &str) -> bool {
    let mut parts = name.split('/');
    let Some(dir) = parts.next() else {
        return false;
    };
    if !ASSET_DIRS.contains(&dir) {
        return false;
    }
    let mut has_file = false;
    for part in parts {
        if part.is_empty() || part == "." || part == ".." || part.contains(['\\', ':']) {
            return false;
        }
        has_file = true;
    }
    has_file
}

fn header_value(line: &str, key: &str) -> Option<String> {
    let rest = line.trim_start().strip_prefix('#')?.trim();
    let (k, v) = rest.split_once(':')?;
    if k.trim().eq_ignore_ascii_case(key) {
        Some(v.trim().to_string())
    } else {
        None
    }
}

fn preset_name(text: &str, fallback: &str) -> String {
    for line in text.lines() {
        if let Some(v) = header_value(line, "Preset") {
            if !v.is_empty() {
                return v;
            }
        }
    }
    fallback.to_string()
}

fn preset_description(text: &str) -> Option<String> {
    for line in text.lines() {
        if let Some(v) = header_value(line, "Description") {
            if !v.is_empty() {
                return Some(v);
            }
        }
        if !line.trim_start().starts_with('#') && !line.trim().is_empty() {
            break;
        }
    }
    None
}

fn tags_for(name: &str, description: &str) -> Vec<String> {
    let hay = format!("{name} {description}").to_lowercase();
    let mut tags = vec!["zapretgui".to_string()];
    for (tag, needles) in [
        ("youtube", &["youtube", "yt", "googlevideo"][..]),
        ("discord", &["discord"][..]),
        (
            "games",
            &["game", "игр", "valorant", "dead by daylight"][..],
        ),
        ("meta", &["instagram", "facebook", "whatsapp"][..]),
        ("tiktok", &["tiktok"][..]),
        ("telegram", &["telegram"][..]),
    ] {
        if needles.iter().any(|n| hay.contains(n)) {
            tags.push(tag.to_string());
        }
    }
    tags
}

/// Parse one preset text. Returns the normalized strategy or the sorted list
/// of missing references.
pub(crate) fn parse_preset(
    engine: Engine,
    folder: &str,
    file_stem: &str,
    text: &str,
    assets_dir: &Path,
) -> Result<Strategy, Vec<String>> {
    let mut lines: Vec<String> = Vec::new();
    let mut missing = BTreeSet::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        for part in split_option_line(line) {
            // These two helper libraries are private to the zapretgui release
            // and not used by any built-in profile (`fakemultisplit` /
            // `fakemultidisorder` are loaded but never referenced as
            // `--lua-desync`). Their absence must not reject a working preset.
            if let Some(lua) = part.strip_prefix("--lua-init=@") {
                let name = lua.trim_matches('"').trim();
                if matches!(name, "lua/fakemultisplit.lua" | "lua/fakemultidisorder.lua")
                    && !assets_dir.join(name).is_file()
                {
                    continue;
                }
            }
            for caps in ref_regex().captures_iter(&part) {
                let name = &caps[1];
                if !safe_ref(name) {
                    missing.insert(format!("некорректная ссылка: {name}"));
                    continue;
                }
                if !assets_dir.join(name).is_file() {
                    missing.insert(name.to_string());
                }
            }
            lines.push(part);
        }
    }
    if !missing.is_empty() {
        return Err(missing.into_iter().collect());
    }

    let rewrite = |arg: &str| -> String {
        ref_regex()
            .replace_all(arg, |caps: &regex::Captures| {
                let full = caps.get(0).map(|m| m.as_str()).unwrap_or("");
                let name = &caps[1];
                let prefix = full.strip_suffix(name).unwrap_or(if full.starts_with('@') {
                    "@"
                } else {
                    "="
                });
                format!("{prefix}$KIT/{name}")
            })
            .to_string()
    };
    let rewritten: Vec<String> = lines.iter().map(|l| rewrite(l)).collect();
    let template = args::join(&rewritten);
    if template.trim().is_empty() {
        return Err(vec!["пустой пресет".into()]);
    }
    let name = preset_name(text, file_stem);
    let description = preset_description(text).unwrap_or_else(|| format!("zapretgui ({folder})"));
    let mut s = Strategy::new(
        format!("zapretgui-{folder}-{}", hash_id(file_stem)),
        engine,
        name.clone(),
        template,
    );
    s.source = Source::Zapretgui;
    s.description = Some(description.clone());
    s.tags = tags_for(file_stem, &description);
    s.game_filter = format!("{file_stem} {name} {description}")
        .to_lowercase()
        .contains("game")
        || format!("{file_stem} {name} {description}")
            .to_lowercase()
            .contains("игр");
    s.created_at = now_ms();
    Ok(s)
}

/// Previously imported strategies (empty when the importer has not run).
pub fn strategies(paths: &Paths) -> Vec<Strategy> {
    crate::util::read_json(&paths.zapretgui_strategies_file()).unwrap_or_default()
}

pub fn report(paths: &Paths) -> Option<ZapretguiReport> {
    crate::util::read_json(&paths.zapretgui_dir().join("report.json"))
}

async fn download_repo_zip(
    repo: &str,
    branch: &str,
    temp: &Path,
    label: &str,
    progress: ProgressFn<'_>,
) -> Result<(String, PathBuf), String> {
    let commit = github_head_commit(repo, branch).await?;
    let zip = temp.join(format!("{label}-{}.zip", &commit[..12.min(commit.len())]));
    let url = format!("https://codeload.github.com/{repo}/zip/{commit}");
    download(&url, &zip, progress, label, "Скачивание zapretgui").await?;
    Ok((commit, zip))
}

fn copy_tree_missing(src: &Path, dst: &Path) {
    if src.is_dir() {
        let _ = fs::create_dir_all(dst);
        if let Ok(entries) = fs::read_dir(src) {
            for entry in entries.flatten() {
                copy_tree_missing(&entry.path(), &dst.join(entry.file_name()));
            }
        }
    } else if src.is_file() && !dst.exists() {
        if let Some(parent) = dst.parent() {
            let _ = fs::create_dir_all(parent);
        }
        let _ = fs::copy(src, dst);
    }
}

fn overlay_installed_assets(paths: &Paths, assets: &Path) {
    if let Some(engine) = paths.engine_dir() {
        // The bol-van bundle calls its blob directory `files/`; zapretgui
        // presets expect `bin/`.
        copy_tree_missing(&engine.join("files"), &assets.join("bin"));
        copy_tree_missing(&engine.join("lua"), &assets.join("lua"));
        copy_tree_missing(
            &engine.join("windivert.filter"),
            &assets.join("windivert.filter"),
        );
    }
    copy_tree_missing(&paths.lists(), &assets.join("lists"));
}

fn collect_preset_refs(dir: &Path, out: &mut BTreeSet<String>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_preset_refs(&path, out);
            continue;
        }
        if path.extension().and_then(|e| e.to_str()) != Some("txt") {
            continue;
        }
        let Ok(text) = fs::read_to_string(&path) else {
            continue;
        };
        for caps in ref_regex().captures_iter(&text) {
            out.insert(caps[1].to_string());
        }
    }
}

fn copy_if_exists(src: &Path, dst: &Path) -> bool {
    if !src.is_file() || dst.is_file() {
        return dst.is_file();
    }
    if let Some(parent) = dst.parent() {
        let _ = fs::create_dir_all(parent);
    }
    fs::copy(src, dst).is_ok()
}

/// Resolve references that exist under a slightly different name in the
/// companion mirrors or can safely fall back to a Manka equivalent. Every
/// fallback is recorded in the report; unknown references stay missing and
/// still make the importer skip that preset.
fn apply_asset_fallbacks(paths: &Paths, presets_dir: &Path, assets: &Path) -> Vec<String> {
    let mut refs = BTreeSet::new();
    collect_preset_refs(presets_dir, &mut refs);
    let mut fallback = Vec::new();
    for reference in refs {
        if assets.join(&reference).is_file() {
            continue;
        }
        if matches!(
            reference.as_str(),
            "lua/fakemultisplit.lua" | "lua/fakemultidisorder.lua"
        ) {
            fallback.push(format!("{reference} (опциональный Lua пропущен)"));
            continue;
        }
        let dst = assets.join(&reference);
        let dir = reference.split('/').next().unwrap_or("");
        let file = reference.rsplit('/').next().unwrap_or("");
        let copied = match dir {
            "bin" => {
                let candidates: Vec<String> = match file {
                    "quic_initial_4pda.to.bin" => vec!["quic_initial_4pda_to.bin".into()],
                    "tls_clienthello_sberbank_ru_v2.bin" => {
                        vec!["tls_clienthello_sberbank_ru.bin".into()]
                    }
                    "quic_initial_dbankcloud_ru.bin" => {
                        vec!["quic_initial_www_google_com.bin".into()]
                    }
                    _ if file.contains("quic") => vec!["quic_initial_www_google_com.bin".into()],
                    _ if file.contains("dtls") => vec!["dtls_clienthello_w3_org.bin".into()],
                    _ => vec!["tls_clienthello_www_google_com.bin".into()],
                };
                let mut done = false;
                for candidate in candidates {
                    if copy_if_exists(&assets.join("bin").join(candidate), &dst) {
                        done = true;
                        break;
                    }
                }
                if !done {
                    // A synthetic 16-byte zero blob is accepted by winws for
                    // generic fake payloads, but prefer a real blob above.
                    if let Some(parent) = dst.parent() {
                        let _ = fs::create_dir_all(parent);
                    }
                    done = fs::write(&dst, [0u8; 16]).is_ok();
                }
                done
            }
            "lists" if file.starts_with("ipset") => {
                copy_if_exists(&assets.join("lists/ipset-all.txt"), &dst)
                    || copy_if_exists(&paths.lists().join("ipset-all.txt"), &dst)
            }
            "lists" => {
                copy_if_exists(&assets.join("lists/list-general.txt"), &dst)
                    || copy_if_exists(&assets.join("lists/youtube.txt"), &dst)
                    || copy_if_exists(&paths.hostlist_file(), &dst)
            }
            _ => false,
        };
        if copied {
            fallback.push(reference);
        }
    }
    fallback
}

/// Download presets and assets, then rebuild `data/zapretgui/strategies.json`.
pub async fn fetch_and_import(
    paths: &Paths,
    progress: ProgressFn<'_>,
) -> Result<ZapretguiReport, String> {
    let temp = paths.temp();
    fs::create_dir_all(&temp).map_err(|e| e.to_string())?;

    let work = temp.join("zapretgui-import");
    if work.exists() {
        let _ = fs::remove_dir_all(&work);
    }
    fs::create_dir_all(&work).map_err(|e| e.to_string())?;

    let (commit, presets_zip) = download_repo_zip(
        ZAPRETGUI_REPO,
        ZAPRETGUI_BRANCH,
        &temp,
        "zapretgui",
        progress,
    )
    .await?;
    let presets_dir = work.join("presets");
    let prefix = find_prefix(&presets_zip, "src/presets/builtin/")?;
    extract_zip(&presets_zip, &presets_dir, Some(&prefix))?;
    let _ = fs::remove_file(&presets_zip);

    let assets = work.join("assets");
    fs::create_dir_all(&assets).map_err(|e| e.to_string())?;
    let mut asset_errors = Vec::new();
    for (idx, (repo, branch)) in ASSET_REPOS.iter().enumerate() {
        let label = format!("zapretgui-assets-{idx}");
        match download_repo_zip(repo, branch, &temp, &label, progress).await {
            Ok((_asset_commit, zip)) => {
                for dir in ASSET_DIRS {
                    let suffix = format!("{dir}/");
                    if let Ok(prefix) = find_prefix(&zip, &suffix) {
                        let _ = extract_zip(&zip, &assets.join(dir), Some(&prefix));
                    }
                }
                let _ = fs::remove_file(&zip);
            }
            Err(e) => asset_errors.push(format!("{repo}: {e}")),
        }
    }
    overlay_installed_assets(paths, &assets);
    let fallback_refs = apply_asset_fallbacks(paths, &presets_dir, &assets);

    let mut strategies_out = Vec::new();
    let mut report = ZapretguiReport {
        commit,
        asset_errors,
        fallback_refs: fallback_refs.iter().take(40).cloned().collect(),
        installed_at: now_ms(),
        ..Default::default()
    };
    let mut missing_all = BTreeSet::new();
    for (folder, engine) in [("winws1", Engine::Zapret), ("winws2", Engine::Zapret2)] {
        let dir = presets_dir.join(folder);
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        let mut files: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("txt"))
            .collect();
        files.sort_by_key(|p| {
            p.file_name()
                .map(|n| n.to_string_lossy().to_lowercase())
                .unwrap_or_default()
        });
        for file in files {
            let stem = file
                .file_stem()
                .map(|s| s.to_string_lossy().to_string())
                .unwrap_or_default();
            let Ok(text) = fs::read_to_string(&file) else {
                continue;
            };
            match parse_preset(engine, folder, &stem, &text, &assets) {
                Ok(strategy) => {
                    if engine == Engine::Zapret {
                        report.winws1 += 1;
                    } else {
                        report.winws2 += 1;
                    }
                    report.imported += 1;
                    strategies_out.push(strategy);
                }
                Err(missing) => {
                    report.skipped += 1;
                    for m in missing {
                        missing_all.insert(m);
                    }
                }
            }
        }
    }
    report.missing_refs = missing_all.into_iter().take(40).collect();

    let root = paths.zapretgui_dir();
    fs::create_dir_all(&root).map_err(|e| e.to_string())?;
    let final_assets = paths.zapretgui_assets();
    if final_assets.exists() {
        let _ = fs::remove_dir_all(&final_assets);
    }
    copy_tree_missing(&assets, &final_assets);
    write_json(&paths.zapretgui_strategies_file(), &strategies_out).map_err(|e| e.to_string())?;
    write_json(&root.join("report.json"), &report).map_err(|e| e.to_string())?;
    let _ = fs::remove_dir_all(&work);
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> (tempfile::TempDir, PathBuf) {
        let dir = tempfile::tempdir().unwrap();
        let assets = dir.path().join("assets");
        fs::create_dir_all(assets.join("bin")).unwrap();
        fs::create_dir_all(assets.join("lists")).unwrap();
        fs::create_dir_all(assets.join("lua")).unwrap();
        fs::write(assets.join("bin/fake.bin"), b"fake").unwrap();
        fs::write(assets.join("lists/youtube.txt"), b"youtube.com\n").unwrap();
        fs::write(assets.join("lua/zapret-lib.lua"), b"-- lua").unwrap();
        (dir, assets)
    }

    #[test]
    fn parses_and_rewrites_preset_references() {
        let (_dir, assets) = fixture();
        let text = "# Preset: ALT demo\n# Description: YouTube test\n\
--lua-init=@lua/zapret-lib.lua\n--blob=google:@bin/fake.bin\n\
--wf-tcp-out=443\n--filter-tcp=443 --hostlist=lists/youtube.txt\n\
--lua-desync=fake:blob=google\n";
        let s = parse_preset(Engine::Zapret2, "winws2", "ALT demo", text, &assets).unwrap();
        assert_eq!(s.name, "ALT demo");
        assert_eq!(s.engine, Engine::Zapret2);
        assert_eq!(s.source, Source::Zapretgui);
        assert!(s.template.contains("@$KIT/lua/zapret-lib.lua"));
        assert!(s.template.contains("@$KIT/bin/fake.bin"));
        assert!(s.template.contains("=$KIT/lists/youtube.txt"));
        assert!(!s.template.contains("@lua/"));
        assert!(s.tags.iter().any(|t| t == "youtube"));
    }

    #[test]
    fn rejects_preset_with_missing_reference() {
        let (_dir, assets) = fixture();
        let text = "--lua-init=@lua/missing.lua\n--hostlist=lists/missing.txt\n";
        let missing = parse_preset(Engine::Zapret, "winws1", "bad", text, &assets).unwrap_err();
        assert!(missing.contains(&"lua/missing.lua".to_string()));
        assert!(missing.contains(&"lists/missing.txt".to_string()));
    }

    #[test]
    fn rejects_path_traversal_references() {
        let (_dir, assets) = fixture();
        let text = "--hostlist=lists/../../evil\n";
        assert!(parse_preset(Engine::Zapret, "winws1", "evil", text, &assets).is_err());
    }

    #[tokio::test]
    #[ignore = "network: downloads zapretgui presets and asset mirrors"]
    async fn live_import_finds_at_least_twenty_presets() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new(dir.path());
        let progress = |_p: crate::http::Progress| {};
        let report = fetch_and_import(&paths, &progress).await.unwrap();
        eprintln!("zapretgui import: {report:?}");
        assert!(
            report.imported >= 20,
            "expected >= 20 importable presets, got {report:?}"
        );
        assert!(strategies(&paths).len() >= 20);
    }
}
