use std::collections::HashMap;
use std::path::Path;
use std::sync::OnceLock;

use anyhow::{Context, Result};
use chrono::{Datelike, Duration, Local, NaiveDate, TimeZone};
use regex::Regex;
use rusqlite::types::Value;
use rusqlite::{Connection, params, params_from_iter};

use crate::embed;
use crate::image_color;
use crate::image_embed;
use crate::models::SearchResult;
use crate::settings::{
    ImageRecognitionMode, ImageRecognitionSettings, TextEmbeddingSettings,
};

const SEMANTIC_MIN_SCORE: f32 = 0.48;
const FILE_SEMANTIC_MIN_SCORE: f32 = 0.45;
const FILE_SEMANTIC_MIN_CHUNKS: usize = 2;
const IMAGE_SEMANTIC_MIN_SCORE: f32 = 0.40;
const COLOR_IMAGE_SEMANTIC_MIN_SCORE: f32 = 0.33;
const COLOR_BACKGROUND_BOOST: f32 = 0.15;
const COLOR_BACKGROUND_MIN_SHARE: f32 = 0.25;
const COLOR_BACKGROUND_FALLBACK_CLIP: f32 = 0.45;
const METADATA_QUERY_LIMIT: usize = 500;
const RRF_K: f64 = 60.0;
const IMAGE_EXTENSIONS: &[&str] = &["png", "jpg", "jpeg", "bmp", "webp", "gif", "tif", "tiff"];
const PDF_EXTENSIONS: &[&str] = &["pdf"];
const WORD_EXTENSIONS: &[&str] = &["docx", "doc"];
const SPREADSHEET_EXTENSIONS: &[&str] = &["xlsx", "xls", "xlsm", "xlsb", "ods", "csv"];
const SLIDE_EXTENSIONS: &[&str] = &["pptx", "ppt"];
const TEXT_EXTENSIONS: &[&str] = &["txt", "md", "log", "json", "csv", "html"];
const LOG_EXTENSIONS: &[&str] = &["log"];
const DOCUMENT_EXTENSIONS: &[&str] = &[
    "pdf", "docx", "doc", "xlsx", "xls", "xlsm", "xlsb", "ods", "pptx", "ppt", "txt", "md",
    "csv", "json", "log", "html",
];
const RELATIVE_TIME_TERMS: &[&str] = &[
    "最近三个月",
    "最近一个月",
    "最近一周",
    "今年",
    "去年",
    "前年",
    "明年",
    "本月",
    "这个月",
    "上个月",
    "上月",
    "下个月",
    "本周",
    "这周",
    "上周",
    "下周",
    "今天",
    "昨天",
    "前天",
    "最近",
    "近期",
    "近日",
];

#[derive(Debug, Clone)]
struct ParsedQuery {
    date_range: Option<(i64, i64)>,
    extensions: Option<&'static [&'static str]>,
    text: String,
    meta_only: bool,
}

struct Hit {
    file_id: i64,
    path: String,
    name: String,
    ext: String,
    size: i64,
    modified: i64,
    text: String,
    page: Option<i64>,
    rank: f64,
}

struct SemanticChunk {
    file_id: i64,
    path: String,
    name: String,
    ext: String,
    size: i64,
    modified: i64,
    text: String,
    page: Option<i64>,
}

struct FileSemanticAccumulator {
    sum: Vec<f32>,
    count: usize,
    best_score: f32,
    best_chunk_id: i64,
    qualified_chunks: usize,
}

fn split_terms(raw_query: &str) -> Vec<String> {
    let mut terms = Vec::new();
    for part in raw_query.split(|ch: char| {
        ch.is_whitespace()
            || matches!(
                ch,
                '，' | '。'
                    | '！'
                    | '？'
                    | '；'
                    | '：'
                    | '、'
                    | ','
                    | '.'
                    | '!'
                    | '?'
                    | ';'
                    | ':'
                    | '"'
                    | '\''
                    | '“'
                    | '”'
                    | '‘'
                    | '’'
                    | '('
                    | ')'
                    | '（'
                    | '）'
            )
    }) {
        let term = part.trim();
        if term.is_empty() {
            continue;
        }
        if terms.iter().any(|existing: &String| existing == term) {
            continue;
        }
        terms.push(term.to_string());
        if terms.len() >= 8 {
            break;
        }
    }
    terms
}

fn map_hit(row: &rusqlite::Row<'_>) -> rusqlite::Result<Hit> {
    Ok(Hit {
        file_id: row.get(0)?,
        path: row.get(1)?,
        name: row.get(2)?,
        ext: row.get(3)?,
        size: row.get(4)?,
        modified: row.get(5)?,
        text: row.get(6)?,
        page: row.get(7)?,
        rank: row.get(8)?,
    })
}

