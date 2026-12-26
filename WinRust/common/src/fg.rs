//! Bringing our own popup (Start, the search card) to the front with the keyboard focus. Windows refuses the foreground to a
//! process that did not get the last input: the popup then shows, but typing goes to the old window (#72). Used by topbar
//! and rs-launcher; call it on the thread that owns `h`.
//!
//! The trick used to be synthetic input: tap Alt with `SendInput`, which makes Windows treat us as the last-input process and
//! let `SetForegroundWindow` through. That keystroke lands in whichever window is in front at that moment, and Chromium-based
//! apps (Edge, Chrome, installed web apps) switch into their menu / keyboard-capture state on it. Combined with the
//! asynchronous activation `SwitchToThisWindow` performs, the injected Alt arrived while the restored window was not ready for
//! input, and Edge hung. Nothing here injects keys any more: when sharing the input queue is not enough, the window asks for
//! the foreground from inside its own message loop (`WM_FORCE`), which Windows grants without any keystroke.
use windows_sys::Win32::{
    Foundation::HWND,
    Graphics::Dwm::{DWMWA_TRANSITIONS_FORCEDISABLED, DwmSetWindowAttribute},
    System::Threading::{AttachThreadInput, GetCurrentThreadId},
    UI::{
        Input::KeyboardAndMouse::SetFocus,
        WindowsAndMessaging::{
            BringWindowToTop, GetForegroundWindow, GetWindowThreadProcessId, IsHungAppWindow, SMTO_ABORTIFHUNG, SW_RESTORE, SendMessageTimeoutW, SetForegroundWindow, ShowWindow, SwitchToThisWindow,
        },
    },
};

/// Sent to a window of ours: take the foreground from inside its own message loop. Only our own windows understand it.
pub const WM_FORCE: u32 = 0x0400 + 0x51; // WM_APP + 0x51

/// Whether it is safe and useful to attach our input queue to the foreground thread `ft`.
/// Skipping hung foreground windows avoids blocking the caller until Windows' hung-app timeout.
fn should_attach(me: u32, ft: u32, fg_hung: bool) -> bool {
    ft != 0 && ft != me && !fg_hung
}

pub fn force(h: HWND) {
    if h.is_null() {
        return;
    }
    unsafe {
        // a click on our own window already gives us the right; attaching while its button is down would hand it back
        if SetForegroundWindow(h) != 0 && GetForegroundWindow() == h {
            SetFocus(h);
            return;
        }
        let me = GetCurrentThreadId();
        // 1) share the input queue of the foreground thread for a moment: while attached we may set the foreground
        let fg = GetForegroundWindow();
        let ft = if fg.is_null() { 0 } else { GetWindowThreadProcessId(fg, std::ptr::null_mut()) };
        let fg_hung = !fg.is_null() && IsHungAppWindow(fg) != 0;
        let attach = should_attach(me, ft, fg_hung) && AttachThreadInput(me, ft, 1) != 0;
        BringWindowToTop(h);
        SetForegroundWindow(h);
        if attach {
            AttachThreadInput(me, ft, 0);
        }
        if GetForegroundWindow() == h {
            SetFocus(h); // detaching drops this thread's keyboard focus; without it the window gets no typing
            return;
        }
        // 2) still not in front (an elevated window, a fullscreen app): a window of ours asks for it itself
        if GetWindowThreadProcessId(h, std::ptr::null_mut()) == me {
            let mut r: usize = 0;
            SendMessageTimeoutW(h, WM_FORCE, 0, 0, SMTO_ABORTIFHUNG, 60, &mut r);
        }
        SetFocus(h);
    }
}

/// Asks DWM to skip the minimize/maximize/restore transition for `h` while this guard lives. Chromium/Electron
/// windows can otherwise stay off screen for 600–1000 ms after a taskbar restore; with the transition disabled the
/// restored frame is on screen in ~80 ms. Dropping the guard puts the window back on DWM's normal transitions.
pub struct NoTransitions {
    h: HWND,
    active: bool,
}

impl NoTransitions {
    pub fn new(h: HWND) -> Self {
        let mut active = false;
        if !h.is_null() {
            unsafe {
                let on: u32 = 1;
                active = DwmSetWindowAttribute(h, DWMWA_TRANSITIONS_FORCEDISABLED as u32, (&on as *const u32).cast(), size_of::<u32>() as u32) == 0;
            }
        }
        Self { h, active }
    }
}

impl Drop for NoTransitions {
    fn drop(&mut self) {
        if self.active {
            unsafe {
                let off: u32 = 0;
                let _ = DwmSetWindowAttribute(self.h, DWMWA_TRANSITIONS_FORCEDISABLED as u32, (&off as *const u32).cast(), size_of::<u32>() as u32);
            }
        }
    }
}

/// Restores a minimized window and brings it to the front. `SwitchToThisWindow` is what Alt+Tab uses: it activates and
/// restores in one step, but it returns before the window is actually in front, so the caller used to follow it with
/// `force()` at once. Here the restore is confirmed first, and `force` is only the fallback for a window that stays behind.
pub fn force_restore(h: HWND) {
    if h.is_null() {
        return;
    }
    let _no_transitions = NoTransitions::new(h);
    unsafe {
        ShowWindow(h, SW_RESTORE);
        SwitchToThisWindow(h, 1);
        // the activation is asynchronous: wait for it, but never for more than ~120 ms (a window that is still starting)
        for _ in 0..12 {
            if GetForegroundWindow() == h {
                SetFocus(h);
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        force(h);
    }
}

/// `force_restore` without the wait: the restore and the activation are left to land on their own, and `force` only
/// steps in at once when the window stayed behind. For a caller that cannot put its thread to sleep for up to
/// ~120 ms — the bar while a drag rests on one of its buttons (#265): the app has to come up that instant.
pub fn force_restore_async(h: HWND) {
    if h.is_null() {
        return;
    }
    let _no_transitions = NoTransitions::new(h);
    unsafe {
        ShowWindow(h, SW_RESTORE);
        SwitchToThisWindow(h, 1);
        if GetForegroundWindow() != h {
            force(h);
        }
    }
}

/// The receiving side of `WM_FORCE`, for a window proc: take the foreground, then let the caller continue.
pub fn take_foreground(h: HWND) {
    unsafe {
        SetForegroundWindow(h);
        BringWindowToTop(h);
        SetFocus(h);
    }
}

#[cfg(test)]
mod tests {
    use super::should_attach;

    #[test]
    fn wm_force_is_a_private_message() {
        assert_eq!(super::WM_FORCE, 0x0451);
    }

    #[test]
    fn should_attach_allows_responsive_other_thread() {
        assert!(should_attach(100, 200, false));
    }

    #[test]
    fn should_attach_skips_same_thread() {
        assert!(!should_attach(100, 100, false));
    }

    #[test]
    fn should_attach_skips_zero_thread() {
        assert!(!should_attach(100, 0, false));
        assert!(!should_attach(0, 0, false));
    }

    #[test]
    fn should_attach_skips_hung_foreground() {
        assert!(!should_attach(100, 200, true));
    }
}
