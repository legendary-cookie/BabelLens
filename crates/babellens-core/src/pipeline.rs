use std::collections::VecDeque;
use std::sync::Arc;

use tokio::sync::{RwLock, broadcast};
use uuid::Uuid;

use crate::cache::TranslationCache;
use crate::config::AppConfig;
use crate::error::Result;
use crate::providers::stt::{SttProvider, build_stt_provider};
use crate::providers::translate::{TranslateProvider, build_translate_provider};
use crate::types::{
    AudioChunk, FeedItem, OcrTextBlock, PipelineEvent, PixelRect, VisionFrameResult,
};

const MAX_HISTORY: usize = 500;

/// Central cross-platform pipeline orchestrator.
pub struct Pipeline {
    config: Arc<RwLock<AppConfig>>,
    cache: Arc<TranslationCache>,
    history: Arc<RwLock<VecDeque<FeedItem>>>,
    events_tx: broadcast::Sender<PipelineEvent>,
}

impl Pipeline {
    pub fn new(config: AppConfig) -> Self {
        let (events_tx, _) = broadcast::channel(256);
        Self {
            config: Arc::new(RwLock::new(config)),
            cache: Arc::new(TranslationCache::new(2048)),
            history: Arc::new(RwLock::new(VecDeque::with_capacity(MAX_HISTORY))),
            events_tx,
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<PipelineEvent> {
        self.events_tx.subscribe()
    }

    pub async fn config(&self) -> AppConfig {
        self.config.read().await.clone()
    }

    pub async fn update_config(&self, new_cfg: AppConfig) {
        *self.config.write().await = new_cfg;
        self.cache.clear();
    }

    pub async fn history(&self) -> Vec<FeedItem> {
        self.history.read().await.iter().cloned().collect()
    }

    pub async fn clear_history(&self) {
        self.history.write().await.clear();
    }

    pub fn emit(&self, event: PipelineEvent) {
        let _ = self.events_tx.send(event);
    }

    async fn push_history(&self, item: FeedItem) {
        let mut h = self.history.write().await;
        if h.len() >= MAX_HISTORY {
            h.pop_front();
        }
        h.push_back(item.clone());
        drop(h);
        self.emit(PipelineEvent::FeedItem(item));
    }

    /// Translate text with LRU cache lookup using the currently configured translator.
    pub async fn translate_text(&self, text: &str) -> Result<(String, String, bool)> {
        let cfg = self.config().await;
        let translator = build_translate_provider(&cfg)?;
        self.translate_with(translator.as_ref(), text, &cfg.source_language, &cfg.target_language)
            .await
    }

    pub async fn translate_with(
        &self,
        translator: &dyn TranslateProvider,
        text: &str,
        source_lang: &str,
        target_lang: &str,
    ) -> Result<(String, String, bool)> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Ok((String::new(), translator.name().to_string(), false));
        }

        if let Some(hit) = self
            .cache
            .get(trimmed, source_lang, target_lang, translator.name())
        {
            return Ok((hit, translator.name().to_string(), true));
        }

        let res = translator
            .translate(trimmed, Some(source_lang), target_lang)
            .await?;
        self.cache.put(
            trimmed,
            source_lang,
            target_lang,
            translator.name(),
            res.translated_text.clone(),
        );
        Ok((res.translated_text, res.provider, false))
    }

    /// Run STT (and optional translation) on a 16 kHz mono audio chunk.
    pub async fn process_audio_chunk(&self, chunk: &AudioChunk) -> Result<Option<FeedItem>> {
        let cfg = self.config().await;
        let stt = build_stt_provider(&cfg)?;
        let translator = if cfg.translate.enabled {
            Some(build_translate_provider(&cfg)?)
        } else {
            None
        };
        self.process_audio_chunk_with(stt.as_ref(), translator.as_deref(), chunk, &cfg)
            .await
    }

