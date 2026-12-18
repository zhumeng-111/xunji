use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};

use xunji_core::Connection;
use xunji_core::watcher::WatchService;

pub struct AppState {
    pub db: Mutex<Connection>,
    pub db_path: PathBuf,
    pub indexing: Arc<AtomicBool>,
    pub scanning: Arc<AtomicBool>,
    pub watcher: Arc<WatchService>,
}
