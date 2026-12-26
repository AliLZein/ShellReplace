//! Full screen: the picture alone on its monitor, without the frame and over the taskbar.
use std::{cell::Cell, ptr::null_mut};
use windows_sys::Win32::{
    Foundation::HWND,
    Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow},
    UI::WindowsAndMessaging::*,
};

// the frame and the place of the window before it filled the screen
thread_local! { static BEFORE: Cell<Option<(i32, WINDOWPLACEMENT)>> = const { Cell::new(None) } }

pub(super) fn on() -> bool {
    BEFORE.get().is_some()
}

pub(super) fn toggle(hwnd: HWND) {
    const FLAGS: u32 = SWP_FRAMECHANGED | SWP_NOOWNERZORDER;
    unsafe {
        if let Some((style, place)) = BEFORE.take() {
            SetWindowLongW(hwnd, GWL_STYLE, style);
            SetWindowPlacement(hwnd, &place);
            SetWindowPos(hwnd, null_mut(), 0, 0, 0, 0, FLAGS | SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER);
            return;
        }
        let mut place = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..std::mem::zeroed() };
        let mut m = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..std::mem::zeroed() };
        if GetWindowPlacement(hwnd, &mut place) == 0 || GetMonitorInfoW(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST), &mut m) == 0 {
            return;
        }
        let style = GetWindowLongW(hwnd, GWL_STYLE);
        BEFORE.set(Some((style, place)));
        SetWindowLongW(hwnd, GWL_STYLE, style & !(WS_OVERLAPPEDWINDOW as i32));
        let r = m.rcMonitor;
        SetWindowPos(hwnd, HWND_TOP, r.left, r.top, r.right - r.left, r.bottom - r.top, FLAGS);
    }
}
