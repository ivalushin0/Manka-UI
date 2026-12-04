//! Strategy repository: built-in, store kits, user and auto strategies.

use std::collections::{BTreeMap, BTreeSet};

use crate::model::{Engine, Source, Strategy};
use crate::paths::Paths;
use crate::settings::Settings;

pub fn user_strategies(paths: &Paths) -> Vec<Strategy> {
    crate::util::read_json(&paths.presets_file()).unwrap_or_default()
}

pub fn save_user_strategies(paths: &Paths, list: &[Strategy]) -> Result<(), String> {
    crate::util::write_json(&paths.presets_file(), &list).map_err(|e| e.to_string())
}

pub fn all(paths: &Paths) -> Vec<Strategy> {
    let mut out = crate::builtin::builtin();
    out.extend(crate::store::installed_presets(paths));
    out.extend(user_strategies(paths));
    out
}

pub fn all_with_catalog(paths: &Paths, engine: Engine, full: bool) -> Vec<Strategy> {
    let mut out = all(paths);
    out.extend(crate::builtin::catalog(engine, full));
    out
}

pub fn by_id(paths: &Paths, id: &str) -> Option<Strategy> {
    all(paths).into_iter().find(|s| s.id == id)
}

/// The strategy a profile should run: the saved one, otherwise the first
/// built-in strategy for the engine.
pub fn active(paths: &Paths, settings: &Settings, engine: Engine) -> Option<Strategy> {
    let list = all(paths);
    if let Some(id) = settings.active_strategy(engine) {
        if let Some(s) = list.iter().find(|s| &s.id == id && s.engine == engine) {
            return Some(s.clone());
        }
    }
    list.into_iter()
        .find(|s| s.engine == engine && s.source == Source::Builtin)
}

/// Store a winning autoselection result as a reusable preset.
///
/// Reuse any existing preset with the same engine and command line first. This
/// is the Windows counterpart of the Android `applyStrategy` logic: applying a
/// built-in or CDPI strategy must not create an `auto-*` copy with the same
/// template and a different name.
pub fn save_auto(
    paths: &Paths,
    name: &str,
    engine: Engine,
    template: &str,
    percent: u32,
) -> Result<Strategy, String> {
    if let Some(mut existing) = all(paths)
        .into_iter()
        .find(|s| s.engine == engine && s.template == template)
    {
        if existing.source == Source::Auto {
            existing.score = Some(percent);
            existing.name = auto_display_name(engine, name, template);
            let _ = save_user(paths, existing.clone());
        }
        return Ok(existing);
    }
    let strategy = auto_strategy(engine, name, template, percent);
    let mut list = user_strategies(paths);
    list.push(strategy.clone());
    save_user_strategies(paths, &list)?;
    Ok(strategy)
}

fn auto_modes(name: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for token in name.split_whitespace() {
        let value = token
            .strip_prefix("--lua-desync=")
            .or_else(|| token.strip_prefix("--dpi-desync="));
        let Some(value) = value else { continue };
        let head = value.split(':').next().unwrap_or(value);
        for mode in head.split(',') {
            let mode = mode.trim();
            if !mode.is_empty() && !out.iter().any(|m| m == mode) {
                out.push(mode.to_string());
            }
        }
    }
    out
}

fn auto_display_name(engine: Engine, name: &str, template: &str) -> String {
    let modes = auto_modes(template);
    let engine = match engine {
        Engine::Zapret2 => "Zapret 2",
        Engine::Zapret => "Zapret 1",
        Engine::Byedpi => "ByeDPI",
    };
    if !modes.is_empty() {
        return format!("{engine} · {}", modes.join(" + "));
    }
    if !name.trim_start().starts_with('-') && !name.trim().is_empty() {
        return name.to_string();
    }
    let short: String = template
        .trim_start_matches('-')
        .replace("lua-desync=", "")
        .replace([':', '='], " ")
        .split_whitespace()
        .take(8)
        .collect::<Vec<_>>()
        .join(" ");
    format!("{engine} · {short}")
}

fn auto_strategy(engine: Engine, name: &str, template: &str, percent: u32) -> Strategy {
    // the engine is part of the id: the same template can exist for both
    // winws and winws2 and they must not collide in presets.json
    let id = format!("auto-{}-{}", engine.id(), crate::util::hash_id(template));
    let mut s = Strategy::new(
        id,
        engine,
        auto_display_name(engine, name, template),
        template,
    );
    s.source = Source::Auto;
    s.score = Some(percent);
    s.created_at = crate::util::now_ms();
    s
}

