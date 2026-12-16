use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use tokio::sync::{RwLock, broadcast};
use uuid::Uuid;

use crate::cache::TranslationCache;
use crate::config::AppConfig;
use crate::error::Result;
use crate::providers::stt::{SttProvider, build_stt_provider};
use crate::providers::translate::{TranslateProvider, build_translate_provider, is_untranslated_echo};
use crate::types::{
    AudioChunk, FeedItem, LatencyMetrics, OcrTextBlock, PipelineEvent, PixelRect, SpeakerRole,
    VisionFrameResult,
};

const MAX_HISTORY: usize = 500;

/// Central cross-platform pipeline orchestrator with warm provider caching,
/// batched OCR translation, LRU deduplication, and per-stage latency telemetry.
pub struct Pipeline {
    config: Arc<RwLock<AppConfig>>,
    cache: Arc<TranslationCache>,
    history: Arc<RwLock<VecDeque<FeedItem>>>,
    events_tx: broadcast::Sender<PipelineEvent>,
    /// Warm cached providers paired with config generation to prevent stale-config races.
    config_gen: AtomicU64,
    cached_stt: RwLock<Option<(u64, Arc<dyn SttProvider>)>>,
    cached_translate: RwLock<Option<(u64, Arc<dyn TranslateProvider>)>>,
}

impl Pipeline {
    pub fn new(config: AppConfig) -> Self {
        let (events_tx, _) = broadcast::channel(256);
        Self {
            config: Arc::new(RwLock::new(config)),
            cache: Arc::new(TranslationCache::new(4096)),
            history: Arc::new(RwLock::new(VecDeque::with_capacity(MAX_HISTORY))),
            events_tx,
            config_gen: AtomicU64::new(0),
            cached_stt: RwLock::new(None),
            cached_translate: RwLock::new(None),
        }
    }

    pub fn subscribe(&self) -> broadcast::Receiver<PipelineEvent> {
        self.events_tx.subscribe()
    }

    pub async fn config(&self) -> AppConfig {
        self.config.read().await.clone()
    }

    pub async fn update_config(&self, new_cfg: AppConfig) {
        self.config_gen.fetch_add(1, Ordering::SeqCst);
        *self.config.write().await = new_cfg;
        *self.cached_stt.write().await = None;
        *self.cached_translate.write().await = None;
        self.cache.clear();
    }

    pub async fn history(&self) -> Vec<FeedItem> {
        self.history.read().await.iter().cloned().collect()
    }

    pub async fn clear_history(&self) {
        self.clear_history_scope(None).await;
    }

    pub async fn clear_history_scope(&self, scope: Option<&str>) {
        let mut h = self.history.write().await;
        match scope {
            None | Some("all") => h.clear(),
            Some("listen") => h.retain(|item| {
                !matches!(
                    item,
                    FeedItem::Speech {
                        speaker: SpeakerRole::Unknown,
                        ..
                    }
                )
            }),
            Some("conversation") => h.retain(|item| {
                !matches!(
                    item,
                    FeedItem::Speech {
                        speaker: SpeakerRole::Person1 | SpeakerRole::Person2,
                        ..
                    }
                )
            }),
            Some("vision") => h.retain(|item| !matches!(item, FeedItem::Vision { .. })),
            Some(_) => h.clear(),
        }
    }

    pub fn emit(&self, event: PipelineEvent) {
        let _ = self.events_tx.send(event);
    }

    async fn get_stt_provider(&self, cfg: &AppConfig) -> Result<Arc<dyn SttProvider>> {
        let gen_now = self.config_gen.load(Ordering::SeqCst);
        if let Some((g, p)) = self.cached_stt.read().await.as_ref()
            && *g == gen_now
        {
            return Ok(p.clone());
        }
        let built: Arc<dyn SttProvider> = Arc::from(build_stt_provider(cfg)?);
        let mut guard = self.cached_stt.write().await;
        if self.config_gen.load(Ordering::SeqCst) == gen_now {
            *guard = Some((gen_now, built.clone()));
        }
        Ok(built)
    }

    async fn get_translate_provider(&self, cfg: &AppConfig) -> Result<Arc<dyn TranslateProvider>> {
        let gen_now = self.config_gen.load(Ordering::SeqCst);
        if let Some((g, p)) = self.cached_translate.read().await.as_ref()
            && *g == gen_now
        {
            return Ok(p.clone());
        }
        let built: Arc<dyn TranslateProvider> = Arc::from(build_translate_provider(cfg)?);
        let mut guard = self.cached_translate.write().await;
        if self.config_gen.load(Ordering::SeqCst) == gen_now {
            *guard = Some((gen_now, built.clone()));
        }
        Ok(built)
    }

