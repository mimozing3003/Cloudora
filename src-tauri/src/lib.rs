pub mod commands;
pub mod db;
pub mod drive;
pub mod error;
pub mod intelligence;
pub mod models;
pub mod pipeline;
pub mod placeholder;
pub mod scanner;
pub mod security;
mod updates;

use commands::{open_profile_context, AppState};
use std::sync::Mutex;
use tauri::Manager;

fn parse_restore_id_from_args() -> Option<String> {
    let args: Vec<String> = std::env::args().collect();
    for i in 0..args.len() {
        if args[i] == "--restore-id" {
            if let Some(id) = args.get(i + 1) {
                return Some(id.clone());
            }
        }
    }
    None
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let root_data_dir = std::env::var_os("CLOUDORA_DATA_DIR")
        .map(std::path::PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| {
            dirs::data_local_dir()
                .expect("Cloudora requires the current user's local data directory")
                .join("Cloudora")
        });
    std::fs::create_dir_all(&root_data_dir).expect("Failed to create Cloudora data directory");

    let ctx = open_profile_context(&root_data_dir, "default")
        .expect("Failed to initialize default Cloudora profile");
    let pending_restore = parse_restore_id_from_args();

    let state = AppState {
        root_data_dir,
        ctx: Mutex::new(ctx),
        pending_restore_id: Mutex::new(pending_restore),
        file_operation: Default::default(),
        scan_control: Default::default(),
        transfer_control: Default::default(),
        scan_schedule_changed: Default::default(),
    };

    tauri::Builder::default()
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(state)
        .setup(|app| {
            let path = app.state::<AppState>().root_data_dir.join("updates.json");
            app.manage(updates::Updates::new(app.handle(), path));
            tauri::async_runtime::spawn(updates::scheduled_updates(app.handle().clone()));
            tauri::async_runtime::spawn(commands::scan_scheduler(app.handle().clone()));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_pending_restore_id,
            updates::get_update_status,
            updates::set_auto_update,
            updates::check_app_updates,
            updates::install_app_update,
            commands::list_profiles,
            commands::switch_profile,
            commands::get_default_folders,
            commands::get_settings,
            commands::save_settings,
            commands::start_scan,
            commands::control_scan,
            commands::get_storage_overview,
            commands::list_files,
            commands::set_file_pinned,
            commands::get_recommendations,
            commands::connect_google_drive,
            commands::cancel_google_drive_connection,
            commands::disconnect_google_drive,
            commands::get_drive_status,
            commands::get_google_drive_setup,
            commands::archive_files,
            commands::control_transfer,
            commands::list_archives,
            commands::restore_file,
            commands::get_rearchive_candidates,
            commands::list_jobs,
            commands::list_audit_logs,
            commands::backup_database,
            commands::check_database_integrity,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Cloudora");
}
