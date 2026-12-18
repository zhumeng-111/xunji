use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow};
use notify::event::ModifyKind;
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use serde::{Deserialize, Serialize};

use crate::db;
use crate::indexer;
use crate::models::IndexSummary;

const DEBOUNCE: Duration = Duration::from_millis(800);
const IDLE_WAIT: Duration = Duration::from_secs(1);
const BUSY_RETRY: Duration = Duration::from_millis(250);

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WatchStatus {
    pub state: String,
    pub pending_files: usize,
    pub updated_files: usize,
    pub removed_files: usize,
    pub watched_roots: usize,
    pub message: Option<String>,
}

impl Default for WatchStatus {
    fn default() -> Self {
        Self {
            state: "starting".to_string(),
            pending_files: 0,
            updated_files: 0,
            removed_files: 0,
            watched_roots: 0,
            message: None,
        }
    }
}

enum Command {
    Fs(notify::Result<Event>),
    RefreshRoots,
    Shutdown,
}

pub struct WatchService {
    tx: Sender<Command>,
    status: Arc<Mutex<WatchStatus>>,
}

impl WatchService {
    pub fn start(
        db_path: PathBuf,
        indexing: Arc<AtomicBool>,
        on_status: impl FnMut(WatchStatus) + Send + 'static,
        on_update: impl FnMut(IndexSummary) + Send + 'static,
    ) -> Result<Self> {
        let (tx, rx) = mpsc::channel();
        let status = Arc::new(Mutex::new(WatchStatus::default()));
        let worker_tx = tx.clone();
        let worker_status = Arc::clone(&status);
        thread::Builder::new()
            .name("xunji-watcher".to_string())
            .spawn(move || {
                let worker = Worker::new(
                    db_path,
                    indexing,
                    worker_tx,
                    worker_status,
                    Box::new(on_status),
                    Box::new(on_update),
                );
                worker.run(rx);
            })
            .map_err(|error| anyhow!("无法启动文件夹监听线程：{error}"))?;

        Ok(Self { tx, status })
    }

    pub fn refresh_roots(&self) {
        let _ = self.tx.send(Command::RefreshRoots);
    }

    pub fn status(&self) -> WatchStatus {
        self.status
            .lock()
            .map(|status| status.clone())
            .unwrap_or_default()
    }
}

impl Drop for WatchService {
    fn drop(&mut self) {
        let _ = self.tx.send(Command::Shutdown);
    }
}

type StatusCallback = Box<dyn FnMut(WatchStatus) + Send>;
type UpdateCallback = Box<dyn FnMut(IndexSummary) + Send>;

struct Worker {
    db_path: PathBuf,
    indexing: Arc<AtomicBool>,
    tx: Sender<Command>,
    status: Arc<Mutex<WatchStatus>>,
    on_status: StatusCallback,
    on_update: UpdateCallback,
    watchers: HashMap<String, RecommendedWatcher>,
    roots: Vec<String>,
    pending_paths: BTreeSet<PathBuf>,
    pending_trees: BTreeSet<PathBuf>,
    last_event: Option<Instant>,
}

impl Worker {
    fn new(
        db_path: PathBuf,
        indexing: Arc<AtomicBool>,
        tx: Sender<Command>,
        status: Arc<Mutex<WatchStatus>>,
        on_status: StatusCallback,
        on_update: UpdateCallback,
    ) -> Self {
        Self {
            db_path,
            indexing,
            tx,
            status,
            on_status,
            on_update,
            watchers: HashMap::new(),
            roots: Vec::new(),
            pending_paths: BTreeSet::new(),
            pending_trees: BTreeSet::new(),
            last_event: None,
        }
    }

