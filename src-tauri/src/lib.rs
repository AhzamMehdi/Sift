mod apps;
mod categories;
mod clean;
mod cmd_removal;
mod cmd_system;
mod cmd_tools;
mod commands;
mod db;
mod dupes;
mod error;
mod junk;
mod launch;
mod model;
mod packages;
mod platform;
mod removal;
mod safety;
mod scan;
mod shell;
mod startup;
mod tools;
mod uninstall;
mod update;
mod vorp;
#[cfg(windows)]
mod winreg;

use std::sync::Mutex;

use tauri::{Emitter, Manager};
use tracing_subscriber::EnvFilter;

fn init_logging(log_dir: Option<std::path::PathBuf>) {
    let filter = EnvFilter::try_from_env("WINBS_LOG").unwrap_or_else(|_| EnvFilter::new("info"));
    let builder = tracing_subscriber::fmt().with_env_filter(filter).with_target(false).with_thread_names(true);

    let file = log_dir.and_then(|dir| {
        std::fs::create_dir_all(&dir).ok()?;
        std::fs::OpenOptions::new().create(true).append(true).open(dir.join("winbs.log")).ok()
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
    launch::wait_for_previous(args.get(1..).unwrap_or_default());
    let launch_scan = launch::scan_request(args.get(1..).unwrap_or_default());
    tauri::Builder::default()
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
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(update::UpdateState::default())
        .setup(move |app| {
            let log_dir = app.path().app_log_dir().ok();
            init_logging(log_dir.clone());
            let data_dir = app.path().app_data_dir()?;
            let db_path = data_dir.join("winbs.sqlite");
            db::init(&db_path)?;
            let elevated = platform::is_elevated();
            tracing::info!(db = %db_path.display(), elevated, version = env!("CARGO_PKG_VERSION"), "WinBS started");
            app.manage(commands::AppState::new(db_path, log_dir, elevated));
            app.manage(vorp::VorpState::load(data_dir.join("vorp-session.bin")));
            if let Some(path) = &launch_scan {
                tracing::info!(%path, "started to scan a folder from File Explorer");
            }
            app.manage(launch::LaunchScan(Mutex::new(launch_scan)));
            cmd_system::show_window_fallback(app.handle());
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_system_info,
            vorp::vorp_session,
            vorp::vorp_sign_in,
            vorp::vorp_verify_2fa,
            vorp::vorp_request_code,
            vorp::vorp_verify_code,
            vorp::vorp_sign_out,
            vorp::vorp_report_usage,
            vorp::vorp_open_site,
            update::check_update,
            update::install_update,
            commands::list_drives,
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
            cmd_system::restart_as_admin,
            cmd_system::clear_scan_history,
            cmd_system::get_system_details,
            cmd_system::get_accent_palette,
            cmd_system::take_launch_scan,
            cmd_tools::list_installed_apps,
            cmd_tools::list_startup_items,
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
            cmd_removal::uninstall_app,
        ])
        .run(tauri::generate_context!())
        .expect("error while running WinBS");
}
