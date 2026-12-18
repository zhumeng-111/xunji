use std::fs;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::thread;
use std::time::Duration;

use tempfile::tempdir;
use xunji_core::settings::{ImageRecognitionMode, ImageRecognitionSettings};
use xunji_core::{db, indexer, search};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

#[test]
fn cloud_caption_is_indexed_as_searchable_text() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let server = thread::spawn(move || {
        let (mut stream, _) = listener.accept().unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .unwrap();
        let mut request = Vec::new();
        let mut buffer = [0u8; 4096];
        loop {
            let read = stream.read(&mut buffer).unwrap();
            if read == 0 {
                break;
            }
            request.extend_from_slice(&buffer[..read]);
            if let Some(header_end) = request.windows(4).position(|window| window == b"\r\n\r\n") {
                let headers = String::from_utf8_lossy(&request[..header_end]);
                let content_length = headers
                    .lines()
                    .find_map(|line| {
                        let (name, value) = line.split_once(':')?;
                        if name.eq_ignore_ascii_case("content-length") {
                            value.trim().parse::<usize>().ok()
                        } else {
                            None
                        }
                    })
                    .unwrap_or(0);
                if request.len() >= header_end + 4 + content_length {
                    break;
                }
            }
        }
        let body = r#"{"choices":[{"message":{"content":"一只橘猫躺在沙发上"}}]}"#;
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        stream.write_all(response.as_bytes()).unwrap();
    });

    let dir = tempdir().unwrap();
    fs::copy(fixture("ocr-zh.png"), dir.path().join("照片.png")).unwrap();
    let mut conn = db::open(&dir.path().join("cloud.db")).unwrap();
    let root = db::normalize_input_dir(dir.path().to_str().unwrap()).unwrap();
    db::add_root(&conn, &root).unwrap();
    ImageRecognitionSettings {
        mode: ImageRecognitionMode::Cloud,
        cloud_endpoint: format!("http://{address}/v1"),
        cloud_model: "mock-vision".to_string(),
        cloud_api_key: "test-key".to_string(),
    }
    .save(&conn)
    .unwrap();

    let summary = indexer::index_all_roots(&mut conn, &mut |_| {}).unwrap();
    assert_eq!(summary.indexed_files, 1, "{summary:?}");
    let caption_exists: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM chunks WHERE text LIKE '%橘猫躺在沙发上%'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(caption_exists, 1);
    let results = search::search_files(&conn, "橘猫", 10).unwrap();
    assert!(
        results.iter().any(|item| item.name == "照片.png"),
        "caption search returned: {:?}",
        results.iter().map(|item| &item.name).collect::<Vec<_>>()
    );
    server.join().unwrap();
}