    pub async fn process_audio_chunk_with(
        &self,
        stt: &dyn SttProvider,
        translator: Option<&dyn TranslateProvider>,
        chunk: &AudioChunk,
        cfg: &AppConfig,
    ) -> Result<Option<FeedItem>> {
        let seg = stt
            .transcribe(chunk, Some(cfg.source_language.as_str()))
            .await?;
        if seg.text.trim().is_empty() {
            return Ok(None);
        }

        let (translation, translate_provider) = if let Some(tr) = translator {
            let src = seg
                .detected_language
                .as_deref()
                .unwrap_or(cfg.source_language.as_str());
            let (translated, prov, _) = self
                .translate_with(tr, &seg.text, src, &cfg.target_language)
                .await?;
            (Some(translated), Some(prov))
        } else {
            (None, None)
        };

        let subtitle_text = translation
            .clone()
            .unwrap_or_else(|| seg.text.clone());

        let item = FeedItem::Speech {
            id: seg.id,
            transcript: seg.text,
            translation,
            source_language: seg.detected_language,
            target_language: cfg.target_language.clone(),
            stt_provider: seg.provider,
            translate_provider,
            timestamp: seg.timestamp,
        };

        self.push_history(item.clone()).await;
        self.emit(PipelineEvent::OverlayUpdate {
            blocks: Vec::new(),
            subtitle: Some(subtitle_text),
            target_rect: None,
        });

        Ok(Some(item))
    }

    /// Translate OCR blocks from native OS OCR (Windows.Media.Ocr / Android ML Kit) and emit overlay + feed events.
    pub async fn process_ocr_blocks(
        &self,
        mut blocks: Vec<OcrTextBlock>,
        frame_width: u32,
        frame_height: u32,
        ocr_provider: &str,
        target_rect: Option<PixelRect>,
    ) -> Result<Option<FeedItem>> {
        if blocks.is_empty() {
            return Ok(None);
        }
        let cfg = self.config().await;
        let translator = if cfg.translate.enabled {
            Some(build_translate_provider(&cfg)?)
        } else {
            None
        };

        let mut translate_provider_name = None;
        if let Some(tr) = translator.as_deref() {
            for block in &mut blocks {
                if block.text.trim().is_empty() {
                    continue;
                }
                let (translated, prov, _) = self
                    .translate_with(tr, &block.text, &cfg.source_language, &cfg.target_language)
                    .await?;
                block.translated_text = Some(translated);
                translate_provider_name = Some(prov);
            }
        }

        let full_text = blocks
            .iter()
            .map(|b| b.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let translated_full_text = if cfg.translate.enabled {
            Some(
                blocks
                    .iter()
                    .filter_map(|b| b.translated_text.as_deref())
                    .collect::<Vec<_>>()
                    .join("\n"),
            )
        } else {
            None
        };

        let result = VisionFrameResult {
            id: Uuid::new_v4(),
            blocks: blocks.clone(),
            full_text,
            translated_full_text: translated_full_text.clone(),
            frame_width,
            frame_height,
            provider: ocr_provider.to_string(),
            timestamp: chrono::Utc::now(),
        };

        let item = FeedItem::Vision {
            id: result.id,
            result,
            target_language: cfg.target_language.clone(),
            translate_provider: translate_provider_name,
        };

        self.push_history(item.clone()).await;
        self.emit(PipelineEvent::OverlayUpdate {
            blocks,
            subtitle: translated_full_text,
            target_rect,
        });

        Ok(Some(item))
    }

    /// Record and emit a VisionFrameResult produced directly by a Vision LLM (which already translated it).
    pub async fn publish_vlm_result(
        &self,
        result: VisionFrameResult,
        target_rect: Option<PixelRect>,
    ) -> FeedItem {
        let cfg = self.config().await;
        let blocks = result.blocks.clone();
        let subtitle = result.translated_full_text.clone();
        let item = FeedItem::Vision {
            id: result.id,
            result,
            target_language: cfg.target_language,
            translate_provider: None,
        };
        self.push_history(item.clone()).await;
        self.emit(PipelineEvent::OverlayUpdate {
            blocks,
            subtitle,
            target_rect,
        });
        item
    }
}
