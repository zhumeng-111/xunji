use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

use anyhow::{Context, Result, anyhow};
use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::Pdf;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings, render};
use image::imageops::FilterType;
use image::{DynamicImage, ImageReader, RgbImage, RgbaImage};
use rapidocr_core::RapidOcr;
use rapidocr_core::config::{PipelineConfig, RecInputLimits};
use rapidocr_core::model::{ModelCache, model_set_by_name};
use rapidocr_core::runtime::OcrRuntime;

const MAX_OCR_DIMENSION: u32 = 3000;
const MODEL_SET_NAME: &str = "ppocrv6-small";
const MODEL_DIR_NAME: &str = "rapidocr-v6-small";

static DET_MODEL: &[u8] =
    include_bytes!("../assets/models/rapidocr/PP-OCRv6_det_small.onnx");
static REC_MODEL: &[u8] =
    include_bytes!("../assets/models/rapidocr/PP-OCRv6_rec_small.onnx");
static CLS_MODEL: &[u8] =
    include_bytes!("../assets/models/rapidocr/ch_ppocr_mobile_v2.0_cls_mobile.onnx");
static DICT_FILE: &[u8] = include_bytes!("../assets/models/rapidocr/ppocrv6_dict.txt");

static OCR_ENGINE: OnceLock<Mutex<Option<RapidOcr>>> = OnceLock::new();

pub fn is_available() -> bool {
    true
}

pub fn max_image_dimension() -> u32 {
    MAX_OCR_DIMENSION
}

pub fn recognize_image_file(path: &Path) -> Result<String> {
    let image = ImageReader::open(path)
        .with_context(|| format!("打开图片失败：{}", path.display()))?
        .with_guessed_format()
        .with_context(|| format!("无法判断图片格式：{}", path.display()))?
        .decode()
        .with_context(|| format!("解码图片失败：{}", path.display()))?;
    recognize_image(image)
}

pub fn recognize_image(image: DynamicImage) -> Result<String> {
    let rgba = image.to_rgba8();
    let rgba = resize_rgba(rgba, MAX_OCR_DIMENSION);
    let rgb = rgba_to_rgb(rgba.as_raw(), rgba.width(), rgba.height())?;
    recognize_rgb(&rgb)
}

pub fn ocr_pdf_pages(path: &Path, page_indices: &[usize]) -> Result<Vec<String>> {
    if page_indices.is_empty() {
        return Ok(Vec::new());
    }

    let bytes =
        fs::read(path).with_context(|| format!("读取 PDF 失败：{}", path.display()))?;
    let pdf = Pdf::new(bytes).map_err(|error| anyhow!("PDF 渲染解析失败：{error}"))?;
    let interpreter_settings = InterpreterSettings::default();
    let render_settings = RenderSettings::default();
    let cache = RenderCache::new();
    let pages = pdf.pages();
    let mut texts = Vec::with_capacity(page_indices.len());

    for &index in page_indices {
        let page = pages
            .get(index)
            .ok_or_else(|| anyhow!("PDF 页码超出范围：第 {} 页", index + 1))?;
        let (width, height) = page.render_dimensions();
        let longest = width.max(height).max(1.0);
        let scale = (MAX_OCR_DIMENSION as f32 / longest).clamp(0.5, 3.0);
        let pixmap = render(
            page,
            &cache,
            &interpreter_settings,
            &render_settings,
            &PixmapSettings {
                x_scale: scale,
                y_scale: scale,
                bg_color: WHITE,
            },
        );
        let rgb = rgba_to_rgb(
            pixmap.data_as_u8_slice(),
            pixmap.width() as u32,
            pixmap.height() as u32,
        )?;
        texts.push(recognize_rgb(&rgb)?);
    }

    Ok(texts)
}

