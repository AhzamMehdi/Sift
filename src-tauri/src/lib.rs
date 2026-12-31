mod app_icons;
mod apps;
mod bloat;
mod categories;
mod changes;
mod closing;
mod clean;
mod cmd_removal;
mod cmd_setup;
mod cmd_system;
mod cmd_tools;
mod commands;
mod db;
mod dns;
mod drivers;
mod dupes;
mod error;
mod features;
mod jobs;
mod junk;
mod launch;
mod leftovers;
mod model;
mod packages;
mod panels;
mod phone;
mod platform;
mod plugged;
mod power;
mod removal;
mod repair;
mod restore;
mod safety;
mod scan;
mod services;
mod shell;
mod startup;
mod tasks;
mod tools;
mod tray;
mod tweaks;
mod uninstall;
mod updates;
#[cfg(feature = "vorp")]
mod update;
#[cfg(feature = "vorp")]
mod vorp;
mod winget;
#[cfg(windows)]
mod winreg;
#[cfg(windows)]
mod wmi;
mod wu;

use std::sync::Mutex;

use tauri::{Emitter, Manager};
use tracing_subscriber::EnvFilter;

fn init_logging(log_dir: Option<std::path::PathBuf>) {
    let filter = EnvFilter::try_from_env("SIFT_LOG").unwrap_or_else(|_| EnvFilter::new("info"));
    let builder = tracing_subscriber::fmt().with_env_filter(filter).with_target(false).with_thread_names(true);

    let file = log_dir.and_then(|dir| {
        std::fs::create_dir_all(&dir).ok()?;
        std::fs::OpenOptions::new().create(true).append(true).open(dir.join("sift.log")).ok()
    });
    let result = match file {
        Some(f) => builder.with_ansi(false).with_writer(Mutex::new(f)).try_init(),
        None => builder.try_init(),
    };
    if let Err(e) = result {
        eprintln!("logging already initialised: {e}");
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let args = launch::args();
    let launch_scan = launch::scan_request(args.get(1..).unwrap_or_default());
    let builder = tauri::Builder::default()
        // First: a second launch hands its arguments to the open window and exits here,
        // before anything else starts.
        .plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
            cmd_system::bring_to_front(app);
            if let Some(path) = launch::scan_request(argv.get(1..).unwrap_or_default()) {
                tracing::info!(%path, "scan requested from File Explorer");
                let _ = app.emit(launch::SCAN_EVENT, path);
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        // Before the setup hook: the main window exists, and sends events, by then.
        .manage(tray::TrayState::default())
        .on_window_event(tray::on_window_event);
    #[cfg(feature = "vorp")]
    let builder = builder.plugin(tauri_plugin_updater::Builder::new().build()).manage(update::UpdateState::default());
    builder
        .setup(move |app| {
            let log_dir = app.path().app_log_dir().ok();
            init_logging(log_dir.clone());
            let data_dir = app.path().app_data_dir()?;
            let db_path = data_dir.join("sift.sqlite");
            db::init(&db_path)?;
            let elevated = platform::is_elevated();
            tracing::info!(db = %db_path.display(), elevated, version = env!("CARGO_PKG_VERSION"), vorp = cfg!(feature = "vorp"), "Sift started");
            app.manage(commands::AppState::new(db_path, log_dir, elevated));
            #[cfg(feature = "vorp")]
            app.manage(vorp::VorpState::load(data_dir.join("vorp-session.bin")));
            if let Some(path) = &launch_scan {
                tracing::info!(%path, "started to scan a folder from File Explorer");
            }
            app.manage(launch::LaunchScan(Mutex::new(launch_scan)));
            tray::setup(app.handle())?;
            closing::listen(app.handle());
            plugged::listen(app.handle());
            cmd_system::show_window_fallback(app.handle());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_system_info,
            #[cfg(feature = "vorp")]
            vorp::vorp_session,
            #[cfg(feature = "vorp")]
            vorp::vorp_sign_in,
            #[cfg(feature = "vorp")]
            vorp::vorp_verify_2fa,
            #[cfg(feature = "vorp")]
            vorp::vorp_request_code,
            #[cfg(feature = "vorp")]
            vorp::vorp_verify_code,
            #[cfg(feature = "vorp")]
            vorp::vorp_sign_out,
            #[cfg(feature = "vorp")]
            vorp::vorp_report_usage,
            #[cfg(feature = "vorp")]
            vorp::vorp_open_site,
            #[cfg(feature = "vorp")]
            update::check_update,
            #[cfg(feature = "vorp")]
            update::install_update,
            commands::list_drives,
            commands::list_phones,
            commands::list_scans,
            commands::get_scan,
            commands::start_scan,
            commands::cancel_scan,
            commands::get_active_scan,
            commands::get_tree,
            commands::get_children,
            commands::get_entry_details,
            commands::search_entries,
            cmd_system::get_icons,
            cmd_system::get_type_names,
            cmd_system::reveal_path,
            cmd_system::open_folder,
            cmd_system::reveal_entry,
            cmd_system::show_properties,
            cmd_system::show_entry_properties,
            cmd_system::set_window_theme,
            cmd_system::app_ready,
            cmd_system::quit_app,
            cmd_system::clear_scan_history,
            cmd_system::get_system_details,
            cmd_system::get_accent_palette,
            cmd_system::take_launch_scan,
            cmd_tools::list_installed_apps,
            cmd_tools::list_startup_items,
            cmd_tools::list_scheduled_tasks,
            cmd_tools::list_services,
            cmd_tools::get_junk_report,
            cmd_tools::measure_junk,
            cmd_tools::find_large_files,
            cmd_tools::find_duplicates,
            cmd_tools::verify_duplicates,
            cmd_tools::cancel_duplicate_verification,
            cmd_tools::find_empty_folders,
            cmd_tools::get_insights,
            cmd_tools::list_safety_rules,
            cmd_tools::locate_path,
            cmd_removal::plan_removal,
            cmd_removal::remove_entries,
            cmd_removal::get_removal_log,
            cmd_removal::clean_junk,
            cmd_removal::cancel_junk_clean,
            cmd_removal::set_startup_enabled,
            cmd_removal::set_task_enabled,
            cmd_removal::set_service_automatic,
            cmd_removal::list_tweaks,
            cmd_removal::apply_tweaks,
            cmd_removal::list_power_plans,
            cmd_removal::set_power_plan,
            cmd_removal::add_power_plan,
            cmd_removal::list_power_modes,
            cmd_removal::set_power_mode,
            cmd_removal::list_dns,
            cmd_removal::set_dns,
            cmd_removal::get_update_settings,
            cmd_removal::set_update_mode,
            cmd_removal::list_features,
            cmd_removal::set_feature,
            cmd_removal::list_repairs,
            cmd_removal::run_repair,
            cmd_system::list_panels,
            cmd_system::open_panel,
            cmd_removal::list_changes,
            cmd_removal::undo_change,
            cmd_removal::create_restore_point,
            cmd_removal::open_system_protection,
            cmd_removal::recent_uninstalls,
            cmd_removal::find_leftovers,
            cmd_removal::start_tracking,
            cmd_removal::finish_tracking,
            cmd_removal::cancel_tracking,
            cmd_removal::recorded_installs,
            cmd_removal::remove_leftovers,
            cmd_removal::uninstall_app,
            cmd_setup::check_updates,
            cmd_setup::install_windows_update,
            cmd_setup::cancel_windows_update,
            cmd_setup::list_drivers,
            cmd_setup::backup_drivers,
            cmd_setup::check_apps,
            cmd_setup::install_app,
            cmd_setup::update_app,
            cmd_setup::list_bloat,
            cmd_setup::remove_bloat,
            tray::set_tray_settings,
            tray::hide_to_tray,
            tray::tray_action,
            tray::tray_panel_ready,
            tray::tray_panel_hide,
            tray::tray_panel_size,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Sift");
}
