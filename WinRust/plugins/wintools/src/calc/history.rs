//! The calculator's history: the list at the right, how far it scrolls sideways, and its right-click menu.
use super::ui::{FIELD, HISTORY, LINES, item, put};
use crate::gui::*;
use windows_sys::Win32::Graphics::Gdi::*;

/// Command ids of the History menu.
pub(super) const COPY: usize = 14;
pub(super) const CLEAR: usize = 15;

/// Puts "2+2 = 4" on top. The list scrolls sideways only as far as its longest line needs.
pub(super) fn add(line: &str, result: &str) {
    let list = item(HISTORY);
    let line = w(line);
    send(list, LB_INSERTSTRING, 0, line.as_ptr() as isize);
    LINES.with_borrow_mut(|l| l.insert(0, result.to_string()));
    let mut size = SIZE { cx: 0, cy: 0 };
    unsafe {
        let dc = GetDC(list);
        let old = SelectObject(dc, send(list, WM_GETFONT, 0, 0) as HGDIOBJ);
        GetTextExtentPoint32W(dc, line.as_ptr(), line.len() as i32 - 1, &mut size);
        SelectObject(dc, old);
        ReleaseDC(list, dc);
    }
    let width = send(list, LB_GETHORIZONTALEXTENT, 0, 0).max((size.cx + px(8)) as isize);
    send(list, LB_SETHORIZONTALEXTENT, width as usize, 0);
}

pub(super) fn clear() {
    let list = item(HISTORY);
    send(list, LB_RESETCONTENT, 0, 0);
    send(list, LB_SETHORIZONTALEXTENT, 0, 0);
    LINES.take();
}

/// The result of the selected line, or of the newest one.
pub(super) fn chosen() -> Option<String> {
    let i = send(item(HISTORY), LB_GETCURSEL, 0, 0).max(0) as usize;
    LINES.with_borrow(|l| l.get(i).cloned())
}

/// Puts that result in the field, to go on with it.
pub(super) fn take() {
    if let Some(r) = chosen() {
        put(&r);
        unsafe { SetFocus(item(FIELD)) };
    }
}

/// `lp`: the screen point, or -1 from the keyboard (the selected line then).
pub(super) fn menu(h: HWND, lp: LPARAM) {
    let list = item(HISTORY);
    if LINES.with_borrow(Vec::is_empty) {
        return;
    }
    let (x, y) = crate::draw::point(lp);
    let mut pt = POINT { x, y };
    let mut on_line = true;
    if lp as i32 == -1 {
        let mut r: RECT = unsafe { std::mem::zeroed() };
        send(list, LB_GETITEMRECT, send(list, LB_GETCURSEL, 0, 0).max(0) as usize, &mut r as *mut _ as isize);
        pt = POINT { x: r.left, y: r.bottom };
        unsafe { ClientToScreen(list, &mut pt) };
    } else {
        let mut at = pt;
        unsafe { ScreenToClient(list, &mut at) };
        let hit = send(list, LB_ITEMFROMPOINT, 0, ((at.y << 16) | (at.x & 0xffff)) as isize);
        on_line = hit >> 16 == 0; // otherwise the nearest line, for a point below the last one
        if on_line {
            send(list, LB_SETCURSEL, (hit & 0xffff) as usize, 0);
        }
    }
    let cmd = popup(h, if on_line { &[COPY, 0, CLEAR] } else { &[CLEAR] }, pt);
    if cmd != 0 {
        send(h, WM_COMMAND, cmd, 0);
    }
}
