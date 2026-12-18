use std::fs;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use tempfile::tempdir;
use xunji_core::watcher::{WatchService, WatchStatus};
use xunji_core::db;

fn wait_until(timeout: Duration, mut condition: impl FnMut() -> bool) -> bool {
    let deadline = Instant::now() + timeout;
    loop {
        if condition() {
            return true;
        }
        if Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

fn file_count(db_path: &Path, name: &str) -> i64 {
    let conn = db::open(db_path).unwrap();
    conn.query_row(
        "SELECT COUNT(*) FROM files WHERE name = ?1",
        [name],
        |row| row.get(0),
    )
    .unwrap()
}

fn file_text(db_path: &Path, name: &str) -> String {
    let conn = db::open(db_path).unwrap();
    conn.query_row(
        "SELECT c.text FROM chunks c JOIN files f ON f.id = c.file_id
         WHERE f.name = ?1 ORDER BY c.ordinal LIMIT 1",
        [name],
        |row| row.get(0),
    )
    .unwrap_or_default()
}

#[test]
fn watcher_updates_index_for_add_modify_delete() {
    let dir = tempdir().unwrap();
    let root = dir.path().join("root");
    fs::create_dir_all(&root).unwrap();
    let watch_db = dir.path().join("watch.db");
    {
        let conn = db::open(&watch_db).unwrap();
        let normalized = db::normalize_input_dir(root.to_str().unwrap()).unwrap();
        db::add_root(&conn, &normalized).unwrap();
    }

    let (status_tx, status_rx) = mpsc::channel::<WatchStatus>();
    let service = WatchService::start(
        watch_db.clone(),
        Arc::new(AtomicBool::new(false)),
        move |status| {
            let _ = status_tx.send(status);
        },
        |_| {},
    )
    .unwrap();

    let started = wait_until(Duration::from_secs(5), || {
        while let Ok(status) = status_rx.try_recv() {
            if status.state == "watching" {
                return true;
            }
        }
        false
    });
    assert!(started, "watcher did not start");

    let first = root.join("第一份.txt");
    fs::write(&first, "第一份文档").unwrap();
    assert!(
        wait_until(Duration::from_secs(15), || {
            file_count(&watch_db, "第一份.txt") == 1
        }),
        "created file was not indexed"
    );

    fs::write(&first, "第二版文档，内容更长一些").unwrap();
    assert!(
        wait_until(Duration::from_secs(15), || {
            file_text(&watch_db, "第一份.txt").contains("第二版")
        }),
        "modified file was not updated"
    );

    let renamed = root.join("改名后.txt");
    fs::rename(&first, &renamed).unwrap();
    assert!(
        wait_until(Duration::from_secs(15), || {
            file_count(&watch_db, "改名后.txt") == 1 && file_count(&watch_db, "第一份.txt") == 0
        }),
        "renamed file was not reflected in the index"
    );

    fs::remove_file(&renamed).unwrap();
    assert!(
        wait_until(Duration::from_secs(15), || {
            file_count(&watch_db, "第一份.txt") == 0
        }),
        "deleted file was not removed"
    );

    drop(service);
    std::thread::sleep(Duration::from_millis(150));
}
