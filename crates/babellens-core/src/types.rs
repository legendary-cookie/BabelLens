use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

/// Normalized bounding box in `[0.0, 1.0]` relative to the captured frame.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct NormalizedRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// Pixel-space rectangle on screen or inside a window.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PixelRect {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// What audio source the app should listen to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AudioSourceTarget {
    /// Windows WASAPI Process Loopback — isolates audio to a single app PID tree.
    ProcessLoopback { pid: u32, process_name: String },
    /// System-wide output loopback.
    SystemLoopback,
    /// Default or named microphone input.
    Microphone { device_name: Option<String> },
}

/// What visual source the app should watch / snip.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum VisualTarget {
    /// Isolate to a single window (HWND on Windows).
    Window {
        hwnd: isize,
        title: String,
        pid: u32,
        process_name: String,
    },
    /// Isolate to a specific display monitor.
    Monitor {
        id: String,
        name: String,
        rect: PixelRect,
    },
    /// Specific screen region (optionally scoped to a monitor).
    Region { rect: PixelRect },
}

impl VisualTarget {
    /// Short name shown above Lens results ("notepad.exe", "DISPLAY1", "1280×720").
    pub fn label(&self) -> String {
        match self {
            VisualTarget::Window { process_name, .. } => process_name.clone(),
            VisualTarget::Monitor { name, .. } => name.trim_start_matches("\\\\.\\").to_string(),
            VisualTarget::Region { rect } => format!("{}×{}", rect.width, rect.height),
        }
    }
}

/// Metadata for an enumerated running window.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WindowInfo {
    pub hwnd: isize,
    pub title: String,
    pub pid: u32,
    pub process_name: String,
    pub rect: PixelRect,
    pub is_minimized: bool,
}

/// Metadata for an enumerated running application process.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProcessInfo {
    pub pid: u32,
    pub name: String,
    pub exe_path: Option<String>,
    pub window_titles: Vec<String>,
}

/// Metadata for an enumerated display monitor.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MonitorInfo {
    pub id: String,
    pub name: String,
    pub rect: PixelRect,
    pub is_primary: bool,
    pub scale_factor: f32,
}

/// Mono 16 kHz PCM audio chunk ready for STT.
#[derive(Debug, Clone)]
pub struct AudioChunk {
    pub samples: Vec<f32>,
    pub sample_rate: u32,
    pub timestamp: DateTime<Utc>,
}

/// Output from an STT provider.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TranscriptSegment {
    pub id: Uuid,
    pub text: String,
    pub detected_language: Option<String>,
    pub confidence: Option<f32>,
    pub duration_ms: u64,
    pub provider: String,
    pub timestamp: DateTime<Utc>,
}

/// Output from a Translation provider.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TranslationResult {
    pub source_text: String,
    pub translated_text: String,
    pub source_language: Option<String>,
    pub target_language: String,
    pub provider: String,
    pub cached: bool,
}

/// A single recognized text block on screen with its bounding box.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OcrTextBlock {
    pub text: String,
    pub translated_text: Option<String>,
    pub bounds: NormalizedRect,
    pub confidence: Option<f32>,
}

/// Per-stage latency telemetry (milliseconds) attached to feed items.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LatencyMetrics {
    pub capture_ms: u64,
    pub inference_ms: u64,
    pub translate_ms: u64,
    pub total_ms: u64,
    pub cache_hits: usize,
    pub translated_count: usize,
}

/// Output from a Vision / OCR pass on a captured frame.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct VisionFrameResult {
    pub id: Uuid,
    pub blocks: Vec<OcrTextBlock>,
    pub full_text: String,
    pub translated_full_text: Option<String>,
    pub frame_width: u32,
    pub frame_height: u32,
    pub provider: String,
    pub latency: LatencyMetrics,
    pub timestamp: DateTime<Utc>,
    /// Window or display the frame was captured from, recorded at capture time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_label: Option<String>,
}

/// Speaker identity for two-way conversation mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum SpeakerRole {
    Person1,
    Person2,
    #[default]
    Unknown,
}

/// Combined feed item stored in session history and emitted to UI.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "modality", rename_all = "snake_case")]
pub enum FeedItem {
    Speech {
        id: Uuid,
        speaker: SpeakerRole,
        speaker_label: String,
        transcript: String,
        translation: Option<String>,
        source_language: Option<String>,
        target_language: String,
        stt_provider: String,
        translate_provider: Option<String>,
        latency: LatencyMetrics,
        timestamp: DateTime<Utc>,
    },
    Vision {
        id: Uuid,
        result: VisionFrameResult,
        target_language: String,
        translate_provider: Option<String>,
    },
}

/// Events emitted by the pipeline to any frontend (Tauri, CLI, Android).
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum PipelineEvent {
    FeedItem {
        item: Box<FeedItem>,
    },
    AudioLevel {
        speaker: SpeakerRole,
        rms: f32,
    },
    OverlayUpdate {
        blocks: Vec<OcrTextBlock>,
        subtitle: Option<String>,
        target_rect: Option<PixelRect>,
    },
    StatusChanged {
        audio_running: bool,
        vision_running: bool,
        conversation_running: bool,
        message: String,
    },
    Warning {
        message: String,
    },
    Error {
        message: String,
    },
}
