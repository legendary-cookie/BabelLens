use babellens_core::{BabelError, PixelRect, Result, VisualTarget};
use windows::Win32::Foundation::{HWND, RECT};
use windows::Win32::Graphics::Gdi::{
    BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, GetDIBits, ReleaseDC, SRCCOPY, SelectObject,
};
use windows::Win32::Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow};
use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;

/// Captured BGRA8 image frame with its screen-space bounding rectangle.
#[derive(Debug, Clone)]
pub struct CapturedFrame {
    pub width: u32,
    pub height: u32,
    /// Tightly packed BGRA8 pixels (`width * height * 4` bytes).
    pub bgra: Vec<u8>,
    pub screen_rect: PixelRect,
}

impl CapturedFrame {
    /// Encode BGRA8 frame as a fast PNG buffer (full resolution).
    pub fn encode_png(&self) -> Result<Vec<u8>> {
        self.encode_png_max_width(u32::MAX)
    }

    /// Encode BGRA8 frame as a fast RGB PNG, downscaling proportionally if `width > max_width`.
    /// For Vision LLMs (e.g. `max_width = 1280`), this cuts payload size by ~75% and speeds up encoding >2x.
    pub fn encode_png_max_width(&self, max_width: u32) -> Result<Vec<u8>> {
        let (out_w, out_h, rgb) = if self.width > max_width && max_width > 0 {
            let scale = max_width as f64 / self.width as f64;
            let dst_w = max_width;
            let dst_h = ((self.height as f64 * scale).round() as u32).max(1);
            let mut buf = Vec::with_capacity((dst_w * dst_h * 3) as usize);
            let src_w = self.width as usize;
            let src_h = self.height as usize;
            for y in 0..dst_h as usize {
                let sy = ((y * src_h) / dst_h as usize).min(src_h - 1);
                let row_off = sy * src_w * 4;
                for x in 0..dst_w as usize {
                    let sx = ((x * src_w) / dst_w as usize).min(src_w - 1);
                    let p = row_off + sx * 4;
                    buf.push(self.bgra[p + 2]); // R
                    buf.push(self.bgra[p + 1]); // G
                    buf.push(self.bgra[p]);     // B
                }
            }
            (dst_w, dst_h, buf)
        } else {
            let mut buf = Vec::with_capacity((self.width * self.height * 3) as usize);
            for px in self.bgra.chunks_exact(4) {
                buf.push(px[2]);
                buf.push(px[1]);
                buf.push(px[0]);
            }
            (self.width, self.height, buf)
        };

        let mut out = Vec::new();
        {
            let mut encoder = png::Encoder::new(&mut out, out_w, out_h);
            encoder.set_color(png::ColorType::Rgb);
            encoder.set_depth(png::BitDepth::Eight);
            encoder.set_compression(png::Compression::Fast);
            let mut writer = encoder
                .write_header()
                .map_err(|e| BabelError::Capture(format!("PNG header error: {e}")))?;
            writer
                .write_image_data(&rgb)
                .map_err(|e| BabelError::Capture(format!("PNG write error: {e}")))?;
        }
        Ok(out)
    }

    /// Detect hardware-DRM protected black frames (e.g. Netflix/Protected video).
    pub fn is_all_black(&self) -> bool {
        if self.bgra.len() < 4 {
            return true;
        }
        // Sample every 16th pixel for speed.
        for px in self.bgra.chunks_exact(4).step_by(16) {
            if px[0] > 4 || px[1] > 4 || px[2] > 4 {
                return false;
            }
        }
        true
    }
}

/// Fast strided luminance difference in `[0.0, 1.0]` between two BGRA frames of identical size.
/// Returns `1.0` if dimensions differ.
pub fn frame_diff_score(prev: &[u8], curr: &[u8]) -> f32 {
    if prev.len() != curr.len() || prev.is_empty() {
        return 1.0;
    }
    let step_pixels = 16usize;
    let mut total_diff = 0u64;
    let mut samples = 0u64;

    for (a, b) in prev
        .chunks_exact(4)
        .step_by(step_pixels)
        .zip(curr.chunks_exact(4).step_by(step_pixels))
    {
        let diff = (a[0] as i32 - b[0] as i32).abs()
            + (a[1] as i32 - b[1] as i32).abs()
            + (a[2] as i32 - b[2] as i32).abs();
        total_diff += diff as u64;
        samples += 1;
    }
    if samples == 0 {
        return 0.0;
    }
    (total_diff as f64 / (samples as f64 * 765.0)) as f32
}

/// Capture the configured visual target (strictly isolated to a window, monitor, or region).
pub fn capture_target(target: &VisualTarget) -> Result<CapturedFrame> {
    match target {
        VisualTarget::Window { hwnd, .. } => capture_window(*hwnd),
        VisualTarget::Monitor { rect, .. } | VisualTarget::Region { rect } => capture_screen_rect(*rect),
    }
}

/// RAII guard for Win32 GDI capture resources so early error returns never leak GDI handles.
struct GdiCaptureGuard {
    hdc_screen: windows::Win32::Graphics::Gdi::HDC,
    hdc_mem: windows::Win32::Graphics::Gdi::HDC,
    hbm: windows::Win32::Graphics::Gdi::HBITMAP,
    old_obj: windows::Win32::Graphics::Gdi::HGDIOBJ,
}

