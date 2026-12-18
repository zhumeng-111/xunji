use std::path::Path;
use std::sync::{Mutex, OnceLock};

use anyhow::{Context, Result, anyhow};
use image::imageops::FilterType;
use image::{DynamicImage, ImageReader, RgbaImage};
use ndarray::{Array2, Array4};
use ort::session::Session;
use ort::session::builder::GraphOptimizationLevel;
use ort::value::Value;
use rapidocr_core::runtime::OcrRuntime;
use tokenizers::Tokenizer;

const MODEL_FILE: &[u8] =
    include_bytes!("../assets/models/chinese-clip/chinese-clip-model-q4.onnx");
const TOKENIZER_FILE: &[u8] = include_bytes!("../assets/models/chinese-clip/tokenizer.json");
const IMAGE_SIZE: u32 = 224;
const TEXT_LENGTH: usize = 52;
const EMBEDDING_DIM: usize = 512;
const IMAGE_MEAN: [f32; 3] = [0.48145466, 0.4578275, 0.40821073];
const IMAGE_STD: [f32; 3] = [0.26862954, 0.26130258, 0.27577711];

static CLIP: OnceLock<Mutex<Option<ClipModel>>> = OnceLock::new();

pub fn embed_image_file(path: &Path) -> Result<Vec<f32>> {
    let image = ImageReader::open(path)
        .with_context(|| format!("打开图片失败：{}", path.display()))?
        .with_guessed_format()
        .with_context(|| format!("无法判断图片格式：{}", path.display()))?
        .decode()
        .with_context(|| format!("解码图片失败：{}", path.display()))?;
    with_clip(|model| model.embed_image(image))
}

pub fn embed_text(text: &str) -> Result<Vec<f32>> {
    with_clip(|model| model.embed_text(text))
}

fn with_clip<T>(action: impl FnOnce(&mut ClipModel) -> Result<T>) -> Result<T> {
    let holder = CLIP.get_or_init(|| Mutex::new(None));
    let mut guard = holder
        .lock()
        .map_err(|_| anyhow!("本地图片模型状态异常"))?;
    if guard.is_none() {
        *guard = Some(load_model()?);
    }
    action(guard.as_mut().expect("CLIP model initialized"))
}

fn load_model() -> Result<ClipModel> {
    let tokenizer = Tokenizer::from_bytes(TOKENIZER_FILE)
        .map_err(|error| anyhow!("加载中文图片模型分词器失败：{error}"))?;
    let cls_id = tokenizer.token_to_id("[CLS]").unwrap_or(101);
    let sep_id = tokenizer.token_to_id("[SEP]").unwrap_or(102);

    // 和其它本地模型共用同一个 ONNX Runtime 环境。
    let runtime = OcrRuntime::new()
        .map_err(|error| anyhow!("初始化本地 ONNX Runtime 失败：{error}"))?;
    let session = Session::builder(runtime.environment())
        .map_err(|error| anyhow!("创建图片模型会话失败：{error}"))?
        .with_optimization_level(GraphOptimizationLevel::Level3)
        .map_err(|error| anyhow!("设置图片模型优化级别失败：{error}"))?
        .commit_from_memory(MODEL_FILE)
        .map_err(|error| anyhow!("加载本地图片模型失败：{error}"))?;

    Ok(ClipModel {
        session,
        tokenizer,
        cls_id,
        sep_id,
    })
}

struct ClipModel {
    session: Session,
    tokenizer: Tokenizer,
    cls_id: u32,
    sep_id: u32,
}

impl ClipModel {
    fn embed_image(&mut self, image: DynamicImage) -> Result<Vec<f32>> {
        let rgba = image.to_rgba8();
        let rgba = flatten_on_white(&rgba);
        let rgb = image::imageops::resize(&rgba, IMAGE_SIZE, IMAGE_SIZE, FilterType::CatmullRom);
        let mut pixels = Vec::with_capacity((IMAGE_SIZE * IMAGE_SIZE * 3) as usize);
        for channel in 0..3 {
            for pixel in rgb.pixels() {
                let value = pixel[channel] as f32 / 255.0;
                pixels.push((value - IMAGE_MEAN[channel]) / IMAGE_STD[channel]);
            }
        }
        let pixel_values = Array4::from_shape_vec(
            (1, 3, IMAGE_SIZE as usize, IMAGE_SIZE as usize),
            pixels,
        )
        .context("图片张量形状错误")?;
        let input_ids =
            Array2::from_shape_vec((1, 2), vec![self.cls_id as i64, self.sep_id as i64])
                .context("图片模型文本输入形状错误")?;
        let attention_mask = Array2::<i64>::ones((1, 2));

        let outputs = self
            .session
            .run(ort::inputs![
                "input_ids" => Value::from_array(input_ids)?,
                "attention_mask" => Value::from_array(attention_mask)?,
                "pixel_values" => Value::from_array(pixel_values)?,
            ])
            .map_err(|error| anyhow!("图片内容识别失败：{error}"))?;
        extract_embedding(&outputs, "image_embeds")
    }

