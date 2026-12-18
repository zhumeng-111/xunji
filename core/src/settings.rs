use anyhow::{Context, Result, bail};
use rusqlite::Connection;
use serde::{Deserialize, Serialize};

use crate::db;

const IMAGE_RECOGNITION_KEY: &str = "image_recognition";
const TEXT_EMBEDDING_KEY: &str = "text_embedding";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ImageRecognitionMode {
    Off,
    Local,
    Cloud,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageRecognitionSettings {
    pub mode: ImageRecognitionMode,
    pub cloud_endpoint: String,
    pub cloud_model: String,
    pub cloud_api_key: String,
}

impl Default for ImageRecognitionSettings {
    fn default() -> Self {
        Self {
            mode: ImageRecognitionMode::Local,
            cloud_endpoint: "https://dashscope.aliyuncs.com/compatible-mode/v1".to_string(),
            cloud_model: "qwen-vl-plus".to_string(),
            cloud_api_key: String::new(),
        }
    }
}

impl ImageRecognitionSettings {
    pub fn load(conn: &Connection) -> Result<Self> {
        match db::get_meta(conn, IMAGE_RECOGNITION_KEY)? {
            Some(value) => serde_json::from_str(&value)
                .context("无法读取图片识别设置，已恢复默认设置")
                .or_else(|_| Ok(Self::default())),
            None => Ok(Self::default()),
        }
    }

    pub fn save(&self, conn: &Connection) -> Result<()> {
        let normalized = self.normalized();
        normalized.validate()?;
        let json = serde_json::to_string(&normalized).context("无法保存图片识别设置")?;
        db::set_meta(conn, IMAGE_RECOGNITION_KEY, &json)
    }

    pub fn normalized(&self) -> Self {
        Self {
            mode: self.mode,
            cloud_endpoint: self.cloud_endpoint.trim().trim_end_matches('/').to_string(),
            cloud_model: self.cloud_model.trim().to_string(),
            cloud_api_key: self.cloud_api_key.trim().to_string(),
        }
    }

    pub fn validate(&self) -> Result<()> {
        if self.mode != ImageRecognitionMode::Cloud {
            return Ok(());
        }
        if self.cloud_endpoint.is_empty() {
            bail!("云端识别需要填写 API 地址");
        }
        if !self.cloud_endpoint.starts_with("http://") && !self.cloud_endpoint.starts_with("https://")
        {
            bail!("API 地址需要以 http:// 或 https:// 开头");
        }
        if self.cloud_model.is_empty() {
            bail!("云端识别需要填写模型名称");
        }
        if self.cloud_api_key.is_empty() {
            bail!("云端识别需要填写 API Key");
        }
        Ok(())
    }

    pub fn public(&self) -> PublicImageRecognitionSettings {
        PublicImageRecognitionSettings {
            mode: self.mode,
            cloud_endpoint: self.cloud_endpoint.clone(),
            cloud_model: self.cloud_model.clone(),
            cloud_api_key_set: !self.cloud_api_key.is_empty(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PublicImageRecognitionSettings {
    pub mode: ImageRecognitionMode,
    pub cloud_endpoint: String,
    pub cloud_model: String,
    pub cloud_api_key_set: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TextEmbeddingMode {
    Local,
    Cloud,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TextEmbeddingSettings {
    pub mode: TextEmbeddingMode,
    pub cloud_endpoint: String,
    pub cloud_model: String,
    pub cloud_api_key: String,
}

impl Default for TextEmbeddingSettings {
    fn default() -> Self {
        Self {
            mode: TextEmbeddingMode::Local,
            cloud_endpoint: "https://dashscope.aliyuncs.com/compatible-mode/v1".to_string(),
            cloud_model: "text-embedding-v3".to_string(),
            cloud_api_key: String::new(),
        }
    }
}

impl TextEmbeddingSettings {
    pub fn load(conn: &Connection) -> Result<Self> {
        match db::get_meta(conn, TEXT_EMBEDDING_KEY)? {
            Some(value) => serde_json::from_str(&value)
                .context("无法读取文本语义设置，已恢复默认设置")
                .or_else(|_| Ok(Self::default())),
            None => Ok(Self::default()),
        }
    }

    pub fn save(&self, conn: &Connection) -> Result<()> {
        let normalized = self.normalized();
        normalized.validate()?;
        let json = serde_json::to_string(&normalized).context("无法保存文本语义设置")?;
        db::set_meta(conn, TEXT_EMBEDDING_KEY, &json)
    }

    pub fn normalized(&self) -> Self {
        Self {
            mode: self.mode,
            cloud_endpoint: self.cloud_endpoint.trim().trim_end_matches('/').to_string(),
            cloud_model: self.cloud_model.trim().to_string(),
            cloud_api_key: self.cloud_api_key.trim().to_string(),
        }
    }

    pub fn validate(&self) -> Result<()> {
        if self.mode != TextEmbeddingMode::Cloud {
            return Ok(());
        }
        if self.cloud_endpoint.is_empty() {
            bail!("云端文本语义需要填写 API 地址");
        }
        if !self.cloud_endpoint.starts_with("http://") && !self.cloud_endpoint.starts_with("https://")
        {
            bail!("API 地址需要以 http:// 或 https:// 开头");
        }
        if self.cloud_model.is_empty() {
            bail!("云端文本语义需要填写模型名称");
        }
        if self.cloud_api_key.is_empty() {
            bail!("云端文本语义需要填写 API Key");
        }
        Ok(())
    }

    pub fn public(&self) -> PublicTextEmbeddingSettings {
        PublicTextEmbeddingSettings {
            mode: self.mode,
            cloud_endpoint: self.cloud_endpoint.clone(),
            cloud_model: self.cloud_model.clone(),
            cloud_api_key_set: !self.cloud_api_key.is_empty(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct PublicTextEmbeddingSettings {
    pub mode: TextEmbeddingMode,
    pub cloud_endpoint: String,
    pub cloud_model: String,
    pub cloud_api_key_set: bool,
}

pub fn image_extensions() -> &'static [&'static str] {
    &["jpg", "jpeg", "png", "bmp", "webp", "gif", "tif", "tiff"]
}

pub fn is_image_extension(ext: &str) -> bool {
    image_extensions().iter().any(|item| *item == ext)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_settings_are_local_and_do_not_require_a_key() {
        let settings = ImageRecognitionSettings::default();
        assert_eq!(settings.mode, ImageRecognitionMode::Local);
        assert!(settings.validate().is_ok());
        assert!(!settings.public().cloud_api_key_set);
    }

    #[test]
    fn cloud_mode_requires_endpoint_model_and_key() {
        let mut settings = ImageRecognitionSettings {
            mode: ImageRecognitionMode::Cloud,
            cloud_endpoint: String::new(),
            cloud_model: String::new(),
            cloud_api_key: String::new(),
        };
        assert!(settings.validate().is_err());
        settings.cloud_endpoint = "https://example.com/v1".to_string();
        settings.cloud_model = "vision-model".to_string();
        settings.cloud_api_key = "secret".to_string();
        assert!(settings.validate().is_ok());
    }

    #[test]
    fn text_embedding_defaults_to_local_and_cloud_requires_credentials() {
        let settings = TextEmbeddingSettings::default();
        assert_eq!(settings.mode, TextEmbeddingMode::Local);
        assert!(settings.validate().is_ok());
        assert!(!settings.public().cloud_api_key_set);

        let mut settings = TextEmbeddingSettings {
            mode: TextEmbeddingMode::Cloud,
            cloud_endpoint: String::new(),
            cloud_model: String::new(),
            cloud_api_key: String::new(),
        };
        assert!(settings.validate().is_err());
        settings.cloud_endpoint = "https://example.com/v1".to_string();
        settings.cloud_model = "text-embedding-model".to_string();
        settings.cloud_api_key = "secret".to_string();
        assert!(settings.validate().is_ok());
    }
}
