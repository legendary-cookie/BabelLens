use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use babellens_core::audio::EnergySegmenter;
#[cfg(target_os = "android")]
use babellens_core::config::SttBackendKind;
use babellens_core::config::{AppConfig, TranslateBackendKind, VisionBackendKind};
use babellens_core::hardware::{HardwareRecommendation, recommend_models};
use babellens_core::local_server::{
    LocalLlamaServer, LocalServerStatus, ensure_llama_server_binary, find_bundled_llama_server,
};
use babellens_core::models::{
    DownloadProgress, ModelStatus, delete_model, download_model, find_model, list_model_statuses,
};
#[cfg(windows)]
use babellens_core::providers::vision::{GeminiVision, OpenAiCompatVision, VisionProvider};
use babellens_core::AudioChunk;
#[cfg(windows)]
use babellens_core::AudioSourceTarget;
use babellens_core::{
    FeedItem, MonitorInfo, Pipeline, PipelineEvent, PixelRect, ProcessInfo, SpeakerRole,
    VisualTarget, WindowInfo,
};
#[cfg(not(windows))]
use base64::Engine as _;
use chrono::Utc;
#[cfg(desktop)]
use tauri::{Manager, PhysicalPosition, PhysicalSize};
use tauri::{AppHandle, Emitter, State};
use tokio::sync::mpsc;
use tokio::sync::Mutex;
use tokio::task::JoinHandle;
use tracing::{error, info, warn};

struct RuntimeState {
    pipeline: Arc<Pipeline>,
    config_path: PathBuf,
    local_server: Arc<Mutex<LocalLlamaServer>>,
    #[cfg(windows)]
    audio_handles: Mutex<Vec<babellens_capture_win::audio_loopback::AudioCaptureHandle>>,
    #[cfg(not(windows))]
    mobile_audio_tx: Mutex<Option<mpsc::Sender<Vec<f32>>>>,
    audio_tasks: Mutex<Vec<JoinHandle<()>>>,
    conversation_active: Mutex<bool>,
    vision_task: Mutex<Option<JoinHandle<()>>>,
}

#[derive(serde::Serialize)]
struct RuntimeStatus {
    audio_running: bool,
    vision_running: bool,
    conversation_running: bool,
    platform: &'static str,
    local_sherpa_compiled: bool,
}

#[tauri::command]
async fn get_config(state: State<'_, RuntimeState>) -> Result<AppConfig, String> {
    Ok(state.pipeline.config().await.redacted_for_ui())
}

#[tauri::command]
async fn save_config(
    app: AppHandle,
    state: State<'_, RuntimeState>,
    mut config: AppConfig,
) -> Result<(), String> {
    let existing = state.pipeline.config().await;
    config.merge_redacted_secrets(&existing);
    config
        .save_to_path(&state.config_path)
        .map_err(|e| e.to_string())?;
    state.pipeline.update_config(config.clone()).await;
    apply_main_window_settings(&app, &config);
    apply_overlay_settings(&app, &config);
    Ok(())
}

#[tauri::command]
async fn get_runtime_status(state: State<'_, RuntimeState>) -> Result<RuntimeStatus, String> {
    let audio_running = !state.audio_tasks.lock().await.is_empty();
    let vision_running = state.vision_task.lock().await.is_some();
    let conversation_running = *state.conversation_active.lock().await;
    Ok(RuntimeStatus {
        audio_running,
        vision_running,
        conversation_running,
        platform: std::env::consts::OS,
        local_sherpa_compiled: cfg!(feature = "local-sherpa"),
    })
}

#[tauri::command]
fn list_windows() -> Result<Vec<WindowInfo>, String> {
    #[cfg(windows)]
    {
        babellens_capture_win::targets::list_windows().map_err(|e| e.to_string())
    }
    #[cfg(not(windows))]
    {
        Ok(Vec::new())
    }
}

#[tauri::command]
fn list_processes() -> Result<Vec<ProcessInfo>, String> {
    #[cfg(windows)]
    {
        babellens_capture_win::targets::list_processes().map_err(|e| e.to_string())
    }
    #[cfg(not(windows))]
    {
        Ok(Vec::new())
    }
}

#[tauri::command]
fn list_monitors() -> Result<Vec<MonitorInfo>, String> {
    #[cfg(windows)]
    {
        babellens_capture_win::targets::list_monitors().map_err(|e| e.to_string())
    }
    #[cfg(not(windows))]
    {
        Ok(Vec::new())
    }
}

#[tauri::command]
fn list_ocr_languages() -> Vec<String> {
    #[cfg(windows)]
    {
        babellens_capture_win::win_ocr::installed_ocr_languages()
    }
    #[cfg(not(windows))]
    {
        Vec::new()
    }
}

#[tauri::command]
async fn get_history(state: State<'_, RuntimeState>) -> Result<Vec<FeedItem>, String> {
    Ok(state.pipeline.history().await)
}

#[tauri::command]
async fn clear_history(state: State<'_, RuntimeState>, scope: Option<String>) -> Result<(), String> {
    state.pipeline.clear_history_scope(scope.as_deref()).await;
    Ok(())
}