    async fn push_history(&self, item: FeedItem) {
        let mut h = self.history.write().await;
        if h.len() >= MAX_HISTORY {
            h.pop_front();
        }
        h.push_back(item.clone());
        drop(h);
        self.emit(PipelineEvent::FeedItem { item: Box::new(item) });
    }

    /// Translate text with LRU cache lookup using the warm cached translator.
    pub async fn translate_text(&self, text: &str) -> Result<(String, String, bool)> {
        let cfg = self.config().await;
        let translator = self.get_translate_provider(&cfg).await?;
        self.translate_with(
            translator.as_ref(),
            text,
            &cfg.source_language,
            &cfg.target_language,
        )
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
        if trimmed.is_empty() || !needs_translation(trimmed) {
            return Ok((trimmed.to_string(), translator.name().to_string(), true));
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
        if !is_untranslated_echo(trimmed, &res.translated_text, target_lang) {
            self.cache.put(
                trimmed,
                source_lang,
                target_lang,
                translator.name(),
                res.translated_text.clone(),
            );
        }
        Ok((res.translated_text, res.provider, false))
    }

    /// Run STT (and optional translation) on a 16 kHz mono audio chunk using warm cached providers.
    pub async fn process_audio_chunk(&self, chunk: &AudioChunk) -> Result<Option<FeedItem>> {
        self.process_speaker_audio_chunk(chunk, SpeakerRole::Unknown)
            .await
    }

    /// Run STT + two-way directional translation for a specific identified speaker (`Person1` or `Person2`).
    pub async fn process_speaker_audio_chunk(
        &self,
        chunk: &AudioChunk,
        speaker: SpeakerRole,
    ) -> Result<Option<FeedItem>> {
        let cfg = self.config().await;
        let stt = self.get_stt_provider(&cfg).await?;
        let translator = if cfg.translate.enabled {
            Some(self.get_translate_provider(&cfg).await?)
        } else {
            None
        };
        self.process_audio_chunk_with(stt.as_ref(), translator.as_deref(), chunk, &cfg, speaker)
            .await
    }

    /// Translate a manual conversation turn typed by Person 1 or Person 2 and append to the live feed.
    pub async fn process_conversation_text(
        &self,
        speaker: SpeakerRole,
        text: &str,
        pre_translated: Option<String>,
    ) -> Result<Option<FeedItem>> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Ok(None);
        }
        let cfg = self.config().await;
        let (speaker_label, src_lang, dst_lang) = resolve_speaker_routing(&cfg, speaker);
        let t_tr = Instant::now();
        let (translation, translate_provider, cached) = if let Some(pre) = pre_translated {
            (Some(pre), Some("android-mlkit".to_string()), false)
        } else if cfg.translate.enabled
            && cfg.translate.backend != crate::config::TranslateBackendKind::AndroidMlKit
        {
            let tr = self.get_translate_provider(&cfg).await?;
            let (out, prov, hit) = self
                .translate_with(tr.as_ref(), trimmed, &src_lang, &dst_lang)
                .await?;
            (Some(out), Some(prov), hit)
        } else {
            (None, None, false)
        };
        let translate_ms = t_tr.elapsed().as_millis() as u64;
        let subtitle_text = format!(
            "{}: {}",
            speaker_label,
            translation.as_deref().unwrap_or(trimmed)
        );
        let has_translation = translate_provider.is_some();
        let item = FeedItem::Speech {
            id: Uuid::new_v4(),
            speaker,
            speaker_label,
            transcript: trimmed.to_string(),
            translation,
            source_language: Some(crate::lang::language_display_name(&src_lang)),
            target_language: dst_lang,
            stt_provider: "manual".into(),
            translate_provider,
            latency: LatencyMetrics {
                capture_ms: 0,
                inference_ms: 0,
                translate_ms,
                total_ms: translate_ms,
                cache_hits: usize::from(cached),
                translated_count: usize::from(has_translation && !cached),
            },
            timestamp: chrono::Utc::now(),
        };
        self.push_history(item.clone()).await;
        self.emit(PipelineEvent::OverlayUpdate {
            blocks: Vec::new(),
            subtitle: Some(subtitle_text),
            target_rect: None,
        });
        Ok(Some(item))
    }

    /// Process a transcript produced externally (e.g. Android native SpeechRecognizer)
    /// with language detection, optional auto-speaker routing, optional pre-translated text (Android ML Kit),
    /// and non-fatal translation fallback.
    pub async fn process_external_transcript(
        &self,
        text: &str,
        conversation_mode: bool,
        provider_name: &str,
        pre_translated: Option<String>,
        pre_translate_provider: Option<String>,
    ) -> Result<Option<FeedItem>> {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Ok(None);
        }
        let cfg = self.config().await;
        let explicit_src = if conversation_mode {
            if !cfg.conversation.auto_detect_speaker {
                let active_src = resolve_speaker_routing(&cfg, cfg.conversation.active_speaker).1;
                if !active_src.is_empty() && active_src != "auto" {
                    Some(crate::lang::normalize_lang_code(&active_src))
                } else {
                    None
                }
            } else {
                None
            }
        } else if !cfg.source_language.is_empty() && cfg.source_language != "auto" {
            Some(crate::lang::normalize_lang_code(&cfg.source_language))
        } else {
            None
        };
        let detected_code = if let Some(ref forced) = explicit_src {
            Some(forced.clone())
        } else {
            crate::lang::detect_language(trimmed).map(|d| d.code.to_string())
        };
        let detected_display = detected_code
            .as_deref()
            .map(crate::lang::language_display_name);

        let speaker = if conversation_mode {
            if cfg.conversation.auto_detect_speaker {
                let p1_code = crate::lang::normalize_lang_code(&cfg.conversation.person1_language);
                let p2_code = crate::lang::normalize_lang_code(&cfg.conversation.person2_language);
                match detected_code.as_deref() {
                    Some(c) if c == p2_code && p2_code != p1_code => SpeakerRole::Person2,
                    Some(c) if c == p1_code => SpeakerRole::Person1,
                    _ => cfg.conversation.active_speaker,
                }
            } else {
                cfg.conversation.active_speaker
            }
        } else {
            SpeakerRole::Unknown
        };

        let (speaker_label, src_hint, target_lang) = resolve_speaker_routing(&cfg, speaker);
        let t_tr = Instant::now();
        let mut cache_hits = 0usize;
        let (translation, translate_provider) = if let Some(pre) = pre_translated {
            (
                Some(pre),
                pre_translate_provider.or_else(|| Some("android-mlkit".to_string())),
            )
        } else if cfg.translate.enabled
            && cfg.translate.backend != crate::config::TranslateBackendKind::AndroidMlKit
        {
            match self.get_translate_provider(&cfg).await {
                Ok(tr) => {
                    let src = explicit_src
                        .as_deref()
                        .or(detected_code.as_deref())
                        .unwrap_or(src_hint.as_str());
                    match self.translate_with(tr.as_ref(), trimmed, src, &target_lang).await {
                        Ok((translated, prov, cached)) => {
                            if cached {
                                cache_hits = 1;
                            }
                            (Some(translated), Some(prov))
                        }
                        Err(e) => {
                            self.emit(PipelineEvent::Warning {
                                message: format!("Translation unavailable: {e}"),
                            });
                            (None, None)
                        }
                    }
                }
                Err(e) => {
                    self.emit(PipelineEvent::Warning {
                        message: format!("Translation unavailable: {e}"),
                    });
                    (None, None)
                }
            }
        } else {
            (None, None)
        };
        let translate_ms = t_tr.elapsed().as_millis() as u64;

        let subtitle_text = match speaker {
            SpeakerRole::Unknown => translation.clone().unwrap_or_else(|| trimmed.to_string()),
            _ => format!(
                "{}: {}",
                speaker_label,
                translation.as_deref().unwrap_or(trimmed)
            ),
        };

        let has_translation = translate_provider.is_some();
        let item = FeedItem::Speech {
            id: Uuid::new_v4(),
            speaker,
            speaker_label,
            transcript: trimmed.to_string(),
            translation,
            source_language: detected_display,
            target_language: target_lang,
            stt_provider: provider_name.to_string(),
            translate_provider,
            latency: LatencyMetrics {
                capture_ms: 0,
                inference_ms: 0,
                translate_ms,
                total_ms: translate_ms,
                cache_hits,
                translated_count: usize::from(has_translation),
            },
            timestamp: chrono::Utc::now(),
        };

        self.push_history(item.clone()).await;
        self.emit(PipelineEvent::OverlayUpdate {
            blocks: Vec::new(),
            subtitle: Some(subtitle_text),
            target_rect: None,
        });
        Ok(Some(item))
    }

    /// Run STT with auto language detection and AUTOMATICALLY identify whether Person 1 or Person 2
    /// spoke by matching the detected language against `person1_language` and `person2_language`.
    pub async fn process_auto_conversation_chunk(
        &self,
        chunk: &AudioChunk,
    ) -> Result<Option<FeedItem>> {
        let cfg = self.config().await;
        let stt = self.get_stt_provider(&cfg).await?;
        let translator = if cfg.translate.enabled {
            Some(self.get_translate_provider(&cfg).await?)
        } else {
            None
        };

        let t_start = Instant::now();
        let t_stt = Instant::now();
        let seg = stt.transcribe(chunk, Some("auto")).await?;
        let inference_ms = t_stt.elapsed().as_millis() as u64;
        if seg.text.trim().is_empty() {
            return Ok(None);
        }

        let detected_code = seg
            .detected_language
            .as_deref()
            .map(crate::lang::normalize_lang_code)
            .filter(|code| crate::lang::is_script_compatible(code, &seg.text))
            .or_else(|| crate::lang::detect_language(&seg.text).map(|d| d.code.to_string()));

        let p1_code = crate::lang::normalize_lang_code(&cfg.conversation.person1_language);
        let p2_code = crate::lang::normalize_lang_code(&cfg.conversation.person2_language);

        let speaker = match detected_code.as_deref() {
            Some(c) if c == p2_code && p2_code != p1_code => SpeakerRole::Person2,
            Some(c) if c == p1_code => SpeakerRole::Person1,
            _ => cfg.conversation.active_speaker,
        };

        let (speaker_label, _, target_lang) = resolve_speaker_routing(&cfg, speaker);
        let detected_display = detected_code
            .as_deref()
            .map(crate::lang::language_display_name);

        let t_tr = Instant::now();
        let mut cache_hits = 0usize;
        let (translation, translate_provider) = if let Some(tr) = translator.as_deref() {
            let src = detected_code.as_deref().unwrap_or("auto");
            match self.translate_with(tr, &seg.text, src, &target_lang).await {
                Ok((translated, prov, cached)) => {
                    if cached {
                        cache_hits = 1;
                    }
                    (Some(translated), Some(prov))
                }
                Err(e) => {
                    self.emit(PipelineEvent::Warning {
                        message: format!("Translation unavailable: {e}"),
                    });
                    (None, None)
                }
            }
        } else {
            (None, None)
        };
        let translate_ms = t_tr.elapsed().as_millis() as u64;

        let subtitle_text = format!(
            "{}: {}",
            speaker_label,
            translation.as_deref().unwrap_or(&seg.text)
        );

        let has_translation = translate_provider.is_some();
        let item = FeedItem::Speech {
            id: seg.id,
            speaker,
            speaker_label,
            transcript: seg.text,
            translation,
            source_language: detected_display,
            target_language: target_lang,
            stt_provider: seg.provider,
            translate_provider,
            latency: LatencyMetrics {
                capture_ms: 0,
                inference_ms,
                translate_ms,
                total_ms: t_start.elapsed().as_millis() as u64,
                cache_hits,
                translated_count: usize::from(has_translation),
            },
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

    pub async fn process_audio_chunk_with(
        &self,
        stt: &dyn SttProvider,
        translator: Option<&dyn TranslateProvider>,
        chunk: &AudioChunk,
        cfg: &AppConfig,
        speaker: SpeakerRole,
    ) -> Result<Option<FeedItem>> {
        let (speaker_label, src_hint, target_lang) = resolve_speaker_routing(cfg, speaker);
        let t_start = Instant::now();
        let t_stt = Instant::now();
        let seg = stt.transcribe(chunk, Some(src_hint.as_str())).await?;
        let inference_ms = t_stt.elapsed().as_millis() as u64;
        if seg.text.trim().is_empty() {
            return Ok(None);
        }

        // Respect the user's explicitly selected source language; ONLY run Auto Detect when source is "auto"!
        let explicit_src = if !src_hint.is_empty() && src_hint != "auto" {
            Some(crate::lang::normalize_lang_code(&src_hint))
        } else {
            None
        };
        let detected_code = if let Some(ref forced) = explicit_src {
            Some(forced.clone())
        } else {
            seg.detected_language
                .as_deref()
                .map(crate::lang::normalize_lang_code)
                .filter(|code| crate::lang::is_script_compatible(code, &seg.text))
                .or_else(|| crate::lang::detect_language(&seg.text).map(|d| d.code.to_string()))
        };
        let detected_display = detected_code
            .as_deref()
            .map(crate::lang::language_display_name);

        let t_tr = Instant::now();
        let mut cache_hits = 0usize;
        let (translation, translate_provider) = if let Some(tr) = translator {
            let src = explicit_src
                .as_deref()
                .or(detected_code.as_deref())
                .unwrap_or("auto");
            match self.translate_with(tr, &seg.text, src, &target_lang).await {
                Ok((translated, prov, cached)) => {
                    if cached {
                        cache_hits = 1;
                    }
                    (Some(translated), Some(prov))
                }
                Err(e) => {
                    self.emit(PipelineEvent::Warning {
                        message: format!("Translation unavailable: {e}"),
                    });
                    (None, None)
                }
            }
        } else {
            (None, None)
        };
        let translate_ms = t_tr.elapsed().as_millis() as u64;

        let subtitle_text = match speaker {
            SpeakerRole::Unknown => translation.clone().unwrap_or_else(|| seg.text.clone()),
            _ => format!(
                "{}: {}",
                speaker_label,
                translation.as_deref().unwrap_or(&seg.text)
            ),
        };

        let has_translation = translate_provider.is_some();
        let item = FeedItem::Speech {
            id: seg.id,
            speaker,
            speaker_label,
            transcript: seg.text,
            translation,
            source_language: detected_display,
            target_language: target_lang,
            stt_provider: seg.provider,
            translate_provider,
            latency: LatencyMetrics {
                capture_ms: 0,
                inference_ms,
                translate_ms,
                total_ms: t_start.elapsed().as_millis() as u64,
                cache_hits,
                translated_count: usize::from(has_translation),
            },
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

    /// Translate OCR blocks in a SINGLE batched request (skipping cached & non-translatable lines),
    /// recording exact capture + OCR + translation latency.
    #[allow(clippy::too_many_arguments)]
    pub async fn process_ocr_blocks(
        &self,
        blocks: Vec<OcrTextBlock>,
        frame_width: u32,
        frame_height: u32,
        ocr_provider: &str,
        target_rect: Option<PixelRect>,
        capture_ms: u64,
        ocr_ms: u64,
        pre_translated_texts: Option<Vec<String>>,
    ) -> Result<Option<FeedItem>> {
        self.process_ocr_blocks_from(
            None,
            blocks,
            frame_width,
            frame_height,
            ocr_provider,
            target_rect,
            capture_ms,
            ocr_ms,
            pre_translated_texts,
        )
        .await
    }

    /// Same as [`Self::process_ocr_blocks`], tagging the result with the capture target's name.
    #[allow(clippy::too_many_arguments)]
    pub async fn process_ocr_blocks_from(
        &self,
        source_label: Option<String>,
        mut blocks: Vec<OcrTextBlock>,
        frame_width: u32,
        frame_height: u32,
        ocr_provider: &str,
        target_rect: Option<PixelRect>,
        capture_ms: u64,
        ocr_ms: u64,
        pre_translated_texts: Option<Vec<String>>,
    ) -> Result<Option<FeedItem>> {
        // Drop window-chrome noise (icons read as "X", "□", "+3", "|") before showing or translating.
        // Keep pre-translated texts aligned with their blocks.
        let pre_translated_texts = match pre_translated_texts {
            Some(texts) if texts.len() == blocks.len() => {
                let (kept, kept_texts): (Vec<_>, Vec<_>) = blocks
                    .into_iter()
                    .zip(texts)
                    .filter(|(b, _)| is_meaningful_ocr_line(&b.text))
                    .unzip();
                blocks = kept;
                Some(kept_texts)
            }
            // Lengths differ: filtering would shift texts onto the wrong blocks, so keep all.
            Some(texts) => Some(texts),
            None => {
                blocks.retain(|b| is_meaningful_ocr_line(&b.text));
                None
            }
        };
        if blocks.is_empty() {
            return Ok(None);
        }
        let cfg = self.config().await;

        let t_tr = Instant::now();
        let mut cache_hits = 0usize;
        let mut translated_count = 0usize;
        let mut translate_provider_name = None;

        if let Some(pre_texts) = pre_translated_texts {
            for (block, translated) in blocks.iter_mut().zip(pre_texts.into_iter()) {
                block.translated_text = Some(translated);
                translated_count += 1;
            }
            if translated_count > 0 {
                translate_provider_name = Some("android-mlkit".to_string());
            }
        } else if cfg.translate.enabled
            && cfg.translate.backend != crate::config::TranslateBackendKind::AndroidMlKit
        {
            match self.get_translate_provider(&cfg).await {
                Ok(tr) => {
                    let prov_name = tr.name();

                    // 1. Resolve cached & non-translatable blocks immediately; collect unique misses.
                    let mut misses_order: Vec<String> = Vec::new();
                    let mut misses_map: HashMap<String, Vec<usize>> = HashMap::new();

                    for (idx, block) in blocks.iter_mut().enumerate() {
                        let trimmed = block.text.trim();
                        if trimmed.is_empty() || !needs_translation(trimmed) {
                            block.translated_text = Some(trimmed.to_string());
                            cache_hits += 1;
                            continue;
                        }
                        if let Some(hit) = self.cache.get(
                            trimmed,
                            &cfg.source_language,
                            &cfg.target_language,
                            prov_name,
                        ) {
                            block.translated_text = Some(hit);
                            cache_hits += 1;
                        } else {
                            misses_map
                                .entry(trimmed.to_string())
                                .or_insert_with(|| {
                                    misses_order.push(trimmed.to_string());
                                    Vec::new()
                                })
                                .push(idx);
                        }
                    }

                    // 2. Send ALL unique cache misses in ONE single batch request!
                    if !misses_order.is_empty() {
                        match tr
                            .translate_batch(
                                &misses_order,
                                Some(&cfg.source_language),
                                &cfg.target_language,
                            )
                            .await
                        {
                            Ok(batch_results) if batch_results.len() == misses_order.len() => {
                                translated_count = misses_order.len();
                                for (src, res) in misses_order.iter().zip(batch_results) {
                                    // Never cache a failed (echoed) translation, or it sticks.
                                    if !is_untranslated_echo(
                                        src,
                                        &res.translated_text,
                                        &cfg.target_language,
                                    ) {
                                        self.cache.put(
                                            src,
                                            &cfg.source_language,
                                            &cfg.target_language,
                                            prov_name,
                                            res.translated_text.clone(),
                                        );
                                    }
                                    if let Some(indices) = misses_map.get(src) {
                                        for &i in indices {
                                            blocks[i].translated_text =
                                                Some(res.translated_text.clone());
                                        }
                                    }
                                }
                            }
                            Ok(_) => {
                                // Provider returned a short/mismatched array; fall back safely per-line.
                                for src in &misses_order {
                                    match self
                                        .translate_with(
                                            tr.as_ref(),
                                            src,
                                            &cfg.source_language,
                                            &cfg.target_language,
                                        )
                                        .await
                                    {
                                        Ok((translated, _, _)) => {
                                            translated_count += 1;
                                            if let Some(indices) = misses_map.get(src) {
                                                for &i in indices {
                                                    blocks[i].translated_text =
                                                        Some(translated.clone());
                                                }
                                            }
                                        }
                                        Err(e) => {
                                            self.emit(PipelineEvent::Warning {
                                                message: format!("Translation unavailable: {e}"),
                                            });
                                        }
                                    }
                                }
                            }
                            Err(e) => {
                                self.emit(PipelineEvent::Warning {
                                    message: format!("Translation unavailable: {e}"),
                                });
                            }
                        }
                    }

                    if cache_hits > 0 || translated_count > 0 {
                        translate_provider_name = Some(prov_name.to_string());
                    }
                }
                Err(e) => {
                    self.emit(PipelineEvent::Warning {
                        message: format!("Translation unavailable: {e}"),
                    });
                }
            }
        }
        let translate_ms = t_tr.elapsed().as_millis() as u64;

        let full_text = blocks
            .iter()
            .map(|b| b.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let translated_lines: Vec<&str> = blocks
            .iter()
            .filter_map(|b| b.translated_text.as_deref())
            .collect();
        let translated_full_text = if translated_lines.is_empty() {
            None
        } else {
            Some(translated_lines.join("\n"))
        };

        let result = VisionFrameResult {
            id: Uuid::new_v4(),
            blocks: blocks.clone(),
            full_text,
            translated_full_text: translated_full_text.clone(),
            frame_width,
            frame_height,
            provider: ocr_provider.to_string(),
            latency: LatencyMetrics {
                capture_ms,
                inference_ms: ocr_ms,
                translate_ms,
                total_ms: capture_ms + ocr_ms + translate_ms,
                cache_hits,
                translated_count,
            },
            timestamp: chrono::Utc::now(),
            source_label,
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

    /// Record and emit a VisionFrameResult produced directly by a Vision LLM.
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

fn resolve_speaker_routing(cfg: &AppConfig, speaker: SpeakerRole) -> (String, String, String) {
    match speaker {
        SpeakerRole::Person1 => (
            cfg.conversation.person1_name.clone(),
            cfg.conversation.person1_language.clone(),
            cfg.conversation.person2_language.clone(),
        ),
        SpeakerRole::Person2 => (
            cfg.conversation.person2_name.clone(),
            cfg.conversation.person2_language.clone(),
            cfg.conversation.person1_language.clone(),
        ),
        SpeakerRole::Unknown => (
            "Audio".to_string(),
            cfg.source_language.clone(),
            cfg.target_language.clone(),
        ),
    }
}

/// Skip pure numbers, timestamps, and punctuation (e.g. "12:45", "100%", "---") to save LLM/API calls.
pub fn needs_translation(text: &str) -> bool {
    text.chars().any(|c| c.is_alphabetic())
}

/// An OCR line worth showing: at least two letters/digits, or any non-ASCII letter
/// (a single CJK character like "出" is meaningful; a lone "X" or "+3" is UI chrome).
pub fn is_meaningful_ocr_line(text: &str) -> bool {
    let t = text.trim();
    t.chars().any(|c| c.is_alphabetic() && !c.is_ascii())
        || t.chars().filter(|c| c.is_alphanumeric()).count() >= 2
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::TranslateBackendKind;
    use crate::types::NormalizedRect;

    fn sample_block(text: &str) -> OcrTextBlock {
        OcrTextBlock {
            text: text.to_string(),
            translated_text: None,
            bounds: NormalizedRect {
                x: 0.1,
                y: 0.2,
                width: 0.3,
                height: 0.05,
            },
            confidence: None,
        }
    }

    #[test]
    fn ocr_chrome_noise_is_dropped_but_real_text_kept() {
        for noise in ["X", "□", "+3", "|", "0", "×", "  l  "] {
            assert!(!is_meaningful_ocr_line(noise), "{noise:?} should be dropped");
        }
        for real in ["出", "OK", "File", "欢迎来到北京", "10:00", "Kak nena?"] {
            assert!(is_meaningful_ocr_line(real), "{real:?} should be kept");
        }
    }

    #[tokio::test]
    async fn manual_source_language_not_overridden_by_whatlang() {
        let mut cfg = AppConfig {
            source_language: "ja".to_string(),
            target_language: "en".to_string(),
            ..Default::default()
        };
        cfg.translate.enabled = false;

        let pipeline = Pipeline::new(cfg);
        let item = pipeline
            .process_external_transcript("Hello", false, "android-speech", None, None)
            .await
            .unwrap()
            .unwrap();

        match item {
            FeedItem::Speech {
                source_language, ..
            } => {
                assert_eq!(source_language.as_deref(), Some("Japanese"));
            }
            other => panic!("expected Speech item, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn auto_source_language_detects_language_properly() {
        let mut cfg = AppConfig {
            source_language: "auto".to_string(),
            target_language: "en".to_string(),
            ..Default::default()
        };
        cfg.translate.enabled = false;

        let pipeline = Pipeline::new(cfg);
        let item = pipeline
            .process_external_transcript(
                "こんにちは、今日はいい天気ですね。",
                false,
                "android-speech",
                None,
                None,
            )
            .await
            .unwrap()
            .unwrap();

        match item {
            FeedItem::Speech {
                source_language, ..
            } => {
                assert_eq!(source_language.as_deref(), Some("Japanese"));
            }
            other => panic!("expected Speech item, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn conversation_manual_speaker_does_not_override_person1_language() {
        let mut cfg = AppConfig::default();
        cfg.conversation.auto_detect_speaker = false;
        cfg.conversation.active_speaker = SpeakerRole::Person1;
        cfg.conversation.person1_language = "ja".to_string();
        cfg.conversation.person2_language = "en".to_string();
        cfg.translate.enabled = false;

        let pipeline = Pipeline::new(cfg);
        let item = pipeline
            .process_external_transcript(
                "Hello from an English sentence",
                true,
                "android-speech",
                None,
                None,
            )
            .await
            .unwrap()
            .unwrap();

        match item {
            FeedItem::Speech {
                speaker,
                source_language,
                target_language,
                ..
            } => {
                assert_eq!(speaker, SpeakerRole::Person1);
                assert_eq!(source_language.as_deref(), Some("Japanese"));
                assert_eq!(target_language, "en");
            }
            other => panic!("expected Speech item, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn android_mlkit_pre_translated_conversation_and_ocr_succeed_without_http() {
        let mut cfg = AppConfig::default();
        cfg.translate.enabled = true;
        cfg.translate.backend = TranslateBackendKind::AndroidMlKit;
        cfg.conversation.person1_language = "en".to_string();
        cfg.conversation.person2_language = "ja".to_string();

        let pipeline = Pipeline::new(cfg);

        // 1. Conversation text with Android ML Kit pre-translated string
        let conv_item = pipeline
            .process_conversation_text(
                SpeakerRole::Person1,
                "Good morning",
                Some("おはようございます".to_string()),
            )
            .await
            .expect("conversation text with pre_translated should succeed")
            .expect("should emit speech item");

        match conv_item {
            FeedItem::Speech {
                translation,
                source_language,
                translate_provider,
                latency,
                ..
            } => {
                assert_eq!(translation.as_deref(), Some("おはようございます"));
                assert_eq!(source_language.as_deref(), Some("English"));
                assert_eq!(translate_provider.as_deref(), Some("android-mlkit"));
                assert_eq!(latency.translated_count, 1);
            }
            other => panic!("expected Speech item, got {other:?}"),
        }

        // 2. OCR blocks with Android ML Kit pre-translated texts
        let blocks = vec![sample_block("設定"), sample_block("終了")];
        let ocr_item = pipeline
            .process_ocr_blocks(
                blocks,
                1080,
                1920,
                "android-mlkit",
                None,
                5,
                12,
                Some(vec!["Settings".to_string(), "Exit".to_string()]),
            )
            .await
            .expect("OCR blocks with pre_translated_texts should succeed")
            .expect("should emit vision item");

        match ocr_item {
            FeedItem::Vision {
                result,
                translate_provider,
                ..
            } => {
                assert_eq!(result.blocks[0].translated_text.as_deref(), Some("Settings"));
                assert_eq!(result.blocks[1].translated_text.as_deref(), Some("Exit"));
                assert_eq!(
                    result.translated_full_text.as_deref(),
                    Some("Settings\nExit")
                );
                assert_eq!(translate_provider.as_deref(), Some("android-mlkit"));
                assert_eq!(result.latency.translated_count, 2);
            }
            other => panic!("expected Vision item, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn process_ocr_blocks_is_non_fatal_on_translation_failure() {
        let mut cfg = AppConfig::default();
        cfg.translate.enabled = true;
        // Missing API key causes build_translate_provider to fail cleanly without network.
        cfg.translate.backend = TranslateBackendKind::DeepL;
        cfg.translate.deepl_api_key.clear();

        let pipeline = Pipeline::new(cfg);
        let mut rx = pipeline.subscribe();

        let blocks = vec![sample_block("こんにちは")];
        let item = pipeline
            .process_ocr_blocks(blocks, 1280, 720, "windows-ocr", None, 4, 8, None)
            .await
            .expect("OCR should remain non-fatal when translation fails")
            .expect("should still emit vision item");

        match item {
            FeedItem::Vision {
                result,
                translate_provider,
                ..
            } => {
                assert_eq!(result.blocks.len(), 1);
                assert_eq!(result.blocks[0].text, "こんにちは");
                assert!(result.blocks[0].translated_text.is_none());
                assert!(result.translated_full_text.is_none());
                assert!(translate_provider.is_none());
            }
            other => panic!("expected Vision item, got {other:?}"),
        }

        let mut saw_warning = false;
        while let Ok(evt) = rx.try_recv() {
            if matches!(evt, PipelineEvent::Warning { .. }) {
                saw_warning = true;
                break;
            }
        }
        assert!(
            saw_warning,
            "expected PipelineEvent::Warning on translation failure"
        );
    }

    struct StubStt {
        text: String,
        detected_language: Option<String>,
    }

    #[async_trait::async_trait]
    impl SttProvider for StubStt {
        fn name(&self) -> &str {
            "stub-stt"
        }

        async fn transcribe(
            &self,
            _chunk: &AudioChunk,
            _language_hint: Option<&str>,
        ) -> Result<crate::types::TranscriptSegment> {
            Ok(crate::types::TranscriptSegment {
                id: Uuid::new_v4(),
                text: self.text.clone(),
                detected_language: self.detected_language.clone(),
                confidence: None,
                duration_ms: 100,
                provider: "stub-stt".to_string(),
                timestamp: chrono::Utc::now(),
            })
        }
    }

    #[tokio::test]
    async fn incompatible_stt_language_tag_falls_back_to_script_detector() {
        let mut cfg = AppConfig {
            source_language: "auto".to_string(),
            target_language: "zh".to_string(),
            ..Default::default()
        };
        cfg.translate.enabled = false;

        let pipeline = Pipeline::new(cfg.clone());
        let stt = StubStt {
            text: "Previous.".to_string(),
            detected_language: Some("Russian".to_string()),
        };
        let chunk = AudioChunk {
            samples: vec![0.0; 160],
            sample_rate: 16_000,
            timestamp: chrono::Utc::now(),
        };

        let item = pipeline
            .process_audio_chunk_with(&stt, None, &chunk, &cfg, SpeakerRole::Unknown)
            .await
            .unwrap()
            .unwrap();

        match item {
            FeedItem::Speech {
                source_language, ..
            } => {
                assert_eq!(source_language.as_deref(), Some("English"));
            }
            other => panic!("expected Speech item, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn clear_history_scope_separates_listen_and_conversation() {
        let mut cfg = AppConfig::default();
        cfg.translate.enabled = false;
        let pipeline = Pipeline::new(cfg.clone());

        pipeline
            .process_external_transcript("Listen line", false, "test", None, None)
            .await
            .unwrap();
        pipeline
            .process_conversation_text(SpeakerRole::Person1, "Chat line", None)
            .await
            .unwrap();

        assert_eq!(pipeline.history().await.len(), 2);

        pipeline.clear_history_scope(Some("conversation")).await;
        let remaining = pipeline.history().await;
        assert_eq!(remaining.len(), 1);
        assert!(matches!(
            &remaining[0],
            FeedItem::Speech {
                speaker: SpeakerRole::Unknown,
                ..
            }
        ));

        pipeline.clear_history_scope(Some("listen")).await;
        assert!(pipeline.history().await.is_empty());
    }
}
