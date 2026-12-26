#![allow(unsafe_op_in_unsafe_fn)]
//! A Windows 11 style file-operation dialog for background jobs (copy, move, delete, packing, unpacking). It reads
//! `jobs::progress()` on a timer, shows the percentage, progress bar, speed, remaining time and current file, and has
//! Pause / Resume and Cancel buttons. It sits in the taskbar like any top-level window, opens above the foreground
//! window (new operations stack in order) and closes itself shortly after the job completes.
use super::*;
mod panel;
use panel::{Action, Panel};
mod paint;
use paint::{draw_button, hit, paint};
use std::{cell::{Cell, RefCell}, ptr, mem::zeroed, sync::atomic::{AtomicIsize, Ordering}, time::{Duration, Instant}};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::{
    Foundation::{HWND, LRESULT, RECT},
    Graphics::Gdi::{GetSysColorBrush, InvalidateRect},
    UI::{Input::KeyboardAndMouse::{TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent}, WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow,
        MSG, GetMessageW, PostQuitMessage, TranslateMessage, DispatchMessageW, WM_KEYDOWN,
        IsIconic, IsWindow, KillTimer, LoadCursorW, LoadIconW, PostMessageW, RegisterClassW, SetTimer, ShowWindow, SetWindowTextW,
        SetForegroundWindow, SetWindowPos, SystemParametersInfoW, WNDCLASSW, SW_RESTORE, SW_SHOW, WM_CLOSE, WM_DESTROY, WM_ERASEBKGND,
        WM_PAINT, WM_TIMER, WM_LBUTTONDOWN, WM_MOUSEMOVE, WS_CAPTION, WS_EX_APPWINDOW,
        WS_MINIMIZEBOX, WS_OVERLAPPED, WS_SYSMENU, IDC_ARROW, SPI_GETWORKAREA, HWND_TOPMOST, HWND_NOTOPMOST,
        SWP_NOMOVE, SWP_NOSIZE, SWP_NOACTIVATE,
    }},
};

const CLASS: &str = "RxProgress";
const PROGRESS_STYLE: u32 = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
const TIMER: usize = 1;
const LINGER_MS: u64 = 250; // the completed state stays this long before the window closes itself
const WM_MOUSELEAVE: u32 = 0x02A3; // not exported under the enabled features
const WM_JOB_ENDED: u32 = 0x8000 + 0x51; // posted by a job's worker when it finishes, so the dialog does not wait for its timer

#[derive(Clone)]
struct Snap {
    what: String,
    current: String,
    files: u64,
    total_files: u64,
    bytes: u64,
    total_bytes: u64,
    pct: u32,
    done: bool,
    failed: bool,
    cancelled: bool,
    paused: bool,
    speed: u64,
    eta: Option<u64>,
    panel: Option<Panel>,
}

// The window handle is read from the job's worker thread too (to wake the dialog when the job ends), so it is static
// rather than thread-local.
static WINDOW: AtomicIsize = AtomicIsize::new(0);
thread_local! {
    static SNAP: RefCell<Option<Snap>> = const { RefCell::new(None) };
    static HOVER: Cell<Action> = const { Cell::new(Action::None) };
    static TRACKING: Cell<bool> = const { Cell::new(false) };
    static DONE_AT: Cell<Option<Instant>> = const { Cell::new(None) }; // when the job finished and the countdown to close began
}

