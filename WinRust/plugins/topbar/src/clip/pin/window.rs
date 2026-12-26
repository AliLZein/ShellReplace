use super::*;
use super::actions::{menu, opacity, passthrough, zoom};

pub(super) struct PinState {
    pub(super) bmp: HBITMAP,
    pub(super) src_w: i32,
    pub(super) src_h: i32,
    pub(super) edit: Option<super::edit::Edit>,
    pub(super) full: Option<(i32, i32)>,
}

/// Spawns a lightweight always-on-top draggable and resizable preview window showing the captured snip.
/// Drag edges/corners or scroll wheel to resize; right-click for actions; double-click, or Esc closes it and frees its bitmap.
pub(in crate::clip) fn spawn_pinned_window(bmp: HBITMAP, x: i32, y: i32, w: i32, h: i32) {
    spawn_view(bmp, (w, h), Rect::from_corners((x, y), (x + w, y + h)));
}

// Only the initial window is scaled. Copy and save retain the full image.
pub(in crate::clip) fn spawn_long(bmp:HBITMAP, area:Rect, screen:Rect, height:i32) {
    let ratio = (screen.h() as f64*0.88/height as f64).min(screen.w() as f64/area.w() as f64).min(1.);
    let (w,h) = super::actions::scaled(area.w(),height,ratio);
    let x = ((area.left+area.right-w)/2).clamp(screen.left,screen.right-w);
    let y = (screen.top+screen.bottom-h)/2;
    spawn_view(bmp,(area.w(),height),Rect::from_corners((x,y),(x+w,y+h)));
}

