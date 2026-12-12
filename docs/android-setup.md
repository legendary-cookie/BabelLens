# Android Build & Native Plugin Guide (Phase 5)

BabelLens uses Tauri v2's `#[cfg_attr(mobile, tauri::mobile_entry_point)]` entry point so the exact same Rust core (`babellens-core`) and React UI compile directly into an Android `.apk` / `.aab`.

## 1. Prerequisites
1. Install Android NDK (r26+ or r27) via Android Studio SDK Manager (`$env:ANDROID_HOME\ndk\<version>`), and set `ANDROID_NDK_HOME`.
2. Add Rust Android targets:
   ```powershell
   rustup target add aarch64-linux-android armv7-linux-androideabi x86_64-linux-android
   ```

## 2. Initialize & Build Android Project
```powershell
cd apps/babellens-app
pnpm tauri android init
pnpm tauri android dev   # or: pnpm tauri android build --apk
```

## 3. Android Native Capture Bridges (Kotlin Plugin)
To mirror Windows isolation on Android, add a Tauri Android Kotlin plugin providing:
- **Audio Capture:** `ForegroundService` (`FOREGROUND_SERVICE_TYPE_MEDIA_PROJECTION | FOREGROUND_SERVICE_TYPE_MICROPHONE`) using `AudioPlaybackCaptureConfiguration` (for apps that allow playback capture) with automatic `AudioRecord` microphone fallback.
- **Screen Vision:** `MediaProjection` + `ImageReader` → on-device **Google ML Kit Text Recognition** (or PNG frame passed to `babellens-core` Vision LLM).
- **Floating Overlay:** `WindowManager` with `TYPE_APPLICATION_OVERLAY` + `FLAG_NOT_TOUCHABLE` for translated subtitles/boxes over other apps.
- **Local Qwen3-ASR:** Build with `--features local-sherpa` and bundle `sherpa-onnx` Android `arm64-v8a` `.so` libraries; download `qwen3-asr-0.6b` + `silero-vad` in-app via the Model Manager.
