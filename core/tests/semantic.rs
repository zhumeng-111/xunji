use std::fs;

use tempfile::tempdir;
use xunji_core::{db, indexer, search};

#[test]
fn semantic_search_finds_paraphrased_documents() {
    let dir = tempdir().unwrap();
    let documents = [
        (
            "华东客户报价单.txt",
            "华东客户季度报价单，服务器三台，总价 120000 元，付款条件 30% 预付款。",
        ),
        (
            "差旅报销.txt",
            "差旅报销：住宿费 860 元，交通费 320 元。",
        ),
        (
            "项目周报.txt",
            "本周完成登录模块开发，下周计划进行前后端联调。",
        ),
        (
            "采购合同.txt",
            "甲方应在验收后 15 日内付款，逾期需按日支付违约金。",
        ),
    ];
    for (name, content) in documents {
        fs::write(dir.path().join(name), content).unwrap();
    }

    let db_path = dir.path().join("semantic.db");
    let mut conn = db::open(&db_path).unwrap();
    let root = db::normalize_input_dir(dir.path().to_str().unwrap()).unwrap();
    db::add_root(&conn, &root).unwrap();
    indexer::index_all_roots(&mut conn, &mut |_| {}).unwrap();

    let cases = [
        ("客户发来的服务器报价", "华东客户报价单.txt"),
        ("出差住宿和交通的费用", "差旅报销.txt"),
        ("登录模块的开发进度", "项目周报.txt"),
        ("验收后什么时候需要付钱", "采购合同.txt"),
    ];

    for (query, expected) in cases {
        let results = search::search_files(&conn, query, 10).unwrap();
        let names: Vec<&str> = results.iter().map(|item| item.name.as_str()).collect();
        let scores: Vec<(&str, f64)> = results
            .iter()
            .take(3)
            .map(|item| (item.name.as_str(), item.score))
            .collect();
        eprintln!("query={query} scores={scores:?}");
        assert!(
            results.first().is_some_and(|item| item.name == expected),
            "query={query}, expected={expected}, got={names:?}"
        );
    }

    let unrelated = search::search_files(&conn, "今天天气怎么样", 10).unwrap();
    eprintln!(
        "unrelated scores={:?}",
        unrelated
            .iter()
            .map(|item| (item.name.as_str(), item.score))
            .collect::<Vec<_>>()
    );
    assert!(
        unrelated.is_empty(),
        "unexpected semantic matches: {:?}",
        unrelated.iter().map(|item| &item.name).collect::<Vec<_>>()
    );
    drop(conn);
}