fn query_fts(conn: &Connection, terms: &[String], limit: usize) -> Result<Vec<Hit>> {
    let match_expression = terms
        .iter()
        .map(|term| format!("\"{}\"", term.replace('"', "\"\"")))
        .collect::<Vec<_>>()
        .join(" AND ");

    let mut stmt = conn
        .prepare(
            "SELECT c.file_id, f.path, f.name, f.ext, f.size, f.modified, c.text, c.page,
                    bm25(chunks_fts) AS rank_value
             FROM chunks_fts
             JOIN chunks c ON c.id = chunks_fts.rowid
             JOIN files f ON f.id = c.file_id
             WHERE chunks_fts MATCH ?1
             ORDER BY rank_value ASC
             LIMIT ?2",
        )
        .context("无法准备全文检索")?;
    let rows = stmt.query_map(params![match_expression, (limit * 8).max(50) as i64], map_hit)?;
    rows.collect::<rusqlite::Result<Vec<_>>>()
        .context("全文检索失败")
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

fn query_like(conn: &Connection, terms: &[String], limit: usize) -> Result<Vec<Hit>> {
    let mut sql = String::from(
        "SELECT c.file_id, f.path, f.name, f.ext, f.size, f.modified, c.text, c.page,
                0.0 AS rank_value
         FROM chunks c
         JOIN files f ON f.id = c.file_id
         WHERE ",
    );
    let mut parameters: Vec<String> = Vec::new();
    for (index, term) in terms.iter().enumerate() {
        if index > 0 {
            sql.push_str(" AND ");
        }
        sql.push_str(&format!("c.text LIKE ?{} ESCAPE '\\'", index + 1));
        parameters.push(format!("%{}%", escape_like(term)));
    }
    sql.push_str(&format!(
        " ORDER BY f.modified DESC, c.id ASC LIMIT {}",
        (limit * 8).max(50)
    ));

    let mut stmt = conn.prepare(&sql).context("无法准备模糊检索")?;
    let rows = stmt.query_map(params_from_iter(parameters.iter()), map_hit)?;
    rows.collect::<rusqlite::Result<Vec<_>>>()
        .context("模糊检索失败")
}

fn make_snippet(text: &str, terms: &[String], file_name: &str) -> String {
    const WINDOW: usize = 180;
    // 索引时把文件名拼进了第一个片段；展示时去掉这段前缀，避免文件名在卡片里重复出现。
    let body = text
        .strip_prefix(file_name)
        .and_then(|rest| rest.strip_prefix('\n'))
        .unwrap_or(text);
    let compact = body.split_whitespace().collect::<Vec<_>>().join(" ");
    if compact.is_empty() {
        return String::new();
    }

    let lower = compact.to_ascii_lowercase();
    let mut best_byte: Option<usize> = None;
    for term in terms {
        let needle = term.to_ascii_lowercase();
        if needle.is_empty() {
            continue;
        }
        if let Some(position) = lower.find(&needle) {
            if best_byte.is_none_or(|current| position < current) {
                best_byte = Some(position);
            }
        }
    }

    let total_chars = compact.chars().count();
    let (start_char, end_char) = if let Some(byte_position) = best_byte {
        let char_position = compact[..byte_position].chars().count();
        let start = char_position.saturating_sub(50);
        let end = (start + WINDOW).min(total_chars);
        (start, end)
    } else {
        (0, WINDOW.min(total_chars))
    };

    let mut snippet: String = compact
        .chars()
        .skip(start_char)
        .take(end_char - start_char)
        .collect();
    if start_char > 0 {
        snippet.insert(0, '…');
    }
    if end_char < total_chars {
        snippet.push('…');
    }
    snippet
}

fn local_midnight_ms(date: NaiveDate) -> Option<i64> {
    date.and_hms_opt(0, 0, 0)
        .and_then(|naive| Local.from_local_datetime(&naive).earliest())
        .map(|value| value.timestamp_millis())
}

fn make_date_range(start: NaiveDate, end: NaiveDate) -> Option<(i64, i64)> {
    Some((local_midnight_ms(start)?, local_midnight_ms(end)?))
}

fn year_range(year: i32) -> Option<(i64, i64)> {
    make_date_range(
        NaiveDate::from_ymd_opt(year, 1, 1)?,
        NaiveDate::from_ymd_opt(year + 1, 1, 1)?,
    )
}

fn month_range(year: i32, month: u32) -> Option<(i64, i64)> {
    if !(1..=12).contains(&month) {
        return None;
    }
    let start = NaiveDate::from_ymd_opt(year, month, 1)?;
    let (next_year, next_month) = if month == 12 {
        (year + 1, 1)
    } else {
        (year, month + 1)
    };
    let end = NaiveDate::from_ymd_opt(next_year, next_month, 1)?;
    make_date_range(start, end)
}

fn day_range(date: NaiveDate) -> Option<(i64, i64)> {
    make_date_range(date, date.checked_add_signed(Duration::days(1))?)
}

fn week_range(today: NaiveDate) -> Option<(i64, i64)> {
    let offset = i64::from(today.weekday().num_days_from_monday());
    let start = today.checked_sub_signed(Duration::days(offset))?;
    let end = start.checked_add_signed(Duration::days(7))?;
    make_date_range(start, end)
}

fn recent_range(today: NaiveDate, days: i64) -> Option<(i64, i64)> {
    let start = today.checked_sub_signed(Duration::days(days - 1))?;
    let end = today.checked_add_signed(Duration::days(1))?;
    make_date_range(start, end)
}

fn relative_range(term: &str, today: NaiveDate) -> Option<(i64, i64)> {
    match term {
        "今年" => year_range(today.year()),
        "去年" => year_range(today.year() - 1),
        "前年" => year_range(today.year() - 2),
        "明年" => year_range(today.year() + 1),
        "本月" | "这个月" => month_range(today.year(), today.month()),
        "上个月" | "上月" => {
            let (year, month) = if today.month() == 1 {
                (today.year() - 1, 12)
            } else {
                (today.year(), today.month() - 1)
            };
            month_range(year, month)
        }
        "下个月" => {
            let (year, month) = if today.month() == 12 {
                (today.year() + 1, 1)
            } else {
                (today.year(), today.month() + 1)
            };
            month_range(year, month)
        }
        "今天" => day_range(today),
        "昨天" => day_range(today.checked_sub_signed(Duration::days(1))?),
        "前天" => day_range(today.checked_sub_signed(Duration::days(2))?),
        "本周" | "这周" => week_range(today),
        "上周" => week_range(today.checked_sub_signed(Duration::days(7))?),
        "下周" => week_range(today.checked_add_signed(Duration::days(7))?),
        "最近一周" => recent_range(today, 7),
        "最近一个月" => recent_range(today, 30),
        "最近三个月" => recent_range(today, 90),
        "最近" | "近期" | "近日" => recent_range(today, 30),
        _ => None,
    }
}

fn date_regex() -> &'static Regex {
    static DATE_REGEX: OnceLock<Regex> = OnceLock::new();
    DATE_REGEX.get_or_init(|| {
        Regex::new(r"((?:19|20)\d{2})\s*年(?:\s*(\d{1,2})\s*月)?(?:\s*(\d{1,2})\s*日)?")
            .expect("valid date regex")
    })
}

