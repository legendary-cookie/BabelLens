use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use babellens_core::audio::EnergySegmenter;
use babellens_core::config::{AppConfig, VisionBackendKind};
use babellens_core::local_server::{LocalLlamaServer, LocalServerStatus};
use babellens_core::models::{
    DownloadProgress, ModelStatus, delete_model, download_model, find_model, list_model_statuses,
};
use babellens_core::providers::vision::{GeminiVision, OpenAiCompatVision, VisionProvider};
use babellens_core::{
    AudioChunk, FeedItem, MonitorInfo, Pipeline, PipelineEvent, PixelRect, ProcessInfo,
    VisualTarget, WindowInfo,
};
use chrono::Utc;
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, State};
use tokio::sync::{Mutex, mpsc};
use tokio::task::JoinHandle;
use tracing::{error, info, warn};

struct RuntimeState {
    pipeline: Arc<Pipeline>,
    config_path: PathBuf,
    local_server: Mutex<LocalLlamaServer>,
    #[cfg(windows)]
    audio_handle: Mutex<Option<babellens_capture_win::audio_loopback::AudioCaptureHandle>>,
    audio_task: Mutex<Option<JoinHandle<()>>>,
    vision_task: Mutex<Option<JoinHandle<()>>>,
}

#[derive(serde::Serialize)]
struct RuntimeStatus {
    audio_running: bool,
    vision_running: bool,
    platform: &'static str,
    local_sherpa_compiled: bool,
}

#[tauri::command]
async fn get_config(state: State<'_, RuntimeState>) -> Result<AppConfig, String> {
    Ok(state.pipeline.config().await)
}

#[tauri::command]
async fn save_config(
    app: AppHandle,
    state: State<'_, RuntimeState>,
    config: AppConfig,
) -> Result<(), String> {
    config
        .save_to_path(&state.config_path)
        .map_err(|e| e.to_string())?;
    state.pipeline.update_config(config.clone()).await;
    apply_overlay_settings(&app, &config);
    Ok(())
}

#[tauri::command]
async fn get_runtime_status(state: State<'_, RuntimeState>) -> Result<RuntimeStatus, String> {
    let audio_running = state.audio_task.lock().await.is_some();
    let vision_running = state.vision_task.lock().await.is_some();
    Ok(RuntimeStatus {
        audio_running,
        vision_running,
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
async fn clear_history(state: State<'_, RuntimeState>) -> Result<(), String> {
    state.pipeline.clear_history().await;
    Ok(())
}

#[tauri::command]
async fn translate_manual(
    state: State<'_, RuntimeState>,
    text: String,
) -> Result<serde_json::Value, String> {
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
    }))
}

#[tauri::command]
async fn start_audio(state: State<'_, RuntimeState>) -> Result<(), String> {
    stop_audio_inner(&state).await;

    #[cfg(windows)]
    {
        let cfg = state.pipeline.config().await;
        let target = cfg.isolation.audio_target.clone();
        let (tx, mut rx) = mpsc::channel::<Vec<f32>>(64);
        let handle = babellens_capture_win::audio_loopback::start_audio_capture(target, tx)
            .map_err(|e| e.to_string())?;
        *state.audio_handle.lock().await = Some(handle);

        let pipeline = state.pipeline.clone();
        let max_chunk_ms = (cfg.stt.max_chunk_secs.clamp(2.0, 20.0) * 1000.0) as u64;
        let task = tokio::spawn(async move {
            let mut segmenter = EnergySegmenter::new(16_000, 0.015, 550, max_chunk_ms);
            while let Some(samples) = rx.recv().await {
                if let Some(utterance) = segmenter.push(&samples) {
                    let chunk = AudioChunk {
                        samples: utterance,
                        sample_rate: 16_000,
                        timestamp: Utc::now(),
                    };
                    if let Err(e) = pipeline.process_audio_chunk(&chunk).await {
                        pipeline.emit(PipelineEvent::Error {
                            message: format!("Audio pipeline error: {e}"),
                        });
                    }
                }
            }
        });
        *state.audio_task.lock().await = Some(task);
        state.pipeline.emit(PipelineEvent::StatusChanged {
            audio_running: true,
            vision_running: state.vision_task.lock().await.is_some(),
            message: "Audio capture started".into(),
        });
        Ok(())
    }

    #[cfg(not(windows))]
    {
        Err("Audio capture on this platform is handled by the Android plugin".into())
    }
}