fn template_key(engine: Engine, template: &str) -> (String, String) {
    (engine.id().to_string(), template.to_string())
}

fn remap_reference(value: &mut String, remap: &BTreeMap<String, String>) {
    if let Some(new) = remap.get(value) {
        if !new.is_empty() {
            *value = new.clone();
        }
    }
}

/// Remove autoselect leftovers that the current build would not create:
/// copies of built-in/store presets, and unreferenced generated presets.
/// Referenced autos (active, known-good, network profiles) stay and keep their
/// score; their names are normalized to `Zapret 2 · fake + multisplit`.
pub fn cleanup_autos(paths: &Paths, settings: &mut Settings) -> Result<usize, String> {
    let mut users = user_strategies(paths);
    if users.is_empty() {
        return Ok(0);
    }

    let mut canonical: BTreeMap<(String, String), String> = BTreeMap::new();
    for s in crate::builtin::builtin() {
        canonical
            .entry(template_key(s.engine, &s.template))
            .or_insert(s.id);
    }
    for s in crate::store::installed_presets(paths) {
        canonical
            .entry(template_key(s.engine, &s.template))
            .or_insert(s.id);
    }
    for s in &users {
        if s.source != Source::Auto {
            canonical
                .entry(template_key(s.engine, &s.template))
                .or_insert_with(|| s.id.clone());
        }
    }

    let mut referenced: BTreeSet<String> = settings.active.values().cloned().collect();
    for id in [
        &settings.last_known_good,
        &settings.watchdog_prev_strategy,
        &settings.watchdog_applied_strategy,
    ] {
        if !id.is_empty() {
            referenced.insert(id.clone());
        }
    }
    for profile in settings.network_profiles.values() {
        if !profile.strategy_id.is_empty() {
            referenced.insert(profile.strategy_id.clone());
        }
    }

    let mut keep: Vec<Strategy> = Vec::with_capacity(users.len());
    let mut remap: BTreeMap<String, String> = BTreeMap::new();
    let mut kept_auto: BTreeMap<(String, String), String> = BTreeMap::new();
    let mut removed = 0usize;
    let mut changed = false;

    for mut s in users.drain(..) {
        if s.source != Source::Auto {
            keep.push(s);
            continue;
        }
        let key = template_key(s.engine, &s.template);
        if let Some(id) = canonical.get(&key) {
            remap.insert(s.id.clone(), id.clone());
            removed += 1;
            changed = true;
            continue;
        }
        if let Some(id) = kept_auto.get(&key) {
            remap.insert(s.id.clone(), id.clone());
            removed += 1;
            changed = true;
            continue;
        }
        if !referenced.contains(&s.id) {
            remap.insert(s.id.clone(), String::new());
            removed += 1;
            changed = true;
            continue;
        }
        let normalized = auto_display_name(s.engine, &s.name, &s.template);
        if normalized != s.name {
            s.name = normalized;
            changed = true;
        }
        kept_auto.insert(key, s.id.clone());
        keep.push(s);
    }

    if changed {
        save_user_strategies(paths, &keep)?;
    }
    for value in settings.active.values_mut() {
        remap_reference(value, &remap);
    }
    remap_reference(&mut settings.last_known_good, &remap);
    remap_reference(&mut settings.watchdog_prev_strategy, &remap);
    remap_reference(&mut settings.watchdog_applied_strategy, &remap);
    for profile in settings.network_profiles.values_mut() {
        remap_reference(&mut profile.strategy_id, &remap);
    }
    Ok(removed)
}

pub fn save_user(paths: &Paths, strategy: Strategy) -> Result<(), String> {
    let mut list = user_strategies(paths);
    list.retain(|s| s.id != strategy.id);
    list.push(strategy);
    save_user_strategies(paths, &list)
}

pub fn delete_user(paths: &Paths, id: &str) -> Result<(), String> {
    let mut list = user_strategies(paths);
    list.retain(|s| s.id != id);
    save_user_strategies(paths, &list)
}