/// Transparently ensure the bundled local `llama-server` translation engine is running and
/// synced with `pipeline`'s `local_server_url`. Zero overhead when already running.
async fn ensure_local_translation_ready(
    pipeline: &Arc<Pipeline>,
    local_server: &Arc<Mutex<LocalLlamaServer>>,
    app: Option<&AppHandle>,
    allow_auto_download: bool,
) -> Result<(), String> {
    {
        let cfg = pipeline.config().await;
        if !cfg.translate.enabled || cfg.translate.backend != TranslateBackendKind::LocalLlamaServer
        {
            return Ok(());
        }
    }

    let mut srv = local_server.lock().await;
    let mut cfg = pipeline.config().await;
    if !cfg.translate.enabled || cfg.translate.backend != TranslateBackendKind::LocalLlamaServer {
        return Ok(());
    }

    if srv.is_running() {
        let current_url = srv.base_url();
        if cfg.translate.local_server_url != current_url {
            cfg.translate.local_server_url = current_url;
            pipeline.update_config(cfg).await;
        }
        return Ok(());
    }

    let root = cfg.resolved_models_dir().map_err(|e| e.to_string())?;
    let preferred = [
        cfg.translate.local_model_id.as_str(),
        "qwen3-0.6b-q4_k_m",
        "hy-mt1.5-1.8b-q4_k_m",
        "qwen3-1.7b-q4_k_m",
    ];
    let gguf_path = preferred
        .into_iter()
        .find_map(|id| {
            let entry = find_model(id)?;
            let first = entry.files.first()?;
            let p = root.join(&entry.id).join(&first.filename);
            p.is_file().then_some(p)
        })
        .ok_or_else(|| {
            "Offline translation models aren't downloaded yet — open Preferences → Models and click One-Click Setup (or Download & Activate Recommended).".to_string()
        })?;

    let bin_path = if let Some(found) = find_bundled_llama_server(&root) {
        found
    } else if allow_auto_download {
        let app_clone = app.cloned();
        ensure_llama_server_binary(&root, move |downloaded, total| {
            if let Some(ah) = &app_clone {
                let _ = ah.emit(
                    "model-download-progress",
                    DownloadProgress {
                        model_id: "llama-server-runtime".to_string(),
                        file: "llama-server.exe".to_string(),
                        downloaded_bytes: downloaded,
                        total_bytes: total,
                        file_index: 1,
                        total_files: 1,
                    },
                );
            }
        })
        .await
        .map_err(|e| e.to_string())?
    } else {
        return Err(
            "Local offline translation engine not yet downloaded; click One-Click Setup in Preferences → Models."
                .to_string(),
        );
    };

    srv.start(&bin_path, &gguf_path)
        .await
        .map_err(|e| e.to_string())?;

    let new_url = srv.base_url();
    let mut fresh_cfg = pipeline.config().await;
    if fresh_cfg.translate.local_server_url != new_url {
        fresh_cfg.translate.local_server_url = new_url;
        pipeline.update_config(fresh_cfg).await;
    }

    if let Some(app_handle) = app {
        let status = srv.status(&root).await;
        let _ = app_handle.emit("local-server-status", status);
    }

    info!(
        "Local translation engine ready at {} ({})",
        srv.base_url(),
        gguf_path.display()
    );
    Ok(())
}

#[tauri::command]
async fn translate_manual(
    app: AppHandle,
    state: State<'_, RuntimeState>,
    text: String,
) -> Result<serde_json::Value, String> {
    ensure_local_translation_ready(&state.pipeline, &state.local_server, Some(&app), true).await?;
    let t0 = Instant::now();
    let (translated, provider, cached) = state
        .pipeline
        .translate_text(&text)
        .await
        .map_err(|e| e.to_string())?;
    Ok(serde_json::json!({
        "source_text": text,
        "translated_text": translated,
        "provider": provider,
        "cached": cached,
        "latency_ms": t0.elapsed().as_millis() as u64,
    }))
}

#[tauri::command]
async fn send_conversation_text(
    app: AppHandle,
    state: State<'_, RuntimeState>,
    speaker: SpeakerRole,
    text: String,
    pre_translated: Option<String>,
) -> Result<Option<FeedItem>, String> {
    if pre_translated.is_none() {
        ensure_local_translation_ready(&state.pipeline, &state.local_server, Some(&app), true).await?;
    }
    state
        .pipeline
        .process_conversation_text(speaker, &text, pre_translated)
        .await
        .map_err(|e| e.to_string())
}

#[cfg(windows)]
async fn spawn_windows_audio_stream(
    state: &RuntimeState,
    target: AudioSourceTarget,
    speaker: SpeakerRole,
    follow_active_speaker: bool,
    max_chunk_ms: u64,
) -> Result<(), String> {
    let (tx, mut rx) = mpsc::channel::<Vec<f32>>(64);
    let handle = babellens_capture_win::audio_loopback::start_audio_capture(target, tx)
        .map_err(|e| e.to_string())?;
    state.audio_handles.lock().await.push(handle);

    let pipeline = state.pipeline.clone();
    // Decouple utterance segmentation from STT network/inference calls so WASAPI never overflows.
    let (utt_tx, mut utt_rx) = mpsc::channel::<AudioChunk>(16);

    let pipeline_worker = pipeline.clone();
    let stt_worker = tokio::spawn(async move {
        while let Some(chunk) = utt_rx.recv().await {
            let res = if follow_active_speaker {
                let live_cfg = pipeline_worker.config().await;
                if live_cfg.conversation.auto_detect_speaker {
                    pipeline_worker.process_auto_conversation_chunk(&chunk).await
                } else {
                    pipeline_worker
                        .process_speaker_audio_chunk(&chunk, live_cfg.conversation.active_speaker)
                        .await
                }
            } else {
                pipeline_worker
                    .process_speaker_audio_chunk(&chunk, speaker)
                    .await
            };
            if let Err(e) = res {
                pipeline_worker.emit(PipelineEvent::Error {
                    message: format!("Audio pipeline error: {e}"),
                });
            }
        }
    });

    let seg_task = tokio::spawn(async move {
        let mut segmenter = EnergySegmenter::new(16_000, 0.015, 500, max_chunk_ms);
        let mut last_meter = Instant::now();
        while let Some(samples) = rx.recv().await {
            if last_meter.elapsed() >= Duration::from_millis(85) {
                let rms = babellens_core::audio::rms_energy(&samples);
                pipeline.emit(PipelineEvent::AudioLevel { speaker, rms });
                last_meter = Instant::now();
            }
            if let Some(utterance) = segmenter.push(&samples) {
                let chunk = AudioChunk {
                    samples: utterance,
                    sample_rate: 16_000,
                    timestamp: Utc::now(),
                };
                if utt_tx.try_send(chunk).is_err() {
                    warn!("STT queue full; dropping oldest utterance to stay real-time");
                }
            }
        }
    });
    let mut tasks = state.audio_tasks.lock().await;
    tasks.push(seg_task);
    tasks.push(stt_worker);
    Ok(())
}