fn extract_date_clue(raw: &str, today: NaiveDate) -> Option<(String, (i64, i64))> {
    if let Some(captures) = date_regex().captures(raw) {
        let whole = captures.get(0)?;
        let year = captures
            .get(1)
            .and_then(|value| value.as_str().parse::<i32>().ok());
        if let Some(year) = year {
            let month = captures
                .get(2)
                .and_then(|value| value.as_str().parse::<u32>().ok());
            let day = captures
                .get(3)
                .and_then(|value| value.as_str().parse::<u32>().ok());
            let range = match (month, day) {
                (Some(month), Some(day)) => {
                    NaiveDate::from_ymd_opt(year, month, day).and_then(day_range)
                }
                (Some(month), None) => month_range(year, month),
                (None, _) => year_range(year),
            };
            if let Some(range) = range {
                let cleaned = format!("{}{}", &raw[..whole.start()], &raw[whole.end()..]);
                return Some((cleaned, range));
            }
        }
    }

    let mut best: Option<(usize, &'static str)> = None;
    for &term in RELATIVE_TIME_TERMS {
        if let Some(position) = raw.find(term) {
            let replace = match best {
                None => true,
                Some((best_position, best_term)) => {
                    position < best_position
                        || (position == best_position && term.len() > best_term.len())
                }
            };
            if replace {
                best = Some((position, term));
            }
        }
    }
    let (position, term) = best?;
    let range = relative_range(term, today)?;
    let cleaned = format!("{}{}", &raw[..position], &raw[position + term.len()..]);
    Some((cleaned, range))
}

fn type_extensions(value: &str) -> Option<&'static [&'static str]> {
    match value.trim().to_ascii_lowercase().as_str() {
        "图片" | "图像" | "照片" | "截图" => Some(IMAGE_EXTENSIONS),
        "pdf" => Some(PDF_EXTENSIONS),
        "word" | "word文档" => Some(WORD_EXTENSIONS),
        "excel" | "表格" | "电子表格" | "工作表" => Some(SPREADSHEET_EXTENSIONS),
        "ppt" | "幻灯片" | "演示文稿" => Some(SLIDE_EXTENSIONS),
        "日志" => Some(LOG_EXTENSIONS),
        "文本" => Some(TEXT_EXTENSIONS),
        "文档" => Some(DOCUMENT_EXTENSIONS),
        _ => None,
    }
}

fn clean_query_fragment(input: &str) -> String {
    const PREFIXES: &[&str] = &[
        "帮我找一下",
        "帮我查一下",
        "帮我搜索",
        "帮我找",
        "帮我查",
        "搜索一下",
        "找一下",
        "查一下",
        "那个",
        "这个",
        "那些",
        "这些",
        "所有",
        "一些",
        "几个",
    ];

    let mut text = input.trim().to_string();
    loop {
        let before = text.clone();
        for prefix in PREFIXES {
            if let Some(rest) = text.strip_prefix(prefix) {
                text = rest.trim_start().to_string();
                break;
            }
        }
        if let Some(rest) = text.strip_suffix("文件") {
            text = rest.trim_end().to_string();
        }
        text = text
            .trim_matches(|ch: char| {
                ch.is_whitespace() || matches!(ch, '的' | '：' | ':' | '，' | ',')
            })
            .to_string();
        if text == before {
            break;
        }
    }
    text
}

