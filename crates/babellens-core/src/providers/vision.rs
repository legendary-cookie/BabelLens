use async_trait::async_trait;
use base64::Engine as _;
use chrono::Utc;
use serde::Deserialize;
use uuid::Uuid;

use crate::config::CustomEndpointConfig;
use crate::error::{BabelError, Result};
use crate::providers::translate::strip_think_tags;
use crate::providers::{build_headers, build_http_client, join_url};
use crate::types::{NormalizedRect, OcrTextBlock, VisionFrameResult};

#[async_trait]
pub trait VisionProvider: Send + Sync {
    fn name(&self) -> &str;
    /// Extract (and optionally directly translate) visible text from a PNG-encoded screen frame.
    async fn recognize_and_translate(
        &self,
        png_bytes: &[u8],
        frame_width: u32,
        frame_height: u32,
        target_lang: &str,
    ) -> Result<VisionFrameResult>;
}

/// OpenAI-compatible Vision LLM provider (works with local Qwen2.5-VL / Qwen3-VL via llama-server or Ollama, GPT-4o, custom endpoints).
pub struct OpenAiCompatVision {
    label: String,
    cfg: CustomEndpointConfig,
    client: reqwest::Client,
}

impl OpenAiCompatVision {
    pub fn new(label: impl Into<String>, cfg: CustomEndpointConfig) -> Result<Self> {
        let client = build_http_client(&cfg.base_url, cfg.timeout_secs.max(10))?;
        Ok(Self {
            label: label.into(),
            cfg,
            client,
        })
    }
}

#[derive(Deserialize)]
struct VlmBlockJson {
    text: String,
    translated: String,
    #[serde(default)]
    x: f32,
    #[serde(default)]
    y: f32,
    #[serde(default = "default_w")]
    w: f32,
    #[serde(default = "default_h")]
    h: f32,
}

fn default_w() -> f32 {
    0.8
}
fn default_h() -> f32 {
    0.1
}

#[async_trait]
impl VisionProvider for OpenAiCompatVision {
    fn name(&self) -> &str {
        &self.label
    }

    async fn recognize_and_translate(
        &self,
        png_bytes: &[u8],
        frame_width: u32,
        frame_height: u32,
        target_lang: &str,
    ) -> Result<VisionFrameResult> {
        let b64 = base64::engine::general_purpose::STANDARD.encode(png_bytes);
        let data_url = format!("data:image/png;base64,{b64}");

        let prompt = format!(
            "Read all visible text in this screenshot and translate each block into {target_lang}. \
             Return ONLY a JSON array of objects: \
             [{{\"text\":\"original\",\"translated\":\"translation\",\"x\":0.0,\"y\":0.0,\"w\":0.5,\"h\":0.1}}] \
             where x,y,w,h are normalized [0,1] bounding boxes. If there is no text, return []."
        );

        let payload = serde_json::json!({
            "model": self.cfg.model,
            "temperature": 0.1,
            "messages": [{
                "role": "user",
                "content": [
                    { "type": "text", "text": prompt },
                    { "type": "image_url", "image_url": { "url": data_url } }
                ]
            }]
        });

        let headers = build_headers(&self.cfg.api_key, &self.cfg.extra_headers)?;
        let url = join_url(&self.cfg.base_url, "chat/completions");

        let resp = self
            .client
            .post(&url)
            .headers(headers)
            .json(&payload)
            .send()
            .await?;

        let status = resp.status();
        let body = resp.text().await?;
        if !status.is_success() {
            return Err(BabelError::Provider {
                provider: self.label.clone(),
                message: format!("HTTP {status}: {body}"),
            });
        }

        let v: serde_json::Value = serde_json::from_str(&body)?;
        let content = v["choices"][0]["message"]["content"]
            .as_str()
            .unwrap_or("")
            .to_string();
        let cleaned = strip_think_tags(&content);

        Ok(parse_vlm_output(
            &cleaned,
            frame_width,
            frame_height,
            &self.label,
        ))
    }
}

/// Google Gemini multimodal vision OCR + translation provider.
pub struct GeminiVision {
    api_key: String,
    model: String,
    base_url: String,
    client: reqwest::Client,
}

impl GeminiVision {
    pub fn new(api_key: String, model: String) -> Result<Self> {
        Self::with_base_url(
            api_key,
            model,
            "https://generativelanguage.googleapis.com/v1beta".to_string(),
        )
    }

