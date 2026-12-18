use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RootRecord {
    pub path: String,
    pub added_at: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DbStats {
    pub total_files: i64,
    pub indexed_files: i64,
    pub error_files: i64,
    pub empty_files: i64,
    pub total_chunks: i64,
    pub last_indexed_at: Option<i64>,
    pub roots: Vec<RootRecord>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchResult {
    pub file_id: i64,
    pub path: String,
    pub name: String,
    pub ext: String,
    pub size: i64,
    pub modified: i64,
    pub snippet: String,
    pub score: f64,
    pub matches: usize,
    pub page: Option<u32>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexProgress {
    pub phase: String,
    pub total_files: usize,
    pub processed_files: usize,
    pub indexed_files: usize,
    pub skipped_files: usize,
    pub failed_files: usize,
    pub empty_files: usize,
    pub current_file: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IndexSummary {
    pub scanned_files: usize,
    pub indexed_files: usize,
    pub skipped_files: usize,
    pub failed_files: usize,
    pub empty_files: usize,
    pub removed_files: usize,
    pub total_chunks: usize,
}

#[derive(Debug, Clone)]
pub struct ExtractedPage {
    pub page: Option<u32>,
    pub text: String,
}

#[derive(Debug, Clone)]
pub struct Chunk {
    pub page: Option<u32>,
    pub ordinal: i64,
    pub text: String,
}
