use std::fs;

use tempfile::tempdir;
use xunji_core::{db, indexer, search};

#[test]
fn index_search_update_and_cleanup() {
    let dir = tempdir().unwrap();
    let quote = dir.path().join("报价单-华东客户.txt");
    fs::write(
        &quote,
        "华东客户报价单：服务器三台，总价 120000 元。\n付款条件 payment terms: 30% 预付款。",
    )
    .unwrap();
    let contract = dir.path().join("采购合同.md");
    fs::write(
        &contract,
        "# 采购合同\n\n甲方应在验收后 15 日内付款。合同编号 HT2026001。",
    )
    .unwrap();
    fs::write(dir.path().join("ignored.tmp"), "报价单 不应被索引").unwrap();

    let node_modules = dir.path().join("node_modules");
    fs::create_dir_all(&node_modules).unwrap();
    fs::write(node_modules.join("quote.txt"), "报价单 node_modules").unwrap();

    let db_path = dir.path().join("xunji-test.db");
    let mut conn = db::open(&db_path).unwrap();
    let root = db::normalize_input_dir(dir.path().to_str().unwrap()).unwrap();
    db::add_root(&conn, &root).unwrap();

    let mut progress_events = 0usize;
    let summary = indexer::index_all_roots(&mut conn, &mut |_| progress_events += 1).unwrap();
    assert_eq!(summary.scanned_files, 2);
    assert_eq!(summary.indexed_files, 2);
    assert_eq!(summary.failed_files, 0);
    assert_eq!(summary.total_chunks, 2);
    assert!(progress_events > 0);

    let quote_results = search::search_keyword_files(&conn, "报价单", 10).unwrap();
    assert!(quote_results.iter().any(|item| item.name == "报价单-华东客户.txt"));
    assert!(quote_results.iter().all(|item| !item.path.contains("node_modules")));

    let short_results = search::search_keyword_files(&conn, "合同", 10).unwrap();
    assert!(short_results.iter().any(|item| item.name == "采购合同.md"));

    let english_results = search::search_keyword_files(&conn, "payment terms", 10).unwrap();
    assert!(english_results.iter().any(|item| item.name == "报价单-华东客户.txt"));

    // 未变化的文件在第二次索引时会被跳过。
    let second = indexer::index_all_roots(&mut conn, &mut |_| {}).unwrap();
    assert_eq!(second.scanned_files, 2);
    assert_eq!(second.indexed_files, 0);
    assert_eq!(second.skipped_files, 2);

    // 修改文件后重新索引，旧关键词应消失，新关键词应可检索。
    fs::write(
        &quote,
        "华东客户报价单已更新：服务器三台，总价 85000 元。",
    )
    .unwrap();
    let third = indexer::index_all_roots(&mut conn, &mut |_| {}).unwrap();
    assert_eq!(third.indexed_files, 1);
    assert!(search::search_keyword_files(&conn, "120000", 10).unwrap().is_empty());
    assert!(
        search::search_keyword_files(&conn, "85000", 10)
            .unwrap()
            .iter()
            .any(|item| item.name == "报价单-华东客户.txt")
    );

    // 删除文件后重新索引，已删除文件的结果应被清理。
    fs::remove_file(&contract).unwrap();
    let fourth = indexer::index_all_roots(&mut conn, &mut |_| {}).unwrap();
    assert_eq!(fourth.scanned_files, 1);
    assert_eq!(fourth.removed_files, 1);
    assert!(
        search::search_keyword_files(&conn, "合同", 10)
            .unwrap()
            .iter()
            .all(|item| item.name != "采购合同.md")
    );

    drop(conn);
}

#[test]
fn finds_file_by_name_without_matching_content() {
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("年度预算表.txt"), "服务器采购计划，正文不含目标词。").unwrap();

    let db_path = dir.path().join("xunji-name.db");
    let mut conn = db::open(&db_path).unwrap();
    let root = db::normalize_input_dir(dir.path().to_str().unwrap()).unwrap();
    db::add_root(&conn, &root).unwrap();
    indexer::index_all_roots(&mut conn, &mut |_| {}).unwrap();

    let results = search::search_keyword_files(&conn, "预算表", 10).unwrap();
    assert!(
        results
            .iter()
            .any(|item| item.name == "年度预算表.txt")
    );
    drop(conn);
}

#[test]
fn missing_index_version_forces_a_rebuild() {
    let dir = tempdir().unwrap();
    fs::write(dir.path().join("会议纪要.txt"), "下周三前完成合同评审。").unwrap();

    let db_path = dir.path().join("xunji-version.db");
    let mut conn = db::open(&db_path).unwrap();
    let root = db::normalize_input_dir(dir.path().to_str().unwrap()).unwrap();
    db::add_root(&conn, &root).unwrap();

    let first = indexer::index_all_roots(&mut conn, &mut |_| {}).unwrap();
    assert_eq!(first.indexed_files, 1);

    conn.execute("DELETE FROM meta WHERE key = 'index_version'", [])
        .unwrap();
    let rebuilt = indexer::index_all_roots(&mut conn, &mut |_| {}).unwrap();
    assert_eq!(rebuilt.indexed_files, 1);
    assert_eq!(rebuilt.skipped_files, 0);
    drop(conn);
}