#[tauri::command]
async fn stop_audio(state: State<'_, RuntimeState>) -> Result<(), String> {
    stop_audio_inner(&state).await;
    state.pipeline.emit(PipelineEvent::StatusChanged {
        audio_running: false,
        vision_running: state.vision_task.lock().await.is_some(),
        message: "Audio capture stopped".into(),
    });
    Ok(())
}

async fn stop_audio_inner(state: &RuntimeState) {
    #[cfg(windows)]
    if let Some(mut handle) = state.audio_handle.lock().await.take() {
        handle.stop();
    }
    if let Some(task) = state.audio_task.lock().await.take() {
        task.abort();
    }
}

#[tauri::command]
async fn capture_once(
    app: AppHandle,
    state: State<'_, RuntimeState>,
    override_target: Option<VisualTarget>,
) -> Result<Option<FeedItem>, String> {
    let cfg = state.pipeline.config().await;
    let target = override_target
        .or(cfg.isolation.visual_target.clone())
        .ok_or_else(|| "Select a Window, Monitor, or Region target first".to_string())?;

    run_single_vision_pass(&app, &state.pipeline, &cfg, &target, None)
        .await
        .map_err(|e| e.to_string())
}

#[tauri::command]
async fn start_live_vision(
    app: AppHandle,
    state: State<'_, RuntimeState>,
) -> Result<(), String> {
    stop_vision_inner(&state).await;
    let cfg = state.pipeline.config().await;
    let target = cfg
        .isolation
        .visual_target
        .clone()
        .ok_or_else(|| "Select a Window, Monitor, or Region target before starting Live Vision".to_string())?;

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
    state.pipeline.emit(PipelineEvent::StatusChanged {
        audio_running: state.audio_task.lock().await.is_some(),
        vision_running: true,
        message: "Live Vision watcher started".into(),
    });
    Ok(())
}

#[tauri::command]
async fn stop_live_vision(state: State<'_, RuntimeState>) -> Result<(), String> {
    stop_vision_inner(&state).await;
    state.pipeline.emit(PipelineEvent::StatusChanged {
        audio_running: state.audio_task.lock().await.is_some(),
        vision_running: false,
        message: "Live Vision watcher stopped".into(),
    });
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
        let frame = tokio::task::spawn_blocking(move || {
            babellens_capture_win::screen_capture::capture_target(&target_clone)
        })
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())?;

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

        // Keep overlay aligned to target window if it moved/resized.
        sync_overlay_to_pixel_rect(app, frame.screen_rect);

        match cfg.vision.backend {
            VisionBackendKind::NativeOcr => {
                let lang = cfg.vision.ocr_language.clone();
                let w = frame.width;
                let h = frame.height;
                let rect = frame.screen_rect;
                let blocks = tokio::task::spawn_blocking(move || {
                    babellens_capture_win::win_ocr::recognize_frame(&frame, lang.as_deref())
                })
                .await
                .map_err(|e| e.to_string())?
                .map_err(|e| e.to_string())?;

                pipeline
                    .process_ocr_blocks(blocks, w, h, "windows-ocr", Some(rect))
                    .await
                    .map_err(|e| e.to_string())
            }
            VisionBackendKind::VisionLlmOpenAiCompat => {
                let png = frame.encode_png().map_err(|e| e.to_string())?;
                let vlm = OpenAiCompatVision::new(
                    format!("vlm:{}", cfg.vision.vlm_custom.model),
                    cfg.vision.vlm_custom.clone(),
                )
                .map_err(|e| e.to_string())?;
                let res = vlm
                    .recognize_and_translate(&png, frame.width, frame.height, &cfg.target_language)
                    .await
                    .map_err(|e| e.to_string())?;
                Ok(Some(
                    pipeline.publish_vlm_result(res, Some(frame.screen_rect)).await,
                ))
            }
            VisionBackendKind::VisionLlmGemini => {
                let png = frame.encode_png().map_err(|e| e.to_string())?;
                let vlm = GeminiVision::new(
                    cfg.vision.gemini_api_key.clone(),
                    cfg.vision.gemini_model.clone(),
                )
                .map_err(|e| e.to_string())?;
                let res = vlm
                    .recognize_and_translate(&png, frame.width, frame.height, &cfg.target_language)
                    .await
                    .map_err(|e| e.to_string())?;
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
    let cfg = state.pipeline.config().await;
    let root = cfg.resolved_models_dir().map_err(|e| e.to_string())?;
    delete_model(&root, &model_id).map_err(|e| e.to_string())
}

#[tauri::command]
async fn local_server_status(state: State<'_, RuntimeState>) -> Result<LocalServerStatus, String> {
    Ok(state.local_server.lock().await.status().await)
}

#[tauri::command]
async fn start_local_server(
    state: State<'_, RuntimeState>,
    llama_server_bin: String,
    model_id: String,
) -> Result<LocalServerStatus, String> {
    let cfg = state.pipeline.config().await;
    let root = cfg.resolved_models_dir().map_err(|e| e.to_string())?;
    let entry = find_model(&model_id).ok_or_else(|| format!("unknown model '{model_id}'"))?;
    let first_file = entry
        .files
        .first()
        .ok_or_else(|| "model has no files".to_string())?;
    let gguf_path = root.join(&entry.id).join(&first_file.filename);

    let mut srv = state.local_server.lock().await;
    srv.start(&PathBuf::from(llama_server_bin), &gguf_path)
        .await
        .map_err(|e| e.to_string())?;
    Ok(srv.status().await)
}

#[tauri::command]
async fn stop_local_server(state: State<'_, RuntimeState>) -> Result<LocalServerStatus, String> {
    let mut srv = state.local_server.lock().await;
    srv.stop().await;
    Ok(srv.status().await)
}

#[tauri::command]
async fn toggle_overlay(
    app: AppHandle,
    state: State<'_, RuntimeState>,
    visible: Option<bool>,
) -> Result<bool, String> {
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
        if let Some(target) = &cfg.isolation.visual_target {
            sync_overlay_rect(&app, target);
        }
        win.show().map_err(|e| e.to_string())?;
    } else {
        win.hide().map_err(|e| e.to_string())?;
    }
    Ok(should_show)
}

