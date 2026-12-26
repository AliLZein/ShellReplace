//! Per-monitor DPI scope and translucent snap preview overlay window (creation, z-order, painting, WndProc).

use super::*;
use windows_sys::Win32::UI::HiDpi::{AreDpiAwarenessContextsEqual, GetThreadDpiAwarenessContext};

pub(super) struct Pmv2(DPI_AWARENESS_CONTEXT);

impl Pmv2 {
    pub(super) unsafe fn enter() -> Pmv2 {
        let cur = GetThreadDpiAwarenessContext();
        if !cur.is_null() && AreDpiAwarenessContextsEqual(cur, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) != 0 {
            return Pmv2(null_mut());
        }
        Pmv2(SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2))
    }
}

impl Drop for Pmv2 {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { SetThreadDpiAwarenessContext(self.0) };
        }
    }
}

thread_local! {
    pub(super) static PREVIEW: Cell<HWND> = const { Cell::new(null_mut()) };
    /// cached DWM accent color for preview painting (avoids DWM IPC on every glide frame)
    static ACCENT: Cell<Option<u32>> = const { Cell::new(None) };
    /// what the preview shows now: the window it sits under and the rectangle
    pub(super) static SHOWN: Cell<Option<(isize, Rt)>> = const { Cell::new(None) };
}

pub(super) unsafe fn refresh_accent() {
    ACCENT.set(Some(accent()));
}

/// The preview window, made once (per-monitor aware, click-through, never active, no taskbar button).
pub(super) unsafe fn window() -> HWND {
    let p = PREVIEW.get();
    if !p.is_null() && IsWindow(p) != 0 {
        return p;
    }
    let _pm = Pmv2::enter();
    let cls = wide("winrust_snap_preview");
    let wc = WNDCLASSW { style: CS_HREDRAW | CS_VREDRAW, lpfnWndProc: Some(proc_), hInstance: GetModuleHandleW(null()), lpszClassName: cls.as_ptr(), ..zeroed() };
    RegisterClassW(&wc); // fails harmlessly when already registered
    let p = CreateWindowExW(
        WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
        cls.as_ptr(),
        null(),
        WS_POPUP,
        0,
        0,
        0,
        0,
        null_mut(),
        null_mut(),
        wc.hInstance,
        null(),
    );
    if p.is_null() {
        return p;
    }
    SetLayeredWindowAttributes(p, 0, ALPHA, LWA_ALPHA);
    let round = DWMWCP_ROUND;
    DwmSetWindowAttribute(p, DWMWA_WINDOW_CORNER_PREFERENCE as u32, &round as *const _ as *const _, size_of::<i32>() as u32);
    PREVIEW.set(p);
    p
}

pub(super) unsafe fn hide(p: HWND) {
    let was_shown = SHOWN.replace(None).is_some();
    if was_shown {
        crate::tiler::cancel(p);
    }
    if !p.is_null() && (was_shown || IsWindowVisible(p) != 0) {
        ShowWindow(p, SW_HIDE);
    }
}

/// Shows the preview on `r` (physical pixels), just below window `w` in the z-order (topmost too when `w` is).
pub(super) unsafe fn show_at(w: HWND, r: RECT) {
    let p = window();
    if p.is_null() || SHOWN.get() == Some((w as isize, t(r))) {
        return;
    }
    let _pm = Pmv2::enter();
    let topmost = |h: HWND| GetWindowLongW(h, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST != 0;
    let top = topmost(w);
    if topmost(p) != top || GetWindow(w, GW_HWNDNEXT) != p {
        // twice at most: one live run (not reproduced) left the preview below a topmost window without topmost itself
        for _ in 0..2 {
            if top != topmost(p) {
                SetWindowPos(p, if top { HWND_TOPMOST } else { HWND_NOTOPMOST }, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            }
            SetWindowPos(p, w, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            if top == topmost(p) {
                break;
            }
        }
    }
    if IsWindowVisible(p) == 0 {
        // it grows out of the dragged window into the place
        let f = crate::frame(w);
        SetWindowPos(p, null_mut(), f.left, f.top, f.right - f.left, f.bottom - f.top, SWP_NOZORDER | SWP_NOACTIVATE);
        ShowWindow(p, SW_SHOWNOACTIVATE);
    }
    crate::tiler::glide(p, [r.left, r.top, r.right, r.bottom]);
    InvalidateRect(p, null(), 0);
    SHOWN.set(Some((w as isize, t(r))));
}

/// The Windows accent colour (COLORREF), or a neutral grey when DWM has none.
unsafe fn accent() -> u32 {
    let (mut c, mut opaque) = (0u32, 0);
    if DwmGetColorizationColor(&mut c, &mut opaque) == 0 {
        rgb((c >> 16) as u8, (c >> 8) as u8, c as u8)
    } else {
        rgb(128, 128, 128)
    }
}

unsafe fn paint(h: HWND) {
    let mut ps: PAINTSTRUCT = zeroed();
    let dc = BeginPaint(h, &mut ps);
    let mut cr: RECT = zeroed();
    GetClientRect(h, &mut cr);
    let fill = ACCENT.get().unwrap_or_else(|| {
        let c = accent();
        ACCENT.set(Some(c));
        c
    });
    let edge = mix(fill, rgb(255, 255, 255), 0.45);
    let dpi = GetDpiForWindow(h).max(96) as i32;
    let (bw, rad) = ((2 * dpi / 96).max(1), 16 * dpi / 96);
    let brush = CreateSolidBrush(fill);
    let pen = CreatePen(PS_INSIDEFRAME, bw, edge);
    let (ob, op) = (SelectObject(dc, brush as _), SelectObject(dc, pen as _));
    RoundRect(dc, cr.left, cr.top, cr.right, cr.bottom, rad, rad);
    SelectObject(dc, ob);
    SelectObject(dc, op);
    DeleteObject(brush as _);
    DeleteObject(pen as _);
    EndPaint(h, &ps);
}

unsafe extern "system" fn proc_(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match m {
        WM_TIMER if wp == ARRIVED => {
            KillTimer(h, ARRIVED);
            crate::snap_group::refresh();
            0
        }
        WM_TIMER if wp == TIMER => {
            super::window::on_tick();
            0
        }
        WM_PAINT => {
            paint(h);
            0
        }
        0x0320 | WM_THEMECHANGED => {
            // WM_DWMCOLORIZATIONCOLORCHANGED / theme change: refresh cached accent color on next paint
            ACCENT.set(None);
            0
        }
        WM_ERASEBKGND => 1,
        WM_NCHITTEST => HTTRANSPARENT as LRESULT,
        WM_MOUSEACTIVATE => MA_NOACTIVATE as LRESULT,
        _ => DefWindowProcW(h, m, wp, lp),
    }
}
