//! Installs the real components into the default Manka data directory and
//! activates the universal built-in strategy. Run once on a fresh machine:
//!
//!   cargo run -p manka-core --example setup
//!
//! The Tauri app will then start the engine on its next launch.

use manka_core::model::Engine;
use manka_core::paths::Paths;
use manka_core::{components, repository, store, Settings};

#[tokio::main]
async fn main() -> Result<(), String> {
    let paths = Paths::detect();
    paths.ensure().map_err(|e| e.to_string())?;
    manka_core::settings::ensure_exclude_list(&paths).map_err(|e| e.to_string())?;
    println!("data dir: {}", paths.root().display());

    let noop = |p: components::Progress| {
        if p.percent.is_multiple_of(20) {
            println!("{} {}%", p.stage, p.percent);
        }
    };

    let commit = components::latest_zapret_commit().await?;
    components::install_zapret(&paths, &commit, &noop, false).await?;
    println!("zapret: {}", components::zapret_version_label(&commit));

    let release = components::latest_tgws_release().await?;
    components::install_tgws(&paths, &release, &noop, false).await?;
    println!("tgws: {}", release.tag);

    // Refresh the CDPI index and install every strategy kit and domain-list
    // subscription. The wizard's step 3 runs the same core entry point.
    let report = store::install_all(&paths, &noop).await;
    if report.store_index_ok {
        for kit in &report.kits {
            match &kit.error {
                Some(e) => println!("kit {}: failed: {e}", kit.store_id),
                None => println!("kit {}: ok", kit.store_id),
            }
        }
    } else {
        println!("store: {}", report.store_error.unwrap_or_default());
    }

    let presets = store::installed_presets(&paths);
    let mut rendered = 0;
    let mut render_errors: Vec<String> = Vec::new();
    for preset in &presets {
        let kit = preset.kit_id.as_ref().map(|id| paths.kit(id));
        match manka_core::args::render(
            preset,
            &Settings::default(),
            &paths,
            paths.engine_dir().as_deref(),
            kit.as_deref(),
        ) {
            Ok(r) if r.args.iter().any(|a| a.starts_with("--wf-tcp")) => rendered += 1,
            Ok(_) => render_errors.push(format!("{}: no wf filter", preset.name)),
            Err(e) => render_errors.push(format!("{}: {e}", preset.name)),
        }
    }
    println!(
        "kit presets: {} parsed, {} renderable, errors: {}",
        presets.len(),
        rendered,
        render_errors.len()
    );
    for e in render_errors.iter().take(5) {
        println!("  render error: {e}");
    }

    let mut settings = Settings::load(&paths).settings;
    if let Some(s) = repository::all(&paths)
        .into_iter()
        .find(|s| s.engine == Engine::Zapret2 && s.id == "builtin-z2-faketls")
    {
        settings.set_active(Engine::Zapret2, s.id.clone());
        settings.engine = Engine::Zapret2;
        println!("active strategy: {}", s.name);
    }
    settings.enabled = true;
    settings.save(&paths).map_err(|e| e.to_string())?;
    println!("settings saved");
    Ok(())
}
