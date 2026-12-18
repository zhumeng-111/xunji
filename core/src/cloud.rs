use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use base64::Engine;
use reqwest::blocking::Client;
use serde_json::{Value, json};

use crate::settings::{ImageRecognitionMode, ImageRecognitionSettings};

const PROMPT: &str = "请用简洁的中文描述这张图片的内容：主体、场景、人物或物品的特征。最多 80 个字。不要逐字抄写图片中的文字，只输出描述本身。";

pub fn describe_image(settings: &ImageRecognitionSettings, path: &Path) -> Result<String> {
    if settings.mode != ImageRecognitionMode::Cloud {
        bail!("当前未启用云端图片识别");
    }
    settings.validate()?;
    let bytes =
        std::fs::read(path).with_context(|| format!("读取图片失败：{}", path.display()))?;
    let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
    let image_url = format!("data:{};base64,{encoded}", mime_for_path(path));
    let body = json!({
        "model": settings.cloud_model,
        "messages": [{
            "role": "user",
            "content": [
                {"type": "text", "text": PROMPT},
                {"type": "image_url", "image_url": {"url": image_url}}
            ]
        }],
        "max_tokens": 256,
        "temperature": 0.2
    });

    let client = Client::builder()
        .timeout(Duration::from_secs(90))
        .build()
        .context("无法创建云端请求客户端")?;
    let response = client
        .post(chat_completions_url(&settings.cloud_endpoint))
        .bearer_auth(&settings.cloud_api_key)
        .json(&body)
        .send()
        .context("无法连接云端图片识别服务")?;
    let status = response.status();
    let text = response
        .text()
        .context("无法读取云端图片识别响应")?;
    if !status.is_success() {
        let message = error_message(&text).unwrap_or_else(|| text.chars().take(300).collect());
        bail!("云端图片识别失败（HTTP {}）：{message}", status.as_u16());
    }

    let payload: Value = serde_json::from_str(&text).context("云端返回内容不是合法 JSON")?;
    let content = payload
        .pointer("/choices/0/message/content")
        .ok_or_else(|| anyhow!("云端返回中没有图片描述"))?;
    let description = content_text(content).trim().to_string();
    if description.is_empty() {
        bail!("云端没有返回图片描述");
    }
    Ok(description.chars().take(500).collect())
}

fn chat_completions_url(endpoint: &str) -> String {
    let endpoint = endpoint.trim().trim_end_matches('/');
    if endpoint.ends_with("/chat/completions") {
        endpoint.to_string()
    } else {
        format!("{endpoint}/chat/completions")
    }
}

fn mime_for_path(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "gif" => "image/gif",
        "tif" | "tiff" => "image/tiff",
        _ => "application/octet-stream",
    }
}

fn content_text(content: &Value) -> String {
    match content {
        Value::String(text) => text.clone(),
        Value::Array(parts) => parts
            .iter()
            .filter_map(|part| match part {
                Value::String(text) => Some(text.clone()),
                Value::Object(object) => object
                    .get("text")
                    .and_then(Value::as_str)
                    .map(str::to_string)
                    .or_else(|| {
                        object
                            .get("content")
                            .and_then(Value::as_str)
                            .map(str::to_string)
                    }),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join(""),
        Value::Object(object) => object
            .get("text")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        _ => String::new(),
    }
}

fn error_message(body: &str) -> Option<String> {
    let payload: Value = serde_json::from_str(body).ok()?;
    let message = payload
        .pointer("/error/message")
        .and_then(Value::as_str)
        .or_else(|| payload.get("message").and_then(Value::as_str))
        .or_else(|| payload.get("error").and_then(Value::as_str))?;
    let message: String = message.chars().take(300).collect();
    (!message.is_empty()).then_some(message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_base_or_complete_endpoints() {
        assert_eq!(
            chat_completions_url("https://example.com/v1/"),
            "https://example.com/v1/chat/completions"
        );
        assert_eq!(
            chat_completions_url("https://example.com/v1/chat/completions"),
            "https://example.com/v1/chat/completions"
        );
    }

    #[test]
    fn reads_string_and_part_array_content() {
        assert_eq!(content_text(&json!("猫在沙发上")), "猫在沙发上");
        assert_eq!(
            content_text(&json!([
                {"type": "text", "text": "一只"},
                {"type": "text", "text": "橘猫"}
            ])),
            "一只橘猫"
        );
    }

    #[test]
    fn extracts_provider_error_messages() {
        assert_eq!(
            error_message(r#"{"error":{"message":"invalid api key"}}"#).as_deref(),
            Some("invalid api key")
        );
    }
}