#[cfg(not(windows))]
async fn spawn_mobile_audio_pipeline(
    state: &RuntimeState,
    speaker: SpeakerRole,
    follow_active_speaker: bool,
    max_chunk_ms: u64,
) {
    let (tx, mut rx) = mpsc::channel::<Vec<f32>>(64);
    *state.mobile_audio_tx.lock().await = Some(tx);

    let pipeline = state.pipeline.clone();
    let (utt_tx, mut utt_rx) = mpsc::channel::<AudioChunk>(16);

    let pipeline_worker = pipeline.clone();
    let stt_worker = tokio::spawn(async move {
        while let Some(chunk) = utt_rx.recv().await {
            let res = if follow_active_speaker {
                let live_cfg = pipeline_worker.config().await;
                if live_cfg.conversation.auto_detect_speaker {
                    pipeline_worker.process_auto_conversation_chunk(&chunk).await
                } else {
                    pipeline_worker
                        .process_speaker_audio_chunk(&chunk, live_cfg.conversation.active_speaker)
                        .await
                }
            } else {
                pipeline_worker
                    .process_speaker_audio_chunk(&chunk, speaker)
                    .await
            };
            if let Err(e) = res {
                pipeline_worker.emit(PipelineEvent::Error {
                    message: format!("Audio pipeline error: {e}"),
                });
            }
        }
    });

    let seg_task = tokio::spawn(async move {
        let mut segmenter = EnergySegmenter::new(16_000, 0.015, 500, max_chunk_ms);
        let mut last_meter = Instant::now();
        while let Some(samples) = rx.recv().await {
            if last_meter.elapsed() >= Duration::from_millis(85) {
                let rms = babellens_core::audio::rms_energy(&samples);
                pipeline.emit(PipelineEvent::AudioLevel { speaker, rms });
                last_meter = Instant::now();
            }
            if let Some(utterance) = segmenter.push(&samples) {
                let chunk = AudioChunk {
                    samples: utterance,
                    sample_rate: 16_000,
                    timestamp: Utc::now(),
                };
                if utt_tx.try_send(chunk).is_err() {
                    warn!("Mobile STT queue full; dropping utterance to stay real-time");
                }
            }
        }
    });

    let mut tasks = state.audio_tasks.lock().await;
    tasks.push(seg_task);
    tasks.push(stt_worker);
}

#[tauri::command]
async fn push_mobile_audio_pcm(
    state: State<'_, RuntimeState>,
    pcm_b64: String,
) -> Result<(), String> {
    #[cfg(not(windows))]
    {
        let raw = base64::engine::general_purpose::STANDARD
            .decode(pcm_b64.as_bytes())
            .map_err(|e| format!("invalid pcm base64: {e}"))?;
        let mut samples = Vec::with_capacity(raw.len() / 2);
        for pair in raw.chunks_exact(2) {
            let s = i16::from_le_bytes([pair[0], pair[1]]);
            samples.push(s as f32 / 32768.0);
        }
        if let Some(tx) = state.mobile_audio_tx.lock().await.as_ref() {
            let _ = tx.try_send(samples);
        }
        Ok(())
    }
    #[cfg(windows)]
    {
        let _ = (state, pcm_b64);
        Ok(())
    }
}

#[tauri::command]
async fn start_audio(app: AppHandle, state: State<'_, RuntimeState>) -> Result<(), String> {
    ensure_local_translation_ready(&state.pipeline, &state.local_server, Some(&app), true).await?;
    stop_audio_inner(&state).await;

    #[cfg(windows)]
    {
        let cfg = state.pipeline.config().await;
        let max_chunk_ms = (cfg.stt.max_chunk_secs.clamp(2.0, 20.0) * 1000.0) as u64;
        spawn_windows_audio_stream(
            &state,
            cfg.isolation.audio_target.clone(),
            SpeakerRole::Unknown,
            false,
            max_chunk_ms,
        )
        .await?;
        emit_status(&state, "Audio capture started").await;
        Ok(())
    }

    #[cfg(not(windows))]
    {
        let cfg = state.pipeline.config().await;
        let max_chunk_ms = (cfg.stt.max_chunk_secs.clamp(2.0, 20.0) * 1000.0) as u64;
        spawn_mobile_audio_pipeline(&state, SpeakerRole::Unknown, false, max_chunk_ms).await;
        emit_status(&state, "Microphone listening started").await;
        Ok(())
    }
}

/// Start two-way Conversation Mode:
/// - Dual-channel Windows mode: Microphone -> Person 1 AND Isolated App/System Loopback -> Person 2 simultaneously.
/// - Single-mic mode: Microphone tagged with `cfg.conversation.active_speaker`.
#[tauri::command]
async fn start_conversation(app: AppHandle, state: State<'_, RuntimeState>) -> Result<(), String> {
    ensure_local_translation_ready(&state.pipeline, &state.local_server, Some(&app), true).await?;
    stop_audio_inner(&state).await;

    #[cfg(windows)]
    {
        let cfg = state.pipeline.config().await;
        let max_chunk_ms = (cfg.stt.max_chunk_secs.clamp(2.0, 20.0) * 1000.0) as u64;

        if cfg.conversation.dual_channel_windows {
            // Person 1: Microphone
            let mic_res = spawn_windows_audio_stream(
                &state,
                AudioSourceTarget::Microphone { device_name: None },
                SpeakerRole::Person1,
                false,
                max_chunk_ms,
            )
            .await;

            // Person 2: Isolated App (or System Loopback if mic was selected as isolation target)
            let remote_target = match &cfg.isolation.audio_target {
                AudioSourceTarget::Microphone { .. } => AudioSourceTarget::SystemLoopback,
                other => other.clone(),
            };
            let remote_res = spawn_windows_audio_stream(
                &state,
                remote_target,
                SpeakerRole::Person2,
                false,
                max_chunk_ms,
            )
            .await;

            if mic_res.is_err() && remote_res.is_err() {
                return Err(format!(
                    "Could not start conversation audio streams (mic: {:?}, remote: {:?})",
                    mic_res.err(),
                    remote_res.err()
                ));
            }
            if let Err(e) = mic_res {
                state.pipeline.emit(PipelineEvent::Warning {
                    message: format!("Person 1 mic unavailable ({e}); listening to Person 2 only"),
                });
            }
            if let Err(e) = remote_res {
                state.pipeline.emit(PipelineEvent::Warning {
                    message: format!("Person 2 app audio unavailable ({e}); listening to Person 1 only"),
                });
            }
        } else {
            spawn_windows_audio_stream(
                &state,
                AudioSourceTarget::Microphone { device_name: None },
                cfg.conversation.active_speaker,
                true,
                max_chunk_ms,
            )
            .await?;
        }

        *state.conversation_active.lock().await = true;
        emit_status(&state, "2-Way Conversation mode started (Person 1 ↔ Person 2)").await;
        Ok(())
    }

    #[cfg(not(windows))]
    {
        let cfg = state.pipeline.config().await;
        let max_chunk_ms = (cfg.stt.max_chunk_secs.clamp(2.0, 20.0) * 1000.0) as u64;
        spawn_mobile_audio_pipeline(&state, cfg.conversation.active_speaker, true, max_chunk_ms)
            .await;
        *state.conversation_active.lock().await = true;
        emit_status(&state, "Conversation listening started").await;
        Ok(())
    }
}

