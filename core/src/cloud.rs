use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use base64::Engine;
use reqwest::blocking::Client;
use serde_json::{Value, json};

use crate::settings::{
    ImageRecognitionMode, ImageRecognitionSettings, TextEmbeddingMode, TextEmbeddingSettings,
};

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

pub fn embed_texts(
    settings: &TextEmbeddingSettings,
    texts: &[String],
) -> Result<Vec<Vec<f32>>> {
    if settings.mode != TextEmbeddingMode::Cloud {
        bail!("当前未启用云端文本语义");
    }
    settings.validate()?;
    if texts.is_empty() {
        return Ok(Vec::new());
    }

    const BATCH_SIZE: usize = 10;
    let client = Client::builder()
        .timeout(Duration::from_secs(120))
        .build()
        .context("无法创建云端文本语义请求客户端")?;
    let url = embeddings_url(&settings.cloud_endpoint);
    let mut results = Vec::with_capacity(texts.len());
    for batch in texts.chunks(BATCH_SIZE) {
        let body = json!({
            "model": settings.cloud_model,
            "input": batch
        });
        let response = client
            .post(&url)
            .bearer_auth(&settings.cloud_api_key)
            .json(&body)
            .send()
            .context("无法连接云端文本语义服务")?;
        let status = response.status();
        let text = response
            .text()
            .context("无法读取云端文本语义响应")?;
        if !status.is_success() {
            let message =
                error_message(&text).unwrap_or_else(|| text.chars().take(300).collect());
            bail!(
                "云端文本语义生成失败（HTTP {}）：{message}",
                status.as_u16()
            );
        }
        let payload: Value =
            serde_json::from_str(&text).context("云端文本语义返回内容不是合法 JSON")?;
        let data = payload
            .get("data")
            .and_then(Value::as_array)
            .ok_or_else(|| anyhow!("云端文本语义返回中没有 data"))?;
        if data.len() != batch.len() {
            bail!(
                "云端文本语义返回数量不符：请求 {}，返回 {}",
                batch.len(),
                data.len()
            );
        }
        let mut ordered: Vec<Option<Vec<f32>>> = vec![None; batch.len()];
        for (position, item) in data.iter().enumerate() {
            let index = item
                .get("index")
                .and_then(Value::as_u64)
                .map(|value| value as usize)
                .unwrap_or(position);
            if index >= ordered.len() || ordered[index].is_some() {
                bail!("云端文本语义返回了无效的 index");
            }
            let embedding = item
                .get("embedding")
                .and_then(Value::as_array)
                .ok_or_else(|| anyhow!("云端文本语义返回格式错误"))?;
            let mut vector = Vec::with_capacity(embedding.len());
            for value in embedding {
                let number = value
                    .as_f64()
                    .ok_or_else(|| anyhow!("云端文本语义向量包含非法数值"))?;
                vector.push(number as f32);
            }
            if vector.is_empty() {
                bail!("云端返回了空的文本向量");
            }
            normalize_vector(&mut vector);
            ordered[index] = Some(vector);
        }
        for vector in ordered {
            results.push(vector.ok_or_else(|| anyhow!("云端文本语义返回缺少向量"))?);
        }
    }
    let dimension = results.first().map(Vec::len).unwrap_or(0);
    if results.iter().any(|vector| vector.len() != dimension) {
        bail!("云端文本语义返回的向量维度不一致");
    }
    Ok(results)
}

fn chat_completions_url(endpoint: &str) -> String {
    let endpoint = endpoint.trim().trim_end_matches('/');
    if endpoint.ends_with("/chat/completions") {
        endpoint.to_string()
    } else {
        format!("{endpoint}/chat/completions")
    }
}

fn embeddings_url(endpoint: &str) -> String {
    let endpoint = endpoint.trim().trim_end_matches('/');
    if endpoint.ends_with("/embeddings") {
        endpoint.to_string()
    } else {
        format!("{endpoint}/embeddings")
    }
}

fn normalize_vector(vector: &mut [f32]) {
    let norm = vector.iter().map(|value| value * value).sum::<f32>().sqrt();
    if norm > 1e-12 {
        for value in vector {
            *value /= norm;
        }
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
        assert_eq!(
            embeddings_url("https://example.com/v1/"),
            "https://example.com/v1/embeddings"
        );
        assert_eq!(
            embeddings_url("https://example.com/v1/embeddings"),
            "https://example.com/v1/embeddings"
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