fn parse_query(raw_query: &str, today: NaiveDate) -> ParsedQuery {
    let raw = raw_query.trim();
    let (remaining, date_range) = match extract_date_clue(raw, today) {
        Some((cleaned, range)) => (cleaned, Some(range)),
        None => (raw.to_string(), None),
    };
    let cleaned = clean_query_fragment(&remaining);
    let extensions = type_extensions(&cleaned);

    if date_range.is_some() {
        if let Some(extensions) = extensions {
            return ParsedQuery {
                date_range,
                extensions: Some(extensions),
                text: String::new(),
                meta_only: true,
            };
        }
        if cleaned.is_empty() {
            return ParsedQuery {
                date_range,
                extensions: None,
                text: String::new(),
                meta_only: true,
            };
        }
        return ParsedQuery {
            date_range,
            extensions: None,
            text: cleaned,
            meta_only: false,
        };
    }

    if let Some(extensions) = extensions {
        return ParsedQuery {
            date_range: None,
            extensions: Some(extensions),
            text: String::new(),
            meta_only: true,
        };
    }

    ParsedQuery {
        date_range: None,
        extensions: None,
        text: raw.to_string(),
        meta_only: false,
    }
}

fn search_files_by_metadata(
    conn: &Connection,
    date_range: Option<(i64, i64)>,
    extensions: Option<&'static [&'static str]>,
    limit: usize,
) -> Result<Vec<SearchResult>> {
    let mut sql = String::from(
        "SELECT f.id, f.path, f.name, f.ext, f.size, f.modified,
                COALESCE((SELECT c.text FROM chunks c WHERE c.file_id = f.id
                          ORDER BY c.page IS NOT NULL, c.ordinal ASC LIMIT 1), ''),
                (SELECT c.page FROM chunks c WHERE c.file_id = f.id
                 ORDER BY c.page IS NOT NULL, c.ordinal ASC LIMIT 1)
         FROM files f
         WHERE 1 = 1",
    );
    let mut values: Vec<Value> = Vec::new();
    if let Some((start, end)) = date_range {
        sql.push_str(" AND f.modified >= ?");
        values.push(Value::Integer(start));
        sql.push_str(" AND f.modified < ?");
        values.push(Value::Integer(end));
    }
    if let Some(extensions) = extensions {
        if extensions.is_empty() {
            return Ok(Vec::new());
        }
        sql.push_str(" AND LOWER(f.ext) IN (");
        for (index, extension) in extensions.iter().enumerate() {
            if index > 0 {
                sql.push(',');
            }
            sql.push('?');
            values.push(Value::Text((*extension).to_string()));
        }
        sql.push(')');
    }
    sql.push_str(" ORDER BY f.modified DESC, f.name COLLATE NOCASE ASC LIMIT ?");
    values.push(Value::Integer(limit as i64));

    let mut stmt = conn
        .prepare(&sql)
        .context("无法准备时间或类型检索")?;
    let rows = stmt.query_map(params_from_iter(values.iter()), |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, i64>(4)?,
            row.get::<_, i64>(5)?,
            row.get::<_, String>(6)?,
            row.get::<_, Option<i64>>(7)?,
        ))
    })?;
    let mut results = Vec::new();
    for row in rows {
        let (file_id, path, name, ext, size, modified, text, page) = row?;
        let snippet = make_snippet(&text, &[], &name);
        results.push(SearchResult {
            file_id,
            path,
            name,
            ext,
            size,
            modified,
            snippet,
            score: 0.0,
            matches: 1,
            page: page.and_then(|value| u32::try_from(value).ok()),
        });
    }
    Ok(results)
}

pub fn search_keyword_files(
    conn: &Connection,
    raw_query: &str,
    limit: usize,
) -> Result<Vec<SearchResult>> {
    let terms = split_terms(raw_query);
    if terms.is_empty() {
        return Ok(Vec::new());
    }
    let limit = limit.clamp(1, 100);
    let use_fts = terms.iter().all(|term| term.chars().count() >= 3);

    let mut hits = if use_fts {
        query_fts(conn, &terms, limit).unwrap_or_default()
    } else {
        Vec::new()
    };
    if hits.is_empty() {
        hits = query_like(conn, &terms, limit)?;
    }

    let mut indexes: HashMap<i64, usize> = HashMap::new();
    let mut results: Vec<SearchResult> = Vec::new();
    for hit in hits {
        if let Some(&index) = indexes.get(&hit.file_id) {
            results[index].matches += 1;
            continue;
        }
        if results.len() >= limit {
            continue;
        }
        indexes.insert(hit.file_id, results.len());
        results.push(SearchResult {
            file_id: hit.file_id,
            path: hit.path.clone(),
            name: hit.name.clone(),
            ext: hit.ext.clone(),
            size: hit.size,
            modified: hit.modified,
            snippet: make_snippet(&hit.text, &terms, &hit.name),
            score: hit.rank,
            matches: 1,
            page: hit.page.and_then(|value| u32::try_from(value).ok()),
        });
    }

    Ok(results)
}

