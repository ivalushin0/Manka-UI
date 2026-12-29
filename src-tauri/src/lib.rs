mod ai_auto;
mod background;
mod commands;
mod engine;
mod hub_client;
mod network_watch;
mod state;
mod tray;
mod updater;
mod whatsapp_media;

use std::sync::atomic::AtomicBool;
use std::sync::Mutex;
use std::time::Duration;

use manka_core::paths::Paths;
use manka_core::runner::ProcessManager;
use manka_core::settings::Settings;
use tauri::{Emitter, Manager};

pub use state::CoreState;

use crate::background::spawn_background_tasks;
use crate::commands::*;
use crate::engine::{bring_engine_up, start_proxy_impl, stop_everything};
use crate::state::{app_log, settings_of};
use crate::tray::{build_tray, create_tray_panel, refresh_tray, resize_tray_panel};

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // When relaunched with UAC (`--relaunch-wait`), wait briefly for the old
    // non-elevated instance to exit so `tauri_plugin_single_instance` binds
    // cleanly instead of waking up the dying instance.
    if std::env::args().any(|a| a == "--relaunch-wait") {
        let self_pid = std::process::id();
        let self_name = std::env::current_exe()
            .ok()
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_string()));
        if let Some(name) = self_name {
            for _ in 0..30 {
                let other_alive = manka_core::util::find_processes(&[&name])
                    .into_iter()
                    .any(|(pid, _, _)| pid != self_pid);
                if !other_alive {
                    break;
                }
                std::thread::sleep(Duration::from_millis(100));
            }
        } else {
            std::thread::sleep(Duration::from_millis(800));
        }
    }

    let paths = Paths::detect();
    let _ = paths.ensure();
    let _ = manka_core::settings::ensure_exclude_list(&paths);
    let _ = manka_core::settings::ensure_hostlist(&paths);
    // Builds effective-hostlist.txt: built-in + remote + proxy CF domains.
    let _ = manka_core::lists::ensure_defaults(&paths);
    let loaded = Settings::load(&paths);
    let recovery_pending = loaded.recovery.is_some();
    let mut settings = loaded.settings;
    let mut settings_dirty = false;
    if !recovery_pending {
        if settings.tgws_secret.trim().is_empty() {
            settings.tgws_secret = Settings::default().tgws_secret;
            settings_dirty = true;
        }
        // Upgrades from pre-wizard versions already have the engine: they must
        // never see the first-run wizard.
        if !settings.setup_completed && paths.engine_dir().is_some() {
            settings.setup_completed = true;
            settings_dirty = true;
        }
        // Older autoselection runs saved every tested candidate as a new auto
        // preset. Remove copies of built-in/store strategies and unreferenced
        // leftovers once, then never create them again.
        let removed = manka_core::repository::cleanup_autos(&paths, &mut settings).unwrap_or(0);
        if removed > 0 {
            settings_dirty = true;
            manka_core::util::append_log(
                &paths.logs().join("app.log"),
                &format!("cleanup: removed {removed} duplicate/unused auto presets"),
            );
        }
        // Kits retired from the catalog (Zapret-Discord-Youtube v1 → replaced by
        // Flowseal 2.0 / zapret2 port) must not linger on disk once nothing
        // references them.
        let pruned = manka_core::store::prune_removed(&paths, &settings);
        if !pruned.is_empty() {
            manka_core::util::append_log(
                &paths.logs().join("app.log"),
                &format!("cleanup: removed outdated kits: {}", pruned.join(", ")),
            );
            let _ = manka_core::lists::rebuild_effective(&paths);
        }
    }
    if settings_dirty {
        let _ = settings.save(&paths);
    }

    let state = CoreState {
        paths,
        settings: Mutex::new(settings),
        processes: ProcessManager::default(),
        cancel: AtomicBool::new(false),
        auto_lock: tokio::sync::Mutex::new(()),
        engine_lock: tokio::sync::Mutex::new(()),
        network_changed: tokio::sync::Notify::new(),
        ai_network_changed: tokio::sync::Notify::new(),
        list_check_cancel: AtomicBool::new(false),
        list_check_lock: tokio::sync::Mutex::new(()),
        monitor: Mutex::new(manka_core::monitor::MonitorState::default()),
        tray: Mutex::new(None),
        last_engine_error: Mutex::new(None),
        settings_recovery: Mutex::new(loaded.recovery),
    };

    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.show();
                let _ = window.set_focus();
            }
        }))
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_clipboard_manager::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(state)
        .setup(move |app| {
            // Only the primary instance reaches setup; a second launch just
            // focuses the running window. Cleaning stale components here keeps
            // a second launch from killing the live engine. With MankaHubd the
            // engine belongs to the service, so the cleanup would kill healthy
            // children — skip it while the pipe answers.
            let cleanup = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                let state = cleanup.state::<CoreState>();
                if !manka_core::util::is_elevated() || crate::hub_client::is_active().await {
                    return;
                }
                let killed = manka_core::util::kill_stale_components(&state.paths.components());
                if killed > 0 {
                    app_log(
                        &state,
                        &format!("cleaned up {killed} stale component process(es)"),
                    );
                }
            });
            build_tray(app)?;
            create_tray_panel(app)?;
            // A fresh install must greet the user with the setup wizard, not
            // hide in the tray: start_minimized applies only after setup.
            let boot_settings = settings_of(&app.state::<CoreState>());
            let start_hidden =
                boot_settings.start_minimized && boot_settings.setup_completed && !recovery_pending;
            if !start_hidden {
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.show();
                    let _ = window.set_focus();
                }
            }
            let handle = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                let state = handle.state::<CoreState>();
                let boot = settings_of(&state);
                // Components, presets and kits stay in the admin-only part of
                // the data directory, but settings/hosts/logs live in `user/`,
                // which the installer makes writable for the current user. The
                // GUI can therefore start without UAC; the LocalSystem service
                // owns the engine. Without the service the engine still needs
                // administrator rights, so keep the old UAC relaunch there.
                let service_active = crate::hub_client::is_active().await;
                // Undo adapter DNS / IPv6 changes left by older builds before
                // any network probe, watchdog run or engine start.
                crate::commands::migrate_legacy_dns(&state, service_active).await;
                // Reset a previous `stop_all` hold on the service-owned Meta DNS. The setting
                // itself stays in settings.json and is reconciled by the daemon every few seconds.
                if service_active {
                    let _ = crate::hub_client::meta_dns_apply().await;
                }
                if !manka_core::util::dir_writable(&state.paths.user_dir()) {
                    if !manka_core::util::is_elevated() {
                        app_log(&state, "user data folder is not writable: relaunching with UAC");
                        let _ = crate::commands::relaunch_elevated_impl(&state).await;
                        return;
                    }
                    app_log(
                        &state,
                        "user data directory is not writable even when elevated — check folder permissions",
                    );
                }
                if !service_active && boot.enabled && !manka_core::util::is_elevated() {
                    app_log(&state, "not elevated and service is absent: relaunching with UAC");
                    let _ = crate::commands::relaunch_elevated_impl(&state).await;
                    return;
                }
                // The first-run wizard installs components and lists into the
                // admin-only part of data/, so it still needs UAC.
                if !boot.setup_completed && !manka_core::util::is_elevated() {
                    app_log(&state, "setup is not completed: relaunching with UAC");
                    let _ = crate::commands::relaunch_elevated_impl(&state).await;
                    return;
                }
                // Re-apply autostart settings: task created by 0.4.x started
                // only on AC power and could be stopped when the PC stopped
                // being idle. The scheduled task needs admin; the service
                // handles boot startup when it is installed.
                if boot.autostart && manka_core::util::is_elevated() {
                    let _ = crate::commands::apply_autostart(&state, true);
                }
                // A saved strategy belongs to one network. Apply the profile
                // for the network we are on now before starting the engine.
                crate::engine::apply_saved_network_profile(&state);
                crate::engine::prepare_startup_check(&state);
                let settings = settings_of(&state);
                if settings.enabled {
                    if manka_core::util::is_elevated() || service_active {
                        app_log(&state, "autostart: starting engine");
                        if let Err(e) = bring_engine_up(&state).await {
                            app_log(&state, &format!("autostart engine failed: {e}"));
                        }
                    } else {
                        app_log(&state, "autostart skipped: not elevated");
                    }
                }
                if settings.tgws_enabled {
                    if let Err(e) = start_proxy_impl(&state).await {
                        app_log(&state, &format!("autostart proxy failed: {e}"));
                    }
                }
                let _ = handle.emit("status-changed", ());
                refresh_tray(&handle).await;
            });
            // Keep the tray honest even when a child process dies on its own.
            let watcher = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                loop {
                    tokio::time::sleep(Duration::from_secs(4)).await;
                    refresh_tray(&watcher).await;
                }
            });
            let wa = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                let state = wa.state::<CoreState>();
                let log = state.paths.logs().join("app.log");
                whatsapp_media::set_enabled(settings_of(&state).meta_pac_enabled);
                whatsapp_media::set_services(
                    settings_of(&state).meta_pac_whatsapp,
                    settings_of(&state).meta_pac_instagram,
                );
                match whatsapp_media::start(log).await {
                    Ok((port, wa, ig)) => {
                        let edge = |ip: Option<std::net::IpAddr>| {
                            ip.map(|i| i.to_string())
                                .unwrap_or_else(|| "нет доступного".into())
                        };
                        app_log(
                            &state,
                            &format!(
                                "whatsapp/instagram proxy on 127.0.0.1:{port}, whatsapp edge {}, instagram edge {}",
                                edge(wa),
                                edge(ig)
                            ),
                        )
                    }
                    Err(e) => app_log(
                        &state,
                        &format!("whatsapp/instagram proxy not started: {e}"),
                    ),
                }
            });
            spawn_background_tasks(app.handle().clone());
            Ok(())
        })
        .on_window_event(|window, event| {
            // The tray panel is a borderless webview window, not a native
            // menu. It must never destroy itself on Alt+F4 / close; hide it.
            if window.label() == "tray" {
                match event {
                    tauri::WindowEvent::CloseRequested { api, .. } => {
                        api.prevent_close();
                        let _ = window.hide();
                    }
                    tauri::WindowEvent::Focused(false) if crate::tray::should_hide_on_blur() => {
                        // Clicking the desktop/another app closes the panel.
                        // The tray click itself is ignored for 600 ms so the
                        // open/close toggle does not fight the focus event.
                        let _ = window.hide();
                    }
                    _ => {}
                }
                return;
            }
            // When the main window comes forward, the tray panel should not
            // float above it. Focus loss alone is not used for hiding: on
            // Windows the tray click that opens the panel also takes focus,
            // which made the panel close and immediately reopen.
            if let tauri::WindowEvent::Focused(true) = event {
                if let Some(panel) = window.app_handle().get_webview_window("tray") {
                    let _ = panel.hide();
                }
            }
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                let app = window.app_handle();
                let close_to_tray = app
                    .state::<CoreState>()
                    .settings
                    .lock()
                    .map(|s| s.close_to_tray)
                    .unwrap_or(false);
                if close_to_tray {
                    api.prevent_close();
                    let _ = window.hide();
                } else {
                    // closing for real: stop the child processes first so no
                    // orphaned winws keeps intercepting traffic
                    api.prevent_close();
                    let app = app.clone();
                    tauri::async_runtime::spawn(async move {
                        let state = app.state::<CoreState>();
                        stop_everything(&state).await;
                        app.exit(0);
                    });
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_state,
            get_status,
            port_owner,
            stop_port_owner,
            save_settings,
            settings_recover,
            set_enabled,
            engine_start,
            engine_stop,
            set_active_strategy,
            set_strategy_option,
            set_strategy_flag,
            catalog,
            install_component,
            check_updates,
            rollback_component,
            tgws_start,
            tgws_stop,
            tgws_check,
            tgws_regenerate_secret,
            warp_status,
            warp_connect,
            warp_disconnect,
            warp_set_mode,
            warp_open_app,
            warp_split_apply,
            warp_split_disable,
            ai_status,
            ai_check,
            ai_set_enabled,
            ai_set_services,
            ai_set_override,
            ai_set_auto_check,
            ai_set_custom,
            ai_clear_custom,
            ipset_get,
            ipset_save,
            ipset_build,
            traffic_snapshot,
            running_apps,
            scan_installed_apps,
            store_refresh,
            store_items,
            store_install,
            store_remove,
            zapretgui_import,
            probe_targets,
            discover_site,
            compose_service_strategy,
            auto_start,
            auto_cancel,
            auto_apply,
            auto_apply_composite,
            get_history,
            read_log,
            log_info,
            clear_log,
            is_elevated,
            relaunch_elevated,
            kill_orphans,
            emergency_stop,
            full_uninstall,
            scan_environment,
            kill_conflicting,
            open_antivirus,
            open_url,
            show_main,
            resize_tray_panel,
            quit_app,
            app_update_check,
            app_update_install,
            open_data_dir,
            open_logs_dir,
            open_lists_dir,
            set_autostart,
            delete_strategy,
            restore_known_good,
            lists_status,
            setup_fetch_all,
            hostlist_check_start,
            hostlist_check_cancel,
            hostlist_check_load,
            lists_update_now,
            doctor_run,
            doctor_export,
            watchdog_check_now,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Manka");
}
