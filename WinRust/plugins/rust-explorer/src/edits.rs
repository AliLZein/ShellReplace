//! rust-explorer: the subclassed edit boxes.
//! (split out of main.rs; shares its items through `super::*`).

use super::*;
use winrust_common::edits::{CTRL_BACKSPACE, delete_word};

/// F4 / Ctrl+L / Alt+D: the address box, its text selected.
pub(super) fn address_focus() {
    let edit = ST.with_borrow(|st| st.edit);
    unsafe {
        ShowWindow(edit, SW_SHOW);
        SetFocus(edit);
    }
    put(edit, EM_SETSEL, 0, -1);
}

/// Updates the address box's search cue text and width for the active search scope.
pub(super) fn update_search_hint() {
    let (edit, tab) = ST.with_borrow(|st| (st.edit, st.tab));
    let hint = w(&search_hint(ui::search_scope(), &cur_dir()));
    unsafe { SendMessageW(edit, 0x1501, 1, hint.as_ptr() as isize) }; // EM_SETCUEBANNER, shown while focused too
    ui::place_edit(tab);
    unsafe { InvalidateRect(tab, ptr::null(), 0) };
}

/// Address box in search mode: empty, a grey hint says what typing does (a "?" in front still works, for those used to it).
pub(super) fn search_focus() {
    let edit = ST.with_borrow(|st| st.edit);
    ui::set_asking(true);
    unsafe {
        SetWindowTextW(edit, w("").as_ptr());
        SetFocus(edit);
    }
    ui::set_asking(true); // SetFocus ran the focus handlers; the box is still taking a search
    update_search_hint();
}

/// Trace of the icon drags (%TEMP%\rx-drag.log), to find out where one stops working. Cheap: a few lines per drag.
pub(super) fn drag_log(s: &str) {
    use std::io::Write;
    let p = std::env::temp_dir().join("rx-drag.log");
    if let Ok(mut f) = fs::OpenOptions::new().create(true).append(true).open(p) { let _ = writeln!(f, "{s}"); }
}

/// Rename box subclass: Ctrl+Backspace plus layered-desktop refresh while typing.
pub(super) unsafe extern "system" fn label_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if m == WM_WINDOWPOSCHANGING {
            ui::clamp_rename_pos(lp);
        }
        if m == WM_CHAR && wp == CTRL_BACKSPACE {
            delete_word(h);
            if desk() { desk_alpha::request_render(ST.with_borrow(|st| st.list)); }
            return 0;
        }
        if m == WM_LABEL_FULL {
            // the thumbnail view shows a shortened label: replace what the list put in the box with the whole name
            let (name, sel) = wm::LABEL_FULL.take(wp);
            SetWindowTextW(h, name.as_ptr());
            SendMessageW(h, EM_SETSEL, 0, sel as isize);
            return 1;
        }
        let r = CallWindowProcW(std::mem::transmute::<isize, WNDPROC>(LABEL_OLD.load(std::sync::atomic::Ordering::Relaxed)), h, m, wp, lp);
        if desk() && (matches!(m, WM_CHAR | WM_KEYDOWN | WM_KEYUP | WM_PASTE | WM_CUT | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_LBUTTONDBLCLK | WM_MOUSEMOVE) || m == 0x00B1 /* EM_SETSEL */) {
            HideCaret(h);
            desk_alpha::reset_blink();
            desk_alpha::request_render(ST.with_borrow(|st| st.list));
        }
        r
    }
}

/// Address bar subclass: Enter / Esc go to the main window, everything else is the normal edit control.
pub(super) unsafe extern "system" fn edit_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if matches!(wp, 13 | 27) && matches!(m, WM_KEYDOWN | WM_CHAR) {
            if m == WM_KEYDOWN { PostMessageW(GetAncestor(h, GA_ROOT), WM_GO, wp, 0); }
            return 0; // WM_CHAR swallowed so there is no beep
        }
        if m == WM_CHAR && wp == CTRL_BACKSPACE { delete_word(h); return 0; }
        CallWindowProcW(std::mem::transmute::<isize, WNDPROC>(EDIT_OLD.load(std::sync::atomic::Ordering::Relaxed)), h, m, wp, lp)
    }
}
