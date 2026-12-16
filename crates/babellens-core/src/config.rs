use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

#[cfg(not(target_os = "android"))]
use directories::ProjectDirs;
use serde::{Deserialize, Serialize};

#[cfg(not(target_os = "android"))]
use crate::error::BabelError;
use crate::error::Result;
use crate::types::{AudioSourceTarget, SpeakerRole, VisualTarget};

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub ui_language: String,     // UI display language ("en", "zh", "es", "fr", "ru", "ar", "ja", "ko", "de", "pt", "id", "vi")
    pub source_language: String, // "auto" or ISO-639-1 code
    pub target_language: String, // e.g. "en", "zh", "ja", "es"
    pub stt: SttConfig,
    pub translate: TranslateConfig,
    pub vision: VisionConfig,
    pub isolation: IsolationConfig,
    pub conversation: ConversationConfig,
    pub overlay: OverlayConfig,
    pub window: WindowConfig,
    pub tts: TtsConfig,
    pub hotkeys: HotkeyConfig,
    pub models_dir: Option<PathBuf>,
    /// Schema version for one-time migrations. A file without it reads as 0.
    #[serde(default)]
    pub config_version: u32,
}

/// Bump when a saved setting must be changed once for existing installs.
/// 1 (v0.10.6): `sync_audio_and_vision_target` was on by default and silently moved the
/// audio source whenever a Lens window was picked; existing configs get it turned off.
pub const CONFIG_VERSION: u32 = 1;

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            ui_language: "en".to_string(),
            source_language: "auto".to_string(),
            target_language: "en".to_string(),
            stt: SttConfig::default(),
            translate: TranslateConfig::default(),
            vision: VisionConfig::default(),
            isolation: IsolationConfig::default(),
            conversation: ConversationConfig::default(),
            overlay: OverlayConfig::default(),
            window: WindowConfig::default(),
            tts: TtsConfig::default(),
            hotkeys: HotkeyConfig::default(),
            models_dir: None,
            config_version: CONFIG_VERSION,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct CustomEndpointConfig {
    pub base_url: String,
    pub api_key: String,
    pub model: String,
    pub extra_headers: BTreeMap<String, String>,
    pub timeout_secs: u64,
}