fn apply_overlay_settings(app: &AppHandle, cfg: &AppConfig) {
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

fn sync_overlay_rect(app: &AppHandle, target: &VisualTarget) {
    #[cfg(windows)]
    let rect = match target {
        VisualTarget::Window { hwnd, .. } => {
            babellens_capture_win::targets::get_window_rect(*hwnd).ok()
        }
        VisualTarget::Monitor { rect, .. } | VisualTarget::Region { rect } => Some(*rect),
    };
    #[cfg(not(windows))]
    let rect: Option<PixelRect> = None;

    if let Some(r) = rect {
        sync_overlay_to_pixel_rect(app, r);
    }
}

fn sync_overlay_to_pixel_rect(app: &AppHandle, rect: PixelRect) {
    let Some(win) = app.get_webview_window("overlay") else {
        return;
    };
    let _ = win.set_position(PhysicalPosition::new(rect.x, rect.y));
    let _ = win.set_size(PhysicalSize::new(rect.width.max(200), rect.height.max(120)));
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
    let initial_cfg = AppConfig::load_from_path(&config_path).unwrap_or_default();
    let pipeline = Arc::new(Pipeline::new(initial_cfg.clone()));

    let state = RuntimeState {
        pipeline: pipeline.clone(),
        config_path,
        local_server: Mutex::new(LocalLlamaServer::new(18421)),
        #[cfg(windows)]
        audio_handle: Mutex::new(None),
        audio_task: Mutex::new(None),
        vision_task: Mutex::new(None),
    };

    let mut builder = tauri::Builder::default().manage(state);

    #[cfg(not(any(target_os = "android", target_os = "ios")))]
    {
        builder = builder.plugin(tauri_plugin_global_shortcut::Builder::new().build());
    }

    builder
        .setup(move |app| {
            let app_handle = app.handle().clone();
            apply_overlay_settings(&app_handle, &initial_cfg);

            // Forward PipelineEvent broadcast stream to both `main` and `overlay` webviews.
            let mut rx = pipeline.subscribe();
            tauri::async_runtime::spawn(async move {
                while let Ok(evt) = rx.recv().await {
                    if let Err(e) = app_handle.emit("pipeline-event", &evt) {
                        error!("failed to emit pipeline-event: {e}");
                    }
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
            start_audio,
            stop_audio,
            capture_once,
            start_live_vision,
            stop_live_vision,
            list_models,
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
