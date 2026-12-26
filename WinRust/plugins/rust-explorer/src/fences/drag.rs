use super::*;
use windows::Win32::System::Ole::RevokeDragDrop;

pub(crate) fn invalidate_fence(i: usize) {
    let hw = FENCES.lock().ok().and_then(|f| f.get(i).map(|f| f.hwnd.get())).unwrap_or(0);
    if hw != 0 { unsafe { InvalidateRect(hw as *mut _, ptr::null(), 0) }; }
}

/// What lies under a drag at `screen`: a slot in the source fence's tab bar, a slot (or the end) in another fence, or
/// the bare desktop. None = the source fence's own body, where dropping does nothing.
pub(crate) fn sheet_drop_target(src_f: usize, screen: POINT) -> Option<SheetDrop> {
    let fences = FENCES.lock().ok()?;
    for (k, f) in fences.iter().enumerate().rev() {
        let hw = f.hwnd.get();
        if hw == 0 { continue; }
        let mut rc = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        unsafe { GetWindowRect(hw as *mut _, &mut rc) };
        if screen.x < rc.left || screen.x >= rc.right || screen.y < rc.top || screen.y >= rc.bottom { continue; }
        let mut pt = screen;
        unsafe { ScreenToClient(hw as *mut _, &mut pt) };
        let n = f.sheets.len();
        if k == src_f {
            if pt.y >= title_h() { return None; }
            return Some(SheetDrop::Fence { fence: k, slot: tab_insert_slot(pt.x, n) });
        }
        let slot = if pt.y < title_h() { tab_insert_slot(pt.x, n) } else { n };
        return Some(SheetDrop::Fence { fence: k, slot });
    }
    Some(SheetDrop::Detach)
}

/// Handles a mouse move while a tab press or drag is in progress on this fence. Returns false when there is none.
pub(crate) unsafe fn update_sheet_drag_move(h: HWND, i: usize, lp: LPARAM) -> bool {
    unsafe {
    let pt = POINT { x: lp as i16 as i32, y: (lp >> 16) as i16 as i32 };
    let mut sp = pt;
    ClientToScreen(h, &mut sp);
    let (started, previous) = {
        let mut g = SHEET_DRAG.lock().unwrap_or_else(|e| e.into_inner());
        let Some(d) = g.as_mut() else { return false };
        if d.fence != i { return false; }
        let mut started = false;
        if !d.dragging {
            let (tx, ty) = (GetSystemMetrics(SM_CXDRAG).max(sc(4)), GetSystemMetrics(SM_CYDRAG).max(sc(4)));
            if !drag_passed(sp.x - d.start_x, sp.y - d.start_y, tx, ty) { return true; }
            d.dragging = true;
            started = true;
        }
        (started, d.target)
    };
    let next = sheet_drop_target(i, sp);
    let changed = {
        let mut g = SHEET_DRAG.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(d) = g.as_mut() {
            if d.dragging && d.target != next { d.target = next; true } else { false }
        } else { false }
    };
    if started || changed {
        invalidate_fence(i);
        for t in [previous, next].into_iter().flatten() {
            if let SheetDrop::Fence { fence, .. } = t {
                if fence != i { invalidate_fence(fence); }
            }
        }
    }
    SetCursor(LoadCursorW(ptr::null_mut(), IDC_SIZEALL));
    true
    }
}

