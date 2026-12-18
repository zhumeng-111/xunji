use std::fs;
use std::io::{ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use tempfile::tempdir;
use xunji_core::settings::{
    ImageRecognitionMode, ImageRecognitionSettings, TextEmbeddingMode, TextEmbeddingSettings,
};
use xunji_core::{db, indexer, search};

fn read_request(stream: &mut TcpStream) -> String {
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
    String::from_utf8_lossy(&request).to_string()
}

#[test]
fn cloud_text_embeddings_index_documents_and_embed_search_queries() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    listener.set_nonblocking(true).unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let requests = Arc::new(Mutex::new(Vec::<String>::new()));

    let server_stop = stop.clone();
    let server_requests = requests.clone();
    let server = thread::spawn(move || {
        while !server_stop.load(Ordering::SeqCst) {
            match listener.accept() {
                Ok((mut stream, _)) => {
                    stream
                        .set_read_timeout(Some(Duration::from_secs(10)))
                        .unwrap();
                    let request = read_request(&mut stream);
                    server_requests.lock().unwrap().push(request);
                    let body = r#"{"data":[{"index":0,"embedding":[1,0,0,0,0,0,0,0]}]}"#;
                    let response = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    stream.write_all(response.as_bytes()).unwrap();
                }
                Err(error) if error.kind() == ErrorKind::WouldBlock => {
                    thread::sleep(Duration::from_millis(10));
                }
                Err(_) => break,
            }
        }
    });

    let dir = tempdir().unwrap();
    fs::write(
        dir.path().join("会议室流程.txt"),
        "提前一天预订会议室，并在群里通知参会人员。",
    )
    .unwrap();
    let mut conn = db::open(&dir.path().join("cloud-text.db")).unwrap();
    let root = db::normalize_input_dir(dir.path().to_str().unwrap()).unwrap();
    db::add_root(&conn, &root).unwrap();
    ImageRecognitionSettings {
        mode: ImageRecognitionMode::Off,
        cloud_endpoint: String::new(),
        cloud_model: String::new(),
        cloud_api_key: String::new(),
    }
    .save(&conn)
    .unwrap();
    TextEmbeddingSettings {
        mode: TextEmbeddingMode::Cloud,
        cloud_endpoint: format!("http://{address}/v1"),
        cloud_model: "mock-embedding".to_string(),
        cloud_api_key: "test-key".to_string(),
    }
    .save(&conn)
    .unwrap();

    let summary = indexer::index_all_roots(&mut conn, &mut |_| {}).unwrap();
    assert_eq!(summary.indexed_files, 1, "{summary:?}");
    // This query does not occur in the document; the result must come from the cloud embeddings.
    let results = search::search_files(&conn, "紫色独角兽", 10).unwrap();
    assert!(
        results.iter().any(|item| item.name == "会议室流程.txt"),
        "cloud semantic search returned: {:?}",
        results.iter().map(|item| &item.name).collect::<Vec<_>>()
    );

    stop.store(true, Ordering::SeqCst);
    server.join().unwrap();
    let requests = requests.lock().unwrap();
    assert!(
        requests
            .iter()
            .all(|request| request.starts_with("POST /v1/embeddings ")),
        "unexpected requests: {requests:?}"
    );
    assert!(
        requests
            .iter()
            .all(|request| request.to_ascii_lowercase().contains("bearer test-key")),
        "missing bearer token"
    );
    assert!(requests.iter().any(|request| request.contains("会议室流程.txt")));
    assert!(requests.iter().any(|request| request.contains("紫色独角兽")));

    let cleared = db::clear_index(&mut conn).unwrap();
    assert_eq!(cleared, 1);
    let files: i64 = conn
        .query_row("SELECT COUNT(*) FROM files", [], |row| row.get(0))
        .unwrap();
    let chunks_fts: i64 = conn
        .query_row("SELECT COUNT(*) FROM chunks_fts", [], |row| row.get(0))
        .unwrap();
    assert_eq!(files, 0);
    assert_eq!(chunks_fts, 0);
}
