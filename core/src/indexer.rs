use std::collections::HashSet;
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use anyhow::{Context, Result, anyhow};
use rusqlite::{Connection, OptionalExtension, params};
use walkdir::{DirEntry, WalkDir};

use crate::chunker;
use crate::cloud;
use crate::db;
use crate::embed;
use crate::extract;
use crate::image_color;
use crate::image_embed;
use crate::models::{Chunk, ExtractedPage, IndexProgress, IndexSummary};
use crate::settings::{
    ImageRecognitionMode, ImageRecognitionSettings, TextEmbeddingMode, TextEmbeddingSettings,
    is_image_extension,
};

const SKIP_DIRS: &[&str] = &[
    ".git",
    "node_modules",
    "target",
    "$RECYCLE.BIN",
    "System Volume Information",
    "AppData",
];

/// 提取/OCR 行为变化时递增，旧索引会在下一次扫描时整体重建。
const INDEX_VERSION: &str = "7";

#[derive(Debug, Clone)]
struct Candidate {
    path: String,
    name: String,
    ext: String,
    size: i64,
    modified: i64,
}

pub fn is_ignored_path(path: &Path) -> bool {
    path.components().any(|component| match component {
        std::path::Component::Normal(name) => {
            let name = name.to_string_lossy();
            name.starts_with('.')
                || SKIP_DIRS
                    .iter()
                    .any(|skipped| name.eq_ignore_ascii_case(skipped))
        }
        _ => false,
    })
}

fn modified_ms(metadata: &fs::Metadata) -> i64 {
    metadata
        .modified()
        .ok()
        .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
        .map(|duration| duration.as_millis() as i64)
        .unwrap_or(0)
}

fn candidate_from_metadata(path: &Path, metadata: &fs::Metadata) -> Option<Candidate> {
    let ext = extract::extension_of(path);
    if !extract::is_supported(&ext) {
        return None;
    }
    let name = path.file_name()?.to_string_lossy().to_string();
    if name.starts_with('.') || name.starts_with("~$") {
        return None;
    }
    let size = metadata.len();
    if size == 0 || size > extract::max_file_bytes() {
        return None;
    }
    Some(Candidate {
        path: path.to_string_lossy().to_string(),
        name,
        ext,
        size: size as i64,
        modified: modified_ms(metadata),
    })
}

enum FileOutcome {
    Indexed,
    Skipped,
    Failed,
    Empty,
}

fn should_skip_dir(entry: &DirEntry) -> bool {
    if !entry.file_type().is_dir() {
        return false;
    }
    let name = entry.file_name().to_string_lossy();
    if name.starts_with('.') {
        return true;
    }
    SKIP_DIRS
        .iter()
        .any(|skipped| name.eq_ignore_ascii_case(skipped))
}

fn collect_candidates(
    roots: &[String],
    progress: &mut dyn FnMut(IndexProgress),
) -> Vec<Candidate> {
    let mut candidates = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();

    for root in roots {
        let walker = WalkDir::new(root)
            .follow_links(false)
            .into_iter()
            .filter_entry(|entry| entry.depth() == 0 || !should_skip_dir(entry))
            .filter_map(|entry| entry.ok());

        for entry in walker {
            if !entry.file_type().is_file() {
                continue;
            }
            let path = entry.path();
            let Ok(metadata) = fs::metadata(path) else {
                continue;
            };
            let Some(candidate) = candidate_from_metadata(path, &metadata) else {
                continue;
            };

            if !seen.insert(candidate.path.to_lowercase()) {
                continue;
            }

            let name = candidate.name.clone();
            candidates.push(candidate);
            if candidates.len() % 200 == 0 {
                progress(IndexProgress {
                    phase: "scanning".to_string(),
                    processed_files: candidates.len(),
                    current_file: Some(name),
                    ..Default::default()
                });
            }
        }
    }

    candidates
}

