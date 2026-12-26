//! The right-click menu of the text: the commands of the Edit menu that have something to do now.
use super::state::{BAR, main_h};
use crate::{gui::*, richedit::*};
use std::ptr::null;
use windows_sys::Win32::Graphics::Gdi::ClientToScreen;

/// Command ids of the Edit menu; 0 = separator.
fn commands(undo: bool, selected: bool, paste: bool) -> Vec<usize> {
    let mut ids = Vec::new();
    if undo {
        ids.extend([11, 0]);
    }
    if selected {
        ids.extend([21, 22]);
    }
    if paste {
        ids.push(23);
    }
    if selected {
        ids.push(24);
    }
    if selected || paste {
        ids.push(0);
    }
    ids.push(8);
    ids
}

/// `lp`: the screen point, or -1 from the keyboard (the caret then).
pub(super) fn open(e: HWND, lp: LPARAM) {
    let (x, y) = crate::draw::point(lp);
    let mut pt = POINT { x, y };
    let mut sel: CHARRANGE = unsafe { std::mem::zeroed() };
    send(e, EM_EXGETSEL, 0, &mut sel as *mut _ as isize);
    let can = |msg| send(e, msg, 0, 0) != 0;
    unsafe {
        if lp as i32 == -1 {
            GetCaretPos(&mut pt);
            ClientToScreen(e, &mut pt);
        }
        let m = CreatePopupMenu();
        for id in commands(can(EM_CANUNDO), sel.cpMin != sel.cpMax, can(EM_CANPASTE)) {
            if id == 0 {
                AppendMenuW(m, MF_OWNERDRAW | MF_SEPARATOR, 0, usize::MAX as *const u16); // no such label: theme draws a line
                continue;
            }
            // the label the Edit menu already has for this command
            let mut it: MENUITEMINFOW = std::mem::zeroed();
            it.cbSize = size_of::<MENUITEMINFOW>() as u32;
            it.fMask = MIIM_DATA;
            GetMenuItemInfoW(BAR.get() as HMENU, id as u32, 0, &mut it);
            AppendMenuW(m, MF_OWNERDRAW, id, it.dwItemData as *const u16);
        }
        crate::theme::menu_bg(m);
        let cmd = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, 0, main_h(), null());
        DestroyMenu(m);
        if cmd != 0 {
            super::actions::command(cmd as usize);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::commands;

    #[test]
    fn the_menu_offers_only_what_can_be_done() {
        assert_eq!(commands(false, false, false), [8]);
        assert_eq!(commands(false, false, true), [23, 0, 8]);
        assert_eq!(commands(true, true, false), [11, 0, 21, 22, 24, 0, 8]);
        assert_eq!(commands(true, true, true), [11, 0, 21, 22, 23, 24, 0, 8]);
    }
}
