# BabelLens

Cross-platform **Rust + Tauri v2** transcription, translation, and screen-vision app for **Windows (`.exe`)** and **Android (`.apk`)**.

## Key Capabilities
- **Fully Local, Cloud, or Custom Endpoints** (configured independently for STT, Translation, and Vision):
  - **Speech-to-Text (STT):** Local **Qwen3-ASR (`0.6B` / `1.7B`)** & Whisper via `sherpa-onnx` (`--features local-sherpa`), OpenAI, Groq, Gemini, or any **Custom OpenAI-compatible** `/v1/audio/transcriptions` endpoint.
  - **Translation:** Local **Qwen3 GGUF** via managed `llama-server` (or auto-detected Ollama / LM Studio), OpenAI, Gemini, DeepL, or any **Custom OpenAI-compatible** `/v1/chat/completions` endpoint.
  - **Screen Vision:** Fast local **Windows.Media.Ocr** (zero download, bounding boxes, <30 ms) + optional **Vision LLM** (local Qwen2.5-VL/Qwen3-VL, Gemini Vision, or custom OpenAI-compatible VLM) for stylized fonts, games, and manga.
- **Strict Windows Isolation (`.exe`):**
  - **Per-App Audio Isolation:** Uses Windows 10/11 **WASAPI Process Loopback** (`AUDIOCLIENT_ACTIVATION_TYPE_PROCESS_LOOPBACK`) to capture audio from a **single selected `.exe` / PID tree only** (plus system loopback & microphone modes).
  - **Per-Window / Monitor / Region Vision Isolation:** Captures a specific `HWND` via `PrintWindow(PW_RENDERFULLCONTENT)`, a specific `HMONITOR`, or a pixel region, gated by a fast frame-diff check.
  - **Anti-Feedback Transparent Overlay:** Click-through always-on-top overlay window using `WDA_EXCLUDEFROMCAPTURE` so it never captures its own translated text.
- **Built-in Model Manager:** Download Qwen3-ASR, Silero VAD, and Qwen3 GGUF weights on demand into your OS app-data directory.

## Workspace Layout
- `crates/babellens-core` — Shared Rust traits, config, audio resampling/WAV/VAD, LRU translation cache, local/cloud/custom providers, model downloader, and pipeline orchestrator.
- `crates/babellens-capture-win` — Windows native isolation crate (WASAPI Process Loopback, window/monitor/region capture, `Windows.Media.Ocr`, `WDA_EXCLUDEFROMCAPTURE` overlay).
- `apps/babellens-app` — Tauri v2 desktop + mobile app (React + TypeScript + Tailwind v4 UI + transparent click-through overlay).

## Development & Build (Windows)

```powershell
# 1. Run Rust unit + Windows capture + mock provider tests
cargo test --workspace

# 2. Build frontend (Main UI + Overlay)
cd apps/babellens-app
pnpm install
pnpm build

# 3. Run in dev mode
pnpm tauri dev

# 4. Build Windows .exe installer / standalone binary
pnpm tauri build

# Optional: enable embedded sherpa-onnx Qwen3-ASR local runtime
cargo build -p babellens-app --features local-sherpa
```

## Android Build
See [docs/android-setup.md](docs/android-setup.md) for Android NDK + `tauri android init` + MediaProjection / ML Kit setup.
