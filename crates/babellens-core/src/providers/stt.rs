use std::path::PathBuf;

use async_trait::async_trait;
use base64::Engine as _;
use chrono::Utc;
use reqwest::multipart;
use serde::Deserialize;
use uuid::Uuid;

use crate::audio::encode_wav_i16;
use crate::config::{AppConfig, CustomEndpointConfig, SttBackendKind};
use crate::error::{BabelError, Result};
use crate::models::model_dir;
use crate::providers::{build_headers, build_http_client, join_url};
use crate::types::{AudioChunk, TranscriptSegment};

#[async_trait]
pub trait SttProvider: Send + Sync {
    fn name(&self) -> &str;
    async fn transcribe(
        &self,
        chunk: &AudioChunk,
        language_hint: Option<&str>,
    ) -> Result<TranscriptSegment>;
}

/// OpenAI-compatible `/v1/audio/transcriptions` provider.
/// Works with OpenAI, Groq, local whisper.cpp server, Faster-Whisper, Qwen3-ASR servers, etc.
pub struct OpenAiCompatStt {
    label: String,
    cfg: CustomEndpointConfig,
    client: reqwest::Client,
}

impl OpenAiCompatStt {
    pub fn new(label: impl Into<String>, cfg: CustomEndpointConfig) -> Result<Self> {
        let client = build_http_client(&cfg.base_url, cfg.timeout_secs)?;
        Ok(Self {
            label: label.into(),
            cfg,
            client,
        })
    }
}

#[derive(Deserialize)]
struct OpenAiTranscriptionResp {
    text: String,
    #[serde(default)]
    language: Option<String>,
}

#[async_trait]
impl SttProvider for OpenAiCompatStt {
    fn name(&self) -> &str {
        &self.label
    }

    async fn transcribe(
        &self,
        chunk: &AudioChunk,
        language_hint: Option<&str>,
    ) -> Result<TranscriptSegment> {
        let wav = encode_wav_i16(&chunk.samples, chunk.sample_rate);
        let duration_ms =
            (chunk.samples.len() as u64 * 1000) / chunk.sample_rate.max(1) as u64;

        let file_part = multipart::Part::bytes(wav)
            .file_name("audio.wav")
            .mime_str("audio/wav")
            .map_err(|e| BabelError::Provider {
                provider: self.label.clone(),
                message: e.to_string(),
            })?;

        let mut form = multipart::Form::new()
            .part("file", file_part)
            .text("model", self.cfg.model.clone())
            .text("response_format", "verbose_json");

        if let Some(lang) = language_hint
            && !lang.is_empty()
            && lang != "auto"
        {
            form = form.text("language", lang.to_string());
        }

        let headers = build_headers(&self.cfg.api_key, &self.cfg.extra_headers)?;
        let url = join_url(&self.cfg.base_url, "audio/transcriptions");

        let resp = self
            .client
            .post(&url)
            .headers(headers)
            .multipart(form)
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

        let parsed: OpenAiTranscriptionResp = serde_json::from_str(&body).or_else(|_| {
            // Some minimal custom endpoints return plain text.
            Ok::<_, serde_json::Error>(OpenAiTranscriptionResp {
                text: body.trim().to_string(),
                language: None,
            })
        })?;

        Ok(TranscriptSegment {
            id: Uuid::new_v4(),
            text: parsed.text.trim().to_string(),
            detected_language: parsed.language,
            confidence: None,
            duration_ms,
            provider: self.label.clone(),
            timestamp: Utc::now(),
        })
    }
}

/// Google Gemini multimodal audio transcription provider.
pub struct GeminiStt {
    api_key: String,
    model: String,
    base_url: String,
    client: reqwest::Client,
}

impl GeminiStt {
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
impl SttProvider for GeminiStt {
    fn name(&self) -> &str {
        "gemini-stt"
    }