impl GdiCaptureGuard {
    unsafe fn new(width: u32, height: u32) -> Result<Self> {
        let hdc_screen = unsafe { GetDC(None) };
        if hdc_screen.is_invalid() {
            return Err(BabelError::Capture("GetDC(None) failed".into()));
        }
        let hdc_mem = unsafe { CreateCompatibleDC(Some(hdc_screen)) };
        if hdc_mem.is_invalid() {
            unsafe { ReleaseDC(None, hdc_screen) };
            return Err(BabelError::Capture("CreateCompatibleDC failed".into()));
        }
        let hbm = unsafe { CreateCompatibleBitmap(hdc_screen, width as i32, height as i32) };
        if hbm.is_invalid() {
            unsafe {
                let _ = DeleteDC(hdc_mem);
                ReleaseDC(None, hdc_screen);
            }
            return Err(BabelError::Capture("CreateCompatibleBitmap failed".into()));
        }
        let old_obj = unsafe { SelectObject(hdc_mem, hbm.into()) };
        Ok(Self {
            hdc_screen,
            hdc_mem,
            hbm,
            old_obj,
        })
    }
}

impl Drop for GdiCaptureGuard {
    fn drop(&mut self) {
        unsafe {
            if !self.old_obj.is_invalid() {
                SelectObject(self.hdc_mem, self.old_obj);
            }
            let _ = DeleteObject(self.hbm.into());
            let _ = DeleteDC(self.hdc_mem);
            ReleaseDC(None, self.hdc_screen);
        }
    }
}

/// Capture a specific window by HWND using `PrintWindow(PW_RENDERFULLCONTENT)`.
/// This isolates strictly to that window even when other windows overlap it.
pub fn capture_window(hwnd_raw: isize) -> Result<CapturedFrame> {
    let hwnd = HWND(hwnd_raw as *mut std::ffi::c_void);
    let mut rect = RECT::default();
    unsafe {
        GetWindowRect(hwnd, &mut rect)
            .map_err(|e| BabelError::Capture(format!("GetWindowRect failed: {e}")))?;
    }
    let width = (rect.right - rect.left).max(0) as u32;
    let height = (rect.bottom - rect.top).max(0) as u32;
    if width == 0 || height == 0 {
        return Err(BabelError::Capture("target window has zero size (minimized?)".into()));
    }

    let screen_rect = PixelRect {
        x: rect.left,
        y: rect.top,
        width,
        height,
    };

    unsafe {
        let gdi = GdiCaptureGuard::new(width, height)?;

        // PW_RENDERFULLCONTENT (0x2) captures DirectComposition / Chromium / modern GPU windows cleanly.
        let ok = PrintWindow(hwnd, gdi.hdc_mem, PRINT_WINDOW_FLAGS(2)).as_bool();
        if !ok {
            BitBlt(
                gdi.hdc_mem,
                0,
                0,
                width as i32,
                height as i32,
                Some(gdi.hdc_screen),
                rect.left,
                rect.top,
                SRCCOPY,
            )
            .map_err(|e| BabelError::Capture(format!("BitBlt fallback failed: {e}")))?;
        }

        let bgra = read_dib_bgra(gdi.hdc_mem, gdi.hbm, width, height)?;

        Ok(CapturedFrame {
            width,
            height,
            bgra,
            screen_rect,
        })
    }
}

/// Capture an arbitrary desktop rectangle (used for Monitor or Region isolation).
pub fn capture_screen_rect(rect: PixelRect) -> Result<CapturedFrame> {
    if rect.width == 0 || rect.height == 0 {
        return Err(BabelError::Capture("capture rect has zero size".into()));
    }
    unsafe {
        let gdi = GdiCaptureGuard::new(rect.width, rect.height)?;

        BitBlt(
            gdi.hdc_mem,
            0,
            0,
            rect.width as i32,
            rect.height as i32,
            Some(gdi.hdc_screen),
            rect.x,
            rect.y,
            SRCCOPY,
        )
        .map_err(|e| BabelError::Capture(format!("BitBlt failed: {e}")))?;

        let bgra = read_dib_bgra(gdi.hdc_mem, gdi.hbm, rect.width, rect.height)?;

        Ok(CapturedFrame {
            width: rect.width,
            height: rect.height,
            bgra,
            screen_rect: rect,
        })
    }
}

unsafe fn read_dib_bgra(
    hdc: windows::Win32::Graphics::Gdi::HDC,
    hbm: windows::Win32::Graphics::Gdi::HBITMAP,
    width: u32,
    height: u32,
) -> Result<Vec<u8>> {
    let mut bmi = BITMAPINFO {
        bmiHeader: BITMAPINFOHEADER {
            biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: width as i32,
            biHeight: -(height as i32), // top-down DIB
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB.0,
            ..Default::default()
        },
        ..Default::default()
    };

    let mut bgra = vec![0u8; (width as usize) * (height as usize) * 4];
    let lines = unsafe {
        GetDIBits(
            hdc,
            hbm,
            0,
            height,
            Some(bgra.as_mut_ptr() as *mut _),
            &mut bmi,
            DIB_RGB_COLORS,
        )
    };
    if lines == 0 {
        return Err(BabelError::Capture("GetDIBits returned 0 scanlines".into()));
    }
    Ok(bgra)
}