    fn embed_text(&mut self, text: &str) -> Result<Vec<f32>> {
        let encoding = self
            .tokenizer
            .encode(text, true)
            .map_err(|error| anyhow!("中文图片文本编码失败：{error}"))?;
        let mut ids: Vec<i64> = encoding.get_ids().iter().map(|id| *id as i64).collect();
        if ids.len() > TEXT_LENGTH {
            ids.truncate(TEXT_LENGTH - 1);
            ids.push(self.sep_id as i64);
        }
        if ids.len() < 2 {
            ids = vec![self.cls_id as i64, self.sep_id as i64];
        }
        let mut attention_mask = vec![0i64; TEXT_LENGTH];
        for (index, _) in ids.iter().enumerate() {
            attention_mask[index] = 1;
        }
        ids.resize(TEXT_LENGTH, 0);

        let input_ids =
            Array2::from_shape_vec((1, TEXT_LENGTH), ids).context("文本模型输入形状错误")?;
        let attention_mask = Array2::from_shape_vec((1, TEXT_LENGTH), attention_mask)
            .context("文本模型 mask 形状错误")?;
        let pixel_values = Array4::<f32>::zeros((1, 3, IMAGE_SIZE as usize, IMAGE_SIZE as usize));

        let outputs = self
            .session
            .run(ort::inputs![
                "input_ids" => Value::from_array(input_ids)?,
                "attention_mask" => Value::from_array(attention_mask)?,
                "pixel_values" => Value::from_array(pixel_values)?,
            ])
            .map_err(|error| anyhow!("中文图片文本识别失败：{error}"))?;
        extract_embedding(&outputs, "text_embeds")
    }
}

fn extract_embedding(outputs: &ort::session::SessionOutputs<'_>, key: &str) -> Result<Vec<f32>> {
    let output = outputs
        .get(key)
        .ok_or_else(|| anyhow!("图片模型缺少输出 {key}"))?;
    let (shape, data) = output
        .try_extract_tensor::<f32>()
        .map_err(|error| anyhow!("读取图片模型输出失败：{error}"))?;
    let dimension = shape
        .iter()
        .last()
        .copied()
        .ok_or_else(|| anyhow!("图片模型输出没有维度"))? as usize;
    if dimension != EMBEDDING_DIM {
        return Err(anyhow!("图片模型输出维度异常：{dimension}"));
    }
    let mut vector = data[..dimension].to_vec();
    let norm = vector.iter().map(|value| value * value).sum::<f32>().sqrt();
    if norm > 1e-12 {
        for value in &mut vector {
            *value /= norm;
        }
    }
    Ok(vector)
}

fn flatten_on_white(image: &RgbaImage) -> RgbaImage {
    let mut out = image.clone();
    for pixel in out.pixels_mut() {
        let alpha = pixel[3] as u16;
        if alpha < 255 {
            for channel in 0..3 {
                let value = pixel[channel] as u16;
                pixel[channel] = ((value * alpha + 255 * (255 - alpha)) / 255) as u8;
            }
            pixel[3] = 255;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    fn dot(left: &[f32], right: &[f32]) -> f32 {
        left.iter().zip(right).map(|(a, b)| a * b).sum()
    }

    #[test]
    fn image_and_matching_text_have_higher_similarity() {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/ocr-zh.png");
        let image = embed_image_file(&path).unwrap();
        let related = embed_text("一张报价单的截图").unwrap();
        let unrelated = embed_text("一只猫在沙发上").unwrap();
        assert_eq!(image.len(), 512);
        assert_eq!(related.len(), 512);
        let related_score = dot(&image, &related);
        let unrelated_score = dot(&image, &unrelated);
        assert!(
            related_score > unrelated_score + 0.05,
            "related={related_score:.4}, unrelated={unrelated_score:.4}"
        );
    }
}
