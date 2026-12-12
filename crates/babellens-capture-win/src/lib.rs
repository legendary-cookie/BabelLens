//! Windows native capture & isolation crate:
//! - App / Window / Monitor enumeration (`targets`)
//! - WASAPI Process Loopback per-PID audio isolation (`audio_loopback`)
//! - Isolated window / monitor / region screen capture + diff gating (`screen_capture`)
//! - Built-in Windows.Media.Ocr with bounding boxes (`win_ocr`)
//! - Click-through + WDA_EXCLUDEFROMCAPTURE anti-feedback overlay helpers (`overlay`)

#[cfg(windows)]
pub mod audio_loopback;
#[cfg(windows)]
pub mod overlay;
#[cfg(windows)]
pub mod screen_capture;
#[cfg(windows)]
pub mod targets;
#[cfg(windows)]
pub mod win_ocr;
