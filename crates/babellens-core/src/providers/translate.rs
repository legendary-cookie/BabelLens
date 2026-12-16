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

        let Some(items) = parse_json_string_array(&raw_content, texts.len()) else {
            // Graceful fallback if a small local model ignored JSON array formatting.
            let all: Vec<usize> = (0..texts.len()).collect();
            let translated = self
                .translate_each(texts, &all, source_lang, target_lang)
                .await?;
            return Ok(translated.into_iter().map(|(_, r)| r).collect());
        };

        let mut out: Vec<TranslationResult> = texts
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
            .collect();

        // Small local models (e.g. Qwen3-0.6B) often return the JSON array untouched.
        // Retry those lines one at a time, which the same models handle well.
        let retry = echoed_items_to_retry(texts, &out, target_lang);
        if !retry.is_empty() {
            for (i, res) in self
                .translate_each(texts, &retry, source_lang, target_lang)
                .await?
            {
                out[i] = res;
            }
        }
        Ok(out)
    }
}

/// Maximum concurrent per-line requests when a batch has to be retried line by line.
const PER_LINE_CONCURRENCY: usize = 4;

impl OpenAiCompatTranslator {
    /// Translate `texts[i]` for every `i` in `indices` with single-line requests,
    /// a few at a time. Returns `(index, result)` pairs in `indices` order.
    async fn translate_each(
        &self,
        texts: &[String],
        indices: &[usize],
        source_lang: Option<&str>,
        target_lang: &str,
    ) -> Result<Vec<(usize, TranslationResult)>> {
        use futures_util::{StreamExt, TryStreamExt, stream};
        stream::iter(indices.iter().copied())
            .map(|i| async move {
                self.translate(&texts[i], source_lang, target_lang)
                    .await
                    .map(|r| (i, r))
            })
            .buffered(PER_LINE_CONCURRENCY)
            .try_collect()
            .await
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Script {
    Latin,
    Cyrillic,
    Greek,
    Arabic,
    Hebrew,
    Han,
    Kana,
    Hangul,
    Devanagari,
    Bengali,
    Gurmukhi,
    Gujarati,
    Tamil,
    Telugu,
    Kannada,
    Malayalam,
    Sinhala,
    Thai,
    Lao,
    Myanmar,
    Khmer,
}

/// Script of a letter, or `None` for non-letters and scripts we don't track.
fn script_of(c: char) -> Option<Script> {
    use Script::*;
    if !c.is_alphabetic() {
        return None;
    }
    Some(match c as u32 {
        0x41..=0x5A
        | 0x61..=0x7A
        | 0xC0..=0x24F
        | 0x1E00..=0x1EFF
        | 0x2C60..=0x2C7F
        | 0xA720..=0xA7FF
        | 0xFF21..=0xFF3A
        | 0xFF41..=0xFF5A => Latin,
        0x370..=0x3FF | 0x1F00..=0x1FFF => Greek,
        0x400..=0x52F | 0x1C80..=0x1C8F | 0x2DE0..=0x2DFF | 0xA640..=0xA69F => Cyrillic,
        0x590..=0x5FF | 0xFB1D..=0xFB4F => Hebrew,
        0x600..=0x6FF | 0x750..=0x77F | 0x8A0..=0x8FF | 0xFB50..=0xFDFF | 0xFE70..=0xFEFF => {
            Arabic
        }
        0x900..=0x97F => Devanagari,
        0x980..=0x9FF => Bengali,
        0xA00..=0xA7F => Gurmukhi,
        0xA80..=0xAFF => Gujarati,
        0xB80..=0xBFF => Tamil,
        0xC00..=0xC7F => Telugu,
        0xC80..=0xCFF => Kannada,
        0xD00..=0xD7F => Malayalam,
        0xD80..=0xDFF => Sinhala,
        0xE00..=0xE7F => Thai,
        0xE80..=0xEFF => Lao,
        0x1000..=0x109F => Myanmar,
        0x1780..=0x17FF => Khmer,
        0x1100..=0x11FF | 0x3130..=0x318F | 0xAC00..=0xD7AF => Hangul,
        0x3040..=0x30FF | 0x31F0..=0x31FF | 0xFF66..=0xFF9F => Kana,
        0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x20000..=0x2FFFF => Han,
        _ => return None,
    })
}

/// Scripts a target language is normally written in, or `None` if we don't know it
/// (then no echo is judged a failure, which is the old behaviour).
fn target_scripts(target_lang: &str) -> Option<&'static [Script]> {
    use Script::*;
    Some(match crate::lang::normalize_lang_code(target_lang).as_str() {
        "zh" | "yue" => &[Han],
        "ja" => &[Han, Kana],
        "ko" => &[Hangul, Han],
        "ru" | "uk" | "bg" | "be" | "mk" | "kk" | "ky" | "mn" | "tg" => &[Cyrillic],
        "sr" => &[Cyrillic, Latin],
        "ar" | "fa" | "ur" | "ps" | "ug" => &[Arabic],
        "he" | "yi" => &[Hebrew],
        "el" => &[Greek],
        "hi" | "mr" | "ne" | "sa" => &[Devanagari],
        "bn" | "as" => &[Bengali],
        "pa" => &[Gurmukhi],
        "gu" => &[Gujarati],
        "ta" => &[Tamil],
        "te" => &[Telugu],
        "kn" => &[Kannada],
        "ml" => &[Malayalam],
        "si" => &[Sinhala],
        "th" => &[Thai],
        "lo" => &[Lao],
        "my" => &[Myanmar],
        "km" => &[Khmer],
        "en" | "es" | "fr" | "de" | "it" | "pt" | "id" | "ms" | "vi" | "tl" | "fil" | "tr"
        | "nl" | "pl" | "cs" | "sk" | "hu" | "ro" | "sv" | "no" | "nb" | "nn" | "da" | "fi"
        | "sw" | "hr" | "bs" | "sl" | "ca" | "af" | "et" | "lv" | "lt" | "is" | "ga" | "cy"
        | "eu" | "gl" | "mt" | "sq" | "az" | "uz" | "so" | "ha" | "yo" | "ig" | "zu" | "xh" => {
            &[Latin]
        }
        _ => return None,
    })
}

fn normalized_for_echo(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ").to_lowercase()
}

/// True when `text` is written (at least partly) in a script `target_lang` doesn't use,
/// so handing it back unchanged can't be a correct translation.
///
/// Any letter from a foreign non-Latin script counts (kana in a line for a Chinese target).
/// Latin letters inside a non-Latin target only count when they are at least half the line,
/// because brand names and acronyms ("iOS 设置") are normal there.
fn has_foreign_script(text: &str, target_lang: &str) -> bool {
    let Some(allowed) = target_scripts(target_lang) else {
        return false;
    };
    let mut letters = 0usize;
    let mut foreign_latin = 0usize;
    for script in text.chars().filter_map(script_of) {
        letters += 1;
        if allowed.contains(&script) {
            continue;
        }
        if script == Script::Latin {
            foreign_latin += 1;
        } else {
            return true;
        }
    }
    foreign_latin > 0 && foreign_latin * 2 >= letters
}

/// True when `output` is just `source` handed back although `source` is in a script the
/// target language doesn't use: a failed translation that must not be cached.
pub(crate) fn is_untranslated_echo(source: &str, output: &str, target_lang: &str) -> bool {
    normalized_for_echo(source) == normalized_for_echo(output) && has_foreign_script(source, target_lang)
}

/// Indices of batch items the model returned unchanged that should be retried per line.
///
/// - An unchanged line in a script the target language doesn't use is always retried.
/// - If at least half of the lines came back unchanged (and at least two), the model
///   ignored the instruction, so unchanged same-script phrases (2+ words) are retried too.
///   Single words such as "File" or "OK" are left alone: they are often the same in both
///   languages, and retrying every menu item would waste a request each.
pub(crate) fn echoed_items_to_retry(
    sources: &[String],
    results: &[TranslationResult],
    target_lang: &str,
) -> Vec<usize> {
    let mut with_letters = 0usize;
    let mut echoed = 0usize;
    let mut same_script_phrases = Vec::new();
    let mut retry = Vec::new();
    for (i, (src, res)) in sources.iter().zip(results).enumerate() {
        let letters = src.chars().filter(|c| c.is_alphabetic()).count();
        if letters == 0 {
            continue;
        }
        with_letters += 1;
        if normalized_for_echo(src) != normalized_for_echo(&res.translated_text) {
            continue;
        }
        echoed += 1;
        if has_foreign_script(src, target_lang) {
            retry.push(i);
        } else if letters >= 3 && src.split_whitespace().count() >= 2 {
            same_script_phrases.push(i);
        }
    }
    if echoed >= 2 && echoed * 2 >= with_letters {
        retry.extend(same_script_phrases);
        retry.sort_unstable();
    }
    retry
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

#[cfg(test)]
mod echo_tests {
    use super::is_untranslated_echo;

    #[test]
    fn foreign_script_echo_is_a_failed_translation() {
        assert!(is_untranslated_echo("欢迎来到北京", "欢迎来到北京", "en"));
        assert!(is_untranslated_echo("Привет", " привет ", "en"));
        assert!(is_untranslated_echo("Hello world", "Hello world", "zh"));
    }

    #[test]
    fn scripts_outside_is_script_compatible_are_judged_correctly() {
        // Review finding: Marathi/Thai/etc. were treated as Latin targets.
        assert!(is_untranslated_echo("Hello world", "Hello world", "mr"));
        assert!(!is_untranslated_echo("नमस्ते", "नमस्ते", "mr"));
        assert!(!is_untranslated_echo("สวัสดี", "สวัสดี", "th"));
        // Kana is foreign to Chinese even though the Kanji are not.
        assert!(is_untranslated_echo("東京の天気は晴れです", "東京の天気は晴れです", "zh"));
        assert!(is_untranslated_echo("Click 保存 to continue", "Click 保存 to continue", "zh"));
        // A brand name inside a Chinese line is normal.
        assert!(!is_untranslated_echo("打开 iOS 设置页面", "打开 iOS 设置页面", "zh"));
        // Unknown target: no judgement.
        assert!(!is_untranslated_echo("Hello", "Hello", "xx"));
    }

    fn results(texts: &[&str]) -> Vec<super::TranslationResult> {
        texts
            .iter()
            .map(|t| super::TranslationResult {
                source_text: String::new(),
                translated_text: t.to_string(),
                source_language: None,
                target_language: "en".into(),
                provider: "test".into(),
                cached: false,
            })
            .collect()
    }

    fn owned(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn short_cjk_lines_count_toward_a_fully_echoed_batch() {
        let src = owned(&["你好", "再见", "Bienvenue a Paris."]);
        let out = results(&["你好", "再见", "Bienvenue a Paris."]);
        assert_eq!(super::echoed_items_to_retry(&src, &out, "en"), vec![0, 1, 2]);
    }

    #[test]
    fn correct_batch_with_english_menu_words_is_not_retried() {
        let src = owned(&["File", "Edit", "View", "Help", "欢迎来到北京"]);
        let out = results(&["File", "Edit", "View", "Help", "Welcome to Beijing"]);
        assert!(super::echoed_items_to_retry(&src, &out, "en").is_empty());
    }

    #[test]
    fn same_script_or_real_translation_is_not_an_echo() {
        assert!(!is_untranslated_echo("File", "File", "en"));
        assert!(!is_untranslated_echo("Bonjour", "Bonjour", "fr"));
        assert!(!is_untranslated_echo("欢迎来到北京", "Welcome to Beijing", "en"));
        assert!(!is_untranslated_echo("東京", "東京", "ja"));
    }
}
