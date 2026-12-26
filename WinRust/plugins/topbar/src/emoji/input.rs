use super::*;
use super::keys::{KEY, OPEN_HW, on_forwarded_key};
use std::sync::atomic::Ordering;
use windows_sys::Win32::Graphics::Gdi::PtInRect;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetCursorPos, GetWindowRect, HTCAPTION, MA_NOACTIVATE, WM_MOUSEACTIVATE, WM_NCLBUTTONDOWN,
};

pub(super) const CLOSE_TIMER: usize = 1;
pub(super) const CLOSE_POLL_MS: u32 = 30;

thread_local! {
    /// The scale of the monitor the picker opened on; the bar can be on one with another scale.
    pub(super) static PICKER_SCALE: Cell<f32> = const { Cell::new(1.0) };
    static DRAGGING: Cell<bool> = const { Cell::new(false) };
    static MOUSE_DOWN: Cell<u8> = const { Cell::new(0) };
}

unsafe fn mouse_mask() -> u8 {
    let mut mask = 0u8;
    for (i, b) in [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON].into_iter().enumerate() {
        if GetAsyncKeyState(b as i32) < 0 {
            mask |= 1 << i;
        }
    }
    mask
}

/// Snapshot currently held mouse buttons so a pre-existing hold or inside click does not dismiss.
pub(super) unsafe fn sync_mouse_state() {
    MOUSE_DOWN.set(mouse_mask());
}

unsafe fn fresh_click() -> bool {
    let now = mouse_mask();
    let prev = MOUSE_DOWN.replace(now);
    (now & !prev) != 0
}

/// Runs `f` with `sc` at the picker's scale.
pub(super) fn at_scale<R>(f: impl FnOnce() -> R) -> R {
    let bar = crate::SCALE.replace(PICKER_SCALE.get());
    let out = f();
    crate::SCALE.set(bar);
    out
}

unsafe fn hit_at(pt: POINT) -> Option<Hit> {
    HITS.with_borrow(|v| {
        v.iter().rev().find(|(r, _)| pt.x >= r.left && pt.x < r.right && pt.y >= r.top && pt.y < r.bottom).map(|(_, h)| *h)
    })
}

pub(super) unsafe extern "system" fn wnd_proc(hw: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => {
            at_scale(|| paint(hw));
            0
        }
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        WM_TIMER if wp == CLOSE_TIMER => {
            let target = TARGET.get();
            let fg = GetForegroundWindow();
            if !fg.is_null() && fg != target && fg != hw && crate::layout_state::pid_of(fg) != std::process::id() {
                close_picker();
                return 0;
            }
            if fresh_click() && !DRAGGING.get() {
                let mut pt: POINT = zeroed();
                let mut rc: RECT = zeroed();
                if GetCursorPos(&mut pt) != 0 && GetWindowRect(hw, &mut rc) != 0 && PtInRect(&rc, pt) == 0 {
                    close_picker();
                }
            }
            0
        }
        KEY => {
            on_forwarded_key(hw, wp, lp);
            0
        }
        WM_MOUSEMOVE => {
            let pt = POINT { x: (lp & 0xFFFF) as i16 as i32, y: ((lp >> 16) & 0xFFFF) as i16 as i32 };
            let next = hit_at(pt);
            if next != HOVER.get() {
                HOVER.set(next);
                InvalidateRect(hw, null(), 0);
            }
            0
        }
        WM_LBUTTONDOWN => {
            sync_mouse_state();
            let pt = POINT { x: (lp & 0xFFFF) as i16 as i32, y: ((lp >> 16) & 0xFFFF) as i16 as i32 };
            match hit_at(pt) {
                Some(Hit::Close) => close_picker(),
                Some(Hit::Grip) => {
                    ReleaseCapture();
                    DRAGGING.set(true);
                    SendMessageW(hw, WM_NCLBUTTONDOWN, HTCAPTION as usize, 0);
                    DRAGGING.set(false);
                    sync_mouse_state();
                }
                Some(Hit::Search) => {
                    if SEL_ALL.replace(false) {
                        InvalidateRect(hw, null(), 0);
                    }
                }
                Some(Hit::Mode(sym)) => {
                    SYM_MODE.set(sym);
                    SEL.set(0);
                    SCROLL.set(0);
                    SEL_ALL.set(false);
                    QUERY.with_borrow_mut(|q| q.clear());
                    InvalidateRect(hw, null(), 0);
                }
                Some(Hit::Cat(c)) => {
                    CAT.set(c);
                    SEL.set(0);
                    SCROLL.set(0);
                    SEL_ALL.set(false);
                    QUERY.with_borrow_mut(|q| q.clear());
                    InvalidateRect(hw, null(), 0);
                }
                Some(Hit::Quick(i)) => {
                    if let Some(ch) = MRU.with_borrow(|v| v.get(i).copied()) {
                        pick_char(ch);
                    }
                }
                Some(Hit::Pick(i)) => {
                    if let Some(ch) = current_items().get(i).copied() {
                        pick_char(ch);
                    }
                }
                None => {}
            }
            0
        }
        WM_MOUSEWHEEL => {
            let steps = crate::bar_input::wheel_notches(i32::MIN + 1, wp); // a touchpad sends many small parts of a notch
            let by = 3 * steps.unsigned_abs() as usize;
            let total_rows = current_items().len().div_ceil(COLS);
            let vis = VISIBLE_ROWS.get();
            let cur = SCROLL.get();
            let next = if steps > 0 { cur.saturating_sub(by) } else { (cur + by).min(total_rows.saturating_sub(vis)) };
            if next != cur {
                SCROLL.set(next);
                InvalidateRect(hw, null(), 0);
            }
            0
        }
        winrust_common::touch::WM_GESTURENOTIFY => {
            winrust_common::touch::allow_vertical_pan(hw);
            DefWindowProcW(hw, msg, wp, lp)
        }
        winrust_common::touch::WM_GESTURE => {
            if let Some(steps) = winrust_common::touch::vertical_pan_steps(hw, lp, at_scale(|| crate::sc(28)).max(1)) {
                if steps != 0 {
                    let total_rows = current_items().len().div_ceil(COLS);
                    let vis = VISIBLE_ROWS.get();
                    let cur = SCROLL.get();
                    let next = if steps < 0 {
                        cur.saturating_sub(steps.unsigned_abs() as usize)
                    } else {
                        (cur + steps as usize).min(total_rows.saturating_sub(vis))
                    };
                    if next != cur {
                        SCROLL.set(next);
                        InvalidateRect(hw, null(), 0);
                    }
                }
                0
            } else {
                DefWindowProcW(hw, msg, wp, lp)
            }
        }
        WM_DESTROY => {
            OPEN_HW.store(0, Ordering::SeqCst);
            KillTimer(hw, CLOSE_TIMER);
            HW.set(null_mut());
            0
        }
        _ => DefWindowProcW(hw, msg, wp, lp),
    }
}