#[tauri::command]
async fn stop_conversation(state: State<'_, RuntimeState>) -> Result<(), String> {
    stop_audio_inner(&state).await;
    emit_status(&state, "Conversation mode stopped").await;
    Ok(())
}

#[tauri::command]
async fn stop_audio(state: State<'_, RuntimeState>) -> Result<(), String> {
    stop_audio_inner(&state).await;
    emit_status(&state, "Audio capture stopped").await;
    Ok(())
}

async fn stop_audio_inner(state: &RuntimeState) {
    #[cfg(not(windows))]
    {
        *state.mobile_audio_tx.lock().await = None;
    }

    // 1. Abort async consumer tasks first so channels close immediately (prevents capture thread deadlock).
    let tasks: Vec<JoinHandle<()>> = {
        let mut guard = state.audio_tasks.lock().await;
        guard.drain(..).collect()
    };
    for t in tasks {
        t.abort();
        let _ = t.await;
    }

    // 2. Join OS WASAPI threads off the Tokio worker pool via spawn_blocking.
    #[cfg(windows)]
    {
        let handles: Vec<_> = {
            let mut guard = state.audio_handles.lock().await;
            guard.drain(..).collect()
        };
        if !handles.is_empty() {
            let _ = tokio::task::spawn_blocking(move || {
                for mut h in handles {
                    h.stop();
                }
            })
            .await;
        }
    }

    *state.conversation_active.lock().await = false;
}

async fn emit_status(state: &RuntimeState, message: &str) {
    let audio_running = !state.audio_tasks.lock().await.is_empty();
    let vision_running = state.vision_task.lock().await.is_some();
    let conversation_running = *state.conversation_active.lock().await;
    state.pipeline.emit(PipelineEvent::StatusChanged {
        audio_running,
        vision_running,
        conversation_running,
        message: message.to_string(),
    });
}

fn resolve_default_visual_target(cfg: &AppConfig) -> Result<VisualTarget, String> {
    if let Some(t) = cfg.isolation.visual_target.clone() {
        return Ok(t);
    }
    #[cfg(windows)]
    {
        let monitors = babellens_capture_win::targets::list_monitors().map_err(|e| e.to_string())?;
        if let Some(primary) = monitors.iter().find(|m| m.is_primary).or_else(|| monitors.first()) {
            return Ok(VisualTarget::Monitor {
                id: primary.id.clone(),
                name: primary.name.clone(),
                rect: primary.rect,
            });
        }
    }
    Err("No display or window target available".to_string())
}

