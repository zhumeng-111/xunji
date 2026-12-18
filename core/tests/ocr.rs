use std::path::PathBuf;
use std::fs;

use tempfile::tempdir;
use xunji_core::{db, extract, indexer, ocr, search};

fn fixtures_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn ocr_unavailable(error: &anyhow::Error) -> bool {
    let message = format!("{error:#}");
    message.contains("语言包")
        || message.contains("NoLanguage")
        || message.contains("不支持 OCR")
        || message.contains("OCR 引擎未安装")
}

fn ocr_ready_or_skip() -> bool {
    if !ocr::is_available() {
        eprintln!("skipping OCR test: OCR is unavailable");
        return false;
    }
    match ocr::recognize_image_file(&fixtures_dir().join("ocr-zh.png")) {
        Ok(_) => true,
        Err(error) if ocr_unavailable(&error) => {
            eprintln!("skipping OCR test: {error:#}");
            false
        }
        Err(error) => panic!("OCR warm-up failed: {error:#}"),
    }
}

#[test]
fn recognizes_chinese_text_in_image() {
    if !ocr::is_available() {
        eprintln!("skipping OCR test: OCR is unavailable");
        return;
    }

    let path = fixtures_dir().join("ocr-zh.png");
    let text = match ocr::recognize_image_file(&path) {
        Ok(text) => text,
        Err(error) if ocr_unavailable(&error) => {
            eprintln!("skipping OCR test: {error:#}");
            return;
        }
        Err(error) => panic!("image OCR failed: {error:#}"),
    };

    assert!(text.contains("报价单"), "unexpected OCR text: {text}");
    assert!(text.contains("120000"), "unexpected OCR text: {text}");
    assert!(text.contains("预付款"), "unexpected OCR text: {text}");
}

#[test]
fn extracts_scanned_pdf_with_ocr_fallback() {
    if !ocr::is_available() {
        eprintln!("skipping OCR test: OCR is unavailable");
        return;
    }

    let path = fixtures_dir().join("ocr-scan.pdf");
    let text = match extract::extract_text(&path) {
        Ok(text) => text,
        Err(error) if ocr_unavailable(&error) => {
            eprintln!("skipping OCR test: {error:#}");
            return;
        }
        Err(error) => panic!("scanned PDF OCR failed: {error:#}"),
    };

    assert!(text.contains("差旅报销单"), "unexpected OCR text: {text}");
    assert!(text.contains("860"), "unexpected OCR text: {text}");
    assert!(text.contains("交通费"), "unexpected OCR text: {text}");
}

#[test]
fn indexes_and_searches_ocr_text() {
    if !ocr_ready_or_skip() {
        return;
    }

    let dir = tempdir().unwrap();
    let fixtures = fixtures_dir();
    fs::copy(fixtures.join("ocr-zh.png"), dir.path().join("报价单截图.png")).unwrap();
    fs::copy(
        fixtures.join("ocr-scan.pdf"),
        dir.path().join("差旅报销单扫描.pdf"),
    )
    .unwrap();

    let db_path = dir.path().join("ocr-test.db");
    let mut conn = db::open(&db_path).unwrap();
    let root = db::normalize_input_dir(dir.path().to_str().unwrap()).unwrap();
    db::add_root(&conn, &root).unwrap();

    let summary = indexer::index_all_roots(&mut conn, &mut |_| {}).unwrap();
    assert_eq!(summary.indexed_files, 2, "summary: {summary:?}");

    let image_results = search::search_files(&conn, "预付款", 10).unwrap();
    assert!(
        image_results
            .iter()
            .any(|item| item.name == "报价单截图.png"),
        "image search returned: {image_results:?}"
    );

    let pdf_results = search::search_files(&conn, "差旅报销单", 10).unwrap();
    assert!(
        pdf_results
            .iter()
            .any(|item| item.name == "差旅报销单扫描.pdf"),
        "pdf search returned: {pdf_results:?}"
    );

    // 同时使用 OCR 和语义模型时，两者必须共用同一个 ONNX Runtime 环境。
    let vector_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM chunk_vectors", [], |row| row.get(0))
        .unwrap();
    assert!(vector_count > 0, "OCR text was not embedded");
    xunji_core::embed::embed_query("预热语义模型").unwrap();

    drop(conn);
}
