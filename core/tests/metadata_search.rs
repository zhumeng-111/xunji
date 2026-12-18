use std::fs;
use std::time::{Duration, SystemTime};

use chrono::{Datelike, Local, TimeZone};
use tempfile::tempdir;
use xunji_core::{db, indexer, search};

#[test]
fn finds_files_by_time_and_type_clues() {
    let dir = tempdir().unwrap();
    let quote = dir.path().join("今年报价单.txt");
    fs::write(&quote, "客户报价单，服务器三台，总价 120000 元。").unwrap();
    let log = dir.path().join("今年日志.log");
    fs::write(&log, "2026-12-16 系统启动成功").unwrap();
    let contract = dir.path().join("去年合同.txt");
    fs::write(&contract, "合同：甲方应在验收后付款。").unwrap();

    let now = Local::now();
    let last_year = Local
        .with_ymd_and_hms(now.year() - 1, 6, 1, 12, 0, 0)
        .single()
        .unwrap();
    let modified = SystemTime::UNIX_EPOCH
        + Duration::from_millis(last_year.timestamp_millis() as u64);
    let file = fs::OpenOptions::new().write(true).open(&contract).unwrap();
    file.set_times(fs::FileTimes::new().set_modified(modified))
        .unwrap();

    let mut conn = db::open(&dir.path().join("metadata.db")).unwrap();
    let root = db::normalize_input_dir(dir.path().to_str().unwrap()).unwrap();
    db::add_root(&conn, &root).unwrap();
    indexer::index_all_roots(&mut conn, &mut |_| {}).unwrap();

    let this_year = search::search_files(&conn, "今年的文件", 30).unwrap();
    let this_year_names: Vec<&str> = this_year.iter().map(|item| item.name.as_str()).collect();
    assert!(
        this_year_names.contains(&"今年报价单.txt"),
        "{this_year_names:?}"
    );
    assert!(
        this_year_names.contains(&"今年日志.log"),
        "{this_year_names:?}"
    );
    assert!(
        !this_year_names.contains(&"去年合同.txt"),
        "{this_year_names:?}"
    );

    let last_year_results = search::search_files(&conn, "去年的文件", 30).unwrap();
    let last_year_names: Vec<&str> = last_year_results
        .iter()
        .map(|item| item.name.as_str())
        .collect();
    assert!(
        last_year_names.contains(&"去年合同.txt"),
        "{last_year_names:?}"
    );
    assert!(
        !last_year_names.contains(&"今年报价单.txt"),
        "{last_year_names:?}"
    );

    let logs = search::search_files(&conn, "今年的日志", 30).unwrap();
    let log_names: Vec<&str> = logs.iter().map(|item| item.name.as_str()).collect();
    assert!(log_names.contains(&"今年日志.log"), "{log_names:?}");
    assert!(
        !log_names.contains(&"今年报价单.txt"),
        "{log_names:?}"
    );

    let quotes = search::search_files(&conn, "今年的报价单", 30).unwrap();
    let quote_names: Vec<&str> = quotes.iter().map(|item| item.name.as_str()).collect();
    assert!(
        quote_names.contains(&"今年报价单.txt"),
        "{quote_names:?}"
    );

    let last_month = search::search_files(&conn, "上个月的报价单", 30).unwrap();
    assert!(
        last_month.iter().all(|item| item.name != "今年报价单.txt"),
        "unexpected last-month result: {:?}",
        last_month
            .iter()
            .map(|item| item.name.as_str())
            .collect::<Vec<_>>()
    );
}
