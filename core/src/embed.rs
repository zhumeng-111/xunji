use std::sync::{Mutex, OnceLock};

use anyhow::{Result, anyhow};
use fastembed::{
    InitOptionsUserDefined, Pooling, TextEmbedding, TokenizerFiles, UserDefinedEmbeddingModel,
};
use rapidocr_core::runtime::OcrRuntime;

use crate::settings::{TextEmbeddingMode, TextEmbeddingSettings};

const QUERY_PREFIX: &str = "为这个句子生成表示以用于检索相关文章：";

static MODEL_FILE: &[u8] =
    include_bytes!("../assets/models/bge-small-zh-v1.5/model_quantized.onnx");
static TOKENIZER_FILE: &[u8] =
    include_bytes!("../assets/models/bge-small-zh-v1.5/tokenizer.json");
static CONFIG_FILE: &[u8] =
    include_bytes!("../assets/models/bge-small-zh-v1.5/config.json");
static SPECIAL_TOKENS_FILE: &[u8] =
    include_bytes!("../assets/models/bge-small-zh-v1.5/special_tokens_map.json");
static TOKENIZER_CONFIG_FILE: &[u8] =
    include_bytes!("../assets/models/bge-small-zh-v1.5/tokenizer_config.json");

static EMBEDDER: OnceLock<Mutex<Option<TextEmbedding>>> = OnceLock::new();

pub fn embed_documents(texts: &[String]) -> Result<Vec<Vec<f32>>> {
    if texts.is_empty() {
        return Ok(Vec::new());
    }
    let mut vectors = with_embedder(|embedder| {
        embedder
            .embed(texts, Some(16))
            .map_err(|error| anyhow!("文档向量化失败：{error}"))
    })?;
    for vector in &mut vectors {
        normalize(vector);
    }
    Ok(vectors)
}

pub fn embed_query(query: &str) -> Result<Vec<f32>> {
    let input = format!("{QUERY_PREFIX}{query}");
    let mut vector = with_embedder(|embedder| {
        let mut embeddings = embedder
            .embed([input], Some(1))
            .map_err(|error| anyhow!("查询向量化失败：{error}"))?;
        embeddings
            .pop()
            .ok_or_else(|| anyhow!("语义模型没有返回查询向量"))
    })?;
    normalize(&mut vector);
    Ok(vector)
}

pub fn embed_documents_with(
    settings: &TextEmbeddingSettings,
    texts: &[String],
) -> Result<Vec<Vec<f32>>> {
    match settings.mode {
        TextEmbeddingMode::Local => embed_documents(texts),
        TextEmbeddingMode::Cloud => crate::cloud::embed_texts(settings, texts),
    }
}

pub fn embed_query_with(settings: &TextEmbeddingSettings, query: &str) -> Result<Vec<f32>> {
    match settings.mode {
        TextEmbeddingMode::Local => embed_query(query),
        TextEmbeddingMode::Cloud => {
            let mut vectors = crate::cloud::embed_texts(settings, &[query.to_string()])?;
            vectors
                .pop()
                .ok_or_else(|| anyhow!("云端没有返回查询向量"))
        }
    }
}

fn with_embedder<T>(action: impl FnOnce(&mut TextEmbedding) -> Result<T>) -> Result<T> {
    let holder = EMBEDDER.get_or_init(|| Mutex::new(None));
    let mut guard = holder
        .lock()
        .map_err(|_| anyhow!("语义模型状态异常"))?;
    if guard.is_none() {
        *guard = Some(load_model()?);
    }
    action(guard.as_mut().expect("embedder initialized"))
}

fn load_model() -> Result<TextEmbedding> {
    // 语义模型和 OCR 共用同一个 ONNX Runtime 环境；同一进程只允许存在一个环境。
    let runtime = OcrRuntime::new()
        .map_err(|error| anyhow!("初始化本地 ONNX Runtime 失败：{error}"))?;
    let options =
        InitOptionsUserDefined::default().with_environment(runtime.environment().clone());
    let tokenizer_files = TokenizerFiles {
        tokenizer_file: TOKENIZER_FILE.to_vec(),
        config_file: CONFIG_FILE.to_vec(),
        special_tokens_map_file: SPECIAL_TOKENS_FILE.to_vec(),
        tokenizer_config_file: TOKENIZER_CONFIG_FILE.to_vec(),
    };
    let model = UserDefinedEmbeddingModel::new(MODEL_FILE.to_vec(), tokenizer_files)
        .with_pooling(Pooling::Cls);
    TextEmbedding::try_new_from_user_defined(model, options)
        .map_err(|error| anyhow!("加载本地语义模型失败：{error}"))
}

fn normalize(vector: &mut [f32]) {
    let norm = vector.iter().map(|value| value * value).sum::<f32>().sqrt();
    if norm > 1e-12 {
        for value in vector {
            *value /= norm;
        }
    }
}

pub fn encode_vector(vector: &[f32]) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(vector.len() * 4);
    for value in vector {
        bytes.extend_from_slice(&value.to_le_bytes());
    }
    bytes
}

pub fn decode_vector(bytes: &[u8]) -> Vec<f32> {
    bytes
        .chunks_exact(4)
        .map(|chunk| f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dot(left: &[f32], right: &[f32]) -> f32 {
        left.iter().zip(right).map(|(a, b)| a * b).sum()
    }

    #[test]
    fn related_text_scores_higher_than_unrelated() {
        let documents = vec![
            "华东客户季度报价单，服务器三台，总价 120000 元，付款条件 30% 预付款。".to_string(),
            "项目周报：本周完成登录模块开发，下周计划联调。".to_string(),
        ];
        let document_vectors = embed_documents(&documents).unwrap();
        let query = embed_query("上个月客户发来的服务器报价").unwrap();
        let related = dot(&document_vectors[0], &query);
        let unrelated = dot(&document_vectors[1], &query);
        eprintln!("related={related:.4}, unrelated={unrelated:.4}");
        assert!(
            related > unrelated + 0.1,
            "related={related:.4}, unrelated={unrelated:.4}"
        );
    }
}