fn write_file_contents(
    conn: &mut Connection,
    candidate: &Candidate,
    status: &str,
    error: Option<&str>,
    chunks: &[Chunk],
    vectors: Option<&[Vec<f32>]>,
    image_vector: Option<&[f32]>,
    image_color_profile: Option<&[f32]>,
) -> Result<()> {
    let tx = conn.transaction().context("无法开启写入事务")?;
    let existing: Option<i64> = tx
        .query_row(
            "SELECT id FROM files WHERE path = ?1",
            params![candidate.path],
            |row| row.get(0),
        )
        .optional()?;

    let file_id = if let Some(id) = existing {
        tx.execute(
            "UPDATE files
             SET name = ?2, ext = ?3, size = ?4, modified = ?5, indexed_at = ?6,
                 chunk_count = 0, status = ?7, error = ?8
             WHERE id = ?1",
            params![
                id,
                candidate.name,
                candidate.ext,
                candidate.size,
                candidate.modified,
                db::now_ms(),
                status,
                error
            ],
        )?;
        id
    } else {
        tx.execute(
            "INSERT INTO files
                (path, name, ext, size, modified, indexed_at, chunk_count, status, error)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, 0, ?7, ?8)",
            params![
                candidate.path,
                candidate.name,
                candidate.ext,
                candidate.size,
                candidate.modified,
                db::now_ms(),
                status,
                error
            ],
        )?;
        tx.last_insert_rowid()
    };

    tx.execute("DELETE FROM chunks WHERE file_id = ?1", params![file_id])?;
    tx.execute(
        "DELETE FROM image_vectors WHERE file_id = ?1",
        params![file_id],
    )?;
    tx.execute(
        "DELETE FROM image_colors WHERE file_id = ?1",
        params![file_id],
    )?;
    if !chunks.is_empty() {
        let vectors = vectors.filter(|vectors| vectors.len() == chunks.len());
        let mut chunk_stmt = tx.prepare(
            "INSERT INTO chunks (file_id, page, ordinal, text) VALUES (?1, ?2, ?3, ?4) RETURNING id",
        )?;
        let mut vector_stmt = if vectors.is_some() {
            Some(tx.prepare(
                "INSERT INTO chunk_vectors (chunk_id, dim, vector) VALUES (?1, ?2, ?3)",
            )?)
        } else {
            None
        };
        for (index, chunk) in chunks.iter().enumerate() {
            let chunk_id: i64 = chunk_stmt.query_row(
                params![
                    file_id,
                    chunk.page.map(i64::from),
                    chunk.ordinal,
                    chunk.text
                ],
                |row| row.get(0),
            )?;
            if let (Some(vectors), Some(vector_stmt)) = (vectors, vector_stmt.as_mut()) {
                let vector = &vectors[index];
                vector_stmt.execute(params![
                    chunk_id,
                    vector.len() as i64,
                    embed::encode_vector(vector)
                ])?;
            }
        }
    }
    if let Some(vector) = image_vector {
        tx.execute(
            "INSERT INTO image_vectors (file_id, dim, vector) VALUES (?1, ?2, ?3)",
            params![file_id, vector.len() as i64, embed::encode_vector(vector)],
        )?;
    }
    if let Some(profile) = image_color_profile {
        tx.execute(
            "INSERT INTO image_colors (file_id, profile) VALUES (?1, ?2)",
            params![file_id, embed::encode_vector(profile)],
        )?;
    }
    tx.execute(
        "UPDATE files SET chunk_count = ?1 WHERE id = ?2",
        params![chunks.len() as i64, file_id],
    )?;
    tx.commit().context("无法提交写入事务")?;
    Ok(())
}

