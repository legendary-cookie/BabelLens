use async_trait::async_trait;
use serde::Deserialize;

use crate::config::{AppConfig, CustomEndpointConfig, TranslateBackendKind};
use crate::error::{BabelError, Result};
use crate::providers::{build_headers, build_http_client, join_url};
use crate::types::TranslationResult;

#[async_trait]
pub trait TranslateProvider: Send + Sync {
    fn name(&self) -> &str;
    async fn translate(
        &self,
        text: &str,
        source_lang: Option<&str>,
        target_lang: &str,
    ) -> Result<TranslationResult>;

    /// Batch-translate multiple strings in a single request when supported by the provider.
    async fn translate_batch(
        &self,
        texts: &[String],
        source_lang: Option<&str>,
        target_lang: &str,
    ) -> Result<Vec<TranslationResult>> {
        let mut out = Vec::with_capacity(texts.len());
        for t in texts {
            out.push(self.translate(t, source_lang, target_lang).await?);
        }
        Ok(out)
    }
}

/// OpenAI-compatible `/v1/chat/completions` translator.
/// Works with local managed `llama-server` (Qwen3 GGUF), Ollama, LM Studio, OpenAI, 9Router, etc.
pub struct OpenAiCompatTranslator {
    label: String,
    cfg: CustomEndpointConfig,
    system_prompt: String,
    client: reqwest::Client,
}

impl OpenAiCompatTranslator {
    pub fn new(
        label: impl Into<String>,
        cfg: CustomEndpointConfig,
        system_prompt: String,
    ) -> Result<Self> {
        let client = build_http_client(&cfg.base_url, cfg.timeout_secs)?;
        Ok(Self {
            label: label.into(),
            cfg,
            system_prompt,
            client,
        })
    }
}

#[derive(Deserialize)]
struct ChatCompletionResp {
    choices: Vec<ChatChoice>,
}

#[derive(Deserialize)]
struct ChatChoice {
    message: ChatMessage,
}

#[derive(Deserialize)]
struct ChatMessage {
    content: String,
}

#[async_trait]
impl TranslateProvider for OpenAiCompatTranslator {
    fn name(&self) -> &str {
        &self.label
    }

