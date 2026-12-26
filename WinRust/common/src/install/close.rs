//! Closes the WinRust Tools before a restart after an update.
use windows_sys::{Win32::{Foundation::{HWND, LPARAM}, UI::WindowsAndMessaging::{EnumWindows, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, WM_CLOSE}}, core::BOOL};

/// The visible top windows of these processes, with the process of each.
pub(super) fn windows_of(pids: &[u32]) -> Vec<(isize, u32)> {
    unsafe extern "system" fn collect(h: HWND, lp: LPARAM) -> BOOL {
        let mut pid = 0;
        unsafe {
            GetWindowThreadProcessId(h, &mut pid);
            if IsWindowVisible(h) != 0 {
                (*(lp as *mut Vec<(isize, u32)>)).push((h as isize, pid));
            }
        }
        1
    }
    let mut v: Vec<(isize, u32)> = vec![];
    unsafe { EnumWindows(Some(collect), &mut v as *mut _ as LPARAM) };
    v.retain(|(_, pid)| pids.contains(pid));
    v
}

/// Asks `windows` to close and waits up to 3 s for their processes to end: Notepad may hold unsaved text. Processes without
/// a window are ended. None is started again: which of the tools were open is not known.
pub(super) fn close(pids: &[u32], windows: &[(isize, u32)]) {
    for &(w, _) in windows {
        unsafe { PostMessageW(w as HWND, WM_CLOSE, 0, 0) };
    }
    for pid in pids.iter().filter(|pid| !windows.iter().any(|(_, p)| p == *pid)) {
        crate::proc::kill(*pid);
    }
    for _ in 0..15 {
        std::thread::sleep(std::time::Duration::from_millis(200));
        if !super::stale::running_exe_snapshot().iter().any(|(pid, ..)| pids.contains(pid)) {
            break;
        }
    }
}