fn process_candidate(conn: &mut Connection, candidate: &Candidate) -> Result<FileOutcome> {
    let path = Path::new(&candidate.path);
    let is_image = is_image_extension(&candidate.ext);
    let settings = ImageRecognitionSettings::load(conn)?;
    let text_settings = TextEmbeddingSettings::load(conn)?;
    let mut image_vector: Option<Vec<f32>> = None;
    let mut image_color_profile: Option<Vec<f32>> = None;
    let mut caption: Option<String> = None;
    let mut image_error: Option<String> = None;

    if is_image {
        match settings.mode {
            ImageRecognitionMode::Off => {}
            ImageRecognitionMode::Local => {
                match image_embed::embed_image_file(path) {
                    Ok(vector) => {
                        image_vector = Some(vector);
                        match image_color::border_profile_file(path) {
                            Ok(profile) => image_color_profile = Some(profile),
                            Err(error) => {
                                eprintln!("图片背景颜色分析失败（{}）：{error:#}", candidate.path);
                            }
                        }
                    }
                    Err(error) => {
                        image_error = Some(format!("本地图片语义识别失败：{error:#}"));
                    }
                }
            }
            ImageRecognitionMode::Cloud => {
                match cloud::describe_image(&settings, path) {
                    Ok(text) => caption = Some(text),
                    Err(error) => {
                        image_error = Some(format!("云端图片识别失败：{error:#}"));
                    }
                }
            }
        }
    }
    let image_has_data = image_vector.is_some() || caption.is_some();

    match extract::extract_document(path, &candidate.ext) {
        Ok(mut pages) => {
            if let Some(caption) = caption.as_ref() {
                pages.push(ExtractedPage {
                    page: None,
                    text: format!("图片内容 AI 描述：{caption}"),
                });
            }
            let mut chunks = chunker::chunk_document(&pages);
            if chunks.is_empty() {
                let title_chunk = Chunk {
                    page: None,
                    ordinal: 0,
                    text: candidate.name.clone(),
                };
                let (status, error, outcome) = if image_error.is_some() {
                    (
                        "error",
                        image_error
                            .as_deref()
                            .map(|message| message.chars().take(500).collect::<String>()),
                        FileOutcome::Failed,
                    )
                } else if is_image && image_has_data {
                    ("ok", None, FileOutcome::Indexed)
                } else {
                    (
                        "empty",
                        Some("未提取到正文文本，仅索引了文件名".to_string()),
                        FileOutcome::Empty,
                    )
                };
                write_file_contents(
                    conn,
                    candidate,
                    status,
                    error.as_deref(),
                    &[title_chunk],
                    None,
                    image_vector.as_deref(),
                    image_color_profile.as_deref(),
                )?;
                Ok(outcome)
            } else {
                // 文件名同样可搜索：拼进第一个片段，避免为每个文件额外维护一个标题片段。
                if let Some(first) = chunks.first_mut() {
                    first.text = format!("{}\n{}", candidate.name, first.text);
                }
                let texts: Vec<String> = chunks.iter().map(|chunk| chunk.text.clone()).collect();
                let vectors = match embed::embed_documents_with(&text_settings, &texts) {
                    Ok(vectors) if vectors.len() == chunks.len() => Some(vectors),
                    Ok(_) => {
                        if text_settings.mode == TextEmbeddingMode::Cloud {
                            return Err(anyhow!(
                                "云端文本语义返回的向量数量与片段数量不一致：{}",
                                candidate.path
                            ));
                        }
                        eprintln!(
                            "语义向量数量与片段数量不一致，跳过该文件的语义索引：{}",
                            candidate.path
                        );
                        None
                    }
                    Err(error) => {
                        if text_settings.mode == TextEmbeddingMode::Cloud {
                            return Err(error)
                                .with_context(|| format!("云端文本语义向量化失败：{}", candidate.path));
                        }
                        eprintln!("语义向量化失败（{}）：{error:#}", candidate.path);
                        None
                    }
                };
                let (status, error, outcome) = if image_error.is_some() {
                    (
                        "error",
                        image_error
                            .as_deref()
                            .map(|message| message.chars().take(500).collect::<String>()),
                        FileOutcome::Failed,
                    )
                } else {
                    ("ok", None, FileOutcome::Indexed)
                };
                write_file_contents(
                    conn,
                    candidate,
                    status,
                    error.as_deref(),
                    &chunks,
                    vectors.as_deref(),
                    image_vector.as_deref(),
                    image_color_profile.as_deref(),
                )?;
                Ok(outcome)
            }
        }
        Err(error) => {
            let mut message = format!("{error:#}");
            if let Some(image_error) = image_error {
                message.push('；');
                message.push_str(&image_error);
            }
            let truncated: String = message.chars().take(500).collect();
            let title_chunk = Chunk {
                page: None,
                ordinal: 0,
                text: candidate.name.clone(),
            };
            write_file_contents(
                conn,
                candidate,
                "error",
                Some(&truncated),
                &[title_chunk],
                None,
                image_vector.as_deref(),
                image_color_profile.as_deref(),
            )?;
            Ok(FileOutcome::Failed)
        }
    }
}

