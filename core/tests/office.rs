use std::path::PathBuf;

use xunji_core::extract;

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

#[test]
fn extracts_xlsx_cells() {
    let text = extract::extract_text(&fixture("office-sample.xlsx")).unwrap();
    assert!(text.contains("华东客户"), "{text}");
    assert!(text.contains("服务器三台"), "{text}");
    assert!(text.contains("120000"), "{text}");
    assert!(text.contains("2026-08-12"), "{text}");
    assert!(text.contains("采购部"), "{text}");
    assert!(text.contains("工作表：报价"), "{text}");
}

#[test]
fn extracts_legacy_xls_cells() {
    let text = extract::extract_text(&fixture("office-legacy.xls")).unwrap();
    assert!(text.contains("华东示例单位"), "{text}");
    assert!(text.contains("李四"), "{text}");
    assert!(text.contains("13800000000"), "{text}");
}

#[test]
fn detects_legacy_xls_content_even_when_named_xlsx() {
    let text = extract::extract_text(&fixture("office-legacy-as-xlsx.xlsx")).unwrap();
    assert!(text.contains("北方示例单位"), "{text}");
    assert!(text.contains("王五"), "{text}");
    assert!(text.contains("13900000000"), "{text}");
}
