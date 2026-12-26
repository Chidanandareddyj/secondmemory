#[cfg(windows)]
pub fn foreground_window() -> Option<(String, String, isize)> {
    use windows::Win32::UI::WindowsAndMessaging::{
        GetForegroundWindow, GetWindowTextW, GetWindowThreadProcessId,
    };
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.0.is_null() {
            return None;
        }
        let mut buf = [0u16; 512];
        let n = GetWindowTextW(hwnd, &mut buf);
        let title = String::from_utf16_lossy(&buf[..n as usize]);
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let app = process_name(pid).unwrap_or_else(|| format!("pid-{pid}"));
        Some((app, title, hwnd.0 as isize))
    }
}

#[cfg(windows)]
fn process_name(pid: u32) -> Option<String> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{
        OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
    };
    unsafe {
        let h = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(h, PROCESS_NAME_WIN32, windows::core::PWSTR(buf.as_mut_ptr()), &mut len);
        let _ = CloseHandle(h);
        ok.ok()?;
        let path = String::from_utf16_lossy(&buf[..len as usize]);
        Some(
            std::path::Path::new(&path)
                .file_name()?
                .to_string_lossy()
                .into_owned(),
        )
    }
}

#[cfg(not(windows))]
pub fn foreground_window() -> Option<(String, String, isize)> {
    None
}

/// True when the window opts out of screen capture (DRM/protected surfaces) or
/// is a known secure OS surface. Such windows must be skipped before UIA/OCR.
#[cfg(windows)]
pub fn is_window_protected(hwnd: isize) -> bool {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::GetWindowDisplayAffinity;
    if hwnd == 0 {
        return true;
    }
    let mut affinity = 0u32;
    unsafe {
        if GetWindowDisplayAffinity(HWND(hwnd as *mut _), &mut affinity).is_err() {
            // Fail closed when capture-protection state cannot be determined.
            return true;
        }
    }
    // WDA_NONE is 0. WDA_MONITOR (1) and WDA_EXCLUDEFROMCAPTURE (17) both
    // mark the surface as protected from capture.
    affinity != 0
}

#[cfg(not(windows))]
pub fn is_window_protected(_hwnd: isize) -> bool {
    false
}

/// Cheap check used between full captures: which window is in front, and has the
/// user touched the keyboard or mouse recently? Two Win32 calls, no COM, no pixels.
#[cfg(windows)]
pub fn foreground_probe() -> Option<(isize, u64)> {
    use windows::Win32::System::SystemInformation::GetTickCount;
    use windows::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    use windows::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.0.is_null() {
            return None;
        }
        let mut info = LASTINPUTINFO {
            cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
            dwTime: 0,
        };
        let idle_ms = if GetLastInputInfo(&mut info).as_bool() {
            GetTickCount().wrapping_sub(info.dwTime) as u64
        } else {
            0
        };
        Some((hwnd.0 as isize, idle_ms))
    }
}

#[cfg(not(windows))]
pub fn foreground_probe() -> Option<(isize, u64)> {
    None
}