fn count_outcome(summary: &mut IndexSummary, outcome: FileOutcome) {
    match outcome {
        FileOutcome::Indexed => summary.indexed_files += 1,
        FileOutcome::Skipped => summary.skipped_files += 1,
        FileOutcome::Failed => summary.failed_files += 1,
        FileOutcome::Empty => summary.empty_files += 1,
    }
}

fn candidate_is_unchanged(conn: &Connection, candidate: &Candidate) -> Result<bool> {
    let existing: Option<(i64, i64, String)> = conn
        .query_row(
            "SELECT modified, size, status FROM files WHERE path = ?1",
            params![candidate.path],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
        )
        .optional()?;
    Ok(existing.is_some_and(|(modified, size, status)| {
        modified == candidate.modified && size == candidate.size && status != "error"
    }))
}

fn remove_indexed_paths(conn: &mut Connection, paths: &[PathBuf]) -> Result<usize> {
    let mut ids = HashSet::new();
    for path in paths {
        let path = path.to_string_lossy();
        let exact: Option<i64> = conn
            .query_row(
                "SELECT id FROM files WHERE path = ?1",
                params![path],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(id) = exact {
            ids.insert(id);
        }
        for (id, _) in db::files_under_root(conn, &path)? {
            ids.insert(id);
        }
    }
    if ids.is_empty() {
        return Ok(0);
    }
    let ids: Vec<i64> = ids.into_iter().collect();
    let count = ids.len();
    db::delete_file_ids(conn, &ids)?;
    Ok(count)
}

/// 处理文件监听收到的一批路径：存在的文件更新索引，已删除的文件或目录清理索引，
/// 新建/重命名的目录会额外做一次定向扫描。
pub fn sync_paths(
    conn: &mut Connection,
    changed_paths: &[PathBuf],
    scan_directories: &[PathBuf],
) -> Result<IndexSummary> {
    let mut summary = IndexSummary::default();
    let mut scanned_tree_files: HashSet<String> = HashSet::new();
    let scan_directories: Vec<&Path> = scan_directories
        .iter()
        .map(PathBuf::as_path)
        .collect();

    for directory in &scan_directories {
        if !directory.is_dir() {
            continue;
        }
        let root = directory.to_string_lossy().to_string();
        let candidates = collect_candidates(&[root], &mut |_| {});
        for candidate in candidates {
            if !scanned_tree_files.insert(candidate.path.to_lowercase()) {
                continue;
            }
            summary.scanned_files += 1;
            if candidate_is_unchanged(conn, &candidate)? {
                summary.skipped_files += 1;
                continue;
            }
            let outcome = process_candidate(conn, &candidate)?;
            count_outcome(&mut summary, outcome);
        }
    }

    let mut missing_paths: Vec<PathBuf> = Vec::new();
    for path in changed_paths {
        let path_text = path.to_string_lossy();
        if path.exists()
            && scan_directories
                .iter()
                .any(|directory| db::is_under_root(&path_text, &directory.to_string_lossy()))
        {
            continue;
        }
        match fs::metadata(path) {
            Ok(metadata) if metadata.is_file() => {
                let Some(candidate) = candidate_from_metadata(path, &metadata) else {
                    summary.removed_files += remove_indexed_paths(conn, &[path.clone()])?;
                    continue;
                };
                summary.scanned_files += 1;
                if candidate_is_unchanged(conn, &candidate)? {
                    summary.skipped_files += 1;
                    continue;
                }
                let outcome = process_candidate(conn, &candidate)?;
                count_outcome(&mut summary, outcome);
            }
            Ok(_) => {}
            Err(error) if error.kind() == ErrorKind::NotFound => {
                missing_paths.push(path.clone());
            }
            Err(_) => {
                summary.skipped_files += 1;
            }
        }
    }

    if !missing_paths.is_empty() {
        summary.removed_files += remove_indexed_paths(conn, &missing_paths)?;
    }

    summary.total_chunks = conn.query_row("SELECT COUNT(*) FROM chunks", [], |row| {
        row.get::<_, i64>(0)
    })? as usize;
    if summary.indexed_files > 0 || summary.removed_files > 0 {
        db::set_meta(conn, "last_indexed_at", &db::now_ms().to_string())?;
    }
    Ok(summary)
}

pub fn index_all_roots(
    conn: &mut Connection,
    progress: &mut dyn FnMut(IndexProgress),
) -> Result<IndexSummary> {
    let roots: Vec<String> = db::list_roots(conn)?
        .into_iter()
        .map(|record| record.path)
        .collect();
    if roots.is_empty() {
        return Ok(IndexSummary::default());
    }
    let force_reindex = db::get_meta(conn, "index_version")?.as_deref() != Some(INDEX_VERSION);

    progress(IndexProgress {
        phase: "scanning".to_string(),
        ..Default::default()
    });
    let candidates = collect_candidates(&roots, &mut *progress);
    let total = candidates.len();
    let seen: HashSet<String> = candidates
        .iter()
        .map(|candidate| candidate.path.to_lowercase())
        .collect();

    let mut summary = IndexSummary {
        scanned_files: total,
        ..Default::default()
    };
    let mut progress_state = IndexProgress {
        phase: "indexing".to_string(),
        total_files: total,
        ..Default::default()
    };

    for (index, candidate) in candidates.iter().enumerate() {
        let unchanged = !force_reindex
            && conn
                .query_row(
                    "SELECT modified, size, status FROM files WHERE path = ?1",
                    params![candidate.path],
                    |row| {
                        Ok((
                            row.get::<_, i64>(0)?,
                            row.get::<_, i64>(1)?,
                            row.get::<_, String>(2)?,
                        ))
                    },
                )
                .optional()?
                .is_some_and(|(modified, size, status)| {
                    modified == candidate.modified && size == candidate.size && status != "error"
                });

        let outcome = if unchanged {
            FileOutcome::Skipped
        } else {
            process_candidate(conn, candidate)
                .with_context(|| format!("处理文件失败：{}", candidate.path))?
        };

        match outcome {
            FileOutcome::Indexed => summary.indexed_files += 1,
            FileOutcome::Skipped => summary.skipped_files += 1,
            FileOutcome::Failed => summary.failed_files += 1,
            FileOutcome::Empty => summary.empty_files += 1,
        }

        progress_state.processed_files = index + 1;
        progress_state.indexed_files = summary.indexed_files;
        progress_state.skipped_files = summary.skipped_files;
        progress_state.failed_files = summary.failed_files;
        progress_state.empty_files = summary.empty_files;
        progress_state.current_file = Some(candidate.name.clone());
        if progress_state.processed_files % 5 == 0 || progress_state.processed_files == total {
            progress(progress_state.clone());
        }
    }

    let mut stale_ids: HashSet<i64> = HashSet::new();
    for root in &roots {
        for (id, path) in db::files_under_root(conn, root)? {
            if !seen.contains(&path.to_lowercase()) {
                stale_ids.insert(id);
            }
        }
    }
    let stale_ids: Vec<i64> = stale_ids.into_iter().collect();
    db::delete_file_ids(conn, &stale_ids)?;
    summary.removed_files = stale_ids.len();

    summary.total_chunks = conn.query_row("SELECT COUNT(*) FROM chunks", [], |row| {
        row.get::<_, i64>(0)
    })? as usize;
    db::set_meta(conn, "last_indexed_at", &db::now_ms().to_string())?;
    db::set_meta(conn, "index_version", INDEX_VERSION)?;

    Ok(summary)
}