fn recognize_rgb(image: &RgbImage) -> Result<String> {
    with_engine(|engine| {
        let output = engine
            .run_image(image)
            .map_err(|error| anyhow!("OCR 识别失败：{error}"))?;
        let text = output
            .lines
            .into_iter()
            .map(|line| line.text)
            .collect::<Vec<_>>()
            .join("\n");
        Ok(normalize_text(&text))
    })
}

fn with_engine<T>(action: impl FnOnce(&mut RapidOcr) -> Result<T>) -> Result<T> {
    let holder = OCR_ENGINE.get_or_init(|| Mutex::new(None));
    let mut guard = holder.lock().map_err(|_| anyhow!("OCR 模型状态异常"))?;
    if guard.is_none() {
        *guard = Some(load_engine()?);
    }
    action(guard.as_mut().expect("OCR engine initialized"))
}

fn load_engine() -> Result<RapidOcr> {
    let model_dir = ensure_model_files()?;
    let model_set = model_set_by_name(MODEL_SET_NAME)
        .ok_or_else(|| anyhow!("未找到 OCR 模型配置：{MODEL_SET_NAME}"))?;
    let cache = ModelCache::new(model_dir);
    let mut config = cache
        .config_for(model_set)
        .with_pipeline(PipelineConfig::full());
    // Wide screenshots can produce a long, thin text line; the recognition
    // batch is padded to the recognition height, so its width can exceed the
    // library's default cap even when the source image is modest in size.
    // The original image is already capped by MAX_OCR_DIMENSION, so allow the
    // recognition stage to process the crop instead of failing the file.
    if let Some(rec) = config.rec.take() {
        config.rec = Some(rec.with_input_limits(RecInputLimits::unrestricted()));
    }
    let runtime = OcrRuntime::new()
        .map_err(|error| anyhow!("初始化本地 OCR 运行时失败：{error}"))?;
    RapidOcr::new_with_runtime(config, &runtime)
        .map_err(|error| anyhow!("加载本地 OCR 模型失败：{error}"))
}

fn ensure_model_files() -> Result<PathBuf> {
    let dir = model_cache_dir();
    fs::create_dir_all(&dir)
        .with_context(|| format!("无法创建 OCR 模型目录：{}", dir.display()))?;
    extract_model_file(&dir.join("PP-OCRv6_det_small.onnx"), DET_MODEL)?;
    extract_model_file(&dir.join("PP-OCRv6_rec_small.onnx"), REC_MODEL)?;
    extract_model_file(&dir.join("ch_ppocr_mobile_v2.0_cls_mobile.onnx"), CLS_MODEL)?;
    extract_model_file(&dir.join("ppocrv6_dict.txt"), DICT_FILE)?;
    Ok(dir)
}

fn model_cache_dir() -> PathBuf {
    if let Some(value) = std::env::var_os("XUNJI_OCR_MODEL_DIR") {
        return PathBuf::from(value);
    }
    let mut root = if let Some(value) = std::env::var_os("XUNJI_DATA_DIR") {
        let mut path = PathBuf::from(value);
        path.push("models");
        path
    } else if let Some(value) = std::env::var_os("LOCALAPPDATA") {
        let mut path = PathBuf::from(value);
        path.push("com.xunji.search");
        path.push("models");
        path
    } else {
        let mut path = std::env::temp_dir();
        path.push("xunji");
        path.push("models");
        path
    };
    root.push(MODEL_DIR_NAME);
    root
}

fn extract_model_file(path: &Path, bytes: &[u8]) -> Result<()> {
    if file_has_size(path, bytes.len() as u64) {
        return Ok(());
    }
    let file_name = path
        .file_name()
        .and_then(|value| value.to_str())
        .unwrap_or("model");
    let temp = path.with_file_name(format!(".{file_name}.{}.tmp", std::process::id()));
    fs::write(&temp, bytes)
        .with_context(|| format!("写入 OCR 模型失败：{}", path.display()))?;
    match fs::rename(&temp, path) {
        Ok(()) => Ok(()),
        Err(error) => {
            if file_has_size(path, bytes.len() as u64) {
                let _ = fs::remove_file(&temp);
                Ok(())
            } else {
                let _ = fs::remove_file(&temp);
                Err(error).with_context(|| format!("写入 OCR 模型失败：{}", path.display()))
            }
        }
    }
}

