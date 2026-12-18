use crate::models::{Chunk, ExtractedPage};

// 控制在中文向量模型 512 token 的上下文限制内，避免语义向量截断正文。
pub const DEFAULT_MAX_CHARS: usize = 450;
pub const DEFAULT_OVERLAP: usize = 80;

fn normalize_text(text: &str) -> String {
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let mut out = String::with_capacity(text.len());
    let mut blank_run = 0usize;

    for line in text.lines() {
        let trimmed = line.trim_end();
        if trimmed.trim().is_empty() {
            blank_run += 1;
            if blank_run > 2 {
                continue;
            }
        } else {
            blank_run = 0;
        }
        out.push_str(trimmed);
        out.push('\n');
    }

    out.trim().to_string()
}

fn is_break(ch: char) -> bool {
    matches!(
        ch,
        '\n' | '。' | '！' | '？' | '；' | '.' | '!' | '?' | ';' | '，' | ','
    )
}

pub fn chunk_text(
    text: &str,
    page: Option<u32>,
    max_chars: usize,
    overlap: usize,
) -> Vec<Chunk> {
    let normalized = normalize_text(text);
    if normalized.is_empty() {
        return Vec::new();
    }

    let chars: Vec<char> = normalized.chars().collect();
    let total = chars.len();
    let max_chars = max_chars.max(120);
    let overlap = overlap.min(max_chars / 2);

    let mut chunks = Vec::new();
    let mut start = 0usize;
    let mut ordinal = 0i64;

    while start < total {
        let hard_end = (start + max_chars).min(total);
        let mut end = hard_end;

        if hard_end < total {
            let soft_start = start + max_chars * 60 / 100;
            if let Some(position) = (soft_start..hard_end).rev().find(|&index| is_break(chars[index]))
            {
                end = position + 1;
            }
        }

        let piece: String = chars[start..end].iter().collect();
        let piece = piece.trim();
        if !piece.is_empty() {
            chunks.push(Chunk {
                page,
                ordinal,
                text: piece.to_string(),
            });
            ordinal += 1;
        }

        if end >= total {
            break;
        }
        let next = end.saturating_sub(overlap);
        start = if next <= start { end } else { next };
    }

    chunks
}

pub fn chunk_pages(
    pages: &[ExtractedPage],
    max_chars: usize,
    overlap: usize,
) -> Vec<Chunk> {
    let mut chunks = Vec::new();
    let mut ordinal = 0i64;

    for page in pages {
        for mut chunk in chunk_text(&page.text, page.page, max_chars, overlap) {
            chunk.ordinal = ordinal;
            ordinal += 1;
            chunks.push(chunk);
        }
    }
    chunks
}

pub fn chunk_document(pages: &[ExtractedPage]) -> Vec<Chunk> {
    chunk_pages(pages, DEFAULT_MAX_CHARS, DEFAULT_OVERLAP)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_long_text_and_keeps_overlap() {
        let text = "第一句话。".repeat(400);
        let chunks = chunk_text(&text, Some(1), 300, 50);
        assert!(chunks.len() > 1);
        assert!(chunks.iter().all(|chunk| chunk.text.chars().count() <= 300));
        assert!(chunks.iter().all(|chunk| chunk.page == Some(1)));
        for pair in chunks.windows(2) {
            assert!(pair[1].ordinal == pair[0].ordinal + 1);
        }
    }

    #[test]
    fn empty_text_produces_no_chunks() {
        assert!(chunk_text("  \n\n ", None, 300, 50).is_empty());
    }

    #[test]
    fn short_text_is_single_chunk() {
        let chunks = chunk_text("只有一个段落。", None, 300, 50);
        assert_eq!(chunks.len(), 1);
        assert_eq!(chunks[0].text, "只有一个段落。");
    }
}
