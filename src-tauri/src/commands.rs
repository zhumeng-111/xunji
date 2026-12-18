use std::path::Path;
use std::process::Command;
use std::sync::atomic::Ordering;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, State};
use xunji_core::models::{DbStats, IndexProgress, IndexSummary, SearchResult};
use xunji_core::settings::{
    ImageRecognitionMode, ImageRecognitionSettings, PublicImageRecognitionSettings,
    PublicTextEmbeddingSettings, TextEmbeddingMode, TextEmbeddingSettings,
};
use xunji_core::watcher::WatchStatus;
use xunji_core::{db, extract};

use crate::state::AppState;

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AppSnapshot {
    #[serde(flatten)]
    pub stats: DbStats,
    pub is_indexing: bool,
    pub supported_extensions: Vec<String>,
    pub watch: WatchStatus,
    pub image_recognition: PublicImageRecognitionSettings,
    pub text_embedding: PublicTextEmbeddingSettings,
}

fn build_snapshot(state: &AppState) -> Result<AppSnapshot, String> {
    let conn = state
        .db
        .lock()
        .map_err(|_| "数据库状态异常".to_string())?;
    let stats = db::stats(&conn).map_err(|error| format!("读取索引状态失败：{error:#}"))?;
    let image_recognition = ImageRecognitionSettings::load(&conn)
        .map_err(|error| format!("读取图片识别设置失败：{error:#}"))?
        .public();
    let text_embedding = TextEmbeddingSettings::load(&conn)
        .map_err(|error| format!("读取文本语义设置失败：{error:#}"))?
        .public();
    Ok(AppSnapshot {
        stats,
        is_indexing: state.scanning.load(Ordering::SeqCst),
        supported_extensions: extract::supported_extensions()
            .into_iter()
            .map(str::to_string)
            .collect(),
        watch: state.watcher.status(),
        image_recognition,
        text_embedding,
    })
}

#[tauri::command]
pub fn get_snapshot(state: State<'_, AppState>) -> Result<AppSnapshot, String> {
    build_snapshot(&state)
}

#[tauri::command]
pub fn add_root(state: State<'_, AppState>, path: String) -> Result<AppSnapshot, String> {
    let normalized = db::normalize_input_dir(&path).map_err(|error| format!("{error:#}"))?;
    {
        let conn = state
            .db
            .lock()
            .map_err(|_| "数据库状态异常".to_string())?;
        db::add_root(&conn, &normalized).map_err(|error| format!("{error:#}"))?;
    }
    state.watcher.refresh_roots();
    build_snapshot(&state)
}

#[tauri::command]
pub fn remove_root(state: State<'_, AppState>, path: String) -> Result<AppSnapshot, String> {
    if state
        .indexing
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Err("索引进行中，请稍后再移除文件夹".to_string());
    }
    let result = (|| -> Result<(), String> {
        let mut conn = state
            .db
            .lock()
            .map_err(|_| "数据库状态异常".to_string())?;
        db::remove_root(&mut conn, &path).map_err(|error| format!("{error:#}"))?;
        Ok(())
    })();
    state.indexing.store(false, Ordering::SeqCst);
    state.watcher.refresh_roots();
    result?;
    build_snapshot(&state)
}

