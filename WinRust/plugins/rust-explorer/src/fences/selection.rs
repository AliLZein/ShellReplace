use super::*;

// ---------- item selection ----------

pub(crate) fn invalidate_hwnds(hwnds: &[isize]) {
    for &hw in hwnds { if hw != 0 { unsafe { InvalidateRect(hw as *mut _, ptr::null(), 0); } } }
}

/// Clears the icon selection in every fence. Called when the user clicks fence chrome/background or anywhere on the
/// desktop, so highlights never linger after focus moves away. Safe to call from non-fence windows (desk_alpha.rs).
pub(crate) fn clear_selections() {
    let mut changed = vec![];
    if let Ok(mut fences) = FENCES.lock() {
        for f in fences.iter_mut() {
            let mut sel = f.sel.borrow_mut();
            if !sel.items.is_empty() || sel.anchor.is_some() {
                sel.clear();
                changed.push(f.hwnd.get());
            }
        }
    }
    invalidate_hwnds(&changed);
}

pub(crate) fn selection_indices(i: usize) -> Vec<usize> {
    FENCES.lock().ok().and_then(|f| f.get(i).map(|f| f.sel.borrow().items.clone())).unwrap_or_default()
}

/// Applies a left press on item `k`: plain click selects one, Ctrl toggles, Shift selects the range from the anchor.
/// Selecting in this fence clears highlights in every other fence. Returns the pending drag state for any non-empty
/// sheet: a drag inside the sheet reorders positions; only an items sheet can also release membership on the desktop.
pub(crate) fn press_item(i: usize, k: usize, ctrl: bool, shift: bool) -> Option<ItemDrag> {
    let mut changed = vec![];
    let mut pending = None;
    if let Ok(mut fences) = FENCES.lock() {
        for (j, f) in fences.iter_mut().enumerate() {
            if j == i { continue; }
            let mut sel = f.sel.borrow_mut();
            if !sel.items.is_empty() { sel.clear(); changed.push(f.hwnd.get()); }
        }
        if let Some(f) = fences.get_mut(i) {
            let n = f.sheets.get(f.active).map(|s| s.items.len()).unwrap_or(0);
            let mut collapse = false;
            let mut can_drag = false;
            {
                let mut sel = f.sel.borrow_mut();
                sel.retain(n);
                if k >= n {
                    sel.clear();
                } else if shift {
                    sel.extend_to(k);
                    can_drag = sel.contains(k);
                } else if ctrl {
                    sel.toggle(k);
                    can_drag = sel.contains(k);
                } else if sel.contains(k) {
                    // keep a multi-selection intact at mouse-down so the whole selection can be dragged; an ordinary
                    // click without a drag collapses it on mouse-up
                    collapse = sel.items.len() > 1;
                    can_drag = true;
                } else {
                    sel.select_only(k);
                    can_drag = true;
                }
            }
            changed.push(f.hwnd.get());
            if can_drag {
                pending = Some(ItemDrag { fence: i, item: k, start_x: 0, start_y: 0, dragging: false, collapse_on_up: collapse, target: None });
            }
        }
    }
    invalidate_hwnds(&changed);
    pending
}

/// Ctrl+A: select every item of this fence's active sheet and clear selections in other fences.
pub(crate) fn select_all_items(i: usize) {
    let mut changed = vec![];
    if let Ok(mut fences) = FENCES.lock() {
        for (j, f) in fences.iter_mut().enumerate() {
            let mut sel = f.sel.borrow_mut();
            if j == i { sel.select_all(f.sheets.get(f.active).map(|s| s.items.len()).unwrap_or(0)); }
            else if !sel.items.is_empty() { sel.clear(); }
            if !sel.items.is_empty() || j == i { changed.push(f.hwnd.get()); }
        }
    }
    invalidate_hwnds(&changed);
}

/// Opens each selected item, in display order. Used by Enter and by the Open entry of the multi-selection menu.
pub(crate) fn open_items(h: HWND, i: usize, indices: &[usize]) {
    let targets: Vec<(PathBuf, bool)> = FENCES.lock().ok().and_then(|f| {
        let f = f.get(i)?;
        let s = f.sheets.get(f.active)?;
        Some(indices.iter().filter_map(|&k| {
            let name = s.items.get(k)?;
            let path = item_path(s, name);
            let is_dir = path.is_dir();
            Some((path, is_dir))
        }).collect())
    }).unwrap_or_default();
    for (path, is_dir) in targets { unsafe { activate(h, path, is_dir); } }
}

/// Pure: removes each selected index once from an items list, in descending order so earlier indices stay valid.
pub(crate) fn release_names(items: &mut Vec<String>, indices: &[usize]) -> usize {
    let mut wanted = indices.to_vec();
    wanted.sort_unstable();
    wanted.dedup();
    let mut removed = 0usize;
    for k in wanted.into_iter().rev() {
        if k < items.len() { items.remove(k); removed += 1; }
    }
    removed
}

/// Releases selected names from the active items sheet. Their files never left the desktop folder, so removing the
/// names from the fence makes the icons reappear on the desktop. Folder mirrors are left untouched.
pub(crate) fn release_items(h: HWND, i: usize, indices: &[usize]) -> bool {
    let mut removed = 0usize;
    if let Ok(mut fences) = FENCES.lock() {
        if let Some(f) = fences.get_mut(i) {
            let active = f.active;
            if let Some(s) = f.sheets.get_mut(active).filter(|s| s.dir().is_none()) {
                removed = release_names(&mut s.items, indices);
            }
            if removed > 0 { f.sel.borrow_mut().clear(); }
        }
    }
    if removed > 0 {
        save();
        unsafe { InvalidateRect(h, ptr::null(), 0); reload_desktop(h); }
    }
    removed > 0
}