/// Raises the dialog in front of the current foreground window. A plain SetForegroundWindow from a background process can
/// be refused by the foreground lock (the dialog would open at the bottom of the stack), so it briefly goes topmost and
/// back — that keeps the stacking order natural, newest window on top, without leaving it always-on-top.
unsafe fn bring_to_front(h: HWND) {
    SetWindowPos(h, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    SetWindowPos(h, HWND_NOTOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
    SetForegroundWindow(h);
}

fn reuse_show_cmd(iconic: bool) -> i32 {
    if iconic { SW_RESTORE } else { SW_SHOW }
}

/// Show the dialog for a new job. Resets the completed state and brings the window to the front.
pub(super) unsafe fn show(what: &str) -> bool {
    let old_snap = SNAP.replace(Some(Snap { what: what.to_string(), current: String::new(), files: 0, total_files: 0, bytes: 0, total_bytes: 0, pct: 0, done: false, failed: false, cancelled: false, paused: false, speed: 0, eta: None, panel: None }));
    HOVER.set(Action::None);
    TRACKING.set(false); // the last window may have closed under the pointer, without a WM_MOUSELEAVE
    DONE_AT.set(None);
    let old = WINDOW.load(Ordering::Relaxed) as HWND;
    if !old.is_null() && IsWindow(old) != 0 {
        SetTimer(old, TIMER, 120, None);
        if old_snap.is_some_and(|s| s.panel.is_some()) { panel::resize(old, false); }
        SetWindowTextW(old, w(what).as_ptr());
        ShowWindow(old, reuse_show_cmd(IsIconic(old) != 0));
        bring_to_front(old);
        InvalidateRect(old, ptr::null(), 0);
        return true; // the timer keeps running during the completed state
    }
    let inst = GetModuleHandleW(ptr::null());
    let cls = w(CLASS);
    RegisterClassW(&WNDCLASSW {
        lpfnWndProc: Some(proc), hInstance: inst, lpszClassName: cls.as_ptr(),
        hCursor: LoadCursorW(0 as _, IDC_ARROW), hIcon: LoadIconW(inst, 1 as _),
        hbrBackground: GetSysColorBrush(1) as _, ..std::mem::zeroed()
    });
    let (ww, wh) = (ui::sc(500), ui::sc(236));
    let mut rc: RECT = zeroed();
    SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut rc as *mut _ as _, 0);
    let (x, y) = ((rc.right - rc.left - ww) / 2 + rc.left, (rc.bottom - rc.top - wh) / 2 + rc.top);
    // WS_EX_APPWINDOW (not a tool window): the dialog gets its own taskbar button while the operation runs
    let hw = CreateWindowExW(WS_EX_APPWINDOW, cls.as_ptr(), w(what).as_ptr(),
        PROGRESS_STYLE, x, y, ww, wh, 0 as _, 0 as _, inst, ptr::null());
    if hw.is_null() { return false; }
    WINDOW.store(hw as isize, Ordering::Relaxed);
    ui::dark_title(hw);
    if SetTimer(hw, TIMER, 120, None) == 0 { DestroyWindow(hw); return false; }
    ShowWindow(hw, SW_SHOW);
    bring_to_front(hw);
    true
}

/// OLE Drop and Undo need an answer before returning to their caller. Keep only
/// the dialog responsive without dispatching another operation in the owner.
pub(super) fn wait_for_result(finished: impl Fn() -> bool) {
    let hw = WINDOW.load(Ordering::Relaxed) as HWND;
    unsafe {
        let mut msg = MSG::default();
        while !finished() && IsWindow(hw) != 0 {
            let got = GetMessageW(&mut msg, hw, 0, 0);
            if got < 0 && IsWindow(hw) != 0 { // one failed call at a UAC prompt (#1533) must not cancel the copy
                std::thread::sleep(std::time::Duration::from_millis(10));
                continue;
            }
            if got <= 0 {
                jobs::cancel();
                if got == 0 { PostQuitMessage(msg.wParam as i32); }
                break;
            }
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

/// Called from a job's worker thread when the job is over: wakes the dialog at once instead of letting it notice on its
/// next 120 ms timer tick.
pub(super) unsafe fn job_ended() {
    let h = WINDOW.load(Ordering::Relaxed) as HWND;
    if !h.is_null() {
        PostMessageW(h, WM_JOB_ENDED, 0, 0);
    }
}

/// Refresh the snapshot from the running job; when the job is gone, latch the completed state (once); the caller then
/// closes the window after a short pause.
unsafe fn tick(hw: HWND) -> bool {
    let previous = SNAP.with_borrow_mut(|s| s.as_mut().and_then(|s| s.panel.take()));
    if let Some(s) = jobs::progress() {
        let expanded = s.notice.is_some();
        let resize = expanded != previous.is_some();
        let panel_changed = previous.as_ref().map(|p| &p.notice) != s.notice.as_ref();
        let mut panel = if panel_changed { s.notice.map(Panel::new) } else { previous };
        let checked = panel.as_mut().is_some_and(Panel::poll_close);
        let changed = SNAP.with_borrow(|old| old.as_ref().is_none_or(|o| {
            o.pct != s.pct || o.files != s.files || o.bytes != s.bytes || o.done || o.paused != s.paused
                || o.eta != s.eta || o.speed != s.speed || o.current != s.current
        }));
        SNAP.replace(Some(Snap {
            what: s.what, current: s.current, files: s.files, total_files: s.total_files, bytes: s.bytes, total_bytes: s.total_bytes,
            pct: s.pct, done: false, failed: false, cancelled: false, paused: s.paused, speed: s.speed, eta: s.eta,
            panel,
        }));
        if panel_changed { HOVER.set(Action::None); }
        if resize { panel::resize(hw, expanded); }
        changed || panel_changed || checked
    } else {
        if previous.is_some() { panel::resize(hw, false); }
        let mut changed = false;
        let cancelled = jobs::last_cancelled();
        let last = jobs::finished();
        SNAP.with_borrow_mut(|s| {
            if let Some(snap) = s.as_mut() {
                if !snap.done {
                    if let Some(f) = last {
                        // the job's real final counts: the dialog may never have polled it while it ran
                        snap.what = f.what;
                        snap.files = f.files;
                        snap.total_files = f.total_files;
                        snap.bytes = f.bytes;
                        snap.total_bytes = f.total_bytes;
                        snap.pct = f.pct;
                    }
                    snap.done = true;
                    let failed = jobs::last_failed();
                    if cancelled { snap.cancelled = true; }
                    else if failed { snap.failed = true; } // keep the partial percentage on failure
                    else { snap.pct = 100; }
                    snap.paused = false;
                    snap.current.clear();
                    snap.eta = None;
                    snap.speed = 0;
                    changed = true;
                }
            }
        });
        changed
    }
}


/// Refreshes the dialog from the job: repaints when anything changed, and once the job is over closes the window when
/// the short completed state has been shown (a one-shot timer wakes it at that moment instead of polling).
unsafe fn refresh(hw: HWND) {
    if tick(hw) {
        InvalidateRect(hw, ptr::null(), 0);
    }
    if SNAP.with_borrow(|s| s.as_ref().is_some_and(|s| s.done)) {
        let since = match DONE_AT.get() {
            Some(t) => t,
            None => {
                let t = Instant::now();
                DONE_AT.set(Some(t));
                t
            }
        };
        let linger = Duration::from_millis(LINGER_MS);
        let elapsed = since.elapsed();
        if elapsed >= linger {
            DestroyWindow(hw);
        } else {
            SetTimer(hw, TIMER, (linger - elapsed).as_millis().max(1) as u32, None);
        }
    }
}

unsafe extern "system" fn proc(hw: HWND, msg: u32, wp: usize, lp: isize) -> LRESULT {
    let (x, y) = ((lp & 0xFFFF) as i16 as i32, ((lp >> 16) & 0xFFFF) as i16 as i32);
    match msg {
        WM_PAINT => { paint(hw); 0 },
        WM_ERASEBKGND => 1,
        WM_TIMER | WM_JOB_ENDED => { refresh(hw); 0 },
        WM_MOUSEMOVE => {
            let hit = hit(hw, x, y);
            if HOVER.replace(hit) != hit {
                InvalidateRect(hw, ptr::null(), 0);
            }
            if !TRACKING.replace(true) {
                TrackMouseEvent(&mut TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hw, dwHoverTime: 0 });
            }
            0
        }
        WM_MOUSELEAVE => {
            TRACKING.set(false);
            if HOVER.replace(Action::None) != Action::None { InvalidateRect(hw, ptr::null(), 0); }
            0
        }
        WM_LBUTTONDOWN => {
            match hit(hw, x, y) {
                Action::None => return 0,
                Action::Cancel if SNAP.with_borrow(|s| s.as_ref().is_some_and(|s| s.done)) => { DestroyWindow(hw); return 0; }
                Action::Cancel => jobs::cancel(),
                Action::Pause => { jobs::toggle_pause(); }
                action => {
                    let panel = SNAP.with_borrow(|s| s.as_ref().and_then(|s| s.panel.clone()));
                    if let Some(mut panel) = panel {
                        panel.click(action);
                        SNAP.with_borrow_mut(|s| {
                            if let Some(s) = s { s.panel = Some(panel); }
                        });
                    }
                }
            }
            HOVER.set(Action::None);
            tick(hw);
            InvalidateRect(hw, ptr::null(), 0);
            0
        }
        WM_KEYDOWN if wp == 0x1b => {
            let back = SNAP.with_borrow_mut(|s| s.as_mut().and_then(|s| s.panel.as_mut()).is_some_and(Panel::back));
            if !back { jobs::cancel(); }
            InvalidateRect(hw, ptr::null(), 0);
            0
        }
        WM_CLOSE => {
            let done = SNAP.with_borrow(|s| s.as_ref().is_some_and(|s| s.done));
            if !done { jobs::cancel(); }
            DestroyWindow(hw);
            0
        }
        WM_DESTROY => {
            KillTimer(hw, TIMER);
            WINDOW.store(0, Ordering::Relaxed);
            SNAP.replace(None);
            DONE_AT.set(None);
            0
        }
        _ => DefWindowProcW(hw, msg, wp, lp),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn progress_window_style_allows_minimize_without_resize_or_maximize() {
        let required = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
        assert_eq!(PROGRESS_STYLE & required, required);
        assert_eq!(PROGRESS_STYLE & (WS_MAXIMIZEBOX | WS_THICKFRAME), 0);
    }

    #[test]
    fn reusing_minimized_dialog_restores_instead_of_sw_show() {
        assert_eq!(reuse_show_cmd(true), SW_RESTORE);
        assert_eq!(reuse_show_cmd(false), SW_SHOW);
    }
}
