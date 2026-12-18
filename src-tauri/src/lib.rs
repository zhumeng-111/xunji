mod commands;
mod state;

use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use tauri::{Emitter, Manager};

use state::AppState;
use xunji_core::watcher::WatchService;

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let mut context = tauri::generate_context!();

    // XUNJI_DATA_DIR：开发、测试或便携使用时，把数据库、WebView2 缓存等
    // 所有应用数据统一放到指定目录；不设置时仍使用系统默认的用户数据目录。
    if let Some(value) = std::env::var_os("XUNJI_DATA_DIR") {
        if !value.is_empty() {
            context.config_mut().app.app_directories_override = Some(
                tauri::utils::config::AppDirectoriesOverride::Root(std::path::PathBuf::from(value)),
            );
        }
    }

    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let data_dir = app.path().app_data_dir()?;
            std::fs::create_dir_all(&data_dir)?;
            let db_path = data_dir.join("xunji.db");
            let conn = xunji_core::db::open(&db_path)
                .map_err(|error| format!("初始化数据库失败：{error:#}"))?;
            let indexing = Arc::new(AtomicBool::new(false));
            let scanning = Arc::new(AtomicBool::new(false));
            let status_app = app.handle().clone();
            let update_app = app.handle().clone();
            let watcher = WatchService::start(
                db_path.clone(),
                Arc::clone(&indexing),
                move |status| {
                    let _ = status_app.emit("watch://status", status);
                },
                move |summary| {
                    let _ = update_app.emit("watch://updated", summary);
                },
            )
            .map_err(|error| format!("无法启动文件夹监听：{error:#}"))?;
            app.manage(AppState {
                db: Mutex::new(conn),
                db_path,
                indexing,
                scanning,
                watcher: Arc::new(watcher),
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            commands::get_snapshot,
            commands::add_root,
            commands::remove_root,
            commands::start_index,
            commands::update_image_settings,
            commands::update_text_embedding_settings,
            commands::search,
            commands::open_file,
            commands::reveal_file,
            commands::open_url,
        ])
        .run(context)
        .expect("error while running Xunji");
}