pub fn search_files(conn: &Connection, raw_query: &str, limit: usize) -> Result<Vec<SearchResult>> {
    let raw_query = raw_query.trim();
    if raw_query.is_empty() {
        return Ok(Vec::new());
    }
    let limit = limit.clamp(1, 100);
    let today = Local::now().date_naive();
    let parsed = parse_query(raw_query, today);
    if parsed.meta_only {
        // 纯时间/类型筛选是确定性过滤，不参与向量排序；直接列出匹配文件。
        return search_files_by_metadata(
            conn,
            parsed.date_range,
            parsed.extensions,
            METADATA_QUERY_LIMIT,
        );
    }
    if parsed.text.trim().is_empty() {
        return Ok(Vec::new());
    }

    let has_filter = parsed.date_range.is_some() || parsed.extensions.is_some();
    let fetch_limit = if has_filter { 100 } else { limit };
    let keyword = search_keyword_files(conn, &parsed.text, fetch_limit)?;
    let semantic = match search_semantic_files(conn, &parsed.text, fetch_limit) {
        Ok(results) => results,
        Err(error) => {
            eprintln!("语义检索失败，已降级为关键词检索：{error:#}");
            Vec::new()
        }
    };
    let has_text_results = !keyword.is_empty() || !semantic.is_empty();
    let visual_intent = query_has_visual_intent(&parsed.text);
    let images = if should_use_image_search(has_text_results, visual_intent)
        && ImageRecognitionSettings::load(conn)
            .is_ok_and(|settings| settings.mode == ImageRecognitionMode::Local)
    {
        match search_image_files(conn, &parsed.text, fetch_limit) {
            Ok(results) => results,
            Err(error) => {
                eprintln!("本地图片语义检索失败，已降级为文本检索：{error:#}");
                Vec::new()
            }
        }
    } else {
        Vec::new()
    };
    let mut results = fuse_results(keyword, semantic, images, fetch_limit);
    if let Some((start, end)) = parsed.date_range {
        results.retain(|item| item.modified >= start && item.modified < end);
    }
    if let Some(extensions) = parsed.extensions {
        results.retain(|item| {
            extensions
                .iter()
                .any(|extension| item.ext.eq_ignore_ascii_case(extension))
        });
    }
    results.truncate(limit);
    Ok(results)
}

pub fn search_semantic_files(
    conn: &Connection,
    raw_query: &str,
    limit: usize,
) -> Result<Vec<SearchResult>> {
    let query = raw_query.trim();
    if query.is_empty() {
        return Ok(Vec::new());
    }
    let terms = split_terms(raw_query);
    let text_settings = TextEmbeddingSettings::load(conn)?;
    let query_vector = embed::embed_query_with(&text_settings, query)?;
    let limit = limit.clamp(1, 100);

    let mut files: HashMap<i64, FileSemanticAccumulator> = HashMap::new();
    {
        let mut stmt = conn
            .prepare(
                "SELECT cv.chunk_id, c.file_id, cv.dim, cv.vector
                 FROM chunk_vectors cv
                 JOIN chunks c ON c.id = cv.chunk_id",
            )
            .context("无法准备语义检索")?;
        let rows = stmt.query_map([], |row| {
            Ok((
                row.get::<_, i64>(0)?,
                row.get::<_, i64>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, Vec<u8>>(3)?,
            ))
        })?;
        for row in rows {
            let (chunk_id, file_id, dim, blob) = row?;
            if dim <= 0 || dim as usize != query_vector.len() {
                continue;
            }
            if blob.len() != dim as usize * 4 {
                continue;
            }
            let vector = embed::decode_vector(&blob);
            let score = dot_product(&vector, &query_vector);
            let entry = files
                .entry(file_id)
                .or_insert_with(|| FileSemanticAccumulator {
                    sum: vec![0.0; query_vector.len()],
                    count: 0,
                    best_score: f32::NEG_INFINITY,
                    best_chunk_id: chunk_id,
                    qualified_chunks: 0,
                });
            for (sum, value) in entry.sum.iter_mut().zip(&vector) {
                *sum += value;
            }
            entry.count += 1;
            if score > entry.best_score {
                entry.best_score = score;
                entry.best_chunk_id = chunk_id;
            }
            if score >= SEMANTIC_MIN_SCORE {
                entry.qualified_chunks += 1;
            }
        }
    }

    let mut selected: Vec<(f32, i64, usize)> = Vec::new();
    for accumulator in files.into_values() {
        let chunk_qualified = accumulator.best_score >= SEMANTIC_MIN_SCORE;
        let mut file_qualified = false;
        let mut mean_score = 0.0;
        if accumulator.count >= FILE_SEMANTIC_MIN_CHUNKS {
            let norm = accumulator
                .sum
                .iter()
                .map(|value| value * value)
                .sum::<f32>()
                .sqrt();
            if norm > 1e-12 {
                mean_score = accumulator
                    .sum
                    .iter()
                    .zip(&query_vector)
                    .map(|(left, right)| *left / norm * right)
                    .sum();
                file_qualified = mean_score >= FILE_SEMANTIC_MIN_SCORE;
            }
        }
        if !chunk_qualified && !file_qualified {
            continue;
        }
        let score = if file_qualified {
            accumulator.best_score.max(mean_score)
        } else {
            accumulator.best_score
        };
        selected.push((
            score,
            accumulator.best_chunk_id,
            accumulator.qualified_chunks.max(1),
        ));
    }

    if selected.is_empty() {
        return Ok(Vec::new());
    }
    selected.sort_by(|left, right| right.0.total_cmp(&left.0));
    selected.truncate(limit);

    let ids: Vec<i64> = selected.iter().map(|(_, chunk_id, _)| *chunk_id).collect();
    let placeholders = vec!["?"; ids.len()].join(",");
    let sql = format!(
        "SELECT c.id, c.file_id, f.path, f.name, f.ext, f.size, f.modified, c.text, c.page
         FROM chunks c
         JOIN files f ON f.id = c.file_id
         WHERE c.id IN ({placeholders})"
    );
    let mut chunks_by_id: HashMap<i64, SemanticChunk> = HashMap::new();
    {
        let mut stmt = conn
            .prepare(&sql)
            .context("无法读取语义检索结果")?;
        let rows = stmt.query_map(params_from_iter(ids.iter()), |row| {
            Ok((
                row.get::<_, i64>(0)?,
                SemanticChunk {
                    file_id: row.get(1)?,
                    path: row.get(2)?,
                    name: row.get(3)?,
                    ext: row.get(4)?,
                    size: row.get(5)?,
                    modified: row.get(6)?,
                    text: row.get(7)?,
                    page: row.get(8)?,
                },
            ))
        })?;
        for row in rows {
            let (chunk_id, chunk) = row?;
            chunks_by_id.insert(chunk_id, chunk);
        }
    }

    let mut results: Vec<SearchResult> = Vec::new();
    for (score, chunk_id, matches) in selected {
        let Some(chunk) = chunks_by_id.remove(&chunk_id) else {
            continue;
        };
        results.push(SearchResult {
            file_id: chunk.file_id,
            path: chunk.path.clone(),
            name: chunk.name.clone(),
            ext: chunk.ext.clone(),
            size: chunk.size,
            modified: chunk.modified,
            snippet: make_snippet(&chunk.text, &terms, &chunk.name),
            score: score as f64,
            matches,
            page: chunk.page.and_then(|value| u32::try_from(value).ok()),
        });
    }
    Ok(results)
}

