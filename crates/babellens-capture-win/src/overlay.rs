use babellens_core::{BabelError, Result};
use windows::Win32::Foundation::{COLORREF, HWND};
use windows::Win32::UI::WindowsAndMessaging::{
    GWL_EXSTYLE, GetWindowLongW, LWA_ALPHA, SetLayeredWindowAttributes, SetWindowDisplayAffinity,
    SetWindowLongW, WDA_EXCLUDEFROMCAPTURE, WDA_NONE, WS_EX_LAYERED, WS_EX_NOACTIVATE,
    WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
};

/// Configure the main BabelLens window on Windows:
/// - `hide_from_capture`: sets `WDA_EXCLUDEFROMCAPTURE` so recording & screen-share apps
///   (OBS, Zoom, Google Meet, VooV, Teams, Discord) cannot see the BabelLens window.
/// - `opacity`: see-through window transparency (`0.30..=1.0`) via `WS_EX_LAYERED` + `LWA_ALPHA`.
pub fn configure_main_window(
    hwnd_raw: isize,
    hide_from_capture: bool,
    opacity: f32,
) -> Result<()> {
    let hwnd = HWND(hwnd_raw as *mut std::ffi::c_void);
    let alpha = (opacity.clamp(0.30, 1.0) * 255.0).round() as u8;
    unsafe {
        let affinity = if hide_from_capture {
            WDA_EXCLUDEFROMCAPTURE
        } else {
            WDA_NONE
        };
        SetWindowDisplayAffinity(hwnd, affinity).map_err(|e| {
            BabelError::Capture(format!("SetWindowDisplayAffinity failed: {e}"))
        })?;

        let mut ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        if alpha < 255 {
            ex_style |= WS_EX_LAYERED.0;
            SetWindowLongW(hwnd, GWL_EXSTYLE, ex_style as i32);
            SetLayeredWindowAttributes(hwnd, COLORREF(0), alpha, LWA_ALPHA).map_err(|e| {
                BabelError::Capture(format!("SetLayeredWindowAttributes failed: {e}"))
            })?;
        } else if (ex_style & WS_EX_LAYERED.0) != 0 {
            let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA);
            ex_style &= !WS_EX_LAYERED.0;
            SetWindowLongW(hwnd, GWL_EXSTYLE, ex_style as i32);
        }
    }
    Ok(())
}

/// Configure a Tauri overlay window's Win32 extended styles:
/// - `exclude_from_capture`: sets `WDA_EXCLUDEFROMCAPTURE` so screen capture NEVER sees the overlay
///   (prevents infinite OCR-of-translation feedback loops).
/// - `click_through`: sets `WS_EX_TRANSPARENT | WS_EX_LAYERED | WS_EX_NOACTIVATE` so clicks pass
///   directly to the underlying game/video/app.
pub fn configure_overlay_window(
    hwnd_raw: isize,
    click_through: bool,
    exclude_from_capture: bool,
) -> Result<()> {
    let hwnd = HWND(hwnd_raw as *mut std::ffi::c_void);
    unsafe {
        let affinity = if exclude_from_capture {
            WDA_EXCLUDEFROMCAPTURE
        } else {
            WDA_NONE
        };
        SetWindowDisplayAffinity(hwnd, affinity).map_err(|e| {
            BabelError::Capture(format!("SetWindowDisplayAffinity failed: {e}"))
        })?;

        let mut ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        ex_style |= WS_EX_TOOLWINDOW.0 | WS_EX_LAYERED.0;
        if click_through {
            ex_style |= WS_EX_TRANSPARENT.0 | WS_EX_NOACTIVATE.0;
        } else {
            ex_style &= !(WS_EX_TRANSPARENT.0 | WS_EX_NOACTIVATE.0);
        }
        SetWindowLongW(hwnd, GWL_EXSTYLE, ex_style as i32);
    }
    Ok(())
}