    pub fn with_base_url(api_key: String, model: String, base_url: String) -> Result<Self> {
        let client = build_http_client(&base_url, 45)?;
        Ok(Self {
            api_key,
            model,
            base_url,
            client,
        })
    }
}

#[async_trait]
impl VisionProvider for GeminiVision {
    fn name(&self) -> &str {
        "gemini-vision"
    }

    async fn recognize_and_translate(
        &self,
        png_bytes: &[u8],
        frame_width: u32,
        frame_height: u32,
        target_lang: &str,
    ) -> Result<VisionFrameResult> {
        if self.api_key.trim().is_empty() {
            return Err(BabelError::Config("Gemini API key is empty".into()));
        }
        let b64 = base64::engine::general_purpose::STANDARD.encode(png_bytes);
        let prompt = format!(
            "Read all visible text in this screenshot and translate each block into {target_lang}. \
             Return ONLY a JSON array: \
             [{{\"text\":\"original\",\"translated\":\"translation\",\"x\":0.0,\"y\":0.0,\"w\":0.5,\"h\":0.1}}]. \
             If no text is visible, return []."
        );
        let payload = serde_json::json!({
            "contents": [{
                "parts": [
                    { "text": prompt },
                    { "inline_data": { "mime_type": "image/png", "data": b64 } }
                ]
            }]
        });
        let url = format!(
            "{}/models/{}:generateContent",
            self.base_url.trim_end_matches('/'),
            self.model
        );
        let resp = self
            .client
            .post(&url)
            .header("x-goog-api-key", self.api_key.trim())
            .json(&payload)
            .send()
            .await?;
        let status = resp.status();
        let body = resp.text().await?;
        if !status.is_success() {
            return Err(BabelError::Provider {
                provider: "gemini-vision".into(),
                message: format!("HTTP {status}: {body}"),
            });
        }
        let v: serde_json::Value = serde_json::from_str(&body)?;
        let content = v["candidates"][0]["content"]["parts"][0]["text"]
            .as_str()
            .unwrap_or("")
            .to_string();

        Ok(parse_vlm_output(
            &strip_think_tags(&content),
            frame_width,
            frame_height,
            &format!("gemini:{}", self.model),
        ))
    }
}

/// Parse JSON array output from a VLM (tolerating markdown ```json fences); falls back to plain text block.
fn parse_vlm_output(
    raw: &str,
    frame_width: u32,
    frame_height: u32,
    provider: &str,
) -> VisionFrameResult {
    let stripped = raw
        .trim()
        .trim_start_matches("```json")
        .trim_start_matches("```")
        .trim_end_matches("```")
        .trim();

    if let Ok(items) = serde_json::from_str::<Vec<VlmBlockJson>>(stripped) {
        let blocks: Vec<OcrTextBlock> = items
            .into_iter()
            .map(|it| OcrTextBlock {
                text: it.text,
                translated_text: Some(it.translated),
                bounds: NormalizedRect {
                    x: it.x.clamp(0.0, 1.0),
                    y: it.y.clamp(0.0, 1.0),
                    width: it.w.clamp(0.0, 1.0),
                    height: it.h.clamp(0.0, 1.0),
                },
                confidence: None,
            })
            .collect();
        let full_text = blocks
            .iter()
            .map(|b| b.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let translated_full_text = Some(
            blocks
                .iter()
                .filter_map(|b| b.translated_text.as_deref())
                .collect::<Vec<_>>()
                .join("\n"),
        );
        return VisionFrameResult {
            id: Uuid::new_v4(),
            blocks,
            full_text,
            translated_full_text,
            frame_width,
            frame_height,
            provider: provider.to_string(),
            latency: Default::default(),
            timestamp: Utc::now(),
        };
    }

    // Fallback: model returned plain translated text
    let trimmed = stripped.to_string();
    let blocks = if trimmed.is_empty() {
        Vec::new()
    } else {
        vec![OcrTextBlock {
            text: trimmed.clone(),
            translated_text: Some(trimmed.clone()),
            bounds: NormalizedRect {
                x: 0.05,
                y: 0.80,
                width: 0.90,
                height: 0.15,
            },
            confidence: None,
        }]
    };
    VisionFrameResult {
        id: Uuid::new_v4(),
        blocks,
        full_text: trimmed.clone(),
        translated_full_text: if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        },
        frame_width,
        frame_height,
        provider: provider.to_string(),
        latency: Default::default(),
        timestamp: Utc::now(),
    }
}