    fn run(mut self, rx: Receiver<Command>) {
        if let Err(error) = self.sync_watchers() {
            self.publish(
                "error",
                0,
                0,
                0,
                Some(format!("无法读取索引文件夹：{error:#}")),
            );
        }

        loop {
            let timeout = self.wait_timeout();
            match rx.recv_timeout(timeout) {
                Ok(Command::Shutdown) => break,
                Ok(Command::RefreshRoots) => {
                    if let Err(error) = self.sync_watchers() {
                        let (updated, removed) = self.current_counts();
                        self.publish(
                            "error",
                            self.pending_count(),
                            updated,
                            removed,
                            Some(format!("无法更新文件夹监听：{error:#}")),
                        );
                    }
                }
                Ok(Command::Fs(Ok(event))) => self.handle_event(event),
                Ok(Command::Fs(Err(error))) => {
                    let (updated, removed) = self.current_counts();
                    self.publish(
                        "error",
                        self.pending_count(),
                        updated,
                        removed,
                        Some(format!("文件夹监听出错：{error}")),
                    );
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
            self.try_process_pending();
        }
    }

    fn sync_watchers(&mut self) -> Result<()> {
        let conn = db::open(&self.db_path)?;
        let roots: Vec<String> = db::list_roots(&conn)?
            .into_iter()
            .map(|record| record.path)
            .collect();
        self.roots = roots.clone();
        let desired: std::collections::HashSet<&str> =
            roots.iter().map(String::as_str).collect();
        self.watchers
            .retain(|root, _| desired.contains(root.as_str()));

        let mut errors = Vec::new();
        for root in &roots {
            if self.watchers.contains_key(root) {
                continue;
            }
            let path = Path::new(root);
            if !path.exists() {
                errors.push(format!("文件夹不存在：{root}"));
                continue;
            }
            let tx = self.tx.clone();
            match notify::recommended_watcher(move |result| {
                let _ = tx.send(Command::Fs(result));
            }) {
                Ok(mut watcher) => {
                    if let Err(error) = watcher.watch(path, RecursiveMode::Recursive) {
                        errors.push(format!("无法监听 {root}：{error}"));
                    } else {
                        self.watchers.insert(root.clone(), watcher);
                    }
                }
                Err(error) => errors.push(format!("无法创建文件夹监听：{error}")),
            }
        }

        let (updated, removed) = self.current_counts();
        let state = if roots.is_empty() {
            "idle"
        } else if self.watchers.is_empty() {
            "error"
        } else {
            "watching"
        };
        let message = if errors.is_empty() {
            None
        } else {
            Some(errors.join("；"))
        };
        self.publish(state, self.pending_count(), updated, removed, message);
        Ok(())
    }

    fn handle_event(&mut self, event: Event) {
        if matches!(event.kind, EventKind::Access(_))
            || matches!(event.kind, EventKind::Modify(ModifyKind::Metadata(_)))
        {
            return;
        }
        let scan_tree = matches!(
            event.kind,
            EventKind::Create(_) | EventKind::Modify(ModifyKind::Name(_))
        );
        let mut queued = false;
        for path in event.paths {
            if self.is_ignored_event_path(&path) {
                continue;
            }
            self.pending_paths.insert(path.clone());
            if scan_tree && path.is_dir() {
                self.pending_trees.insert(path);
            }
            queued = true;
        }
        if queued {
            self.last_event = Some(Instant::now());
        }
    }

    fn wait_timeout(&self) -> Duration {
        if self.pending_count() == 0 {
            return IDLE_WAIT;
        }
        if let Some(last_event) = self.last_event {
            let elapsed = last_event.elapsed();
            if elapsed < DEBOUNCE {
                return DEBOUNCE - elapsed;
            }
        }
        if self.indexing.load(Ordering::SeqCst) {
            BUSY_RETRY
        } else {
            Duration::from_millis(1)
        }
    }

    fn try_process_pending(&mut self) {
        if self.pending_count() == 0 {
            return;
        }
        if self
            .last_event
            .is_some_and(|last_event| last_event.elapsed() < DEBOUNCE)
        {
            return;
        }
        if self.indexing.load(Ordering::SeqCst) {
            return;
        }
        if self
            .indexing
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return;
        }

        let pending_count = self.pending_count();
        let paths: Vec<PathBuf> = self.pending_paths.iter().cloned().collect();
        let trees: Vec<PathBuf> = self.pending_trees.iter().cloned().collect();
        self.pending_paths.clear();
        self.pending_trees.clear();
        self.last_event = None;
        self.publish("updating", pending_count, 0, 0, None);

        let retry_paths = paths.clone();
        let retry_trees = trees.clone();
        let result = (|| -> Result<IndexSummary> {
            let mut conn = db::open(&self.db_path)?;
            let roots: Vec<String> = db::list_roots(&conn)?
                .into_iter()
                .map(|record| record.path)
                .collect();
            let inside_roots = |path: &PathBuf| {
                let text = path.to_string_lossy();
                roots
                    .iter()
                    .any(|root| db::is_under_root(&text, root))
            };
            let paths: Vec<PathBuf> = paths.into_iter().filter(inside_roots).collect();
            let trees: Vec<PathBuf> = trees.into_iter().filter(inside_roots).collect();
            if paths.is_empty() && trees.is_empty() {
                return Ok(IndexSummary::default());
            }
            indexer::sync_paths(&mut conn, &paths, &trees)
        })();
        self.indexing.store(false, Ordering::SeqCst);

        match result {
            Ok(summary) => {
                let state = if self.watchers.is_empty() {
                    "idle"
                } else {
                    "watching"
                };
                self.publish(
                    state,
                    0,
                    summary.indexed_files,
                    summary.removed_files,
                    None,
                );
                (self.on_update)(summary);
            }
            Err(error) => {
                self.pending_paths.extend(retry_paths);
                self.pending_trees.extend(retry_trees);
                self.last_event = Some(Instant::now());
                self.publish(
                    "error",
                    pending_count,
                    0,
                    0,
                    Some(format!("自动更新失败：{error:#}")),
                );
            }
        }
    }

    fn publish(
        &mut self,
        state: &str,
        pending: usize,
        updated: usize,
        removed: usize,
        message: Option<String>,
    ) {
        let snapshot = {
            let mut status = self
                .status
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            status.state = state.to_string();
            status.pending_files = pending;
            status.updated_files = updated;
            status.removed_files = removed;
            status.watched_roots = self.watchers.len();
            status.message = message;
            status.clone()
        };
        (self.on_status)(snapshot);
    }

    fn pending_count(&self) -> usize {
        self.pending_paths.union(&self.pending_trees).count()
    }

    fn is_ignored_event_path(&self, path: &Path) -> bool {
        let path_text = path.to_string_lossy();
        let mut matched_root = false;
        for root in &self.roots {
            if !db::is_under_root(&path_text, root) {
                continue;
            }
            matched_root = true;
            let relative = relative_to_root(&path_text, root);
            if !indexer::is_ignored_path(Path::new(&relative)) {
                return false;
            }
        }
        matched_root
    }

    fn current_counts(&self) -> (usize, usize) {
        self.status
            .lock()
            .map(|status| (status.updated_files, status.removed_files))
            .unwrap_or((0, 0))
    }
}

fn relative_to_root(path: &str, root: &str) -> String {
    let path = path.replace('/', "\\");
    let root = root.replace('/', "\\");
    let root = root.trim_end_matches('\\');
    #[cfg(windows)]
    let (compare_path, compare_root) = (path.to_lowercase(), root.to_lowercase());
    #[cfg(not(windows))]
    let (compare_path, compare_root) = (path.clone(), root.to_string());
    if compare_path == compare_root {
        return String::new();
    }
    if let Some(rest) = compare_path.strip_prefix(&compare_root) {
        if rest.starts_with('\\') {
            return path[root.len() + 1..].to_string();
        }
    }
    path
}
