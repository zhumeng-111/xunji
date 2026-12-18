use std::fs;
use std::path::PathBuf;

use tempfile::tempdir;
use xunji_core::settings::{ImageRecognitionMode, ImageRecognitionSettings};
use xunji_core::{db, indexer, search};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

#[test]
fn local_mode_indexes_image_vectors_and_resets_images() {
    let dir = tempdir().unwrap();
    fs::copy(fixture("ocr-zh.png"), dir.path().join("报价单截图.png")).unwrap();
    let mut conn = db::open(&dir.path().join("images.db")).unwrap();
    let root = db::normalize_input_dir(dir.path().to_str().unwrap()).unwrap();
    db::add_root(&conn, &root).unwrap();
    ImageRecognitionSettings {
        mode: ImageRecognitionMode::Local,
        ..Default::default()
    }
    .save(&conn)
    .unwrap();

    let summary = indexer::index_all_roots(&mut conn, &mut |_| {}).unwrap();
    assert_eq!(summary.indexed_files, 1, "{summary:?}");
    let image_vectors: i64 = conn
        .query_row("SELECT COUNT(*) FROM image_vectors", [], |row| row.get(0))
        .unwrap();
    assert_eq!(image_vectors, 1);

    let results = search::search_files(&conn, "白底黑字的文档截图", 10).unwrap();
    assert!(
        results.iter().any(|item| item.name == "报价单截图.png"),
        "image search returned: {:?}",
        results.iter().map(|item| &item.name).collect::<Vec<_>>()
    );

    let removed = db::delete_indexed_images(&mut conn).unwrap();
    assert_eq!(removed, 1);
    let remaining: i64 = conn
        .query_row("SELECT COUNT(*) FROM image_vectors", [], |row| row.get(0))
        .unwrap();
    assert_eq!(remaining, 0);
}