    async fn translate(
        &self,
        text: &str,
        source_lang: Option<&str>,
        target_lang: &str,
    ) -> Result<TranslationResult> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Ok(TranslationResult {
                source_text: String::new(),
                translated_text: String::new(),
                source_language: source_lang.map(str::to_string),
                target_language: target_lang.to_string(),
                provider: self.label.clone(),
                cached: false,
            });
        }

        let user_msg = match source_lang {
            Some(src) if !src.is_empty() && src != "auto" => {
                format!("Translate from {src} to {target_lang}:\n{trimmed}")
            }
            _ => format!("Translate to {target_lang}:\n{trimmed}"),
        };

        let is_qwen3 = self.cfg.model.to_lowercase().contains("qwen3");
        let sys_prompt = if is_qwen3 && !self.system_prompt.contains("/no_think") {
            format!("{} /no_think", self.system_prompt)
        } else {
            self.system_prompt.clone()
        };

        let payload = serde_json::json!({
            "model": self.cfg.model,
            "temperature": 0.1,
            "messages": [
                { "role": "system", "content": sys_prompt },
                { "role": "user", "content": user_msg }
            ]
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

        let parsed: ChatCompletionResp = serde_json::from_str(&body)?;
        let translated = parsed
            .choices
            .first()
            .map(|c| strip_think_tags(&c.message.content))
            .unwrap_or_default();

        Ok(TranslationResult {
            source_text: trimmed.to_string(),
            translated_text: translated,
            source_language: source_lang.map(str::to_string),
            target_language: target_lang.to_string(),
            provider: self.label.clone(),
            cached: false,
        })
    }

    async fn translate_batch(
        &self,
        texts: &[String],
        source_lang: Option<&str>,
        target_lang: &str,
    ) -> Result<Vec<TranslationResult>> {
        if texts.is_empty() {
            return Ok(Vec::new());
        }
        if texts.len() == 1 {
            return Ok(vec![self.translate(&texts[0], source_lang, target_lang).await?]);
        }

        let input_json = serde_json::to_string(texts)?;
        let src_clause = match source_lang {
            Some(src) if !src.is_empty() && src != "auto" => format!(" from {src}"),
            _ => String::new(),
        };
        let user_msg = format!(
            "Translate each string in this JSON array{src_clause} to {target_lang}. \
             Return ONLY a JSON array of strings of the exact same length ({}) in the same order, with no markdown or commentary:\n{input_json}",
            texts.len()
        );

        let is_qwen3 = self.cfg.model.to_lowercase().contains("qwen3");
        let sys_prompt = if is_qwen3 && !self.system_prompt.contains("/no_think") {
            format!("{} /no_think", self.system_prompt)
        } else {
            self.system_prompt.clone()
        };

        let payload = serde_json::json!({
            "model": self.cfg.model,
            "temperature": 0.1,
            "messages": [
                { "role": "system", "content": sys_prompt },
                { "role": "user", "content": user_msg }
            ]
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

        let parsed: ChatCompletionResp = serde_json::from_str(&body)?;
        let raw_content = parsed
            .choices
            .first()
            .map(|c| strip_think_tags(&c.message.content))
            .unwrap_or_default();

        if let Some(items) = parse_json_string_array(&raw_content, texts.len()) {
            return Ok(texts
                .iter()
                .zip(items)
                .map(|(src, tr)| TranslationResult {
                    source_text: src.clone(),
                    translated_text: tr,
                    source_language: source_lang.map(str::to_string),
                    target_language: target_lang.to_string(),
                    provider: self.label.clone(),
                    cached: false,
                })
                .collect());
        }

        // Graceful fallback if a small local model ignored JSON array formatting
        let mut out = Vec::with_capacity(texts.len());
        for t in texts {
            out.push(self.translate(t, source_lang, target_lang).await?);
        }
        Ok(out)
    }
}

fn parse_json_string_array(raw: &str, expected_len: usize) -> Option<Vec<String>> {
    let cleaned = raw
        .trim()
        .trim_start_matches("```json")
        .trim_start_matches("```")
        .trim_end_matches("```")
        .trim();
    let arr: Vec<String> = serde_json::from_str(cleaned).ok()?;
    if arr.len() == expected_len {
        Some(arr)
    } else {
        None
    }
}

/// Strip `<think>...</think>` blocks emitted by reasoning models like Qwen3 if present.
pub fn strip_think_tags(raw: &str) -> String {
    let mut s = raw.trim().to_string();
    while let Some(start) = s.find("<think>") {
        if let Some(end) = s[start..].find("</think>") {
            s.replace_range(start..start + end + "</think>".len(), "");
        } else {
            break;
        }
    }
    s.trim().to_string()
}

/// DeepL REST API translator.
pub struct DeepLTranslator {
    api_key: String,
    base_url: String,
    client: reqwest::Client,
}

impl DeepLTranslator {
    pub fn new(api_key: String, free_tier: bool) -> Result<Self> {
        let base_url = if free_tier {
            "https://api-free.deepl.com/v2".to_string()
        } else {
            "https://api.deepl.com/v2".to_string()
        };
        Self::with_base_url(api_key, base_url)
    }

    pub fn with_base_url(api_key: String, base_url: String) -> Result<Self> {
        let client = build_http_client(&base_url, 20)?;
        Ok(Self {
            api_key,
            base_url,
            client,
        })
    }
}

#[derive(Deserialize)]
struct DeepLResp {
    translations: Vec<DeepLItem>,
}

#[derive(Deserialize)]
struct DeepLItem {
    detected_source_language: Option<String>,
    text: String,
}

#[async_trait]
impl TranslateProvider for DeepLTranslator {
    fn name(&self) -> &str {
        "deepl"
    }

    async fn translate(
        &self,
        text: &str,
        source_lang: Option<&str>,
        target_lang: &str,
    ) -> Result<TranslationResult> {
        if self.api_key.trim().is_empty() {
            return Err(BabelError::Config("DeepL API key is empty".into()));
        }
        let mut body = serde_json::json!({
            "text": [text],
            "target_lang": target_lang.to_uppercase(),
        });
        if let Some(src) = source_lang
            && !src.is_empty()
            && src != "auto"
        {
            body["source_lang"] = serde_json::json!(src.to_uppercase());
        }

        let url = join_url(&self.base_url, "translate");
        let resp = self
            .client
            .post(&url)
            .header(
                reqwest::header::AUTHORIZATION,
                format!("DeepL-Auth-Key {}", self.api_key.trim()),
            )
            .json(&body)
            .send()
            .await?;

        let status = resp.status();
        let raw = resp.text().await?;
        if !status.is_success() {
            return Err(BabelError::Provider {
                provider: "deepl".into(),
                message: format!("HTTP {status}: {raw}"),
            });
        }

        let parsed: DeepLResp = serde_json::from_str(&raw)?;
        let item = parsed.translations.into_iter().next().ok_or_else(|| {
            BabelError::Provider {
                provider: "deepl".into(),
                message: "empty translations response".into(),
            }
        })?;

        Ok(TranslationResult {
            source_text: text.to_string(),
            translated_text: item.text,
            source_language: item.detected_source_language,
            target_language: target_lang.to_string(),
            provider: "deepl".into(),
            cached: false,
        })
    }

    async fn translate_batch(
        &self,
        texts: &[String],
        source_lang: Option<&str>,
        target_lang: &str,
    ) -> Result<Vec<TranslationResult>> {
        if texts.is_empty() {
            return Ok(Vec::new());
        }
        if self.api_key.trim().is_empty() {
            return Err(BabelError::Config("DeepL API key is empty".into()));
        }
        let mut body = serde_json::json!({
            "text": texts,
            "target_lang": target_lang.to_uppercase(),
        });
        if let Some(src) = source_lang
            && !src.is_empty()
            && src != "auto"
        {
            body["source_lang"] = serde_json::json!(src.to_uppercase());
        }

        let url = join_url(&self.base_url, "translate");
        let resp = self
            .client
            .post(&url)
            .header(
                reqwest::header::AUTHORIZATION,
                format!("DeepL-Auth-Key {}", self.api_key.trim()),
            )
            .json(&body)
            .send()
            .await?;

        let status = resp.status();
        let raw = resp.text().await?;
        if !status.is_success() {
            return Err(BabelError::Provider {
                provider: "deepl".into(),
                message: format!("HTTP {status}: {raw}"),
            });
        }

        let parsed: DeepLResp = serde_json::from_str(&raw)?;
        Ok(texts
            .iter()
            .zip(parsed.translations)
            .map(|(src, item)| TranslationResult {
                source_text: src.clone(),
                translated_text: item.text,
                source_language: item.detected_source_language,
                target_language: target_lang.to_string(),
                provider: "deepl".into(),
                cached: false,
            })
            .collect())
    }
}

/// Google Gemini text translation provider.
pub struct GeminiTranslator {
    api_key: String,
    model: String,
    system_prompt: String,
    base_url: String,
    client: reqwest::Client,
}

impl GeminiTranslator {
    pub fn new(api_key: String, model: String, system_prompt: String) -> Result<Self> {
        Self::with_base_url(
            api_key,
            model,
            system_prompt,
            "https://generativelanguage.googleapis.com/v1beta".to_string(),
        )
    }

    pub fn with_base_url(
        api_key: String,
        model: String,
        system_prompt: String,
        base_url: String,
    ) -> Result<Self> {
        let client = build_http_client(&base_url, 25)?;
        Ok(Self {
            api_key,
            model,
            system_prompt,
            base_url,
            client,
        })
    }
}

#[async_trait]
impl TranslateProvider for GeminiTranslator {
    fn name(&self) -> &str {
        "gemini-translate"
    }

    async fn translate(
        &self,
        text: &str,
        source_lang: Option<&str>,
        target_lang: &str,
    ) -> Result<TranslationResult> {
        if self.api_key.trim().is_empty() {
            return Err(BabelError::Config("Gemini API key is empty".into()));
        }
        let prompt = match source_lang {
            Some(src) if !src.is_empty() && src != "auto" => {
                format!("{}\n\nTranslate from {src} to {target_lang}:\n{text}", self.system_prompt)
            }
            _ => format!("{}\n\nTranslate to {target_lang}:\n{text}", self.system_prompt),
        };

        let payload = serde_json::json!({
            "contents": [{ "parts": [{ "text": prompt }] }]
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
                provider: "gemini-translate".into(),
                message: format!("HTTP {status}: {body}"),
            });
        }
        let v: serde_json::Value = serde_json::from_str(&body)?;
        let translated = v["candidates"][0]["content"]["parts"][0]["text"]
            .as_str()
            .unwrap_or("")
            .trim()
            .to_string();

        Ok(TranslationResult {
            source_text: text.to_string(),
            translated_text: translated,
            source_language: source_lang.map(str::to_string),
            target_language: target_lang.to_string(),
            provider: format!("gemini:{}", self.model),
            cached: false,
        })
    }
}

pub fn build_translate_provider(cfg: &AppConfig) -> Result<Box<dyn TranslateProvider>> {
    match cfg.translate.backend {
        TranslateBackendKind::LocalLlamaServer => {
            let local_cfg = CustomEndpointConfig {
                base_url: cfg.translate.local_server_url.clone(),
                api_key: String::new(),
                model: cfg.translate.local_model_id.clone(),
                ..Default::default()
            };
            Ok(Box::new(OpenAiCompatTranslator::new(
                format!("local-gguf:{}", cfg.translate.local_model_id),
                local_cfg,
                cfg.translate.system_prompt.clone(),
            )?))
        }
        TranslateBackendKind::AndroidMlKit => Err(BabelError::FeatureDisabled(
            "Android ML Kit on-device translation runs natively on Android".into(),
        )),
        TranslateBackendKind::DeepSeek => Ok(Box::new(OpenAiCompatTranslator::new(
            format!("deepseek:{}", cfg.translate.deepseek.model),
            cfg.translate.deepseek.clone(),
            cfg.translate.system_prompt.clone(),
        )?)),
        TranslateBackendKind::OpenAi => Ok(Box::new(OpenAiCompatTranslator::new(
            format!("openai:{}", cfg.translate.openai.model),
            cfg.translate.openai.clone(),
            cfg.translate.system_prompt.clone(),
        )?)),
        TranslateBackendKind::Gemini => Ok(Box::new(GeminiTranslator::new(
            cfg.translate.gemini_api_key.clone(),
            cfg.translate.gemini_model.clone(),
            cfg.translate.system_prompt.clone(),
        )?)),
        TranslateBackendKind::DeepL => Ok(Box::new(DeepLTranslator::new(
            cfg.translate.deepl_api_key.clone(),
            cfg.translate.deepl_free_tier,
        )?)),
        TranslateBackendKind::CustomOpenAiCompat => Ok(Box::new(OpenAiCompatTranslator::new(
            format!("custom-translate:{}", cfg.translate.custom.model),
            cfg.translate.custom.clone(),
            cfg.translate.system_prompt.clone(),
        )?)),
    }
}
