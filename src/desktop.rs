use std::ptr::{null, null_mut};
use windows_sys::Win32::{
    Foundation::*,
    System::Power::*,
    UI::Input::KeyboardAndMouse::*,
    UI::WindowsAndMessaging::*,
};

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

fn child(parent: HWND, after: HWND, class: &str) -> HWND {
    unsafe { FindWindowExW(parent, after, wide(class).as_ptr(), null()) }
}

fn shell_def_view() -> HWND {
    let mut view = child(
        unsafe { FindWindowW(wide("Progman").as_ptr(), null()) },
        null_mut(),
        "SHELLDLL_DefView",
    );
    let mut worker = null_mut();
    while view.is_null() {
        worker = child(null_mut(), worker, "WorkerW");
        if worker.is_null() {
            return null_mut();
        }
        view = child(worker, null_mut(), "SHELLDLL_DefView");
    }
    view
}

fn icon_list() -> HWND {
    let view = shell_def_view();
    if view.is_null() {
        return null_mut();
    }
    child(view, null_mut(), "SysListView32")
}

/// Hides or restores Explorer's native desktop icon view so `DesktopGrid` is the sole icon owner.
pub fn hide_icons(hide: bool) {
    let view = shell_def_view();
    if view.is_null() {
        return;
    }
    unsafe {
        ShowWindowAsync(view, if hide { SW_HIDE } else { SW_SHOWNA });
    }
}

/// Starts the desktop icons `top` pixels lower, so the bar doesn't cover them. 0 undoes it.
pub fn shift_icons(top: i32) {
    let list = icon_list();
    if list.is_null() {
        return;
    }
    unsafe {
        let parent = GetParent(list);
        let mut area: RECT = std::mem::zeroed();
        GetClientRect(parent, &mut area);
        let mut now: RECT = std::mem::zeroed();
        GetWindowRect(list, &mut now);
        let mut origin: RECT = std::mem::zeroed();
        GetWindowRect(parent, &mut origin);
        if now.top - origin.top != top {
            SetWindowPos(
                list,
                null_mut(),
                0,
                top,
                area.right,
                area.bottom - top,
                SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
            );
        }
    }
}

/// Presses the keys together, then lets go.
pub fn keys(codes: &[u16]) {
    unsafe {
        for &k in codes {
            keybd_event(
                k as u8,
                0,
                if k == VK_LEFT || k == VK_RIGHT {
                    KEYEVENTF_EXTENDEDKEY
                } else {
                    0
                },
                0,
            );
        }
        for &k in codes.iter().rev() {
            keybd_event(k as u8, 0, KEYEVENTF_KEYUP, 0);
        }
    }
}

/// Tool windows stay visible on every virtual desktop.
pub fn keep_everywhere(title: &str) {
    unsafe {
        let window = FindWindowW(null(), wide(title).as_ptr());
        if window.is_null() {
            return;
        }
        let style = GetWindowLongW(window, GWL_EXSTYLE) as u32;
        if style & WS_EX_TOOLWINDOW == 0 {
            ShowWindow(window, SW_HIDE);
            SetWindowLongW(
                window,
                GWL_EXSTYLE,
                ((style | WS_EX_TOOLWINDOW) & !WS_EX_APPWINDOW) as i32,
            );
            ShowWindow(window, SW_SHOWNA);
        }
    }
}

/// Puts a window above the bar without stalling the UI thread.
pub fn raise(title: &str) {
    unsafe {
        let window = FindWindowW(null(), wide(title).as_ptr());
        if window.is_null() {
            return;
        }
        SetWindowPos(
            window,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS,
        );
    }
}

/// Lets clicks fall through the window while the drop-down is closed.
pub fn click_through(title: &str, on: bool) {
    unsafe {
        let window = FindWindowW(null(), wide(title).as_ptr());
        if window.is_null() {
            return;
        }
        let style = GetWindowLongW(window, GWL_EXSTYLE) as u32;
        let both = WS_EX_LAYERED | WS_EX_TRANSPARENT;
        let want = if on { style | both } else { style & !both };
        if want != style {
            SetWindowLongW(window, GWL_EXSTYLE, want as i32);
            if on {
                SetLayeredWindowAttributes(window, 0, 255, LWA_ALPHA);
            }
        }
    }
}

pub fn keep_awake(on: bool) {
    let display = if on {
        ES_DISPLAY_REQUIRED | ES_SYSTEM_REQUIRED
    } else {
        0
    };
    unsafe { SetThreadExecutionState(ES_CONTINUOUS | display) };
}
