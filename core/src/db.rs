use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use rusqlite::{Connection, OptionalExtension, params};

use crate::models::{DbStats, RootRecord};

pub fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

pub fn open(path: &Path) -> Result<Connection> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("无法创建数据目录：{}", parent.display()))?;
    }

    let conn = Connection::open(path)
        .with_context(|| format!("无法打开数据库：{}", path.display()))?;
    conn.execute_batch(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA foreign_keys = ON;
         PRAGMA busy_timeout = 5000;",
    )
    .context("无法设置数据库参数")?;
    init_schema(&conn)?;
    Ok(conn)
}

pub fn init_schema(conn: &Connection) -> Result<()> {
    conn.execute_batch(
        r#"
        CREATE TABLE IF NOT EXISTS files (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            path TEXT NOT NULL UNIQUE COLLATE NOCASE,
            name TEXT NOT NULL,
            ext TEXT NOT NULL,
            size INTEGER NOT NULL,
            modified INTEGER NOT NULL,
            indexed_at INTEGER NOT NULL,
            chunk_count INTEGER NOT NULL DEFAULT 0,
            status TEXT NOT NULL DEFAULT 'ok',
            error TEXT
        );
        CREATE INDEX IF NOT EXISTS idx_files_status ON files(status);

        CREATE TABLE IF NOT EXISTS chunks (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            file_id INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
            page INTEGER,
            ordinal INTEGER NOT NULL,
            text TEXT NOT NULL
        );
        CREATE INDEX IF NOT EXISTS idx_chunks_file_id ON chunks(file_id);

        CREATE TABLE IF NOT EXISTS chunk_vectors (
            chunk_id INTEGER PRIMARY KEY REFERENCES chunks(id) ON DELETE CASCADE,
            dim INTEGER NOT NULL,
            vector BLOB NOT NULL
        );

        CREATE TABLE IF NOT EXISTS image_vectors (
            file_id INTEGER PRIMARY KEY REFERENCES files(id) ON DELETE CASCADE,
            dim INTEGER NOT NULL,
            vector BLOB NOT NULL
        );

        CREATE TABLE IF NOT EXISTS image_colors (
            file_id INTEGER PRIMARY KEY REFERENCES files(id) ON DELETE CASCADE,
            profile BLOB NOT NULL
        );

        CREATE VIRTUAL TABLE IF NOT EXISTS chunks_fts USING fts5(
            text,
            content='chunks',
            content_rowid='id',
            tokenize='trigram'
        );

        CREATE TRIGGER IF NOT EXISTS chunks_ai AFTER INSERT ON chunks BEGIN
            INSERT INTO chunks_fts(rowid, text) VALUES (new.id, new.text);
        END;

        CREATE TRIGGER IF NOT EXISTS chunks_ad AFTER DELETE ON chunks BEGIN
            INSERT INTO chunks_fts(chunks_fts, rowid, text) VALUES ('delete', old.id, old.text);
        END;

        CREATE TRIGGER IF NOT EXISTS chunks_au AFTER UPDATE ON chunks BEGIN
            INSERT INTO chunks_fts(chunks_fts, rowid, text) VALUES ('delete', old.id, old.text);
            INSERT INTO chunks_fts(rowid, text) VALUES (new.id, new.text);
        END;

        CREATE TABLE IF NOT EXISTS roots (
            id INTEGER PRIMARY KEY AUTOINCREMENT,
            path TEXT NOT NULL UNIQUE COLLATE NOCASE,
            added_at INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS meta (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL
        );
        "#,
    )
    .context("无法初始化数据库结构")?;
    Ok(())
}

/// 把用户选择的目录规范化为绝对路径，并去掉末尾多余的分隔符（盘符根目录除外）。
pub fn normalize_input_dir(input: &str) -> Result<String> {
    let path = Path::new(input);
    if !path.is_dir() {
        anyhow::bail!("文件夹不存在或无法访问：{input}");
    }

    let absolute = std::path::absolute(path)
        .with_context(|| format!("无法解析路径：{input}"))?;
    let mut text = absolute.to_string_lossy().to_string();
    while text.len() > 3 && (text.ends_with('\\') || text.ends_with('/')) {
        text.pop();
    }
    Ok(text)
}

pub fn add_root(conn: &Connection, path: &str) -> Result<()> {
    conn.execute(
        "INSERT OR IGNORE INTO roots (path, added_at) VALUES (?1, ?2)",
        params![path, now_ms()],
    )
    .with_context(|| format!("无法添加索引文件夹：{path}"))?;
    Ok(())
}

pub fn list_roots(conn: &Connection) -> Result<Vec<RootRecord>> {
    let mut stmt = conn
        .prepare("SELECT path, added_at FROM roots ORDER BY added_at ASC, id ASC")
        .context("无法读取索引文件夹")?;
    let rows = stmt.query_map([], |row| {
        Ok(RootRecord {
            path: row.get(0)?,
            added_at: row.get(1)?,
        })
    })?;
    rows.collect::<rusqlite::Result<Vec<_>>>()
        .context("无法读取索引文件夹")
}

pub fn get_meta(conn: &Connection, key: &str) -> Result<Option<String>> {
    conn.query_row(
        "SELECT value FROM meta WHERE key = ?1",
        params![key],
        |row| row.get(0),
    )
    .optional()
    .context("无法读取应用元数据")
}

pub fn set_meta(conn: &Connection, key: &str, value: &str) -> Result<()> {
    conn.execute(
        "INSERT INTO meta (key, value) VALUES (?1, ?2)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        params![key, value],
    )
    .context("无法写入应用元数据")?;
    Ok(())
}

pub fn stats(conn: &Connection) -> Result<DbStats> {
    let total_files: i64 = conn.query_row("SELECT COUNT(*) FROM files", [], |row| row.get(0))?;
    let indexed_files: i64 =
        conn.query_row("SELECT COUNT(*) FROM files WHERE status = 'ok'", [], |row| {
            row.get(0)
        })?;
    let error_files: i64 =
        conn.query_row("SELECT COUNT(*) FROM files WHERE status = 'error'", [], |row| {
            row.get(0)
        })?;
    let empty_files: i64 =
        conn.query_row("SELECT COUNT(*) FROM files WHERE status = 'empty'", [], |row| {
            row.get(0)
        })?;
    let total_chunks: i64 = conn.query_row("SELECT COUNT(*) FROM chunks", [], |row| row.get(0))?;
    let last_indexed_at = get_meta(conn, "last_indexed_at")?.and_then(|value| value.parse().ok());

    Ok(DbStats {
        total_files,
        indexed_files,
        error_files,
        empty_files,
        total_chunks,
        last_indexed_at,
        roots: list_roots(conn)?,
    })
}

pub fn delete_file_ids(conn: &mut Connection, ids: &[i64]) -> Result<()> {
    if ids.is_empty() {
        return Ok(());
    }
    let tx = conn.transaction().context("无法开启删除事务")?;
    for id in ids {
        tx.execute("DELETE FROM chunks WHERE file_id = ?1", params![id])?;
        tx.execute("DELETE FROM files WHERE id = ?1", params![id])?;
    }
    tx.commit().context("无法提交删除事务")?;
    Ok(())
}

fn escape_like(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 4);
    for ch in value.chars() {
        if matches!(ch, '\\' | '%' | '_') {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

fn directory_prefix(root: &str) -> String {
    if root.ends_with('\\') || root.ends_with('/') {
        root.to_string()
    } else {
        format!("{root}\\")
    }
}

pub fn like_pattern_for_root(root: &str) -> String {
    format!("{}%", escape_like(&directory_prefix(root)))
}

fn normalize_for_compare(path: &str) -> String {
    let normalized = path.replace('/', "\\");
    #[cfg(windows)]
    {
        normalized.to_lowercase()
    }
    #[cfg(not(windows))]
    {
        normalized
    }
}

pub fn is_under_root(file_path: &str, root: &str) -> bool {
    let file = normalize_for_compare(file_path);
    let root = normalize_for_compare(root);
    if file == root {
        return true;
    }
    if !file.starts_with(&root) {
        return false;
    }
    let rest = &file[root.len()..];
    root.ends_with('\\') || root.ends_with('/') || rest.starts_with('\\') || rest.starts_with('/')
}

pub fn files_under_root(conn: &Connection, root: &str) -> Result<Vec<(i64, String)>> {
    let mut stmt = conn
        .prepare("SELECT id, path FROM files WHERE path LIKE ?1 ESCAPE '\\'")
        .context("无法查询文件夹下的文件")?;
    let rows = stmt.query_map([like_pattern_for_root(root)], |row| {
        Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
    })?;
    rows.collect::<rusqlite::Result<Vec<_>>>()
        .context("无法查询文件夹下的文件")
}

pub fn remove_root(conn: &mut Connection, root: &str) -> Result<()> {
    let remaining_roots: Vec<String> = list_roots(conn)?
        .into_iter()
        .filter(|record| !normalize_for_compare(&record.path).eq(&normalize_for_compare(root)))
        .map(|record| record.path)
        .collect();

    let stale_ids: Vec<i64> = files_under_root(conn, root)?
        .into_iter()
        .filter(|(_, path)| {
            !remaining_roots
                .iter()
                .any(|remaining| is_under_root(path, remaining))
        })
        .map(|(id, _)| id)
        .collect();

    delete_file_ids(conn, &stale_ids)?;
    conn.execute("DELETE FROM roots WHERE path = ?1", params![root])
        .with_context(|| format!("无法移除索引文件夹：{root}"))?;
    Ok(())
}

pub fn delete_indexed_images(conn: &mut Connection) -> Result<usize> {
    let extensions = crate::settings::image_extensions();
    let placeholders = vec!["?"; extensions.len()].join(",");
    let sql = format!("SELECT id FROM files WHERE LOWER(ext) IN ({placeholders})");
    let mut stmt = conn
        .prepare(&sql)
        .context("无法查询图片索引")?;
    let ids: Vec<i64> = stmt
        .query_map(
            rusqlite::params_from_iter(extensions.iter()),
            |row| row.get(0),
        )?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    drop(stmt);
    let count = ids.len();
    delete_file_ids(conn, &ids)?;
    Ok(count)
}

pub fn clear_index(conn: &mut Connection) -> Result<usize> {
    let count: i64 = conn
        .query_row("SELECT COUNT(*) FROM files", [], |row| row.get(0))
        .context("无法统计数据中的文件")?;
    let tx = conn.transaction().context("无法开启清空索引事务")?;
    tx.execute("DELETE FROM chunks", [])?;
    tx.execute("DELETE FROM files", [])?;
    tx.commit().context("无法提交清空索引事务")?;
    Ok(count as usize)
}

pub fn root_exists(conn: &Connection, root: &str) -> Result<bool> {
    let count: i64 = conn.query_row(
        "SELECT COUNT(*) FROM roots WHERE path = ?1",
        params![root],
        |row| row.get(0),
    )?;
    Ok(count > 0)
}
