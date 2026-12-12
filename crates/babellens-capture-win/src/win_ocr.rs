use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use babellens_core::{BabelError, NormalizedRect, OcrTextBlock, Result};
use windows::Globalization::Language;
use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Security::Cryptography::CryptographicBuffer;
use windows::core::HSTRING;

use crate::screen_capture::CapturedFrame;

static OCR_CACHE: OnceLock<Mutex<HashMap<String, OcrEngine>>> = OnceLock::new();

fn get_or_create_engine(language_tag: Option<&str>) -> Result<OcrEngine> {
    let key = language_tag
        .map(str::trim)
        .filter(|s| !s.is_empty() && *s != "auto")
        .unwrap_or("auto")
        .to_string();

    let map_mutex = OCR_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = map_mutex.lock()
        && let Some(engine) = guard.get(&key)
    {
        return Ok(engine.clone());
    }

    let engine = if key == "auto" {
        OcrEngine::TryCreateFromUserProfileLanguages().map_err(|e| {
            BabelError::Capture(format!("Windows OCR engine unavailable: {e}"))
        })?
    } else {
        let lang = Language::CreateLanguage(&HSTRING::from(&key))
            .map_err(|e| BabelError::Capture(format!("invalid OCR language '{key}': {e}")))?;
        OcrEngine::TryCreateFromLanguage(&lang).map_err(|e| {
            BabelError::Capture(format!(
                "Windows OCR language '{key}' is not installed on this PC: {e}"
            ))
        })?
    };

    if let Ok(mut guard) = map_mutex.lock() {
        guard.insert(key, engine.clone());
    }
    Ok(engine)
}

/// Run built-in Windows.Media.Ocr on a captured BGRA8 frame using a cached warm OcrEngine,
/// returning normalized bounding boxes.
pub fn recognize_frame(
    frame: &CapturedFrame,
    language_tag: Option<&str>,
) -> Result<Vec<OcrTextBlock>> {
    if frame.width == 0 || frame.height == 0 || frame.bgra.is_empty() {
        return Ok(Vec::new());
    }

    let engine = get_or_create_engine(language_tag)?;

    // Windows.Media.Ocr rejects images larger than OcrEngine::MaxImageDimension() (typically 2600px).
    // Downscale 4K+ frames proportionally while preserving exact normalized [0,1] bounding boxes.
    let max_dim = OcrEngine::MaxImageDimension().unwrap_or(2600).max(512);
    let (ocr_w, ocr_h, scaled_buf): (u32, u32, Option<Vec<u8>>) =
        if frame.width > max_dim || frame.height > max_dim {
            let scale = (max_dim as f64) / (frame.width.max(frame.height) as f64);
            let dst_w = ((frame.width as f64 * scale).floor() as u32).max(1);
            let dst_h = ((frame.height as f64 * scale).floor() as u32).max(1);
            let mut out = Vec::with_capacity((dst_w * dst_h * 4) as usize);
            let src_w = frame.width as usize;
            let src_h = frame.height as usize;
            for y in 0..dst_h as usize {
                let sy = ((y * src_h) / dst_h as usize).min(src_h - 1);
                let row = sy * src_w * 4;
                for x in 0..dst_w as usize {
                    let sx = ((x * src_w) / dst_w as usize).min(src_w - 1);
                    let p = row + sx * 4;
                    out.extend_from_slice(&frame.bgra[p..p + 4]);
                }
            }
            (dst_w, dst_h, Some(out))
        } else {
            (frame.width, frame.height, None)
        };

    let bgra_slice = scaled_buf.as_deref().unwrap_or(&frame.bgra);
    let ibuf = CryptographicBuffer::CreateFromByteArray(bgra_slice)
        .map_err(|e| BabelError::Capture(format!("CreateFromByteArray failed: {e}")))?;

    let bitmap = SoftwareBitmap::CreateCopyFromBuffer(
        &ibuf,
        BitmapPixelFormat::Bgra8,
        ocr_w as i32,
        ocr_h as i32,
    )
    .map_err(|e| BabelError::Capture(format!("SoftwareBitmap creation failed: {e}")))?;

    let ocr_result = engine
        .RecognizeAsync(&bitmap)
        .map_err(|e| BabelError::Capture(format!("RecognizeAsync start failed: {e}")))?
        .get()
        .map_err(|e| BabelError::Capture(format!("RecognizeAsync failed: {e}")))?;

    let lines = ocr_result
        .Lines()
        .map_err(|e| BabelError::Capture(format!("OCR Lines() failed: {e}")))?;

    let fw = ocr_w as f32;
    let fh = ocr_h as f32;
    let mut blocks = Vec::new();

    for line in lines {
        let text = line
            .Text()
            .map(|h| h.to_string_lossy())
            .unwrap_or_default();
        if text.trim().is_empty() {
            continue;
        }

        let mut min_x = f32::MAX;
        let mut min_y = f32::MAX;
        let mut max_x = f32::MIN;
        let mut max_y = f32::MIN;

        if let Ok(words) = line.Words() {
            for word in words {
                if let Ok(r) = word.BoundingRect() {
                    min_x = min_x.min(r.X);
                    min_y = min_y.min(r.Y);
                    max_x = max_x.max(r.X + r.Width);
                    max_y = max_y.max(r.Y + r.Height);
                }
            }
        }

        let bounds = if min_x < max_x && min_y < max_y {
            NormalizedRect {
                x: (min_x / fw).clamp(0.0, 1.0),
                y: (min_y / fh).clamp(0.0, 1.0),
                width: ((max_x - min_x) / fw).clamp(0.0, 1.0),
                height: ((max_y - min_y) / fh).clamp(0.0, 1.0),
            }
        } else {
            NormalizedRect {
                x: 0.0,
                y: 0.0,
                width: 1.0,
                height: 0.1,
            }
        };

        blocks.push(OcrTextBlock {
            text,
            translated_text: None,
            bounds,
            confidence: None,
        });
    }

    Ok(blocks)
}

/// List all Windows OCR language tags installed on this machine (e.g. `en-US`, `ja`, `zh-Hans-CN`).
pub fn installed_ocr_languages() -> Vec<String> {
    let Ok(langs) = OcrEngine::AvailableRecognizerLanguages() else {
        return Vec::new();
    };
    langs
        .into_iter()
        .filter_map(|l| l.LanguageTag().ok().map(|h| h.to_string_lossy()))
        .collect()
}