#[tauri::command]
async fn capture_once(
    app: AppHandle,
    state: State<'_, RuntimeState>,
    override_target: Option<VisualTarget>,
) -> Result<Option<FeedItem>, String> {
    ensure_local_translation_ready(&state.pipeline, &state.local_server, Some(&app), true).await?;
    let cfg = state.pipeline.config().await;
    let target = match override_target {
        Some(t) => t,
        None => resolve_default_visual_target(&cfg)?,
    };

    run_single_vision_pass(&app, &state.pipeline, &cfg, &target, None)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn start_live_vision(
    app: AppHandle,
    state: State<'_, RuntimeState>,
) -> Result<(), String> {
    ensure_local_translation_ready(&state.pipeline, &state.local_server, Some(&app), true).await?;
    stop_vision_inner(&state).await;
    let cfg = state.pipeline.config().await;
    let target = resolve_default_visual_target(&cfg)?;

    sync_overlay_rect(&app, &target);

    let pipeline = state.pipeline.clone();
    let app_handle = app.clone();
    let task = tokio::spawn(async move {
        let mut prev_frame: Option<Vec<u8>> = None;
        loop {
            let live_cfg = pipeline.config().await;
            let interval_ms = live_cfg.vision.live_interval_ms.clamp(250, 10_000);
            let current_target = live_cfg
                .isolation
                .visual_target
                .clone()
                .unwrap_or_else(|| target.clone());

            match run_single_vision_pass(
                &app_handle,
                &pipeline,
                &live_cfg,
                &current_target,
                Some(&mut prev_frame),
            )
            .await
            {
                Ok(_) => {}
                Err(e) => {
                    warn!("Live vision pass warning: {e}");
                    pipeline.emit(PipelineEvent::Warning { message: e });
                }
            }

            tokio::time::sleep(Duration::from_millis(interval_ms)).await;
        }
    });

    *state.vision_task.lock().await = Some(task);
    emit_status(&state, "Live Vision watcher started").await;
    Ok(())
}

#[tauri::command]
async fn stop_live_vision(state: State<'_, RuntimeState>) -> Result<(), String> {
    stop_vision_inner(&state).await;
    emit_status(&state, "Live Vision watcher stopped").await;
    Ok(())
}

async fn stop_vision_inner(state: &RuntimeState) {
    if let Some(task) = state.vision_task.lock().await.take() {
        task.abort();
    }
}

async fn run_single_vision_pass(
    app: &AppHandle,
    pipeline: &Arc<Pipeline>,
    cfg: &AppConfig,
    target: &VisualTarget,
    prev_frame: Option<&mut Option<Vec<u8>>>,
) -> Result<Option<FeedItem>, String> {
    #[cfg(windows)]
    {
        let target_clone = target.clone();
        let t_cap = Instant::now();
        let frame = tokio::task::spawn_blocking(move || {
            babellens_capture_win::screen_capture::capture_target(&target_clone)
        })
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;
        let capture_ms = t_cap.elapsed().as_millis() as u64;

        if frame.is_all_black() {
            return Err("Captured frame is solid black (window may be minimized or DRM-protected)".into());
        }

        if let Some(prev_slot) = prev_frame {
            if let Some(prev) = prev_slot.as_deref() {
                let diff = babellens_capture_win::screen_capture::frame_diff_score(prev, &frame.bgra);
                if diff < cfg.vision.change_threshold {
                    return Ok(None);
                }
            }
            *prev_slot = Some(frame.bgra.clone());
        }

        sync_overlay_to_pixel_rect(app, frame.screen_rect);

        match cfg.vision.backend {
            VisionBackendKind::NativeOcr => {
                let lang = cfg
                    .vision
                    .ocr_language
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .or_else(|| {
                        let src = cfg.source_language.trim();
                        if !src.is_empty() && src != "auto" {
                            Some(src.to_string())
                        } else {
                            None
                        }
                    });
                let w = frame.width;
                let h = frame.height;
                let rect = frame.screen_rect;
                let t_ocr = Instant::now();
                let blocks = tokio::task::spawn_blocking(move || {
                    babellens_capture_win::win_ocr::recognize_frame(&frame, lang.as_deref())
                })
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())?;
                let ocr_ms = t_ocr.elapsed().as_millis() as u64;

                pipeline
                    .process_ocr_blocks_from(
                        Some(target.label()),
                        blocks,
                        w,
                        h,
                        "windows-ocr",
                        Some(rect),
                        capture_ms,
                        ocr_ms,
                        None,
                    )
                    .await
                    .map_err(|e| e.to_string())
            }
            VisionBackendKind::LocalPaddleOcr => {
                let root = cfg.resolved_models_dir().map_err(|e| e.to_string())?;
                let model_dir = root.join("paddle-ocr-v5-mobile");
                let w = frame.width;
                let h = frame.height;
                let rect = frame.screen_rect;
                let png = frame.encode_png_max_width(1920).map_err(|e| e.to_string())?;
                let t_ocr = Instant::now();
                let blocks = tokio::task::spawn_blocking(move || {
                    babellens_core::providers::vision::recognize_paddle_ocr_png(
                        &model_dir, &png, w, h,
                    )
                })
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())?;
                let ocr_ms = t_ocr.elapsed().as_millis() as u64;

                pipeline
                    .process_ocr_blocks_from(
                        Some(target.label()),
                        blocks,
                        w,
                        h,
                        "paddle-ocr-v5",
                        Some(rect),
                        capture_ms,
                        ocr_ms,
                        None,
                    )
                    .await
                    .map_err(|e| e.to_string())
            }
            VisionBackendKind::VisionLlmOpenAiCompat => {
                let t_vlm = Instant::now();
                // Downscale to <=1280px wide RGB PNG for ~75% smaller payload and much faster VLM inference
                let png = frame.encode_png_max_width(1280).map_err(|e| e.to_string())?;
                let vlm = OpenAiCompatVision::new(
                    format!("vlm:{}", cfg.vision.vlm_custom.model),
                    cfg.vision.vlm_custom.clone(),
                )
                .map_err(|e| e.to_string())?;
                let mut res = vlm
                    .recognize_and_translate(&png, frame.width, frame.height, &cfg.target_language)
                    .await
                    .map_err(|e| e.to_string())?;
                let vlm_ms = t_vlm.elapsed().as_millis() as u64;
                res.latency.capture_ms = capture_ms;
                res.latency.inference_ms = vlm_ms;
                res.latency.total_ms = capture_ms + vlm_ms;
                res.latency.translated_count = res.blocks.len();
                Ok(Some(
                    pipeline.publish_vlm_result(res, Some(frame.screen_rect)).await,
                ))
            }
            VisionBackendKind::VisionLlmGemini => {
                let t_vlm = Instant::now();
                let png = frame.encode_png_max_width(1280).map_err(|e| e.to_string())?;
                let vlm = GeminiVision::new(
                    cfg.vision.gemini_api_key.clone(),
                    cfg.vision.gemini_model.clone(),
                )
                .map_err(|e| e.to_string())?;
                let mut res = vlm
                    .recognize_and_translate(&png, frame.width, frame.height, &cfg.target_language)
                    .await
                    .map_err(|e| e.to_string())?;
                let vlm_ms = t_vlm.elapsed().as_millis() as u64;
                res.latency.capture_ms = capture_ms;
                res.latency.inference_ms = vlm_ms;
                res.latency.total_ms = capture_ms + vlm_ms;
                res.latency.translated_count = res.blocks.len();
                Ok(Some(
                    pipeline.publish_vlm_result(res, Some(frame.screen_rect)).await,
                ))
            }
        }
    }

    #[cfg(not(windows))]
    {
        let _ = (app, pipeline, cfg, target, prev_frame);
        Err("Desktop screen capture is only available on Windows; Android uses MediaProjection".into())
    }
}

#[tauri::command]
async fn list_models(state: State<'_, RuntimeState>) -> Result<Vec<ModelStatus>, String> {
    let cfg = state.pipeline.config().await;
    let root = cfg.resolved_models_dir().map_err(|e| e.to_string())?;
    Ok(list_model_statuses(&root))
}

#[tauri::command]
async fn download_model_cmd(
    app: AppHandle,
    state: State<'_, RuntimeState>,
    model_id: String,
) -> Result<String, String> {
    let entry = find_model(&model_id).ok_or_else(|| format!("unknown model '{model_id}'"))?;
    let cfg = state.pipeline.config().await;
    let root = cfg.resolved_models_dir().map_err(|e| e.to_string())?;
    let client = reqwest::Client::builder()
        .timeout(Duration::from_secs(600))
        .build()
        .map_err(|e| e.to_string())?;

    let app_clone = app.clone();
    let dir = download_model(&client, &root, &entry, move |progress: DownloadProgress| {
        let _ = app_clone.emit("model-download-progress", progress);
    })
    .await
    .map_err(|e| e.to_string())?;

    Ok(dir.to_string_lossy().into_owned())
}

#[tauri::command]
async fn delete_model_cmd(
    state: State<'_, RuntimeState>,
    model_id: String,
) -> Result<(), String> {
    // Validate against known catalog to prevent path traversal via `..`.
    let entry = find_model(&model_id).ok_or_else(|| format!("unknown model '{model_id}'"))?;
    let cfg = state.pipeline.config().await;
    let root = cfg.resolved_models_dir().map_err(|e| e.to_string())?;
    delete_model(&root, &entry.id).map_err(|e| e.to_string())
}