fn dot_product(left: &[f32], right: &[f32]) -> f32 {
    left.iter().zip(right).map(|(a, b)| a * b).sum()
}

fn search_image_files(
    conn: &Connection,
    raw_query: &str,
    limit: usize,
) -> Result<Vec<SearchResult>> {
    let query_vector = image_embed::embed_text(raw_query)?;
    let target_color = image_color::background_color_for_query(raw_query);
    let min_score = if target_color.is_some() {
        COLOR_IMAGE_SEMANTIC_MIN_SCORE
    } else {
        IMAGE_SEMANTIC_MIN_SCORE
    };
    if target_color.is_some() {
        fill_missing_color_profiles(conn)?;
    }
    let terms = split_terms(raw_query);
    let mut stmt = conn
        .prepare(
            "SELECT iv.file_id, f.path, f.name, f.ext, f.size, f.modified, iv.dim, iv.vector,
                    COALESCE((SELECT c.text FROM chunks c WHERE c.file_id = f.id
                              ORDER BY c.page IS NOT NULL, c.ordinal ASC LIMIT 1), ''),
                    (SELECT c.page FROM chunks c WHERE c.file_id = f.id
                     ORDER BY c.page IS NOT NULL, c.ordinal ASC LIMIT 1),
                    ic.profile
             FROM image_vectors iv
             JOIN files f ON f.id = iv.file_id
             LEFT JOIN image_colors ic ON ic.file_id = iv.file_id",
        )
        .context("无法准备本地图片语义检索")?;
    let rows = stmt.query_map([], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, i64>(4)?,
            row.get::<_, i64>(5)?,
            row.get::<_, i64>(6)?,
            row.get::<_, Vec<u8>>(7)?,
            row.get::<_, String>(8)?,
            row.get::<_, Option<i64>>(9)?,
            row.get::<_, Option<Vec<u8>>>(10)?,
        ))
    })?;

    let mut results: Vec<SearchResult> = Vec::new();
    for row in rows {
        let (
            file_id,
            path,
            name,
            ext,
            size,
            modified,
            dim,
            blob,
            text,
            page,
            profile_blob,
        ) = row?;
        if dim <= 0 || dim as usize != query_vector.len() || blob.len() != dim as usize * 4 {
            continue;
        }
        let vector = embed::decode_vector(&blob);
        let clip_score = dot_product(&vector, &query_vector);
        let mut color_share = 0.0;
        if let (Some(target_color), Some(profile_blob)) = (target_color, profile_blob) {
            if profile_blob.len() == image_color::COLOR_NAMES.len() * 4 {
                let profile = embed::decode_vector(&profile_blob);
                color_share = profile
                    .get(target_color)
                    .copied()
                    .unwrap_or(0.0)
                    .clamp(0.0, 1.0);
            }
        }
        // 用户明确要求某种背景色时，优先采信图片边缘的主色；只有语义分数非常高时才允许
        // 颜色证据不足的图片进入结果，避免 CLIP 把“蓝色裙子/蓝色元素”误判成蓝色背景。
        if target_color.is_some()
            && color_share < COLOR_BACKGROUND_MIN_SHARE
            && clip_score < COLOR_BACKGROUND_FALLBACK_CLIP
        {
            continue;
        }
        let score = clip_score + COLOR_BACKGROUND_BOOST * color_share;
        if score < min_score {
            continue;
        }
        results.push(SearchResult {
            file_id,
            path,
            name: name.clone(),
            ext,
            size,
            modified,
            snippet: make_snippet(&text, &terms, &name),
            score: score as f64,
            matches: 1,
            page: page.and_then(|value| u32::try_from(value).ok()),
        });
    }
    results.sort_by(|left, right| right.score.total_cmp(&left.score));
    results.truncate(limit);
    Ok(results)
}

