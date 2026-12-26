use std::mem;
use std::ptr::null_mut;
use windows_sys::core::BOOL;
use windows_sys::Win32::{Foundation::*, Graphics::Dwm::*, System::Threading::*, UI::WindowsAndMessaging::*};

pub type Window = HWND;

fn process_id(window: HWND) -> u32 {
    let mut id = 0;
    unsafe { GetWindowThreadProcessId(window, &mut id) };
    id
}

pub fn process_name(id: u32) -> String {
    let path = path_of(id).unwrap_or_default();
    let name = std::path::Path::new(&path).file_stem().map(|n| n.to_string_lossy().into_owned());
    name.unwrap_or_else(|| "System sounds".into())
}

fn exe_path(window: HWND) -> Option<String> {
    path_of(process_id(window))
}

fn path_of(id: u32) -> Option<String> {
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, id);
        if process.is_null() {
            return None;
        }
        let mut buf = [0u16; 520];
        let mut len = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(process, 0, buf.as_mut_ptr(), &mut len);
        CloseHandle(process);
        (ok != 0).then(|| String::from_utf16_lossy(&buf[..len as usize]))
    }
}

unsafe extern "system" fn collect(window: HWND, data: LPARAM) -> BOOL {
    let list = &mut *(data as *mut Vec<(String, HWND)>);
    let mut cloaked = 0u32;
    DwmGetWindowAttribute(window, DWMWA_CLOAKED as _, &mut cloaked as *mut _ as _, 4);
    let tool = GetWindowLongW(window, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW != 0;
    if IsWindowVisible(window) != 0
        && cloaked == 0
        && !tool
        && GetWindow(window, GW_OWNER).is_null()
        && GetWindowTextLengthW(window) > 0
        && process_id(window) != std::process::id()
    {
        if let Some(path) = exe_path(window) {
            if !path.ends_with("ApplicationFrameHost.exe") && !list.iter().any(|(p, _)| *p == path) {
                list.push((path, window));
            }
        }
    }
    1
}

/// One window per running program, in a stable order.
pub fn running() -> Vec<(String, HWND)> {
    let mut list: Vec<(String, HWND)> = Vec::new();
    unsafe { EnumWindows(Some(collect), &mut list as *mut _ as LPARAM) };
    list.sort_by(|a, b| a.0.cmp(&b.0));
    list
}

pub fn focus(window: HWND) {
    unsafe {
        if IsIconic(window) != 0 {
            ShowWindow(window, SW_RESTORE);
        }
        SetForegroundWindow(window);
    }
}

pub fn close(window: HWND) {
    unsafe { PostMessageW(window, WM_CLOSE, 0, 0) };
}

/// Path of the program in front, unless it's this one.
pub fn active_path() -> Option<String> {
    let window = unsafe { GetForegroundWindow() };
    if process_id(window) == std::process::id() {
        return None;
    }
    exe_path(window)
}

pub fn cursor() -> (i32, i32) {
    let mut p = POINT { x: 0, y: 0 };
    unsafe { GetCursorPos(&mut p) };
    (p.x, p.y)
}

pub fn screen_height() -> i32 {
    unsafe { GetSystemMetrics(SM_CYSCREEN) }
}

struct CoverCheck {
    monitor: windows_sys::Win32::Graphics::Gdi::HMONITOR,
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
    found: bool,
}

unsafe extern "system" fn check_covered(window: HWND, data: LPARAM) -> BOOL {
    use windows_sys::Win32::Graphics::Gdi::*;
    let state = &mut *(data as *mut CoverCheck);
    if process_id(window) == std::process::id()
        || IsWindowVisible(window) == 0
        || IsIconic(window) != 0
    {
        return 1;
    }
    let mut cloaked = 0u32;
    DwmGetWindowAttribute(window, DWMWA_CLOAKED as _, &mut cloaked as *mut _ as _, 4);
    if cloaked != 0 {
        return 1;
    }
    let tool = GetWindowLongW(window, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW != 0;
    if tool || !GetWindow(window, GW_OWNER).is_null() {
        return 1;
    }
    if MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST) != state.monitor {
        return 1;
    }
    let mut class = [0u16; 32];
    let n = GetClassNameW(window, class.as_mut_ptr(), 32);
    let class = String::from_utf16_lossy(&class[..n.max(0) as usize]);
    if class == "Progman" || class == "WorkerW" || class == "Shell_TrayWnd" || class == "Shell_SecondaryTrayWnd" {
        return 1;
    }
    let mut r: RECT = mem::zeroed();
    GetWindowRect(window, &mut r);
    let fills_monitor = r.left <= state.left && r.top <= state.top && r.right >= state.right && r.bottom >= state.bottom;
    if IsZoomed(window) != 0 || fills_monitor {
        state.found = true;
        return 0; // stop enumerating early
    }
    1
}

/// Is ANY visible, non-minimized window maximized or fullscreen on the monitor holding this point?
pub fn covered(point: (i32, i32)) -> bool {
    use windows_sys::Win32::Graphics::Gdi::*;
    let (left, top, width, height, _) = crate::win::monitor_at(point);
    unsafe {
        let monitor = MonitorFromPoint(POINT { x: point.0, y: point.1 }, MONITOR_DEFAULTTONEAREST);
        let mut state = CoverCheck {
            monitor,
            left,
            top,
            right: left + width,
            bottom: top + height,
            found: false,
        };
        EnumWindows(Some(check_covered), &mut state as *mut _ as LPARAM);
        state.found
    }
}

/// Title of the active window, and whether ANY app covers the main monitor. None if it's ours.
pub fn foreground() -> Option<(String, Option<bool>)> {
    if process_id(unsafe { GetForegroundWindow() }) == std::process::id() {
        // Our own desktop counts as the desktop, not as one of our popups
        return (crate::win::active_title() == "DesktopGrid").then(|| ("Desktop".into(), Some(covered((0, 0)))));
    }
    Some((crate::win::active_title(), Some(covered((0, 0)))))
}

static OPEN_APPS: std::sync::Mutex<Vec<(String, isize)>> = std::sync::Mutex::new(Vec::new());

pub fn watch() {
    std::thread::spawn(|| loop {
        let list = running().into_iter().map(|(p, w)| (p, w as isize)).collect();
        *OPEN_APPS.lock().unwrap() = list;
        std::thread::sleep(std::time::Duration::from_millis(400));
    });
}

pub fn cached() -> Vec<(String, HWND)> {
    OPEN_APPS.lock().unwrap().iter().map(|(p, w)| (p.clone(), *w as HWND)).collect()
}

static MINIMIZED_FOR_DESKTOP: std::sync::Mutex<Vec<isize>> = std::sync::Mutex::new(Vec::new());

unsafe extern "system" fn collect_minimizable(window: HWND, data: LPARAM) -> BOOL {
    let list = &mut *(data as *mut Vec<HWND>);
    if process_id(window) == std::process::id()
        || IsWindowVisible(window) == 0
        || IsIconic(window) != 0
    {
        return 1;
    }
    let mut cloaked = 0u32;
    DwmGetWindowAttribute(window, DWMWA_CLOAKED as _, &mut cloaked as *mut _ as _, 4);
    if cloaked != 0 {
        return 1;
    }
    let tool = GetWindowLongW(window, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW != 0;
    if tool || !GetWindow(window, GW_OWNER).is_null() {
        return 1;
    }
    let mut class = [0u16; 32];
    let n = GetClassNameW(window, class.as_mut_ptr(), 32);
    let class = String::from_utf16_lossy(&class[..n.max(0) as usize]);
    if matches!(
        class.as_str(),
        "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
    ) {
        return 1;
    }
    list.push(window);
    1
}

unsafe extern "system" fn collect_all(window: HWND, data: LPARAM) -> BOOL {
    let list = &mut *(data as *mut Vec<(String, String, HWND)>);
    let mut cloaked = 0u32;
    DwmGetWindowAttribute(window, DWMWA_CLOAKED as _, &mut cloaked as *mut _ as _, 4);
    let tool = GetWindowLongW(window, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW != 0;
    if IsWindowVisible(window) != 0
        && cloaked == 0
        && !tool
        && GetWindow(window, GW_OWNER).is_null()
        && GetWindowTextLengthW(window) > 0
        && process_id(window) != std::process::id()
    {
        if let Some(path) = exe_path(window) {
            let mut buf = [0u16; 256];
            let n = GetWindowTextW(window, buf.as_mut_ptr(), 256);
            let title = String::from_utf16_lossy(&buf[..n.max(0) as usize]);
            if !title.is_empty() && !path.ends_with("ApplicationFrameHost.exe") {
                list.push((path, title, window));
            }
        }
    }
    1
}

/// Every visible top-level app window: `(exe_path, title, hwnd)`.
pub fn all_windows() -> Vec<(String, String, HWND)> {
    let mut list: Vec<(String, String, HWND)> = Vec::new();
    unsafe { EnumWindows(Some(collect_all), &mut list as *mut _ as LPARAM) };
    list
}

fn next_window_index(current: Option<usize>, count: usize) -> Option<usize> {
    if count == 0 {
        None
    } else {
        Some(current.map_or(0, |index| (index + 1) % count))
    }
}

/// Cycles through every visible window belonging to a docked application.
pub fn cycle_window(path: &str) {
    let matches: Vec<HWND> = all_windows()
        .into_iter()
        .filter(|(candidate, _, _)| candidate.eq_ignore_ascii_case(path))
        .map(|(_, _, window)| window)
        .collect();
    let foreground = unsafe { GetForegroundWindow() };
    let current = matches.iter().position(|&window| window == foreground);
    if let Some(next) = next_window_index(current, matches.len()) {
        focus(matches[next]);
    }
}

/// Minimizes all visible app windows (`Win+M`).
pub fn minimize_all() {
    let mut visible: Vec<HWND> = Vec::new();
    unsafe {
        EnumWindows(Some(collect_minimizable), &mut visible as *mut _ as LPARAM);
    }
    for hwnd in visible {
        unsafe {
            ShowWindowAsync(hwnd, SW_MINIMIZE);
        }
    }
}

/// Snaps the active window on its current monitor (Left=0, Right=1, Up=2, Down=3).
pub fn snap_window(dir: u8) {
    use windows_sys::Win32::Graphics::Gdi::*;
    unsafe {
        let hwnd = GetForegroundWindow();
        if hwnd.is_null() || process_id(hwnd) == std::process::id() {
            return;
        }
        let mut class = [0u16; 32];
        let n = GetClassNameW(hwnd, class.as_mut_ptr(), 32);
        let class = String::from_utf16_lossy(&class[..n.max(0) as usize]);
        if matches!(
            class.as_str(),
            "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
        ) {
            return;
        }
        let mut info: MONITORINFO = mem::zeroed();
        info.cbSize = mem::size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut info) == 0 {
            return;
        }
        let w = info.rcWork;
        let work_w = w.right - w.left;
        let work_h = w.bottom - w.top;
        match dir {
            0 => {
                if IsZoomed(hwnd) != 0 {
                    ShowWindow(hwnd, SW_RESTORE);
                }
                SetWindowPos(
                    hwnd,
                    null_mut(),
                    w.left,
                    w.top,
                    work_w / 2,
                    work_h,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            1 => {
                if IsZoomed(hwnd) != 0 {
                    ShowWindow(hwnd, SW_RESTORE);
                }
                SetWindowPos(
                    hwnd,
                    null_mut(),
                    w.left + work_w / 2,
                    w.top,
                    work_w - work_w / 2,
                    work_h,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
            }
            2 => {
                ShowWindowAsync(hwnd, SW_MAXIMIZE);
            }
            _ => {
                if IsZoomed(hwnd) != 0 {
                    ShowWindowAsync(hwnd, SW_RESTORE);
                } else {
                    ShowWindowAsync(hwnd, SW_MINIMIZE);
                }
            }
        }
    }
}

/// Minimizes all visible app windows to show the desktop; clicking again restores them.
pub fn show_desktop() {
    let mut visible: Vec<HWND> = Vec::new();
    unsafe {
        EnumWindows(Some(collect_minimizable), &mut visible as *mut _ as LPARAM);
    }
    if !visible.is_empty() {
        let mut saved = MINIMIZED_FOR_DESKTOP.lock().unwrap();
        saved.clear();
        for hwnd in visible {
            saved.push(hwnd as isize);
            unsafe {
                ShowWindowAsync(hwnd, SW_MINIMIZE);
            }
        }
        let desk = crate::system::find("DesktopGrid");
        if !desk.is_null() {
            unsafe {
                SetForegroundWindow(desk);
            }
        }
    } else {
        let saved: Vec<isize> = MINIMIZED_FOR_DESKTOP.lock().unwrap().drain(..).collect();
        for raw in saved {
            let hwnd = raw as HWND;
            unsafe {
                if IsWindow(hwnd) != 0 {
                    ShowWindowAsync(hwnd, SW_RESTORE);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::next_window_index;

    #[test]
    fn cycles_through_all_windows_and_starts_at_first_when_app_is_inactive() {
        assert_eq!(next_window_index(None, 3), Some(0));
        assert_eq!(next_window_index(Some(0), 3), Some(1));
        assert_eq!(next_window_index(Some(1), 3), Some(2));
        assert_eq!(next_window_index(Some(2), 3), Some(0));
    }

    #[test]
    fn empty_window_list_has_no_selection() {
        assert_eq!(next_window_index(None, 0), None);
    }
}