fn file_has_size(path: &Path, expected: u64) -> bool {
    fs::metadata(path)
        .map(|metadata| metadata.len() == expected)
        .unwrap_or(false)
}

fn resize_rgba(image: RgbaImage, limit: u32) -> RgbaImage {
    let (width, height) = image.dimensions();
    let longest = width.max(height);
    if longest <= limit {
        return image;
    }
    let scale = limit as f32 / longest as f32;
    let new_width = ((width as f32 * scale).round() as u32).max(1);
    let new_height = ((height as f32 * scale).round() as u32).max(1);
    image::imageops::resize(&image, new_width, new_height, FilterType::CatmullRom)
}

fn rgba_to_rgb(data: &[u8], width: u32, height: u32) -> Result<RgbImage> {
    let expected = width as usize * height as usize * 4;
    if data.len() < expected {
        return Err(anyhow!("OCR 图像缓冲区长度不正确"));
    }
    let mut rgb = Vec::with_capacity(width as usize * height as usize * 3);
    for pixel in data[..expected].chunks_exact(4) {
        let alpha = pixel[3] as u16;
        for channel in 0..3 {
            let value = pixel[channel] as u16;
            rgb.push(((value * alpha + 255 * (255 - alpha)) / 255) as u8);
        }
    }
    RgbImage::from_raw(width, height, rgb).ok_or_else(|| anyhow!("无法创建 OCR 图像"))
}

/// 整理 OCR 输出：中文词之间常出现空格，去掉它们以免影响连续中文的检索；
/// 英文单词之间的空格保留。
pub fn normalize_text(text: &str) -> String {
    let mut lines = Vec::new();
    for line in text.lines() {
        let mut cleaned = String::new();
        let mut pending_space = false;

        for ch in line.chars() {
            if ch.is_whitespace() {
                pending_space = true;
                continue;
            }
            if pending_space {
                if let Some(previous) = cleaned.chars().last() {
                    if !(is_cjk_or_punctuation(previous) && is_cjk_or_punctuation(ch)) {
                        cleaned.push(' ');
                    }
                }
                pending_space = false;
            }
            cleaned.push(ch);
        }

        let cleaned = cleaned.trim();
        if !cleaned.is_empty() {
            lines.push(cleaned.to_string());
        }
    }
    lines.join("\n")
}

fn is_cjk_or_punctuation(ch: char) -> bool {
    matches!(
        ch,
        '\u{3400}'..='\u{4DBF}'
            | '\u{4E00}'..='\u{9FFF}'
            | '\u{F900}'..='\u{FAFF}'
            | '，'
            | '。'
            | '！'
            | '？'
            | '；'
            | '：'
            | '、'
            | '（'
            | '）'
            | '《'
            | '》'
            | '【'
            | '】'
            | '「'
            | '」'
            | '『'
            | '』'
            | '〈'
            | '〉'
            | '…'
            | '—'
            | '·'
            | '“'
            | '”'
            | '‘'
            | '’'
    )
}

#[cfg(test)]
mod tests {
    use super::normalize_text;

    #[test]
    fn removes_spaces_between_chinese_characters() {
        assert_eq!(normalize_text("华东 客户 报价单"), "华东客户报价单");
        assert_eq!(normalize_text("付款条件 ： 30% 预付款"), "付款条件： 30% 预付款");
    }

    #[test]
    fn keeps_spaces_between_english_words() {
        assert_eq!(normalize_text("payment terms"), "payment terms");
        assert_eq!(normalize_text("合同编号  HT2026001"), "合同编号 HT2026001");
    }
}