fn spawn_view(bmp: HBITMAP, source: (i32, i32), view: Rect) {
    let (x, y, w, h) = (view.left, view.top, view.w(), view.h());
    let bmp_raw = bmp as isize;
    crate::shared::spawn(move || unsafe {
        windows_sys::Win32::UI::HiDpi::SetThreadDpiAwarenessContext(-4isize as _);
        let (cls, hi) = (crate::wide("WinRustSnipPin"), GetModuleHandleW(null()));
        let mut wc: WNDCLASSW = zeroed();
        wc.lpfnWndProc = Some(pin_proc);
        wc.style = CS_DBLCLKS | CS_HREDRAW | CS_VREDRAW;
        wc.hInstance = hi;
        wc.hCursor = LoadCursorW(null_mut(), IDC_SIZEALL);
        wc.lpszClassName = cls.as_ptr();
        RegisterClassW(&wc);
        let hw = CreateWindowExW(
            WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_LAYERED,
            cls.as_ptr(),
            null(),
            WS_POPUP | WS_THICKFRAME,
            x,
            y,
            w,
            h,
            null_mut(),
            null_mut(),
            hi,
            null(),
        );
        if hw.is_null() {
            DeleteObject(bmp_raw as HBITMAP);
            return;
        }
        let st = Box::new(PinState { bmp: bmp_raw as HBITMAP, src_w: source.0.max(1), src_h: source.1.max(1), full: None, edit: None });
        SetWindowLongPtrW(hw, GWLP_USERDATA, Box::into_raw(st) as isize);
        // Draw the resize outline outside the bitmap, including when DWM draws a frame.
        use windows_sys::Win32::Graphics::Dwm::{DwmSetWindowAttribute, DWMWA_NCRENDERING_POLICY, DWMNCRP_DISABLED};
        let disabled = DWMNCRP_DISABLED;
        DwmSetWindowAttribute(hw, DWMWA_NCRENDERING_POLICY as _, (&disabled as *const i32).cast(), size_of::<i32>() as u32);
        SetWindowPos(hw, null_mut(), x, y, w, h, SWP_NOZORDER | SWP_FRAMECHANGED);
        SetLayeredWindowAttributes(hw, 0, 255, LWA_ALPHA);
        WINDOWS.lock().unwrap().push(hw as usize);
        ShowWindow(hw, SW_SHOW);
        InvalidateRect(hw, null(), 0);
        let mut m: MSG = zeroed();
        while winrust_common::msg::next(&mut m) {
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    });
}

// Dispatch through the context menu handler so transforms and file feedback stay identical.
fn shortcut(key: u16, ctrl: bool, other: bool) -> Option<usize> {
    if other { return None; }
    match (ctrl, key) {
        (true, VK_C) => Some(1),
        (true, VK_S) => Some(2),
        (false, VK_0 | VK_NUMPAD0) => Some(5),
        (false, VK_1..=VK_4) => Some(7 + usize::from(key - VK_1)),
        (false, VK_NUMPAD1..=VK_NUMPAD4) => Some(7 + usize::from(key - VK_NUMPAD1)),
        _ => None,
    }
}

unsafe extern "system" fn pin_proc(hw: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    frame::event(hw, msg, wp);
    if let Some(result) = super::edit::input(hw, msg, wp, lp) { return result; }
    match msg {
        PASS => { passthrough(hw, wp != 0); 0 }
        SHOW => { ShowWindow(hw, if wp == 0 { SW_HIDE } else { SW_SHOWNOACTIVATE }); 0 }
        // WS_THICKFRAME gives us resizing. The pinned image owns the entire client area,
        // so DefWindowProc must not paint a second frame when activation changes.
        // nor may it hold the window to the size a framed one has at least and at most: the picture would be stretched
        WM_GETMINMAXINFO => {
            let m = &mut *(lp as *mut MINMAXINFO);
            m.ptMinTrackSize = POINT { x: 1, y: 1 };
            m.ptMaxTrackSize = POINT { x: 16400, y: 16400 }; // zoom() ends at 16384
            0
        }
        WM_NCCALCSIZE | WM_NCPAINT => 0,
        WM_NCACTIVATE => 1,
        WM_ERASEBKGND => 1,
        WM_NCHITTEST => {
            let mut wr: RECT = zeroed();
            GetWindowRect(hw, &mut wr);
            let (px, py) = ((lp & 0xffff) as i16 as i32, ((lp >> 16) & 0xffff) as i16 as i32);
            let grip = 8;
            let (l, r, t, b) = (px < wr.left + grip, px >= wr.right - grip, py < wr.top + grip, py >= wr.bottom - grip);
            match (l, r, t, b) {
                (true, _, true, _) => HTTOPLEFT as LRESULT,
                (_, true, true, _) => HTTOPRIGHT as LRESULT,
                (true, _, _, true) => HTBOTTOMLEFT as LRESULT,
                (_, true, _, true) => HTBOTTOMRIGHT as LRESULT,
                (true, _, _, _) => HTLEFT as LRESULT,
                (_, true, _, _) => HTRIGHT as LRESULT,
                (_, _, true, _) => HTTOP as LRESULT,
                (_, _, _, true) => HTBOTTOM as LRESULT,
                _ => HTCAPTION as LRESULT,
            }
        }
        WM_SIZING => {
            let ptr = GetWindowLongPtrW(hw, GWLP_USERDATA) as *const PinState;
            if !ptr.is_null() && lp != 0 {
                let st = &*ptr;
                let r = &mut *(lp as *mut RECT);
                let out = ui::pin_aspect_rect(wp as u32, Rect { left: r.left, top: r.top, right: r.right, bottom: r.bottom }, st.src_w, st.src_h);
                r.left = out.left;
                r.top = out.top;
                r.right = out.right;
                r.bottom = out.bottom;
            }
            1
        }
        WM_MOUSEWHEEL => {
            let dir = crate::bar_input::wheel_notches(i32::MAX, wp).signum(); // a touchpad sends many small parts of a notch
            if dir == 0 {
                return 0;
            }
            if wp & 8 != 0 { opacity(hw, dir); } else { zoom(hw, if dir > 0 { 3 } else { 4 }); }
            0
        }
        WM_PAINT => {
            let mut ps: PAINTSTRUCT = zeroed();
            let dc = BeginPaint(hw, &mut ps);
            let mut rc: RECT = zeroed();
            GetClientRect(hw, &mut rc);
            let ptr = GetWindowLongPtrW(hw, GWLP_USERDATA) as *const PinState;
            if !ptr.is_null() {
                let st = &*ptr;
                let mem = CreateCompatibleDC(dc);
                let old = SelectObject(mem, st.image());
                SetStretchBltMode(dc, HALFTONE);
                SetBrushOrgEx(dc, 0, 0, null_mut());
                StretchBlt(dc, 0, 0, rc.right, rc.bottom, mem, 0, 0, st.src_w, st.src_h, SRCCOPY);
                SelectObject(mem, old);
                DeleteDC(mem);
            }
            EndPaint(hw, &ps);
            0
        }
        WM_NCRBUTTONDOWN => 0,
        WM_NCRBUTTONUP | WM_RBUTTONUP => { menu(hw); 0 }
        WM_NCLBUTTONDBLCLK | WM_LBUTTONDBLCLK => {
            DestroyWindow(hw);
            0
        }
        WM_KEYDOWN if wp == VK_ESCAPE as usize => {
            DestroyWindow(hw);
            0
        }
        WM_KEYDOWN if lp & (1 << 30) == 0 => {
            let down = |key: u16| GetKeyState(key as i32) < 0;
            let other = [VK_SHIFT, VK_MENU, VK_LWIN, VK_RWIN].into_iter().any(down);
            if let Some(id) = shortcut(wp as u16, down(VK_CONTROL), other) {
                super::actions::command(hw, id);
                if id == 5 { opacity(hw, 0); }
                return 0;
            }
            DefWindowProcW(hw, msg, wp, lp)
        }
        WM_NCDESTROY => {
            WINDOWS.lock().unwrap().retain(|&p| p != hw as usize);
            let ptr = SetWindowLongPtrW(hw, GWLP_USERDATA, 0) as *mut PinState;
            if !ptr.is_null() {
                let st = Box::from_raw(ptr);
                if !st.bmp.is_null() {
                    DeleteObject(st.bmp);
                }
            }
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hw, msg, wp, lp),
    }
}

#[test]
fn pin_commands_require_exact_modifiers() {
    assert_eq!(shortcut(VK_C, true, false), Some(1));
    assert_eq!(shortcut(VK_S, true, false), Some(2));
    for (offset, command) in [5, 7, 8, 9, 10].into_iter().enumerate() {
        for first in [VK_0, VK_NUMPAD0] {
            assert_eq!(shortcut(first + offset as u16, false, false), Some(command));
        }
    }
    assert_eq!(shortcut(VK_C, false, false), None);
    assert_eq!(shortcut(VK_S, true, true), None);
    assert_eq!(shortcut(VK_1, true, false), None);
}
