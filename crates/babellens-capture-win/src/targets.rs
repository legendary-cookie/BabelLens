use std::collections::BTreeMap;
use std::ffi::OsString;
use std::os::windows::ffi::OsStringExt;

use babellens_core::{BabelError, MonitorInfo, PixelRect, ProcessInfo, Result, WindowInfo};
use windows::Win32::Foundation::{HWND, LPARAM, RECT};
use windows::Win32::Graphics::Gdi::{
    EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFOEXW,
};
use windows::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GWL_EXSTYLE, GetWindowLongW, GetWindowRect, GetWindowTextLengthW, GetWindowTextW,
    GetWindowThreadProcessId, IsIconic, IsWindowVisible, WS_EX_TOOLWINDOW,
};
use windows::core::{BOOL, PWSTR};

fn query_process_image(pid: u32) -> Option<String> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = vec![0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
        .is_ok();
        let _ = windows::Win32::Foundation::CloseHandle(handle);
        if !ok || len == 0 {
            return None;
        }
        let s = OsString::from_wide(&buf[..len as usize]);
        Some(s.to_string_lossy().into_owned())
    }
}

fn exe_basename(path: &str) -> String {
    std::path::Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string())
}

/// Enumerate all visible top-level application windows on Windows.
pub fn list_windows() -> Result<Vec<WindowInfo>> {
    struct State {
        windows: Vec<WindowInfo>,
        self_pid: u32,
    }

    unsafe extern "system" fn enum_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
        unsafe {
            let state = &mut *(lparam.0 as *mut State);
            if !IsWindowVisible(hwnd).as_bool() {
                return BOOL(1);
            }
            let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
            if (ex_style & WS_EX_TOOLWINDOW.0) != 0 {
                return BOOL(1);
            }
            let title_len = GetWindowTextLengthW(hwnd);
            if title_len <= 0 {
                return BOOL(1);
            }
            let mut title_buf = vec![0u16; (title_len + 1) as usize];
            let copied = GetWindowTextW(hwnd, &mut title_buf);
            if copied <= 0 {
                return BOOL(1);
            }
            let title = String::from_utf16_lossy(&title_buf[..copied as usize]);
            if title.trim().is_empty() {
                return BOOL(1);
            }

            let mut pid = 0u32;
            GetWindowThreadProcessId(hwnd, Some(&mut pid));
            if pid == 0 || pid == state.self_pid {
                return BOOL(1);
            }

            let mut rect = RECT::default();
            if GetWindowRect(hwnd, &mut rect).is_err() {
                return BOOL(1);
            }
            let w = (rect.right - rect.left).max(0) as u32;
            let h = (rect.bottom - rect.top).max(0) as u32;
            if w < 32 || h < 32 {
                return BOOL(1);
            }

            let process_name = query_process_image(pid)
                .map(|p| exe_basename(&p))
                .unwrap_or_else(|| format!("pid-{pid}"));

            state.windows.push(WindowInfo {
                hwnd: hwnd.0 as isize,
                title,
                pid,
                process_name,
                rect: PixelRect {
                    x: rect.left,
                    y: rect.top,
                    width: w,
                    height: h,
                },
                is_minimized: IsIconic(hwnd).as_bool(),
            });
            BOOL(1)
        }
    }

    let mut state = State {
        windows: Vec::new(),
        self_pid: std::process::id(),
    };
    unsafe {
        let _ = EnumWindows(Some(enum_proc), LPARAM(&mut state as *mut State as isize));
    }
    state
        .windows
        .sort_by(|a, b| a.process_name.to_lowercase().cmp(&b.process_name.to_lowercase()));
    Ok(state.windows)
}

/// Enumerate running user processes, enriched with any visible window titles.
pub fn list_processes() -> Result<Vec<ProcessInfo>> {
    let windows = list_windows().unwrap_or_default();
    let mut titles_by_pid: BTreeMap<u32, Vec<String>> = BTreeMap::new();
    for w in windows {
        titles_by_pid.entry(w.pid).or_default().push(w.title);
    }

    let mut out = Vec::new();
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)
            .map_err(|e| BabelError::Capture(format!("CreateToolhelp32Snapshot failed: {e}")))?;
        let mut entry = PROCESSENTRY32W {
            dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        if Process32FirstW(snap, &mut entry).is_ok() {
            loop {
                let pid = entry.th32ProcessID;
                let end = entry
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(entry.szExeFile.len());
                let name = String::from_utf16_lossy(&entry.szExeFile[..end]);
                let window_titles = titles_by_pid.remove(&pid).unwrap_or_default();
                if !window_titles.is_empty() {
                    let exe_path = query_process_image(pid);
                    out.push(ProcessInfo {
                        pid,
                        name,
                        exe_path,
                        window_titles,
                    });
                }
                if Process32NextW(snap, &mut entry).is_err() {
                    break;
                }
            }
        }
        let _ = windows::Win32::Foundation::CloseHandle(snap);
    }

    out.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
    Ok(out)
}

/// Enumerate connected display monitors with coordinates and DPI scaling.
pub fn list_monitors() -> Result<Vec<MonitorInfo>> {
    unsafe extern "system" fn enum_mon(
        hmon: HMONITOR,
        _hdc: HDC,
        _rect: *mut RECT,
        lparam: LPARAM,
    ) -> BOOL {
        unsafe {
            let monitors = &mut *(lparam.0 as *mut Vec<MonitorInfo>);
            let mut info = MONITORINFOEXW::default();
            info.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
            if GetMonitorInfoW(hmon, &mut info.monitorInfo as *mut _ as *mut _).as_bool() {
                let end = info
                    .szDevice
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(info.szDevice.len());
                let name = String::from_utf16_lossy(&info.szDevice[..end]);
                let rc = info.monitorInfo.rcMonitor;
                let is_primary = (info.monitorInfo.dwFlags & 1) != 0;
                let mut dpi_x = 96u32;
                let mut dpi_y = 96u32;
                let _ = GetDpiForMonitor(hmon, MDT_EFFECTIVE_DPI, &mut dpi_x, &mut dpi_y);
                monitors.push(MonitorInfo {
                    id: format!("hmon-{:x}", hmon.0 as usize),
                    name,
                    rect: PixelRect {
                        x: rc.left,
                        y: rc.top,
                        width: (rc.right - rc.left).max(0) as u32,
                        height: (rc.bottom - rc.top).max(0) as u32,
                    },
                    is_primary,
                    scale_factor: dpi_x as f32 / 96.0,
                });
            }
            BOOL(1)
        }
    }

    let mut monitors: Vec<MonitorInfo> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(
            None,
            None,
            Some(enum_mon),
            LPARAM(&mut monitors as *mut Vec<MonitorInfo> as isize),
        );
    }
    Ok(monitors)
}

/// Fetch the current bounding rectangle of a specific HWND.
pub fn get_window_rect(hwnd_raw: isize) -> Result<PixelRect> {
    let hwnd = HWND(hwnd_raw as *mut std::ffi::c_void);
    let mut rect = RECT::default();
    unsafe {
        GetWindowRect(hwnd, &mut rect)
            .map_err(|e| BabelError::Capture(format!("GetWindowRect failed: {e}")))?;
    }
    Ok(PixelRect {
        x: rect.left,
        y: rect.top,
        width: (rect.right - rect.left).max(0) as u32,
        height: (rect.bottom - rect.top).max(0) as u32,
    })
}
