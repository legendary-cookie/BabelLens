BabelLens v0.10.6 — Full Offline Portable Bundle (Windows x64)
==============================================================

Unzip and double-click BabelLens.exe. Everything works offline out of the box
using the lightest end-to-end stack:

  1. Speech-to-Text (52 languages):  models/qwen3-asr-0.6b + models/silero-vad
  2. Screen Vision / OCR (all scripts): models/paddle-ocr-v5-mobile (pure-Rust ONNX)
  3. Local Translation:               models/qwen3-0.6b-q4_k_m + bin/llama-server.exe
     (starts silently on a free loopback port, 127.0.0.1:18421 when available,
      and stops together with BabelLens)

Only one copy of BabelLens runs at a time: launching it again brings the open
window to the front.

Want higher accuracy on a 16 GB+ or 32 GB+ machine?
Open Preferences -> Models to see the Hardware Auto-Detect recommendation tailored
to your RAM, CPU and GPU.

Packaging note: copy this file into the bundle root as README-OFFLINE.txt and
update the version line to match apps/babellens-app/src-tauri/Cargo.toml.