    async fn transcribe(
        &self,
        chunk: &AudioChunk,
        language_hint: Option<&str>,
    ) -> Result<TranscriptSegment> {
        if self.api_key.trim().is_empty() {
            return Err(BabelError::Config("Gemini API key is empty".into()));
        }
        let wav = encode_wav_i16(&chunk.samples, chunk.sample_rate);
        let duration_ms =
            (chunk.samples.len() as u64 * 1000) / chunk.sample_rate.max(1) as u64;
        let b64 = base64::engine::general_purpose::STANDARD.encode(&wav);

        let prompt = match language_hint {
            Some(lang) if !lang.is_empty() && lang != "auto" => format!(
                "Transcribe this audio accurately in language '{lang}'. Output ONLY the verbatim transcript, nothing else."
            ),
            _ => "Transcribe this audio accurately in its original spoken language. Output ONLY the verbatim transcript, nothing else.".to_string(),
        };

        let payload = serde_json::json!({
            "contents": [{
                "parts": [
                    { "text": prompt },
                    { "inline_data": { "mime_type": "audio/wav", "data": b64 } }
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
                provider: "gemini-stt".into(),
                message: format!("HTTP {status}: {body}"),
            });
        }

        let v: serde_json::Value = serde_json::from_str(&body)?;
        let text = v["candidates"][0]["content"]["parts"][0]["text"]
            .as_str()
            .unwrap_or("")
            .trim()
            .to_string();

        Ok(TranscriptSegment {
            id: Uuid::new_v4(),
            text,
            detected_language: language_hint.filter(|&l| l != "auto").map(str::to_string),
            confidence: None,
            duration_ms,
            provider: format!("gemini:{}", self.model),
            timestamp: Utc::now(),
        })
    }
}

/// Local Qwen3-ASR / Whisper provider backed by `sherpa-onnx` when compiled with `local-sherpa`.
/// Keeps the loaded ONNX recognizer warm across utterances so models are loaded once, not per chunk.
pub struct LocalSherpaStt {
    model_id: String,
    model_dir: PathBuf,
    #[cfg(feature = "local-sherpa")]
    recognizer: std::sync::Arc<std::sync::Mutex<Option<sherpa_onnx::OfflineRecognizer>>>,
}

impl LocalSherpaStt {
    pub fn new(model_id: String, model_dir: PathBuf) -> Result<Self> {
        if !model_dir.exists() {
            return Err(BabelError::ModelNotInstalled(model_id));
        }
        Ok(Self {
            model_id,
            model_dir,
            #[cfg(feature = "local-sherpa")]
            recognizer: std::sync::Arc::new(std::sync::Mutex::new(None)),
        })
    }
}

#[async_trait]
impl SttProvider for LocalSherpaStt {
    fn name(&self) -> &str {
        &self.model_id
    }

    async fn transcribe(
        &self,
        chunk: &AudioChunk,
        _language_hint: Option<&str>,
    ) -> Result<TranscriptSegment> {
        #[cfg(feature = "local-sherpa")]
        {
            let dir = self.model_dir.clone();
            let model_id = self.model_id.clone();
            let samples = chunk.samples.clone();
            let sample_rate = chunk.sample_rate;
            let duration_ms = (samples.len() as u64 * 1000) / sample_rate.max(1) as u64;
            let slot = self.recognizer.clone();

            let text = tokio::task::spawn_blocking(move || -> Result<String> {
                use sherpa_onnx::{
                    OfflineQwen3ASRModelConfig, OfflineRecognizer, OfflineRecognizerConfig,
                };
                let mut guard = slot.lock().map_err(|_| BabelError::Provider {
                    provider: model_id.clone(),
                    message: "recognizer mutex poisoned".into(),
                })?;
                if guard.is_none() {
                    let mut cfg = OfflineRecognizerConfig::default();
                    cfg.model_config.num_threads =
                        crate::hardware::recommended_llm_threads() as i32;
                    cfg.model_config.provider = Some("cpu".into());
                    cfg.model_config.qwen3_asr = OfflineQwen3ASRModelConfig {
                        conv_frontend: Some(dir.join("conv_frontend.onnx").to_string_lossy().into()),
                        encoder: Some(dir.join("encoder.int8.onnx").to_string_lossy().into()),
                        decoder: Some(dir.join("decoder.int8.onnx").to_string_lossy().into()),
                        tokenizer: Some(dir.join("tokenizer").to_string_lossy().into()),
                        ..Default::default()
                    };
                    let rec = OfflineRecognizer::create(&cfg).ok_or_else(|| {
                        BabelError::Provider {
                            provider: model_id.clone(),
                            message: format!(
                                "failed to initialize sherpa-onnx Qwen3-ASR recognizer from '{}'",
                                dir.display()
                            ),
                        }
                    })?;
                    *guard = Some(rec);
                }
                let recognizer = guard.as_ref().expect("initialized above");
                let stream = recognizer.create_stream();
                stream.accept_waveform(sample_rate as i32, &samples);
                recognizer.decode(&stream);
                Ok(stream
                    .get_result()
                    .map(|r| r.text.trim().to_string())
                    .unwrap_or_default())
            })
            .await
            .map_err(|e| BabelError::Provider {
                provider: self.model_id.clone(),
                message: format!("inference task failed: {e}"),
            })??;

            return Ok(TranscriptSegment {
                id: Uuid::new_v4(),
                text,
                detected_language: None,
                confidence: None,
                duration_ms,
                provider: format!("local:{}", self.model_id),
                timestamp: Utc::now(),
            });
        }

        #[cfg(not(feature = "local-sherpa"))]
        {
            let _ = (&self.model_dir, chunk);
            Err(BabelError::FeatureDisabled(
                "local-sherpa feature is not enabled; build with `--features local-sherpa` or switch STT backend to Custom/Cloud endpoint".into(),
            ))
        }
    }
}

/// Build the configured STT provider from `AppConfig`.
pub fn build_stt_provider(cfg: &AppConfig) -> Result<Box<dyn SttProvider>> {
    match cfg.stt.backend {
        SttBackendKind::LocalQwen3Asr | SttBackendKind::LocalWhisper => {
            let root = cfg.resolved_models_dir()?;
            let dir = model_dir(&root, &cfg.stt.local_model_id);
            Ok(Box::new(LocalSherpaStt::new(
                cfg.stt.local_model_id.clone(),
                dir,
            )?))
        }
        SttBackendKind::AndroidNativeSpeech => Err(BabelError::FeatureDisabled(
            "Android Native Speech runs directly via Android SpeechRecognizer".into(),
        )),
        SttBackendKind::OpenAi => Ok(Box::new(OpenAiCompatStt::new(
            format!("openai:{}", cfg.stt.openai.model),
            cfg.stt.openai.clone(),
        )?)),
        SttBackendKind::Groq => Ok(Box::new(OpenAiCompatStt::new(
            format!("groq:{}", cfg.stt.groq.model),
            cfg.stt.groq.clone(),
        )?)),
        SttBackendKind::Gemini => Ok(Box::new(GeminiStt::new(
            cfg.stt.gemini_api_key.clone(),
            cfg.stt.gemini_model.clone(),
        )?)),
        SttBackendKind::CustomOpenAiCompat => Ok(Box::new(OpenAiCompatStt::new(
            format!("custom-stt:{}", cfg.stt.custom.model),
            cfg.stt.custom.clone(),
        )?)),
    }
}