#[tauri::command]
async fn recommend_models_cmd(
    state: State<'_, RuntimeState>,
) -> Result<HardwareRecommendation, String> {
    let cfg = state.pipeline.config().await;
    let root = cfg.resolved_models_dir().map_err(|e| e.to_string())?;
    Ok(recommend_models(&root))
}

#[tauri::command]
async fn local_server_status(state: State<'_, RuntimeState>) -> Result<LocalServerStatus, String> {
    let cfg = state.pipeline.config().await;
    let root = cfg.resolved_models_dir().map_err(|e| e.to_string())?;
    Ok(state.local_server.lock().await.status(&root).await)
}

#[tauri::command]
async fn start_local_server(
    app: AppHandle,
    state: State<'_, RuntimeState>,
    llama_server_bin: String,
    model_id: String,
) -> Result<LocalServerStatus, String> {
    let cfg = state.pipeline.config().await;
    let root = cfg.resolved_models_dir().map_err(|e| e.to_string())?;

    let bin_path = if llama_server_bin.trim().is_empty() {
        let app_clone = app.clone();
        ensure_llama_server_binary(&root, move |downloaded, total| {
            let _ = app_clone.emit(
                "model-download-progress",
                DownloadProgress {
                    model_id: "llama-server-runtime".to_string(),
                    file: "llama-server.exe".to_string(),
                    downloaded_bytes: downloaded,
                    total_bytes: total,
                    file_index: 1,
                    total_files: 1,
                },
            );
        })
        .await
        .map_err(|e| e.to_string())?
    } else {
        PathBuf::from(llama_server_bin.trim())
    };

    let stem = bin_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("");
    if !stem.eq_ignore_ascii_case("llama-server") {
        return Err("Refusing to spawn binary: filename must be 'llama-server' or 'llama-server.exe'".into());
    }

    let entry = find_model(&model_id).ok_or_else(|| format!("unknown model '{model_id}'"))?;
    let first_file = entry
        .files
        .first()
        .ok_or_else(|| "model has no files".to_string())?;
    let gguf_path = root.join(&entry.id).join(&first_file.filename);
    if !gguf_path.is_file() {
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(600))
            .build()
            .map_err(|e| e.to_string())?;
        let app_clone = app.clone();
        download_model(&client, &root, &entry, move |progress: DownloadProgress| {
            let _ = app_clone.emit("model-download-progress", progress);
        })
        .await
        .map_err(|e| e.to_string())?;
    }

    let mut srv = state.local_server.lock().await;
    srv.start(&bin_path, &gguf_path)
        .await
        .map_err(|e| e.to_string())?;
    let new_url = srv.base_url();
    let mut fresh_cfg = state.pipeline.config().await;
    if fresh_cfg.translate.local_server_url != new_url {
        fresh_cfg.translate.local_server_url = new_url;
        state.pipeline.update_config(fresh_cfg).await;
    }
    let status = srv.status(&root).await;
    let _ = app.emit("local-server-status", &status);
    Ok(status)
}

#[tauri::command]
async fn stop_local_server(state: State<'_, RuntimeState>) -> Result<LocalServerStatus, String> {
    let cfg = state.pipeline.config().await;
    let root = cfg.resolved_models_dir().map_err(|e| e.to_string())?;
    let mut srv = state.local_server.lock().await;
    srv.stop().await;
    Ok(srv.status(&root).await)
}

#[tauri::command]
async fn toggle_overlay(
    app: AppHandle,
    state: State<'_, RuntimeState>,
    visible: Option<bool>,
) -> Result<bool, String> {
    #[cfg(desktop)]
    {
        let Some(win) = app.get_webview_window("overlay") else {
            return Err("overlay window not found".into());
        };
        let should_show = match visible {
            Some(v) => v,
            None => !win.is_visible().unwrap_or(false),
        };
        if should_show {
            let cfg = state.pipeline.config().await;
            apply_overlay_settings(&app, &cfg);
            if let Ok(target) = resolve_default_visual_target(&cfg) {
                sync_overlay_rect(&app, &target);
            }
            win.show().map_err(|e| e.to_string())?;
            state.pipeline.emit(PipelineEvent::OverlayUpdate {
                blocks: Vec::new(),
                subtitle: Some("BabelLens Overlay · Click-through active".into()),
                target_rect: None,
            });
        } else {
            win.hide().map_err(|e| e.to_string())?;
        }
        Ok(should_show)
    }
    #[cfg(mobile)]
    {
        let _ = (app, state, visible);
        Ok(false)
    }
}

