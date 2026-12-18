use std::path::PathBuf;

use xunji_core::{embed, ocr};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

#[test]
fn ocr_still_works_after_semantic_model_initialization() {
    // 先初始化语义模型（会占用进程唯一的 ONNX Runtime 环境），再运行 OCR。
    embed::embed_query("预热语义模型").unwrap();
    let text = ocr::recognize_image_file(&fixture("ocr-zh.png")).unwrap();
    assert!(text.contains("报价单"), "unexpected OCR text: {text}");
    assert!(text.contains("120000"), "unexpected OCR text: {text}");
}
