use super::*;
use windows::Win32::System::Ole::RevokeDragDrop;

/// Removes the fence: its items return to the open desktop (they never left the folder), the window goes away.
/// Every fence behind it moves up one slot, so their windows' stored indices are written again: a stale index
/// made the next menu act on the wrong fence (or on none) until a restart.
pub(crate) fn delete(_h: HWND, i: usize) {
    let hwnd = FENCES.lock().ok().and_then(|f| f.get(i).map(|f| f.hwnd.get())).unwrap_or(0);
    if hwnd != 0 { unsafe { let _ = RevokeDragDrop(windows::Win32::Foundation::HWND(hwnd as *mut _)); DestroyWindow(hwnd as *mut _); } }
    if let Ok(mut f) = FENCES.lock() {
        if i < f.len() { f.remove(i); }
        // the fence that owned the menu is gone: the caller's `h` may be destroyed too, so the owner comes first
        for (k, f) in f.iter().enumerate() {
            let hw = f.hwnd.get();
            if hw != 0 { unsafe { SetWindowLongPtrW(hw as *mut _, GWLP_USERDATA, k as isize) }; }
        }
        let owner = f.first().map(|f| f.hwnd.get()).filter(|hw| *hw != 0);
        if let Some(owner) = owner { reload_desktop(owner as *mut _); }
    }
}

/// The right-click menu of a fence at client point `pt`: the item's menu on an item, the fence's menu elsewhere.
pub(crate) unsafe fn context_menu(h: HWND, i: usize, pt: POINT) {
    unsafe {
    let mut rc = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    GetClientRect(h, &mut rc);
    let n = FENCES.lock().ok().and_then(|f| f.get(i).and_then(|f| f.sheets.get(f.active)).map(|s| s.items.len())).unwrap_or(0);
    let mut sp = pt; ClientToScreen(h, &mut sp);
    match FENCES.lock().ok().and_then(|f| f.get(i).and_then(|f| f.sheets.get(f.active)).and_then(|sh| item_at(pt, sh, rc.right, n))) {
        Some(k) => {
            // Explorer's multi-selection rule: right-click an unselected item selects only it; right-click any member
            // of the current selection keeps the whole selection so the menu command applies to every selected item.
            let mut changed = vec![];
            if let Ok(mut fences) = FENCES.lock() {
                let (left, right) = fences.split_at_mut(i);
                for other in left.iter_mut().chain(right.iter_mut().skip(1)) {
                    let mut sel = other.sel.borrow_mut();
                    if !sel.items.is_empty() { sel.clear(); changed.push(other.hwnd.get()); }
                }
                if let Some(f) = fences.get_mut(i) {
                    let mut sel = f.sel.borrow_mut();
                    if !sel.contains(k) { sel.select_only(k); }
                    changed.push(f.hwnd.get());
                }
            }
            invalidate_hwnds(&changed);
            super::sheet_menu::item_menu(h, i, k, sp);
        }
        None => super::sheet_menu::bg_menu(h, i, sp),
    }
    InvalidateRect(h, ptr::null(), 0);
    }
}