#[tauri::command]
async fn submit_mobile_transcript(
    state: State<'_, RuntimeState>,
    text: String,
    conversation_mode: bool,
    pre_translated: Option<String>,
) -> Result<Option<FeedItem>, String> {
    state
        .pipeline
        .process_external_transcript(
            &text,
            conversation_mode,
            "android-speech",
            pre_translated,
            Some("android-mlkit".to_string()),
        )
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn submit_mobile_ocr_blocks(
    state: State<'_, RuntimeState>,
    blocks_json: String,
    width: u32,
    height: u32,
    pre_translated_texts: Option<Vec<String>>,
) -> Result<Option<FeedItem>, String> {
    #[derive(serde::Deserialize)]
    struct RawMobileBlock {
        text: String,
        x: f32,
        y: f32,
        width: f32,
        height: f32,
    }
    let raw: Vec<RawMobileBlock> =
        serde_json::from_str(&blocks_json).map_err(|e| format!("invalid OCR JSON: {e}"))?;
    let raw_len = raw.len();
    let aligned_pre = match pre_translated_texts {
        Some(pre) if pre.len() == raw_len => Some(
            raw.iter()
                .zip(pre)
                .filter(|(b, _)| !b.text.trim().is_empty())
                .map(|(_, t)| t)
                .collect::<Vec<_>>(),
        ),
        other => other,
    };
    let blocks: Vec<babellens_core::OcrTextBlock> = raw
        .into_iter()
        .filter(|b| !b.text.trim().is_empty())
        .map(|b| babellens_core::OcrTextBlock {
            text: b.text,
            translated_text: None,
            bounds: babellens_core::NormalizedRect {
                x: b.x,
                y: b.y,
                width: b.width,
                height: b.height,
            },
            confidence: None,
        })
        .collect();
    if blocks.is_empty() {
        return Ok(None);
    }
    state
        .pipeline
        .process_ocr_blocks(
            blocks,
            width.max(1),
            height.max(1),
            "android-mlkit",
            None,
            0,
            0,
            aligned_pre,
        )
        .await
        .map_err(|e| e.to_string())
}

fn apply_main_window_settings(app: &AppHandle, cfg: &AppConfig) {
    #[cfg(desktop)]
    {
        let Some(win) = app.get_webview_window("main") else {
            return;
        };
        let _ = win.set_always_on_top(cfg.window.always_on_top);
        #[cfg(windows)]
        if let Ok(hwnd) = win.hwnd() {
            let _ = babellens_capture_win::overlay::configure_main_window(
                hwnd.0 as isize,
                cfg.window.hide_from_capture,
                cfg.window.opacity,
            );
        }
    }
    #[cfg(mobile)]
    {
        let _ = (app, cfg);
    }
}

#[cfg(desktop)]
fn setup_desktop_tray(app: &AppHandle) {
    use tauri::menu::{Menu, MenuItem};
    use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};

    let Ok(show_i) = MenuItem::with_id(app, "tray_show", "Show BabelLens", true, None::<&str>)
    else {
        return;
    };
    let Ok(ovl_i) = MenuItem::with_id(app, "tray_overlay", "Toggle Overlay", true, None::<&str>)
    else {
        return;
    };
    let Ok(quit_i) = MenuItem::with_id(app, "tray_quit", "Quit BabelLens", true, None::<&str>)
    else {
        return;
    };
    let Ok(menu) = Menu::with_items(app, &[&show_i, &ovl_i, &quit_i]) else {
        return;
    };

    let mut builder = TrayIconBuilder::with_id("babellens-tray")
        .menu(&menu)
        .tooltip("BabelLens")
        .on_menu_event(|app, event| match event.id.as_ref() {
            "tray_show" => {
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.show();
                    let _ = w.unminimize();
                    let _ = w.set_focus();
                }
            }
            "tray_overlay" => {
                let _ = app.emit("hotkey-triggered", "toggle_overlay");
            }
            "tray_quit" => {
                app.exit(0);
            }
            _ => {}
        })
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                let app = tray.app_handle();
                if let Some(w) = app.get_webview_window("main") {
                    let _ = w.show();
                    let _ = w.unminimize();
                    let _ = w.set_focus();
                }
            }
        });

    if let Some(icon) = app.default_window_icon().cloned() {
        builder = builder.icon(icon);
    }
    if let Err(e) = builder.build(app) {
        warn!("Could not initialize system tray icon: {e}");
    }
}

fn apply_overlay_settings(app: &AppHandle, cfg: &AppConfig) {
    #[cfg(desktop)]
    {
        let Some(win) = app.get_webview_window("overlay") else {
            return;
        };
        let _ = win.set_ignore_cursor_events(cfg.overlay.click_through);
        #[cfg(windows)]
        if let Ok(hwnd) = win.hwnd() {
            let _ = babellens_capture_win::overlay::configure_overlay_window(
                hwnd.0 as isize,
                cfg.overlay.click_through,
                cfg.overlay.exclude_from_capture,
            );
        }
    }
    #[cfg(mobile)]
    {
        let _ = (app, cfg);
    }
}

fn sync_overlay_rect(app: &AppHandle, target: &VisualTarget) {
    #[cfg(windows)]
    let rect = match target {
        VisualTarget::Window { hwnd, .. } => {
            babellens_capture_win::targets::get_window_rect(*hwnd).ok()
        }
        VisualTarget::Monitor { rect, .. } | VisualTarget::Region { rect } => Some(*rect),
    };
    #[cfg(not(windows))]
    let rect: Option<PixelRect> = {
        let _ = target;
        None
    };

    if let Some(r) = rect {
        sync_overlay_to_pixel_rect(app, r);
    }
}

fn sync_overlay_to_pixel_rect(app: &AppHandle, rect: PixelRect) {
    #[cfg(desktop)]
    {
        let Some(win) = app.get_webview_window("overlay") else {
            return;
        };
        let _ = win.set_position(PhysicalPosition::new(rect.x, rect.y));
        let _ = win.set_size(PhysicalSize::new(rect.width.max(200), rect.height.max(120)));
    }
    #[cfg(mobile)]
    {
        let _ = (app, rect);
    }
}