/// Tears a sheet off into a new fence around the drop point. Its tab lands under the pointer as it was grabbed, and
/// the new fence inherits the source's size (at least the default new-fence size), fitted inside the virtual desktop.
pub(crate) fn detach_sheet(source_h: HWND, d: SheetDrag, drop: POINT) -> bool {
    let (vx, vy, vw, vh) = unsafe {
        (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN), GetSystemMetrics(SM_CXVIRTUALSCREEN), GetSystemMetrics(SM_CYVIRTUALSCREEN))
    };
    let owner = unsafe { GetWindow(source_h, GW_OWNER) };
    let made = (|| -> Option<(usize, isize, i32, i32, i32, i32)> {
        let mut fences = FENCES.lock().ok()?;
        let src = fences.get_mut(d.fence)?;
        if src.sheets.len() <= 1 { return None; }
        let (w, h) = (src.w.max(sc(320)).min(vw.max(sc(120))), src.h.max(sc(260)).min(vh.max(sc(80))));
        let want_x = drop.x - d.grab_x - sc(TITLE_INSET);
        let want_y = drop.y - d.grab_y - sc(4);
        let (x, y) = detached_position(want_x, want_y, w, h, vx, vy, vx + vw, vy + vh);
        let source_hw = src.hwnd.get();
        let idx = detach_sheet_at(&mut fences, d.fence, d.from, x, y, w, h)?;
        Some((idx, source_hw, x, y, w, h))
    })();
    let Some((idx, source_hw, x, y, w, h)) = made else { return false };
    if !owner.is_null() { show(owner, idx); }
    save();
    if source_hw != 0 { unsafe { InvalidateRect(source_hw as *mut _, ptr::null(), 0) }; }
    trace(&format!("sheet fence{}[{}] detached -> fence{idx} ({x},{y}) {}x{h}", d.fence, d.from, w));
    true
}

/// Completes a drag on release: reorder in the same fence, move into another fence, or detach onto bare desktop.
/// Returns true when the source window destroyed itself because its last sheet moved away.
pub(crate) fn drop_dragged_sheet(h: HWND, i: usize, d: SheetDrag, drop: POINT) -> bool {
    let Some(target) = sheet_drop_target(i, drop) else {
        invalidate_fence(i);
        trace(&format!("sheet fence{i}[{}] dropped on its own body: unchanged", d.from));
        return false;
    };
    match target {
        SheetDrop::Detach => {
            if !detach_sheet(h, d, drop) {
                invalidate_fence(i);
                trace(&format!("sheet fence{i}[{}] drop outside ignored (single sheet or no room)", d.from));
            }
            false
        }
        SheetDrop::Fence { fence: dst, slot } if dst == i => {
            let Some(at) = reorder_index(d.from, slot) else { invalidate_fence(i); return false; };
            let moved = FENCES.lock().ok().and_then(|mut fences| move_sheet(&mut fences, i, d.from, i, at));
            if let Some(mv) = moved {
                save();
                invalidate_fence(mv.target);
                trace(&format!("sheet fence{i}: {} -> slot {at}", d.from));
            } else {
                invalidate_fence(i);
            }
            false
        }
        SheetDrop::Fence { fence: dst, slot } => {
            let result = FENCES.lock().ok().and_then(|mut fences| {
                let mv = move_sheet(&mut fences, i, d.from, dst, slot)?;
                if mv.removed_hwnd != 0 {
                    // the emptied source is gone from the list: the fences behind it move up one slot
                    for (k, f) in fences.iter().enumerate() {
                        let hw = f.hwnd.get();
                        if hw != 0 { unsafe { SetWindowLongPtrW(hw as *mut _, GWLP_USERDATA, k as isize) }; }
                    }
                }
                let target_hw = fences.get(mv.target).map(|f| f.hwnd.get()).unwrap_or(0);
                Some((mv, target_hw))
            });
            let Some((mv, target_hw)) = result else {
                invalidate_fence(i);
                invalidate_fence(dst);
                trace(&format!("sheet fence{i}[{}] refused by fence{dst} (full or gone)", d.from));
                return false;
            };
            if mv.removed_hwnd != 0 {
                unsafe {
                    let _ = RevokeDragDrop(windows::Win32::Foundation::HWND(mv.removed_hwnd as *mut _));
                    DestroyWindow(mv.removed_hwnd as *mut _);
                }
            }
            if target_hw != 0 {
                fit_min_width(target_hw as *mut _, mv.target);
                unsafe { InvalidateRect(target_hw as *mut _, ptr::null(), 0); reload_desktop(target_hw as *mut _); }
            }
            if mv.removed_hwnd == 0 { unsafe { InvalidateRect(h, ptr::null(), 0) }; }
            save();
            trace(&format!("sheet fence{i}[{}] -> fence{dst} slot {} (now fence{} active {})", d.from, slot, mv.target, mv.at));
            mv.removed_hwnd != 0
        }
    }
}
