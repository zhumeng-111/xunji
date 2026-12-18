use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::PathBuf;
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use xunji_core::cloud;
use xunji_core::settings::{ImageRecognitionMode, ImageRecognitionSettings};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

#[test]
fn sends_image_to_openai_compatible_endpoint() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap();
    let (request_tx, request_rx) = mpsc::channel();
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
        let _ = request_tx.send(String::from_utf8_lossy(&request).to_string());
        let body = r#"{"choices":[{"message":{"content":"一只橘猫躺在沙发上"}}]}"#;
        let response = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            body.len(),
            body
        );
        stream.write_all(response.as_bytes()).unwrap();
    });

    let settings = ImageRecognitionSettings {
        mode: ImageRecognitionMode::Cloud,
        cloud_endpoint: format!("http://{address}/v1"),
        cloud_model: "mock-vision".to_string(),
        cloud_api_key: "test-key".to_string(),
    };
    let description = cloud::describe_image(&settings, &fixture("ocr-zh.png")).unwrap();
    assert_eq!(description, "一只橘猫躺在沙发上");
    let request = request_rx.recv_timeout(Duration::from_secs(5)).unwrap();
    assert!(request.starts_with("POST /v1/chat/completions "));
    assert!(request.contains("authorization: Bearer test-key") || request.contains("Authorization: Bearer test-key"));
    assert!(request.contains("\"model\":\"mock-vision\""));
    assert!(request.contains("data:image/png;base64,"));
    server.join().unwrap();
}