fn query_has_visual_intent(query: &str) -> bool {
    if image_color::background_color_for_query(query).is_some() {
        return true;
    }
    const VISUAL_TERMS: &[&str] = &[
        "图片", "照片", "图像", "截图", "画面", "壁纸", "海报", "插画", "人像", "证件照",
        "表情包", "头像", "背景图", "封面",
    ];
    VISUAL_TERMS.iter().any(|term| query.contains(term))
}

fn should_use_image_search(has_text_results: bool, visual_intent: bool) -> bool {
    // 文本/OCR 已有结果时，图片语义只作为“找图”或“找某种背景色”的补充；
    // 没有文本结果时才用图片语义兜底，避免通用文字查询被相似截图淹没。
    visual_intent || !has_text_results
}

fn fill_missing_color_profiles(conn: &Connection) -> Result<()> {
    let rows = {
        let mut stmt = conn.prepare(
            "SELECT iv.file_id, f.path
             FROM image_vectors iv
             JOIN files f ON f.id = iv.file_id
             LEFT JOIN image_colors ic ON ic.file_id = iv.file_id
             WHERE ic.file_id IS NULL",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })?;
        rows.collect::<rusqlite::Result<Vec<_>>>()?
    };
    for (file_id, path) in rows {
        match image_color::border_profile_file(Path::new(&path)) {
            Ok(profile) => {
                let blob = embed::encode_vector(&profile);
                if let Err(error) = conn.execute(
                    "INSERT OR REPLACE INTO image_colors (file_id, profile) VALUES (?1, ?2)",
                    params![file_id, blob],
                ) {
                    eprintln!("缓存图片背景颜色失败（{path}）：{error:#}");
                }
            }
            Err(error) => {
                eprintln!("图片背景颜色分析失败（{path}）：{error:#}");
            }
        }
    }
    Ok(())
}

fn fuse_results(
    keyword: Vec<SearchResult>,
    semantic: Vec<SearchResult>,
    images: Vec<SearchResult>,
    limit: usize,
) -> Vec<SearchResult> {
    let mut merged: Vec<SearchResult> = Vec::new();
    let mut indexes: HashMap<i64, usize> = HashMap::new();
    add_ranked(keyword, &mut merged, &mut indexes);
    add_ranked(semantic, &mut merged, &mut indexes);
    add_ranked(images, &mut merged, &mut indexes);
    merged.sort_by(|left, right| right.score.total_cmp(&left.score));
    merged.truncate(limit);
    merged
}

fn add_ranked(
    source: Vec<SearchResult>,
    merged: &mut Vec<SearchResult>,
    indexes: &mut HashMap<i64, usize>,
) {
    for (rank, mut item) in source.into_iter().enumerate() {
        let contribution = 1.0 / (RRF_K + rank as f64 + 1.0);
        if let Some(&index) = indexes.get(&item.file_id) {
            merged[index].score += contribution;
        } else {
            item.score = contribution;
            indexes.insert(item.file_id, merged.len());
            merged.push(item);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn date(year: i32, month: u32, day: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(year, month, day).unwrap()
    }

    #[test]
    fn parses_metadata_only_time_queries() {
        let today = date(2026, 12, 16);
        let parsed = parse_query("今年的文件", today);
        assert!(parsed.meta_only);
        assert_eq!(parsed.date_range, year_range(2026));
        assert_eq!(parsed.extensions, None);
        assert_eq!(parsed.text, "");

        let parsed = parse_query("找一下今年的文件", today);
        assert!(parsed.meta_only);
        assert_eq!(parsed.text, "");
    }

    #[test]
    fn parses_time_and_type_queries() {
        let today = date(2026, 12, 16);
        let parsed = parse_query("今年的图片", today);
        assert!(parsed.meta_only);
        assert_eq!(parsed.date_range, year_range(2026));
        assert_eq!(parsed.extensions, Some(IMAGE_EXTENSIONS));
        assert_eq!(parsed.text, "");

        let parsed = parse_query("2026年8月的日志", today);
        assert!(parsed.meta_only);
        assert_eq!(parsed.date_range, month_range(2026, 8));
        assert_eq!(parsed.extensions, Some(LOG_EXTENSIONS));

        let parsed = parse_query("今年的文档", today);
        assert!(parsed.meta_only);
        assert_eq!(parsed.extensions, Some(DOCUMENT_EXTENSIONS));
    }

    #[test]
    fn keeps_content_when_time_is_a_clue() {
        let today = date(2026, 12, 16);
        let parsed = parse_query("上个月客户的报价单", today);
        assert!(!parsed.meta_only);
        assert_eq!(parsed.date_range, month_range(2026, 11));
        assert_eq!(parsed.text, "客户的报价单");
        assert_eq!(parsed.extensions, None);

        let parsed = parse_query("今年报价单", today);
        assert!(!parsed.meta_only);
        assert_eq!(parsed.date_range, year_range(2026));
        assert_eq!(parsed.text, "报价单");
    }

    #[test]
    fn handles_month_rollover_and_relative_ranges() {
        let parsed = parse_query("上个月的文件", date(2026, 1, 10));
        assert!(parsed.meta_only);
        assert_eq!(parsed.date_range, month_range(2025, 12));

        let parsed = parse_query("最近的文件", date(2026, 12, 16));
        assert!(parsed.meta_only);
        assert_eq!(parsed.date_range, recent_range(date(2026, 12, 16), 30));
    }

    #[test]
    fn keeps_plain_queries_unchanged() {
        let parsed = parse_query("文件", date(2026, 12, 16));
        assert!(!parsed.meta_only);
        assert_eq!(parsed.text, "文件");
        assert_eq!(parsed.date_range, None);
        assert_eq!(parsed.extensions, None);
    }

    #[test]
    fn pure_type_query_enumerates_matching_files_without_vector_search() {
        let conn = Connection::open_in_memory().unwrap();
        crate::db::init_schema(&conn).unwrap();
        for index in 0..40 {
            conn.execute(
                "INSERT INTO files
                    (path, name, ext, size, modified, indexed_at, chunk_count, status, error)
                 VALUES (?1, ?2, 'png', 1, ?3, ?3, 0, 'ok', NULL)",
                params![
                    format!("C:\\images\\image-{index}.png"),
                    format!("image-{index}.png"),
                    index as i64
                ],
            )
            .unwrap();
        }
        conn.execute(
            "INSERT INTO files
                (path, name, ext, size, modified, indexed_at, chunk_count, status, error)
             VALUES ('C:\\images\\图片.txt', '图片.txt', 'txt', 1, 100, 100, 0, 'ok', NULL)",
            [],
        )
        .unwrap();

        let results = search_files(&conn, "图片", 10).unwrap();
        assert_eq!(results.len(), 40);
        assert!(results.iter().all(|item| item.ext == "png"));
    }

    #[test]
    fn image_search_is_a_fallback_or_explicit_visual_query() {
        assert!(query_has_visual_intent("蓝色背景"));
        assert!(query_has_visual_intent("聊天截图"));
        assert!(!query_has_visual_intent("简历"));
        assert!(!query_has_visual_intent("合同"));

        assert!(!should_use_image_search(true, false));
        assert!(should_use_image_search(false, false));
        assert!(should_use_image_search(true, true));
    }

    #[test]
    fn file_level_semantics_find_multi_chunk_documents() {
        let conn = Connection::open_in_memory().unwrap();
        crate::db::init_schema(&conn).unwrap();
        let query_vector = embed::embed_query("简历").unwrap();
        let norm = |vector: &[f32]| {
            let length = vector.iter().map(|value| value * value).sum::<f32>().sqrt();
            vector.iter().map(|value| value / length).collect::<Vec<_>>()
        };
        let orthogonal = |index: usize| {
            let mut vector = vec![0.0; query_vector.len()];
            vector[index] = 1.0;
            let projection = dot_product(&vector, &query_vector);
            for (value, query) in vector.iter_mut().zip(&query_vector) {
                *value -= projection * query;
            }
            norm(&vector)
        };
        let orthogonal_one = orthogonal(0);
        let orthogonal_two = orthogonal(1);
        let make_vector = |orthogonal: &[f32], sign: f32| {
            norm(&query_vector
                .iter()
                .zip(orthogonal)
                .map(|(query, extra)| query * 0.40 + extra * sign * 0.916515)
                .collect::<Vec<_>>())
        };

        let insert_file = |name: &str| -> i64 {
            conn.execute(
                "INSERT INTO files
                    (path, name, ext, size, modified, indexed_at, chunk_count, status, error)
                 VALUES (?1, ?2, 'txt', 1, 1, 1, 0, 'ok', NULL)",
                params![format!("C:\\semantic\\{name}"), name],
            )
            .unwrap();
            conn.last_insert_rowid()
        };
        let insert_chunk = |file_id: i64, index: i64, vector: &[f32]| {
            conn.execute(
                "INSERT INTO chunks (file_id, page, ordinal, text) VALUES (?1, NULL, ?2, ?3)",
                params![file_id, index, format!("chunk {index}")],
            )
            .unwrap();
            let chunk_id = conn.last_insert_rowid();
            conn.execute(
                "INSERT INTO chunk_vectors (chunk_id, dim, vector) VALUES (?1, ?2, ?3)",
                params![
                    chunk_id,
                    vector.len() as i64,
                    embed::encode_vector(vector)
                ],
            )
            .unwrap();
        };

        let multi = insert_file("多段内容.txt");
        insert_chunk(multi, 0, &make_vector(&orthogonal_one, 1.0));
        insert_chunk(multi, 1, &make_vector(&orthogonal_one, -1.0));
        insert_chunk(multi, 2, &make_vector(&orthogonal_two, 1.0));
        insert_chunk(multi, 3, &make_vector(&orthogonal_two, -1.0));

        let single = insert_file("单段内容.txt");
        insert_chunk(single, 0, &make_vector(&orthogonal_one, 1.0));

        let results = search_semantic_files(&conn, "简历", 10).unwrap();
        assert!(
            results.iter().any(|item| item.file_id == multi),
            "multi-chunk document was not found: {:?}",
            results
                .iter()
                .map(|item| item.name.as_str())
                .collect::<Vec<_>>()
        );
        assert!(
            results.iter().all(|item| item.file_id != single),
            "single-chunk document should require the chunk-level threshold"
        );
    }
}