/// Remember which strategy each engine uses.
pub fn set_active(
    paths: &Paths,
    settings: &mut Settings,
    engine: Engine,
    id: &str,
) -> Result<(), String> {
    settings.set_active(engine, id);
    settings.engine = engine;
    settings.save(paths).map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_auto_deduplicates_by_template() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new(dir.path());
        let a = save_auto(
            &paths,
            "Alpha",
            Engine::Zapret2,
            "--wf-tcp=443 --lua-desync=fake",
            80,
        )
        .unwrap();
        let b = save_auto(
            &paths,
            "Alpha 2",
            Engine::Zapret2,
            "--wf-tcp=443 --lua-desync=fake",
            95,
        )
        .unwrap();
        assert_eq!(a.id, b.id, "same template must map to the same preset");
        assert_eq!(b.score, Some(95), "score is refreshed");
        let list = user_strategies(&paths);
        assert_eq!(
            list.iter()
                .filter(|s| s.template == "--wf-tcp=443 --lua-desync=fake")
                .count(),
            1
        );
        // a different engine with the same template is a separate preset
        let c = save_auto(
            &paths,
            "Legacy",
            Engine::Zapret,
            "--wf-tcp=443 --lua-desync=fake",
            50,
        )
        .unwrap();
        assert_ne!(a.id, c.id);
    }

    #[test]
    fn save_auto_reuses_existing_builtin_instead_of_copying_it() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new(dir.path());
        let builtin = crate::builtin::builtin()
            .into_iter()
            .find(|s| s.engine == Engine::Zapret2)
            .unwrap();
        let saved = save_auto(
            &paths,
            "generated fragment",
            Engine::Zapret2,
            &builtin.template,
            90,
        )
        .unwrap();
        assert_eq!(saved.id, builtin.id);
        assert_eq!(saved.source, Source::Builtin);
        assert!(user_strategies(&paths).is_empty());
    }

    #[test]
    fn cleanup_removes_auto_copies_and_unreferenced_autos() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new(dir.path());
        let builtin = crate::builtin::builtin()
            .into_iter()
            .find(|s| s.engine == Engine::Zapret2)
            .unwrap();
        let mut duplicate = Strategy::new(
            "auto-old-duplicate",
            Engine::Zapret2,
            "Авто · 04.12 20:39 · fake",
            builtin.template.clone(),
        );
        duplicate.source = Source::Auto;
        let mut junk = Strategy::new(
            "auto-old-junk",
            Engine::Zapret2,
            "Авто · 05.12 00:44 · junk",
            "--lua-desync=multisplit:pos=1",
        );
        junk.source = Source::Auto;
        let mut keep = Strategy::new(
            "auto-keep",
            Engine::Zapret2,
            "Авто · 05.12 00:44 · fake blob fake_default_tls",
            "--lua-desync=fake:blob=fake_default_tls:tcp_md5",
        );
        keep.source = Source::Auto;
        keep.score = Some(76);
        save_user_strategies(&paths, &[duplicate, junk, keep]).unwrap();

        let mut settings = Settings::default();
        settings.active.insert("zapret2".into(), "auto-keep".into());
        let removed = cleanup_autos(&paths, &mut settings).unwrap();
        assert_eq!(removed, 2);
        assert_eq!(
            settings.active.get("zapret2").map(String::as_str),
            Some("auto-keep")
        );
        let list = user_strategies(&paths);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, "auto-keep");
        assert_eq!(list[0].name, "Zapret 2 · fake");
    }

    #[test]
    fn cleanup_maps_active_auto_to_builtin_template() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new(dir.path());
        let builtin = crate::builtin::builtin()
            .into_iter()
            .find(|s| s.engine == Engine::Zapret2)
            .unwrap();
        let mut duplicate = Strategy::new(
            "auto-old-duplicate",
            Engine::Zapret2,
            "Авто · 04.12 20:39 · fake",
            builtin.template.clone(),
        );
        duplicate.source = Source::Auto;
        save_user_strategies(&paths, &[duplicate]).unwrap();
        let mut settings = Settings::default();
        settings
            .active
            .insert("zapret2".into(), "auto-old-duplicate".into());
        cleanup_autos(&paths, &mut settings).unwrap();
        assert_eq!(
            settings.active.get("zapret2").map(String::as_str),
            Some(builtin.id.as_str())
        );
        assert!(user_strategies(&paths).is_empty());
    }

    #[test]
    fn delete_user_removes_only_target() {
        let dir = tempfile::tempdir().unwrap();
        let paths = Paths::new(dir.path());
        let a = save_auto(&paths, "A", Engine::Zapret2, "--x=1", 10).unwrap();
        let b = save_auto(&paths, "B", Engine::Zapret2, "--x=2", 20).unwrap();
        delete_user(&paths, &a.id).unwrap();
        let list = user_strategies(&paths);
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].id, b.id);
    }
}
