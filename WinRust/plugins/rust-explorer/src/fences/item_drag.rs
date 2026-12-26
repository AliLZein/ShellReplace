use super::*;

/// Live rubber-band update while the fence holds capture. Replaces the selection with the items touched by the current
/// rectangle (or none while the rectangle has no area), and repaints the fence to move the outline and highlights.
pub(crate) unsafe fn update_marquee_move(h: HWND, i: usize, lp: LPARAM) -> bool {
    let pt = mouse_point(lp);
    let current = {
        let mut g = MARQUEE.lock().unwrap_or_else(|e| e.into_inner());
        let Some(m) = g.as_mut() else { return false };
        if m.fence != i { return false; }
        m.current = pt;
        *m
    };
    let mut rc = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    unsafe { GetClientRect(h, &mut rc) };
    if let Ok(mut fences) = FENCES.lock() {
        if let Some(f) = fences.get_mut(i) {
            let hits = match f.sheets.get(f.active) {
                Some(sh) => marquee_hits(sh, rc.right, current.start, current.current),
                None => vec![],
            };
            let mut sel = f.sel.borrow_mut();
            sel.items = hits;
            sel.anchor = None;
        }
    }
    // Repaint on every move: the outline follows the pointer even while it is between or outside item cells.
    unsafe { InvalidateRect(h, ptr::null(), 0) };
    true
}

/// The topmost fence under a screen point, or None on the bare desktop.
pub(crate) fn fence_under(screen: POINT) -> Option<usize> {
    let fences = FENCES.lock().ok()?;
    for (k, f) in fences.iter().enumerate().rev() {
        let hw = f.hwnd.get();
        if hw == 0 { continue; }
        let mut rc = RECT { left: 0, top: 0, right: 0, bottom: 0 };
        unsafe { GetWindowRect(hw as *mut _, &mut rc); }
        if screen.x >= rc.left && screen.x < rc.right && screen.y >= rc.top && screen.y < rc.bottom { return Some(k); }
    }
    None
}

pub(crate) fn over_any_fence(screen: POINT) -> bool { fence_under(screen).is_some() }

/// Where a dragged selection would land if released at `client` over this same fence, or None when the pointer is
/// outside it, over its title/blank without an item index, or over one of the dragged items (no-op).
pub(crate) fn item_reorder_target(i: usize, client: POINT, screen: POINT) -> Option<usize> {
    if fence_under(screen) != Some(i) { return None; }
    let mut rc = RECT { left: 0, top: 0, right: 0, bottom: 0 };
    unsafe { GetClientRect(FENCES.lock().ok()?.get(i)?.hwnd.get() as *mut _, &mut rc) };
    let fences = FENCES.lock().ok()?;
    let f = fences.get(i)?;
    let sh = f.sheets.get(f.active)?;
    if rc.right <= 0 || rc.bottom <= 0 { return None; }
    let target = item_drop_index(sh, rc.right, client, sh.items.len())?;
    let selected = f.sel.borrow();
    (!selected.items.is_empty() && !selected.items.contains(&target)).then_some(target)
}

/// Applies a manual drag inside the active sheet: moves the selected icons as a group to unselected destination
/// `target`, keeps those icons selected at their new indices, saves the order, and repaints. True when moved.
pub(crate) fn reorder_items_at(h: HWND, i: usize, target: usize) -> bool {
    let moved = FENCES.lock().ok().and_then(|mut fences| {
        let f = fences.get_mut(i)?;
        let active = f.active;
        let selected = f.sel.borrow().items.clone();
        let sh = f.sheets.get_mut(active)?;
        let new_sel = reorder_selected_items(&mut sh.items, &selected, target)?;
        let mut sel = f.sel.borrow_mut();
        sel.items = new_sel.clone();
        sel.anchor = new_sel.first().copied();
        Some((selected, new_sel))
    });
    let Some((old, new_sel)) = moved else { return false };
    save();
    unsafe { InvalidateRect(h, ptr::null(), 0); }
    trace(&format!("items fence{i} moved {old:?} -> {new_sel:?}"));
    true
}

/// A left-move while an item press is captured: until the system drag threshold it is still a click; after it the
/// whole selection can be dropped on an unselected cell of this sheet to change its order, or dragged to bare desktop
/// to release membership. The target cell gets an accent preview; dragged icons keep their dimmed selected highlight.
pub(crate) unsafe fn update_item_drag_move(h: HWND, i: usize, lp: LPARAM) -> bool {
    let pt = mouse_point(lp);
    let mut sp = pt;
    unsafe { ClientToScreen(h, &mut sp) };
    let (started, dragging) = {
        let mut g = ITEM_DRAG.lock().unwrap_or_else(|e| e.into_inner());
        let Some(d) = g.as_mut() else { return false };
        if d.fence != i { return false; }
        if !d.dragging {
            let (tx, ty) = unsafe { (GetSystemMetrics(SM_CXDRAG).max(sc(4)), GetSystemMetrics(SM_CYDRAG).max(sc(4))) };
            if !drag_passed(sp.x - d.start_x, sp.y - d.start_y, tx, ty) { return true; }
            d.dragging = true;
            (true, true)
        } else { (false, true) }
    };
    let target = if dragging { item_reorder_target(i, pt, sp) } else { None };
    let changed = {
        let mut g = ITEM_DRAG.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(d) = g.as_mut() {
            if d.target != target { d.target = target; true } else { false }
        } else { false }
    };
    if started { trace(&format!("items fence{i} drag started")); }
    if started || changed { invalidate_fence(i); }
    if changed { trace(&format!("items fence{i} reorder target {target:?}")); }
    unsafe { SetCursor(LoadCursorW(ptr::null_mut(), IDC_SIZEALL)); }
    true
}

/// Whether the top window at this screen point belongs to the open desktop (its icon list or desktop chrome), as
/// opposed to another application covering the wallpaper.
pub(crate) fn over_open_desktop(point: POINT) -> bool {
    let hit = unsafe { WindowFromPoint(point) };
    if hit.is_null() { return false; }
    let list = ST.with_borrow(|st| st.list);
    if list.is_null() { return false; }
    unsafe {
        let root = GetAncestor(hit, GA_ROOT);
        let desktop = GetAncestor(list as HWND, GA_ROOT);
        !root.is_null() && root == desktop
    }
}

/// Ends a dragged selection. Releasing outside every fence and over the open desktop removes those names from the
/// items sheet; their files were never moved, so the desktop icons simply reappear. Anything else cancels the drag.
pub(crate) fn finish_item_drag(h: HWND, i: usize, drop: POINT) -> bool {
    let items_sheet = FENCES.lock().ok().and_then(|f| f.get(i).and_then(|f| f.sheets.get(f.active)).map(|s| s.dir().is_none())).unwrap_or(false);
    if !items_sheet {
        invalidate_fence(i);
        trace(&format!("items fence{i} drag outside ignored for a folder mirror (files stay in their folder)"));
        return false;
    }
    if over_any_fence(drop) || !over_open_desktop(drop) {
        invalidate_fence(i);
        trace(&format!("items fence{i} drag cancelled (not released on bare desktop)"));
        return false;
    }
    let selected = selection_indices(i);
    let released = release_items(h, i, &selected);
    trace(&format!("items fence{i} released {} selected item(s) to the desktop", selected.len()));
    released
}