#[tauri::command]
pub fn start_index(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    if state
        .indexing
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Err("索引正在进行中".to_string());
    }
    state.scanning.store(true, Ordering::SeqCst);

    let roots = {
        let conn = match state.db.lock() {
            Ok(conn) => conn,
            Err(_) => {
                state.scanning.store(false, Ordering::SeqCst);
                state.indexing.store(false, Ordering::SeqCst);
                return Err("数据库状态异常".to_string());
            }
        };
        match db::list_roots(&conn) {
            Ok(roots) => roots,
            Err(error) => {
                state.scanning.store(false, Ordering::SeqCst);
                state.indexing.store(false, Ordering::SeqCst);
                return Err(format!("读取索引文件夹失败：{error:#}"));
            }
        }
    };
    if roots.is_empty() {
        state.scanning.store(false, Ordering::SeqCst);
        state.indexing.store(false, Ordering::SeqCst);
        return Err("请先添加要索引的文件夹".to_string());
    }

    let db_path = state.db_path.clone();
    let indexing = state.indexing.clone();
    let thread_indexing = indexing.clone();
    let scanning = state.scanning.clone();
    let app_handle = app.clone();

    let spawn_result = std::thread::Builder::new()
        .name("xunji-indexer".to_string())
        .spawn(move || {
            let result = (|| -> anyhow::Result<IndexSummary> {
                let mut conn = db::open(&db_path)?;
                xunji_core::indexer::index_all_roots(&mut conn, &mut |progress: IndexProgress| {
                    let _ = app_handle.emit("index://progress", progress);
                })
            })();

            scanning.store(false, Ordering::SeqCst);
            thread_indexing.store(false, Ordering::SeqCst);
            match result {
                Ok(summary) => {
                    let _ = app_handle.emit("index://done", summary);
                }
                Err(error) => {
                    let _ = app_handle.emit("index://error", format!("{error:#}"));
                }
            }
        });

    if let Err(error) = spawn_result {
        state.scanning.store(false, Ordering::SeqCst);
        indexing.store(false, Ordering::SeqCst);
        return Err(format!("无法启动索引线程：{error}"));
    }
    Ok(())
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageSettingsInput {
    pub mode: ImageRecognitionMode,
    pub cloud_endpoint: String,
    pub cloud_model: String,
    #[serde(default)]
    pub cloud_api_key: Option<String>,
}

#[tauri::command]
pub fn update_image_settings(
    state: State<'_, AppState>,
    settings: ImageSettingsInput,
) -> Result<AppSnapshot, String> {
    if state
        .indexing
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Err("索引进行中，请稍候再修改图片识别方式".to_string());
    }

    let result = (|| -> Result<(), String> {
        let mut conn = state
            .db
            .lock()
            .map_err(|_| "数据库状态异常".to_string())?;
        let old = ImageRecognitionSettings::load(&conn)
            .map_err(|error| format!("读取图片识别设置失败：{error:#}"))?
            .normalized();
        let next = ImageRecognitionSettings {
            mode: settings.mode,
            cloud_endpoint: settings.cloud_endpoint,
            cloud_model: settings.cloud_model,
            cloud_api_key: settings
                .cloud_api_key
                .filter(|key| !key.trim().is_empty())
                .unwrap_or_else(|| old.cloud_api_key.clone()),
        }
        .normalized();
        next.validate().map_err(|error| format!("{error:#}"))?;
        let images_changed = old.mode != next.mode
            || (next.mode == ImageRecognitionMode::Cloud
                && (old.cloud_endpoint != next.cloud_endpoint
                    || old.cloud_model != next.cloud_model
                    || old.cloud_api_key != next.cloud_api_key));
        next.save(&conn)
            .map_err(|error| format!("保存图片识别设置失败：{error:#}"))?;
        if images_changed {
            db::delete_indexed_images(&mut conn)
                .map_err(|error| format!("重置图片索引失败：{error:#}"))?;
        }
        Ok(())
    })();
    state.indexing.store(false, Ordering::SeqCst);
    result?;
    build_snapshot(&state)
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextEmbeddingInput {
    pub mode: TextEmbeddingMode,
    pub cloud_endpoint: String,
    pub cloud_model: String,
    #[serde(default)]
    pub cloud_api_key: Option<String>,
}

#[tauri::command]
pub fn update_text_embedding_settings(
    state: State<'_, AppState>,
    settings: TextEmbeddingInput,
) -> Result<AppSnapshot, String> {
    if state
        .indexing
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Err("索引进行中，请稍候再修改文本语义设置".to_string());
    }

    let result = (|| -> Result<(), String> {
        let mut conn = state
            .db
            .lock()
            .map_err(|_| "数据库状态异常".to_string())?;
        let old = TextEmbeddingSettings::load(&conn)
            .map_err(|error| format!("读取文本语义设置失败：{error:#}"))?
            .normalized();
        let next = TextEmbeddingSettings {
            mode: settings.mode,
            cloud_endpoint: settings.cloud_endpoint,
            cloud_model: settings.cloud_model,
            cloud_api_key: settings
                .cloud_api_key
                .filter(|key| !key.trim().is_empty())
                .unwrap_or_else(|| old.cloud_api_key.clone()),
        }
        .normalized();
        next.validate().map_err(|error| format!("{error:#}"))?;
        let index_changed = old.mode != next.mode
            || (next.mode == TextEmbeddingMode::Cloud
                && (old.cloud_endpoint != next.cloud_endpoint
                    || old.cloud_model != next.cloud_model));
        next.save(&conn)
            .map_err(|error| format!("保存文本语义设置失败：{error:#}"))?;
        if index_changed {
            db::clear_index(&mut conn)
                .map_err(|error| format!("重置索引失败：{error:#}"))?;
        }
        Ok(())
    })();
    state.indexing.store(false, Ordering::SeqCst);
    result?;
    build_snapshot(&state)
}

