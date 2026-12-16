export interface PixelRect {
  x: number;
  y: number;
  width: number;
  height: number;
}

export interface NormalizedRect {
  x: number;
  y: number;
  width: number;
  height: number;
}

export type SpeakerRole = "person1" | "person2" | "unknown";

export interface LatencyMetrics {
  capture_ms: number;
  inference_ms: number;
  translate_ms: number;
  total_ms: number;
  cache_hits: number;
  translated_count: number;
}

export type AudioSourceTarget =
  | { kind: "process_loopback"; pid: number; process_name: string }
  | { kind: "system_loopback" }
  | { kind: "microphone"; device_name: string | null };

export type VisualTarget =
  | { kind: "window"; hwnd: number; title: string; pid: number; process_name: string }
  | { kind: "monitor"; id: string; name: string; rect: PixelRect }
  | { kind: "region"; rect: PixelRect };

export interface WindowInfo {
  hwnd: number;
  title: string;
  pid: number;
  process_name: string;
  rect: PixelRect;
  is_minimized: boolean;
}

export interface ProcessInfo {
  pid: number;
  name: string;
  exe_path: string | null;
  window_titles: string[];
}

export interface MonitorInfo {
  id: string;
  name: string;
  rect: PixelRect;
  is_primary: boolean;
  scale_factor: number;
}

export interface CustomEndpointConfig {
  base_url: string;
  api_key: string;
  model: string;
  extra_headers: Record<string, string>;
  timeout_secs: number;
}

export type SttBackendKind =
  | "local_qwen3_asr"
  | "local_whisper"
  | "android_native_speech"
  | "open_ai"
  | "groq"
  | "gemini"
  | "custom_open_ai_compat";

export type TranslateBackendKind =
  | "local_llama_server"
  | "android_ml_kit"
  | "deep_seek"
  | "open_ai"
  | "gemini"
  | "deep_l"
  | "custom_open_ai_compat";

export type VisionBackendKind =
  | "native_ocr"
  | "local_paddle_ocr"
  | "vision_llm_open_ai_compat"
  | "vision_llm_gemini";

export type OverlayMode = "subtitle_bar" | "in_place_boxes" | "both";

export interface AppConfig {
  /** Schema version for one-time migrations (backend-owned; round-trip it unchanged). */
  config_version?: number;
  ui_language: string;
  source_language: string;
  target_language: string;
  stt: {
    backend: SttBackendKind;
    local_model_id: string;
    use_vad: boolean;
    vad_threshold: number;
    max_chunk_secs: number;
    openai: CustomEndpointConfig;
    groq: CustomEndpointConfig;
    gemini_api_key: string;
    gemini_model: string;
    custom: CustomEndpointConfig;
  };
  translate: {
    enabled: boolean;
    backend: TranslateBackendKind;
    local_model_id: string;
    local_server_url: string;
    system_prompt: string;
    deepseek: CustomEndpointConfig;
    openai: CustomEndpointConfig;
    gemini_api_key: string;
    gemini_model: string;
    deepl_api_key: string;
    deepl_free_tier: boolean;
    custom: CustomEndpointConfig;
  };
  vision: {
    backend: VisionBackendKind;
    live_interval_ms: number;
    change_threshold: number;
    ocr_language: string | null;
    vlm_custom: CustomEndpointConfig;
    gemini_api_key: string;
    gemini_model: string;
  };
  isolation: {
    audio_target: AudioSourceTarget;
    visual_target: VisualTarget | null;
    sync_audio_and_vision_target: boolean;
  };
  conversation: {
    person1_name: string;
    person1_language: string;
    person2_name: string;
    person2_language: string;
    dual_channel_windows: boolean;
    auto_detect_speaker: boolean;
    active_speaker: SpeakerRole;
  };
  overlay: {
    enabled: boolean;
    mode: OverlayMode;
    click_through: boolean;
    exclude_from_capture: boolean;
    font_size_px: number;
    opacity: number;
  };
  window: {
    hide_from_capture: boolean;
    always_on_top: boolean;
    opacity: number;
    close_to_tray: boolean;
  };
  tts: {
    enabled: boolean;
    rate: number;
  };
  hotkeys: {
    snip_translate: string;
    toggle_live_vision: string;
    toggle_audio: string;
    toggle_overlay: string;
  };
  models_dir: string | null;
}

export interface OcrTextBlock {
  text: string;
  translated_text: string | null;
  bounds: NormalizedRect;
  confidence: number | null;
}

export interface VisionFrameResult {
  id: string;
  blocks: OcrTextBlock[];
  full_text: string;
  translated_full_text: string | null;
  frame_width: number;
  frame_height: number;
  provider: string;
  latency: LatencyMetrics;
  timestamp: string;
  /** Window or display the frame was captured from (set by the backend at capture time). */
  source_label?: string | null;
}

export type FeedItem =
  | {
      modality: "speech";
      id: string;
      speaker: SpeakerRole;
      speaker_label: string;
      transcript: string;
      translation: string | null;
      source_language: string | null;
      target_language: string;
      stt_provider: string;
      translate_provider: string | null;
      latency: LatencyMetrics;
      timestamp: string;
    }
  | {
      modality: "vision";
      id: string;
      result: VisionFrameResult;
      target_language: string;
      translate_provider: string | null;
    };

export type PipelineEvent =
  | { type: "feed_item"; item: FeedItem }
  | { type: "audio_level"; speaker: SpeakerRole; rms: number }
  | {
      type: "overlay_update";
      blocks: OcrTextBlock[];
      subtitle: string | null;
      target_rect: PixelRect | null;
    }
  | {
      type: "status_changed";
      audio_running: boolean;
      vision_running: boolean;
      conversation_running: boolean;
      message: string;
    }
  | { type: "warning"; message: string }
  | { type: "error"; message: string };

export interface ModelStatus {
  entry: {
    id: string;
    name: string;
    kind: string;
    description: string;
    approx_size_mb: number;
    mobile_friendly: boolean;
  };
  installed: boolean;
  local_dir: string;
  installed_bytes: number;
}

export interface DownloadProgress {
  model_id: string;
  file: string;
  downloaded_bytes: number;
  total_bytes: number | null;
  file_index: number;
  total_files: number;
}

export interface RuntimeStatus {
  audio_running: boolean;
  vision_running: boolean;
  conversation_running: boolean;
  platform: string;
  local_sherpa_compiled: boolean;
}

export interface LocalServerStatus {
  running: boolean;
  base_url: string;
  model_path: string | null;
  detected_external: string | null;
  bundled_bin: string | null;
}

export interface HardwareSpecs {
  total_ram_mb: number;
  available_ram_mb: number;
  reserved_headroom_mb: number;
  ai_budget_mb: number;
  cpu_cores: number;
  free_disk_mb: number;
  gpu_name: string | null;
  gpu_vram_mb: number;
  platform: string;
}

export interface HardwareRecommendation {
  specs: HardwareSpecs;
  tier: "light" | "balanced" | "high";
  tier_label: string;
  reason: string;
  recommended_model_ids: string[];
  missing_model_ids: string[];
  lightest_model_ids: string[];
  estimated_ram_mb: number;
  estimated_disk_mb: number;
  remaining_headroom_mb: number;
}