impl Default for CustomEndpointConfig {
    fn default() -> Self {
        Self {
            base_url: "http://127.0.0.1:8080/v1".to_string(),
            api_key: String::new(),
            model: "qwen3-1.7b".to_string(),
            extra_headers: BTreeMap::new(),
            timeout_secs: 30,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SttBackendKind {
    LocalQwen3Asr,
    LocalWhisper,
    AndroidNativeSpeech,
    OpenAi,
    Groq,
    Gemini,
    CustomOpenAiCompat,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SttConfig {
    pub backend: SttBackendKind,
    /// Local model ID from catalog (e.g. "qwen3-asr-0.6b" or "qwen3-asr-1.7b").
    pub local_model_id: String,
    pub use_vad: bool,
    pub vad_threshold: f32,
    pub max_chunk_secs: f32,
    pub openai: CustomEndpointConfig,
    pub groq: CustomEndpointConfig,
    pub gemini_api_key: String,
    pub gemini_model: String,
    pub custom: CustomEndpointConfig,
}

impl Default for SttConfig {
    fn default() -> Self {
        #[cfg(target_os = "android")]
        let default_backend = SttBackendKind::AndroidNativeSpeech;
        #[cfg(not(target_os = "android"))]
        let default_backend = SttBackendKind::LocalQwen3Asr;

        Self {
            backend: default_backend,
            local_model_id: "qwen3-asr-0.6b".to_string(),
            use_vad: true,
            vad_threshold: 0.45,
            max_chunk_secs: 8.0,
            openai: CustomEndpointConfig {
                base_url: "https://api.openai.com/v1".to_string(),
                model: "gpt-4o-mini-transcribe".to_string(),
                ..Default::default()
            },
            groq: CustomEndpointConfig {
                base_url: "https://api.groq.com/openai/v1".to_string(),
                model: "whisper-large-v3-turbo".to_string(),
                ..Default::default()
            },
            gemini_api_key: String::new(),
            gemini_model: "gemini-2.5-flash".to_string(),
            custom: CustomEndpointConfig {
                base_url: "http://127.0.0.1:8081/v1".to_string(),
                model: "qwen3-asr-0.6b".to_string(),
                ..Default::default()
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TranslateBackendKind {
    LocalLlamaServer,
    AndroidMlKit,
    DeepSeek,
    OpenAi,
    Gemini,
    DeepL,
    CustomOpenAiCompat,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct TranslateConfig {
    pub enabled: bool,
    pub backend: TranslateBackendKind,
    pub local_model_id: String,
    pub local_server_url: String,
    pub system_prompt: String,
    pub deepseek: CustomEndpointConfig,
    pub openai: CustomEndpointConfig,
    pub gemini_api_key: String,
    pub gemini_model: String,
    pub deepl_api_key: String,
    pub deepl_free_tier: bool,
    pub custom: CustomEndpointConfig,
}

impl Default for TranslateConfig {
    fn default() -> Self {
        #[cfg(target_os = "android")]
        let default_backend = TranslateBackendKind::AndroidMlKit;
        #[cfg(not(target_os = "android"))]
        let default_backend = TranslateBackendKind::LocalLlamaServer;

        Self {
            enabled: true,
            backend: default_backend,
            local_model_id: "qwen3-0.6b-q4_k_m".to_string(),
            local_server_url: "http://127.0.0.1:18421/v1".to_string(),
            system_prompt: "You are a precise real-time translator. Translate the user's text into the requested target language naturally and concisely. Preserve the exact meaning, tone, slang, and profanity faithfully without censoring, softening, or omitting any words. Output ONLY the translation with no commentary or quotes.".to_string(),
            deepseek: CustomEndpointConfig {
                base_url: "https://api.deepseek.com/v1".to_string(),
                model: "deepseek-chat".to_string(),
                ..Default::default()
            },
            openai: CustomEndpointConfig {
                base_url: "https://api.openai.com/v1".to_string(),
                model: "gpt-4o-mini".to_string(),
                ..Default::default()
            },
            gemini_api_key: String::new(),
            gemini_model: "gemini-2.5-flash".to_string(),
            deepl_api_key: String::new(),
            deepl_free_tier: true,
            custom: CustomEndpointConfig {
                base_url: "http://127.0.0.1:11434/v1".to_string(),
                model: "qwen3:1.7b".to_string(),
                ..Default::default()
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VisionBackendKind {
    /// Built-in OS OCR (Windows.Media.Ocr / Android ML Kit) + configured Translator.
    NativeOcr,
    /// Pure-Rust local PaddleOCR (PP-OCRv5 ONNX via pure-onnx-ocr) — no OS language packs required.
    LocalPaddleOcr,
    /// OpenAI-compatible Vision LLM (local Qwen-VL via llama-server/Ollama, OpenAI GPT-4o, custom).
    VisionLlmOpenAiCompat,
    /// Google Gemini multimodal vision.
    VisionLlmGemini,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct VisionConfig {
    pub backend: VisionBackendKind,
    /// Live polling interval in milliseconds (default 1000 ms = 1 Hz).
    pub live_interval_ms: u64,
    /// Minimum normalized pixel-diff (0.0..1.0) required to re-run OCR/VLM.
    pub change_threshold: f32,
    pub ocr_language: Option<String>,
    pub vlm_custom: CustomEndpointConfig,
    pub gemini_api_key: String,
    pub gemini_model: String,
}

impl Default for VisionConfig {
    fn default() -> Self {
        Self {
            backend: VisionBackendKind::NativeOcr,
            live_interval_ms: 1000,
            change_threshold: 0.02,
            ocr_language: None,
            vlm_custom: CustomEndpointConfig {
                base_url: "http://127.0.0.1:11434/v1".to_string(),
                model: "qwen2.5vl:3b".to_string(),
                ..Default::default()
            },
            gemini_api_key: String::new(),
            gemini_model: "gemini-2.5-flash".to_string(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct IsolationConfig {
    pub audio_target: AudioSourceTarget,
    pub visual_target: Option<VisualTarget>,
    /// Keep audio and vision locked to the same app/window when a window is picked.
    pub sync_audio_and_vision_target: bool,
}

impl Default for IsolationConfig {
    fn default() -> Self {
        Self {
            audio_target: AudioSourceTarget::SystemLoopback,
            visual_target: None,
            sync_audio_and_vision_target: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ConversationConfig {
    pub person1_name: String,
    pub person1_language: String,
    pub person2_name: String,
    pub person2_language: String,
    /// When true, Windows captures Mic (Person 1) AND Isolated App/System Audio (Person 2) simultaneously.
    pub dual_channel_windows: bool,
    /// When true in single-mic mode, automatically identify Person 1 vs Person 2 by detected spoken language.
    pub auto_detect_speaker: bool,
    /// Active speaker fallback for manual single-mic mode.
    pub active_speaker: SpeakerRole,
}

impl Default for ConversationConfig {
    fn default() -> Self {
        Self {
            person1_name: "Person 1".to_string(),
            person1_language: "en".to_string(),
            person2_name: "Person 2".to_string(),
            person2_language: "ja".to_string(),
            dual_channel_windows: true,
            auto_detect_speaker: true,
            active_speaker: SpeakerRole::Person1,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum OverlayMode {
    SubtitleBar,
    InPlaceBoxes,
    Both,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct OverlayConfig {
    pub enabled: bool,
    pub mode: OverlayMode,
    pub click_through: bool,
    pub exclude_from_capture: bool,
    pub font_size_px: u32,
    pub opacity: f32,
}

impl Default for OverlayConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            mode: OverlayMode::Both,
            click_through: true,
            exclude_from_capture: true,
            font_size_px: 18,
            opacity: 0.88,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct WindowConfig {
    /// Hide the main BabelLens window from OBS, Zoom, Google Meet, VooV, Teams, Discord (WDA_EXCLUDEFROMCAPTURE).
    pub hide_from_capture: bool,
    /// Keep the main BabelLens window pinned above other apps.
    pub always_on_top: bool,
    /// Main window see-through opacity (0.30..=1.0).
    pub opacity: f32,
    /// Minimize/close to the Windows system tray to keep global hotkeys running quietly.
    pub close_to_tray: bool,
}

impl Default for WindowConfig {
    fn default() -> Self {
        Self {
            hide_from_capture: false,
            always_on_top: false,
            opacity: 1.0,
            close_to_tray: true,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct TtsConfig {
    /// Optional auto-speak for translated utterances (default: false).
    pub enabled: bool,
    /// Speech rate multiplier (0.7..=1.5).
    pub rate: f32,
}

impl Default for TtsConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            rate: 1.0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct HotkeyConfig {
    pub snip_translate: String,
    pub toggle_live_vision: String,
    pub toggle_audio: String,
    pub toggle_overlay: String,
}

impl Default for HotkeyConfig {
    fn default() -> Self {
        Self {
            snip_translate: "Ctrl+Shift+T".to_string(),
            toggle_live_vision: "Ctrl+Shift+V".to_string(),
            toggle_audio: "Ctrl+Shift+A".to_string(),
            toggle_overlay: "Ctrl+Shift+O".to_string(),
        }
    }
}

pub const REDACTED_SECRET_SENTINEL: &str = "••••••••";

fn mask_secret(s: &mut String) {
    if !s.trim().is_empty() {
        *s = REDACTED_SECRET_SENTINEL.to_string();
    }
}

fn preserve_if_redacted(incoming: &mut String, existing: &str) {
    if incoming == REDACTED_SECRET_SENTINEL {
        *incoming = existing.to_string();
    }
}

impl AppConfig {
    /// Return a copy of config with all API keys masked for safe delivery to the WebView UI.
    pub fn redacted_for_ui(&self) -> Self {
        let mut copy = self.clone();
        mask_secret(&mut copy.stt.openai.api_key);
        mask_secret(&mut copy.stt.groq.api_key);
        mask_secret(&mut copy.stt.gemini_api_key);
        mask_secret(&mut copy.stt.custom.api_key);
        mask_secret(&mut copy.translate.deepseek.api_key);
        mask_secret(&mut copy.translate.openai.api_key);
        mask_secret(&mut copy.translate.gemini_api_key);
        mask_secret(&mut copy.translate.deepl_api_key);
        mask_secret(&mut copy.translate.custom.api_key);
        mask_secret(&mut copy.vision.vlm_custom.api_key);
        mask_secret(&mut copy.vision.gemini_api_key);
        copy
    }

    /// Restore any masked sentinel fields from the previously saved config before persisting.
    pub fn merge_redacted_secrets(&mut self, existing: &Self) {
        preserve_if_redacted(&mut self.stt.openai.api_key, &existing.stt.openai.api_key);
        preserve_if_redacted(&mut self.stt.groq.api_key, &existing.stt.groq.api_key);
        preserve_if_redacted(&mut self.stt.gemini_api_key, &existing.stt.gemini_api_key);
        preserve_if_redacted(&mut self.stt.custom.api_key, &existing.stt.custom.api_key);
        preserve_if_redacted(&mut self.translate.deepseek.api_key, &existing.translate.deepseek.api_key);
        preserve_if_redacted(&mut self.translate.openai.api_key, &existing.translate.openai.api_key);
        preserve_if_redacted(&mut self.translate.gemini_api_key, &existing.translate.gemini_api_key);
        preserve_if_redacted(&mut self.translate.deepl_api_key, &existing.translate.deepl_api_key);
        preserve_if_redacted(&mut self.translate.custom.api_key, &existing.translate.custom.api_key);
        preserve_if_redacted(&mut self.vision.vlm_custom.api_key, &existing.vision.vlm_custom.api_key);
        preserve_if_redacted(&mut self.vision.gemini_api_key, &existing.vision.gemini_api_key);
    }

    pub fn default_data_dir() -> Result<PathBuf> {
        #[cfg(target_os = "android")]
        {
            return Ok(PathBuf::from("/data/data/io.babellens.app/files"));
        }
        #[cfg(not(target_os = "android"))]
        {
            let dirs = ProjectDirs::from("io", "babellens", "BabelLens")
                .ok_or_else(|| BabelError::Config("cannot resolve OS app-data directory".into()))?;
            Ok(dirs.data_local_dir().to_path_buf())
        }
    }

    pub fn default_config_path() -> Result<PathBuf> {
        #[cfg(target_os = "android")]
        {
            return Ok(PathBuf::from("/data/data/io.babellens.app/files/config.json"));
        }
        #[cfg(not(target_os = "android"))]
        {
            let dirs = ProjectDirs::from("io", "babellens", "BabelLens")
                .ok_or_else(|| BabelError::Config("cannot resolve OS config directory".into()))?;
            Ok(dirs.config_dir().join("config.json"))
        }
    }

    pub fn resolved_models_dir(&self) -> Result<PathBuf> {
        if let Some(dir) = &self.models_dir {
            return Ok(dir.clone());
        }
        // Portable bundle support: if a `models/` directory sits next to the executable, use it immediately!
        if let Ok(exe) = std::env::current_exe()
            && let Some(exe_dir) = exe.parent()
        {
            let portable = exe_dir.join("models");
            if portable.is_dir() {
                return Ok(portable);
            }
        }
        Ok(Self::default_data_dir()?.join("models"))
    }

    pub fn load_from_path(path: &Path) -> Result<Self> {
        if !path.exists() {
            return Ok(Self::default());
        }
        let raw = std::fs::read_to_string(path)?;
        let mut cfg: Self = serde_json::from_str(&raw)?;
        cfg.migrate();
        Ok(cfg)
    }

    /// Apply one-time changes to configs saved by older versions.
    pub fn migrate(&mut self) {
        if self.config_version < 1 {
            self.isolation.sync_audio_and_vision_target = false;
        }
        self.config_version = self.config_version.max(CONFIG_VERSION);
    }

    pub fn save_to_path(&self, path: &Path) -> Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let json = serde_json::to_string_pretty(self)?;
        // Atomic write via sibling temp file to prevent corrupting config on crash/power loss.
        let tmp = path.with_extension("json.tmp");
        std::fs::write(&tmp, json)?;
        std::fs::rename(&tmp, path)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_config_gets_audio_sync_turned_off_once() {
        let old = r#"{"isolation": {"sync_audio_and_vision_target": true}}"#;
        let mut cfg: AppConfig = serde_json::from_str(old).unwrap();
        assert_eq!(cfg.config_version, 0);
        cfg.migrate();
        assert!(!cfg.isolation.sync_audio_and_vision_target);
        assert_eq!(cfg.config_version, CONFIG_VERSION);

        // A user who turns it back on keeps it after the next load.
        cfg.isolation.sync_audio_and_vision_target = true;
        let saved = serde_json::to_string(&cfg).unwrap();
        let mut again: AppConfig = serde_json::from_str(&saved).unwrap();
        again.migrate();
        assert!(again.isolation.sync_audio_and_vision_target);
    }

    #[test]
    fn new_config_is_current_and_sync_off() {
        let cfg = AppConfig::default();
        assert_eq!(cfg.config_version, CONFIG_VERSION);
        assert!(!cfg.isolation.sync_audio_and_vision_target);
    }
}