#[tauri::command]
pub fn search(
    state: State<'_, AppState>,
    query: String,
    limit: Option<usize>,
) -> Result<Vec<SearchResult>, String> {
    if query.trim().is_empty() {
        return Ok(Vec::new());
    }
    let conn = state
        .db
        .lock()
        .map_err(|_| "数据库状态异常".to_string())?;
    xunji_core::search::search_files(&conn, &query, limit.unwrap_or(30))
        .map_err(|error| format!("搜索失败：{error:#}"))
}

#[tauri::command]
pub fn open_file(path: String) -> Result<(), String> {
    if !Path::new(&path).exists() {
        return Err(format!("文件不存在：{path}"));
    }
    open_path(&path)
}

#[tauri::command]
pub fn reveal_file(path: String) -> Result<(), String> {
    if !Path::new(&path).exists() {
        return Err(format!("文件不存在：{path}"));
    }
    reveal_path(&path)
}

#[tauri::command]
pub fn open_url(url: String) -> Result<(), String> {
    let allowed = url == "https://github.com/zhumeng-111"
        || url.starts_with("https://github.com/zhumeng-111/")
        || url == "https://polyformproject.org/licenses/noncommercial/1.0.0";
    if !allowed {
        return Err("不允许打开该链接".to_string());
    }
    open_external_url(&url)
}

#[cfg(target_os = "windows")]
fn open_path(path: &str) -> Result<(), String> {
    Command::new("explorer")
        .arg(path)
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("无法打开文件：{error}"))
}

#[cfg(target_os = "macos")]
fn open_path(path: &str) -> Result<(), String> {
    Command::new("open")
        .arg(path)
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("无法打开文件：{error}"))
}

#[cfg(all(unix, not(target_os = "macos")))]
fn open_path(path: &str) -> Result<(), String> {
    Command::new("xdg-open")
        .arg(path)
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("无法打开文件：{error}"))
}

#[cfg(target_os = "windows")]
fn reveal_path(path: &str) -> Result<(), String> {
    Command::new("explorer")
        .arg(format!("/select,{path}"))
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("无法定位文件：{error}"))
}

#[cfg(target_os = "windows")]
fn open_external_url(url: &str) -> Result<(), String> {
    Command::new("explorer")
        .arg(url)
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("无法打开链接：{error}"))
}

#[cfg(target_os = "macos")]
fn open_external_url(url: &str) -> Result<(), String> {
    Command::new("open")
        .arg(url)
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("无法打开链接：{error}"))
}

#[cfg(all(unix, not(target_os = "macos")))]
fn open_external_url(url: &str) -> Result<(), String> {
    Command::new("xdg-open")
        .arg(url)
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("无法打开链接：{error}"))
}

#[cfg(target_os = "macos")]
fn reveal_path(path: &str) -> Result<(), String> {
    Command::new("open")
        .arg("-R")
        .arg(path)
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("无法定位文件：{error}"))
}

#[cfg(all(unix, not(target_os = "macos")))]
fn reveal_path(path: &str) -> Result<(), String> {
    let parent = Path::new(path)
        .parent()
        .map(|value| value.to_string_lossy().to_string())
        .unwrap_or_else(|| path.to_string());
    Command::new("xdg-open")
        .arg(parent)
        .spawn()
        .map(|_| ())
        .map_err(|error| format!("无法定位文件：{error}"))
}