#[cfg(not(any(target_os = "android", target_os = "ios")))]
fn register_desktop_shortcuts(app: &AppHandle, cfg: &AppConfig) {
    use tauri_plugin_global_shortcut::{GlobalShortcutExt, ShortcutState};

    let snip_key = cfg.hotkeys.snip_translate.clone();
    let overlay_key = cfg.hotkeys.toggle_overlay.clone();

    let app_for_snip = app.clone();
    if let Err(e) = app.global_shortcut().on_shortcut(snip_key.as_str(), move |_app, _sc, evt| {
        if evt.state() == ShortcutState::Pressed {
            let _ = app_for_snip.emit("hotkey-triggered", "snip_translate");
        }
    }) {
        warn!("Could not register shortcut '{snip_key}': {e}");
    }

    let app_for_ovl = app.clone();
    if let Err(e) = app.global_shortcut().on_shortcut(overlay_key.as_str(), move |_app, _sc, evt| {
        if evt.state() == ShortcutState::Pressed {
            let _ = app_for_ovl.emit("hotkey-triggered", "toggle_overlay");
        }
    }) {
        warn!("Could not register shortcut '{overlay_key}': {e}");
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let _ = tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "babellens_app_lib=info,babellens_core=info".into()),
        )
        .try_init();

    let config_path = AppConfig::default_config_path()
        .unwrap_or_else(|_| PathBuf::from("babellens-config.json"));
    let is_first_launch = !config_path.exists();
    let mut initial_cfg = AppConfig::load_from_path(&config_path).unwrap_or_default();
    #[cfg(target_os = "android")]
    {
        // Auto-migrate saved Android configs away from desktop-only local_qwen3_asr / local_llama_server.
        let mut migrated = false;
        if matches!(
            initial_cfg.stt.backend,
            SttBackendKind::LocalQwen3Asr | SttBackendKind::LocalWhisper
        ) {
            initial_cfg.stt.backend = SttBackendKind::AndroidNativeSpeech;
            migrated = true;
        }
        if initial_cfg.translate.backend == TranslateBackendKind::LocalLlamaServer {
            initial_cfg.translate.backend = TranslateBackendKind::AndroidMlKit;
            migrated = true;
        }
        if migrated {
            let _ = initial_cfg.save_to_path(&config_path);
        }
    }
    if is_first_launch && let Ok(root) = initial_cfg.resolved_models_dir() {
        // On a fresh portable offline bundle launch, default Vision to local PaddleOCR v5 if bundled.
        if root.join("paddle-ocr-v5-mobile").join("det.onnx").is_file() {
            initial_cfg.vision.backend = VisionBackendKind::LocalPaddleOcr;
        }
        // Pick the lightest installed GGUF translator if present.
        for candidate in ["qwen3-0.6b-q4_k_m", "hy-mt1.5-1.8b-q4_k_m", "qwen3-1.7b-q4_k_m"] {
            if let Some(entry) = find_model(candidate)
                && let Some(first) = entry.files.first()
                && root.join(&entry.id).join(&first.filename).is_file()
            {
                initial_cfg.translate.local_model_id = candidate.to_string();
                break;
            }
        }
    }
    let pipeline = Arc::new(Pipeline::new(initial_cfg.clone()));
    let local_server = Arc::new(Mutex::new(LocalLlamaServer::new(18421)));

    let state = RuntimeState {
        pipeline: pipeline.clone(),
        config_path,
        local_server: local_server.clone(),
        #[cfg(windows)]
        audio_handles: Mutex::new(Vec::new()),
        #[cfg(not(windows))]
        mobile_audio_tx: Mutex::new(None),
        audio_tasks: Mutex::new(Vec::new()),
        conversation_active: Mutex::new(false),
        vision_task: Mutex::new(None),
    };

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    let builder = tauri::Builder::default()
        // Must be registered first: a second launch hands off to the running copy and exits,
        // instead of starting a second app + second llama-server and racing on config.json.
        .plugin(tauri_plugin_single_instance::init(|app, _argv, _cwd| {
            if let Some(win) = app.get_webview_window("main") {
                let _ = win.unminimize();
                let _ = win.show();
                let _ = win.set_focus();
            }
        }))
        .manage(state)
        .plugin(tauri_plugin_global_shortcut::Builder::new().build());

    #[cfg(any(target_os = "android", target_os = "ios"))]
    let builder = tauri::Builder::default().manage(state);

    builder
        .setup(move |app| {
            let app_handle = app.handle().clone();

            // Create the transparent click-through overlay window only on desktop.
            // Android hosts a single WebView Activity and uses BabelCaptureService.kt for overlays.
            #[cfg(desktop)]
            {
                if app.get_webview_window("overlay").is_none()
                    && let Err(e) = tauri::WebviewWindowBuilder::new(
                        app,
                        "overlay",
                        tauri::WebviewUrl::App("overlay.html".into()),
                    )
                    .title("BabelLens Overlay")
                    .inner_size(960.0, 540.0)
                    .transparent(true)
                    .decorations(false)
                    .always_on_top(true)
                    .skip_taskbar(true)
                    .visible(false)
                    .shadow(false)
                    .resizable(true)
                    .build()
                {
                    warn!("Could not create desktop overlay window: {e}");
                }
            }

            apply_main_window_settings(&app_handle, &initial_cfg);
            apply_overlay_settings(&app_handle, &initial_cfg);

            #[cfg(desktop)]
            {
                setup_desktop_tray(&app_handle);
                if let Some(main_win) = app.get_webview_window("main") {
                    let pipe_for_close = pipeline.clone();
                    let win_for_close = main_win.clone();
                    main_win.on_window_event(move |event| {
                        if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                            let close_to_tray = tauri::async_runtime::block_on(async {
                                pipe_for_close.config().await.window.close_to_tray
                            });
                            if close_to_tray {
                                api.prevent_close();
                                let _ = win_for_close.hide();
                            }
                        }
                    });
                }
            }

            #[cfg(not(any(target_os = "android", target_os = "ios")))]
            register_desktop_shortcuts(&app_handle, &initial_cfg);

            let mut rx = pipeline.subscribe();
            tauri::async_runtime::spawn(async move {
                loop {
                    match rx.recv().await {
                        Ok(evt) => {
                            if let Err(e) = app_handle.emit("pipeline-event", &evt) {
                                error!("failed to emit pipeline-event: {e}");
                            }
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Lagged(skipped)) => {
                            warn!("UI event forwarder lagged by {skipped} events; continuing");
                        }
                        Err(tokio::sync::broadcast::error::RecvError::Closed) => break,
                    }
                }
            });

            // Auto-start bundled local llama-server in the background for zero-setup offline translation.
            let startup_pipeline = pipeline.clone();
            let startup_srv = local_server.clone();
            let startup_app = app.handle().clone();
            tauri::async_runtime::spawn(async move {
                if let Err(e) = ensure_local_translation_ready(
                    &startup_pipeline,
                    &startup_srv,
                    Some(&startup_app),
                    false,
                )
                .await
                {
                    warn!("Auto-start local translation server skipped: {e}");
                }
            });

            info!("BabelLens initialized");
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_config,
            save_config,
            get_runtime_status,
            list_windows,
            list_processes,
            list_monitors,
            list_ocr_languages,
            get_history,
            clear_history,
            translate_manual,
            send_conversation_text,
            start_audio,
            stop_audio,
            push_mobile_audio_pcm,
            submit_mobile_transcript,
            start_conversation,
            stop_conversation,
            capture_once,
            submit_mobile_ocr_blocks,
            start_live_vision,
            stop_live_vision,
            list_models,
            recommend_models_cmd,
            download_model_cmd,
            delete_model_cmd,
            local_server_status,
            start_local_server,
            stop_local_server,
            toggle_overlay,
        ])
        .run(tauri::generate_context!())
        .expect("error while running BabelLens");
}
