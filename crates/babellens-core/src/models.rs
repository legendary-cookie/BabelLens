use std::path::{Path, PathBuf};

use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::io::AsyncWriteExt;

use crate::error::{BabelError, Result};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelKind {
    SttQwen3Asr,
    SttWhisper,
    Vad,
    OcrPaddle,
    TranslateGguf,
    VisionGguf,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelFileSpec {
    pub filename: String,
    pub url: String,
    /// Optional hex SHA-256 checksum. Verified after download if present.
    pub sha256: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelCatalogEntry {
    pub id: String,
    pub name: String,
    pub kind: ModelKind,
    pub description: String,
    pub approx_size_mb: u64,
    pub mobile_friendly: bool,
    pub files: Vec<ModelFileSpec>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ModelStatus {
    pub entry: ModelCatalogEntry,
    pub installed: bool,
    pub local_dir: PathBuf,
    pub installed_bytes: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DownloadProgress {
    pub model_id: String,
    pub file: String,
    pub downloaded_bytes: u64,
    pub total_bytes: Option<u64>,
    pub file_index: usize,
    pub total_files: usize,
}

/// Curated local models for Windows & Android.
pub fn default_model_catalog() -> Vec<ModelCatalogEntry> {
    vec![
        ModelCatalogEntry {
            id: "qwen3-asr-0.6b".into(),
            name: "Qwen3-ASR 0.6B (ONNX INT8 · 52 Languages)".into(),
            kind: ModelKind::SttQwen3Asr,
            description: "Official sherpa-onnx INT8 Qwen3-ASR 0.6B supporting 52 languages & dialects with strong code-switching.".into(),
            approx_size_mb: 940,
            mobile_friendly: true,
            files: vec![
                ModelFileSpec {
                    filename: "conv_frontend.onnx".into(),
                    url: "https://huggingface.co/csukuangfj2/sherpa-onnx-qwen3-asr-0.6B-int8-2026-03-25/resolve/main/conv_frontend.onnx".into(),
                    sha256: None,
                },
                ModelFileSpec {
                    filename: "encoder.int8.onnx".into(),
                    url: "https://huggingface.co/csukuangfj2/sherpa-onnx-qwen3-asr-0.6B-int8-2026-03-25/resolve/main/encoder.int8.onnx".into(),
                    sha256: None,
                },
                ModelFileSpec {
                    filename: "decoder.int8.onnx".into(),
                    url: "https://huggingface.co/csukuangfj2/sherpa-onnx-qwen3-asr-0.6B-int8-2026-03-25/resolve/main/decoder.int8.onnx".into(),
                    sha256: None,
                },
                ModelFileSpec {
                    filename: "tokenizer/vocab.json".into(),
                    url: "https://huggingface.co/csukuangfj2/sherpa-onnx-qwen3-asr-0.6B-int8-2026-03-25/resolve/main/tokenizer/vocab.json".into(),
                    sha256: None,
                },
                ModelFileSpec {
                    filename: "tokenizer/merges.txt".into(),
                    url: "https://huggingface.co/csukuangfj2/sherpa-onnx-qwen3-asr-0.6B-int8-2026-03-25/resolve/main/tokenizer/merges.txt".into(),
                    sha256: None,
                },
                ModelFileSpec {
                    filename: "tokenizer/tokenizer_config.json".into(),
                    url: "https://huggingface.co/csukuangfj2/sherpa-onnx-qwen3-asr-0.6B-int8-2026-03-25/resolve/main/tokenizer/tokenizer_config.json".into(),
                    sha256: None,
                },
            ],
        },
        ModelCatalogEntry {
            id: "qwen3-asr-1.7b".into(),
            name: "Qwen3-ASR 1.7B (ONNX INT8 · Max Accuracy)".into(),
            kind: ModelKind::SttQwen3Asr,
            description: "Highest-accuracy 52-language local ASR for noisy audio, accents, and code-switching (Windows desktop).".into(),
            approx_size_mb: 1850,
            mobile_friendly: false,
            files: vec![
                ModelFileSpec {
                    filename: "conv_frontend.onnx".into(),
                    url: "https://huggingface.co/chinayin/sherpa-onnx-qwen3-asr-1.7B-int8/resolve/main/conv_frontend.onnx".into(),
                    sha256: None,
                },
                ModelFileSpec {
                    filename: "encoder.int8.onnx".into(),
                    url: "https://huggingface.co/chinayin/sherpa-onnx-qwen3-asr-1.7B-int8/resolve/main/encoder.int8.onnx".into(),
                    sha256: None,
                },
                ModelFileSpec {
                    filename: "decoder.int8.onnx".into(),
                    url: "https://huggingface.co/chinayin/sherpa-onnx-qwen3-asr-1.7B-int8/resolve/main/decoder.int8.onnx".into(),
                    sha256: None,
                },
                ModelFileSpec {
                    filename: "tokenizer/vocab.json".into(),
                    url: "https://huggingface.co/chinayin/sherpa-onnx-qwen3-asr-1.7B-int8/resolve/main/tokenizer/vocab.json".into(),
                    sha256: None,
                },
                ModelFileSpec {
                    filename: "tokenizer/merges.txt".into(),
                    url: "https://huggingface.co/chinayin/sherpa-onnx-qwen3-asr-1.7B-int8/resolve/main/tokenizer/merges.txt".into(),
                    sha256: None,
                },
                ModelFileSpec {
                    filename: "tokenizer/tokenizer_config.json".into(),
                    url: "https://huggingface.co/chinayin/sherpa-onnx-qwen3-asr-1.7B-int8/resolve/main/tokenizer/tokenizer_config.json".into(),
                    sha256: None,
                },
            ],
        },
        ModelCatalogEntry {
            id: "silero-vad".into(),
            name: "Silero VAD v5 (ONNX)".into(),
            kind: ModelKind::Vad,
            description: "Ultra-lightweight voice activity detector (~2 MB) to segment speech cleanly before ASR.".into(),
            approx_size_mb: 2,
            mobile_friendly: true,
            files: vec![ModelFileSpec {
                filename: "silero_vad.onnx".into(),
                url: "https://github.com/k2-fsa/sherpa-onnx/releases/download/asr-models/silero_vad.onnx".into(),
                sha256: None,
            }],
        },
        ModelCatalogEntry {
            id: "paddle-ocr-v5-mobile".into(),
            name: "PaddleOCR v5 Multilingual (CJK + Latin)".into(),
            kind: ModelKind::OcrPaddle,
            description: "Pure-Rust local PaddleOCR v5 (DBNet + SVTR). Reads CJK, English, game HUDs & subtitles with zero OS packs.".into(),
            approx_size_mb: 165,
            mobile_friendly: true,
            files: vec![
                ModelFileSpec {
                    filename: "det.onnx".into(),
                    url: "https://huggingface.co/monkt/paddleocr-onnx/resolve/main/detection/v5/det.onnx".into(),
                    sha256: None,
                },
                ModelFileSpec {
                    filename: "rec.onnx".into(),
                    url: "https://huggingface.co/monkt/paddleocr-onnx/resolve/main/languages/chinese/rec.onnx".into(),
                    sha256: None,
                },
                ModelFileSpec {
                    filename: "dict.txt".into(),
                    url: "https://huggingface.co/monkt/paddleocr-onnx/resolve/main/languages/chinese/dict.txt".into(),
                    sha256: None,
                },
            ],
        },
        ModelCatalogEntry {
            id: "paddle-ocr-v5-en".into(),
            name: "PaddleOCR v5 English / Latin (Ultra-Light)".into(),
            kind: ModelKind::OcrPaddle,
            description: "Smaller, faster PaddleOCR v5 recognizer tailored for English and Latin scripts.".into(),
            approx_size_mb: 95,
            mobile_friendly: true,
            files: vec![
                ModelFileSpec {
                    filename: "det.onnx".into(),
                    url: "https://huggingface.co/monkt/paddleocr-onnx/resolve/main/detection/v5/det.onnx".into(),
                    sha256: None,
                },
                ModelFileSpec {
                    filename: "rec.onnx".into(),
                    url: "https://huggingface.co/monkt/paddleocr-onnx/resolve/main/languages/english/rec.onnx".into(),
                    sha256: None,
                },
                ModelFileSpec {
                    filename: "dict.txt".into(),
                    url: "https://huggingface.co/monkt/paddleocr-onnx/resolve/main/languages/english/dict.txt".into(),
                    sha256: None,
                },
            ],
        },
        ModelCatalogEntry {
            id: "qwen3-0.6b-q4_k_m".into(),
            name: "Qwen3 0.6B (Lightest · GGUF Q4_K_M)".into(),
            kind: ModelKind::TranslateGguf,
            description: "Smallest & fastest local translator (~380 MB) for maximum headroom on laptops and phones.".into(),
            approx_size_mb: 380,
            mobile_friendly: true,
            files: vec![ModelFileSpec {
                filename: "Qwen3-0.6B-Q4_K_M.gguf".into(),
                url: "https://huggingface.co/unsloth/Qwen3-0.6B-GGUF/resolve/main/Qwen3-0.6B-Q4_K_M.gguf".into(),
                sha256: None,
            }],
        },
        ModelCatalogEntry {
            id: "gemma-3-1b-q4_k_m".into(),
            name: "Gemma 3 1B (Fast Multilingual · GGUF Q4_K_M)".into(),
            kind: ModelKind::TranslateGguf,
            description: "Google's compact 1B multilingual model (~800 MB) — crisp step up from 0.6B with low RAM use.".into(),
            approx_size_mb: 806,
            mobile_friendly: true,
            files: vec![ModelFileSpec {
                filename: "gemma-3-1b-it-Q4_K_M.gguf".into(),
                url: "https://huggingface.co/unsloth/gemma-3-1b-it-GGUF/resolve/main/gemma-3-1b-it-Q4_K_M.gguf".into(),
                sha256: None,
            }],
        },
        ModelCatalogEntry {
            id: "hy-mt1.5-1.8b-q4_k_m".into(),
            name: "HY-MT1.5 1.8B (Dedicated Translator · Q4_K_M)".into(),
            kind: ModelKind::TranslateGguf,
            description: "Tencent's dedicated multilingual translator (~1.1 GB). Best quality-to-RAM ratio for 30+ languages.".into(),
            approx_size_mb: 1120,
            mobile_friendly: true,
            files: vec![ModelFileSpec {
                filename: "HY-MT1.5-1.8B-Q4_K_M.gguf".into(),
                url: "https://huggingface.co/tencent/HY-MT1.5-1.8B-GGUF/resolve/main/HY-MT1.5-1.8B-Q4_K_M.gguf".into(),
                sha256: None,
            }],
        },
        ModelCatalogEntry {
            id: "hy-mt1.5-1.8b-q8_0".into(),
            name: "HY-MT1.5 1.8B (High Precision · Q8_0)".into(),
            kind: ModelKind::TranslateGguf,
            description: "Near-lossless 8-bit quantization of Tencent's dedicated HY-MT1.5 1.8B translator for 16 GB+ devices.".into(),
            approx_size_mb: 1950,
            mobile_friendly: false,
            files: vec![ModelFileSpec {
                filename: "HY-MT1.5-1.8B-Q8_0.gguf".into(),
                url: "https://huggingface.co/tencent/HY-MT1.5-1.8B-GGUF/resolve/main/HY-MT1.5-1.8B-Q8_0.gguf".into(),
                sha256: None,
            }],
        },
        ModelCatalogEntry {
            id: "qwen3-1.7b-q4_k_m".into(),
            name: "Qwen3 1.7B (General Multilingual · Q4_K_M)".into(),
            kind: ModelKind::TranslateGguf,
            description: "Balanced general-purpose multilingual translator for desktop.".into(),
            approx_size_mb: 1200,
            mobile_friendly: true,
            files: vec![ModelFileSpec {
                filename: "Qwen3-1.7B-Q4_K_M.gguf".into(),
                url: "https://huggingface.co/unsloth/Qwen3-1.7B-GGUF/resolve/main/Qwen3-1.7B-Q4_K_M.gguf".into(),
                sha256: None,
            }],
        },
        ModelCatalogEntry {
            id: "qwen3-4b-q4_k_m".into(),
            name: "Qwen3 4B (Max Nuance · GGUF Q4_K_M)".into(),
            kind: ModelKind::TranslateGguf,
            description: "High-nuance local translation LLM for idioms, games, and technical text (16 GB+ devices).".into(),
            approx_size_mb: 2600,
            mobile_friendly: false,
            files: vec![ModelFileSpec {
                filename: "Qwen3-4B-Q4_K_M.gguf".into(),
                url: "https://huggingface.co/unsloth/Qwen3-4B-GGUF/resolve/main/Qwen3-4B-Q4_K_M.gguf".into(),
                sha256: None,
            }],
        },
    ]
}

pub fn model_dir(models_root: &Path, model_id: &str) -> PathBuf {
    models_root.join(model_id)
}

pub fn list_model_statuses(models_root: &Path) -> Vec<ModelStatus> {
    default_model_catalog()
        .into_iter()
        .map(|entry| {
            let dir = model_dir(models_root, &entry.id);
            let mut installed = !entry.files.is_empty();
            let mut installed_bytes = 0u64;
            for f in &entry.files {
                let p = dir.join(&f.filename);
                match std::fs::metadata(&p) {
                    Ok(meta) if meta.len() > 0 => installed_bytes += meta.len(),
                    _ => installed = false,
                }
            }
            ModelStatus {
                entry,
                installed,
                local_dir: dir,
                installed_bytes,
            }
        })
        .collect()
}

pub fn find_model(model_id: &str) -> Option<ModelCatalogEntry> {
    default_model_catalog().into_iter().find(|m| m.id == model_id)
}

/// Download all files for a catalog model into `models_root/<model_id>/` with progress callbacks.
pub async fn download_model<F>(
    client: &reqwest::Client,
    models_root: &Path,
    entry: &ModelCatalogEntry,
    mut on_progress: F,
) -> Result<PathBuf>
where
    F: FnMut(DownloadProgress),
{
    let dest_dir = model_dir(models_root, &entry.id);
    tokio::fs::create_dir_all(&dest_dir).await?;

    let total_files = entry.files.len();
    for (idx, file_spec) in entry.files.iter().enumerate() {
        let final_path = dest_dir.join(&file_spec.filename);
        if let Some(parent) = final_path.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }
        let tmp_path = final_path.with_extension("part");

        let resp = client
            .get(&file_spec.url)
            .send()
            .await?
            .error_for_status()?;
        let total_bytes = resp.content_length();

        let mut file = tokio::fs::File::create(&tmp_path).await?;
        let mut hasher = Sha256::new();
        let mut downloaded = 0u64;
        let mut stream = resp.bytes_stream();

        while let Some(chunk) = stream.next().await {
            let bytes = chunk?;
            file.write_all(&bytes).await?;
            hasher.update(&bytes);
            downloaded += bytes.len() as u64;
            on_progress(DownloadProgress {
                model_id: entry.id.clone(),
                file: file_spec.filename.clone(),
                downloaded_bytes: downloaded,
                total_bytes,
                file_index: idx + 1,
                total_files,
            });
        }
        file.flush().await?;
        drop(file);

        if let Some(expected) = &file_spec.sha256 {
            let actual = format!("{:x}", hasher.finalize());
            if !actual.eq_ignore_ascii_case(expected) {
                let _ = tokio::fs::remove_file(&tmp_path).await;
                return Err(BabelError::ChecksumMismatch {
                    file: file_spec.filename.clone(),
                    expected: expected.clone(),
                    actual,
                });
            }
        }

        tokio::fs::rename(&tmp_path, &final_path).await?;
    }

    Ok(dest_dir)
}

pub fn delete_model(models_root: &Path, model_id: &str) -> Result<()> {
    let dir = model_dir(models_root, model_id);
    if dir.exists() {
        std::fs::remove_dir_all(dir)?;
    }
    Ok(())
}
