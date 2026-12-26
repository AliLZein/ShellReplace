use crate::*;
use super::{cur_dir, put};
#[cfg(test)]
use super::w;

/// Applies a folder's saved view `(thumbs, logical size)` to this window's list controls before rows are loaded.
/// Never writes to disk; navigation only reads what the folder remembers.
pub(crate) fn apply_folder_view(size: i32, thumbs: bool) {
    let list_mode = thumbs && size == viewmode::LIST_SIZE;
    viewmode::list_set(list_mode);
    THUMBS.store(thumbs, Relaxed);
    ST.with_borrow_mut(|st| st.thumbs = thumbs);
    if list_mode {
        viewmode::size_set(size);
        cancel_dir_sizes();
        return;
    }
    VIEW_SIZE.store(size, Relaxed);
    viewmode::size_set(size);
    let (px, old_px, himl, ghiml, main_list, glist) = ST.with_borrow(|st| {
        (ui::sc(size), THUMB_PX.load(Relaxed), st.himl, st.ghiml, st.main_list, st.glist)
    });
    if px != old_px {
        THUMB_PX.store(px, Relaxed);
        unsafe {
            // Fresh handles force SysListView32 to drop its cached icon size (#1111), and resizing empties both lists.
            let new_himl = replace_normal_imagelist(main_list, himl, px, px);
            let new_ghiml = if ghiml != 0 { replace_normal_imagelist(glist, ghiml, px, px + ui::sc(GROUP_HEAD_PAD)) } else { 0 };
            ST.with_borrow_mut(|st| { st.himl = new_himl; st.ghiml = new_ghiml; });
        }
        listing::pictures::forget(); // the pictures went with the old lists
    }
    if thumbs { cancel_dir_sizes(); }
}

/// The window came to a monitor with another scaling: the pictures are asked for again at their new size. Call before
/// `ui::restyle`, which spaces them. A search still streaming in keeps its size: new pictures would stop it.
pub(crate) fn rescale_thumbs() {
    if !ST.with_borrow(|st| st.thumbs) || viewmode::list() || ui::sc(view_size()) == thumb() || search_live() { return; }
    reset_thumbs();
    apply_folder_view(view_size(), true);
}

pub(crate) fn toggle_view(h: HWND) {
    let keep = chosen();
    let on = ST.with_borrow_mut(|st| { st.thumbs = !st.thumbs; st.thumbs });
    viewmode::list_set(false);
    viewmode::size_set(view_size());
    THUMBS.store(on, Relaxed);
    if !ui::searching() && !in_zip() { folders::remember_view(h, &cur_dir(), (on, view_size())); }
    if on { cancel_dir_sizes(); }
    relist(h); // picks the view's list (details, plain icons or the date-grouped icon list) and lays it out
    choose_again(&keep);
}

/// Switches the folder window to List view (small icons, top to bottom in columns).
pub(crate) fn set_list(h: HWND) {
    if this_pc(&cur_dir()) { return; }
    let keep = chosen();
    if !ui::searching() && !in_zip() { folders::remember_view(h, &cur_dir(), (true, viewmode::LIST_SIZE)); }
    let (on, was_list) = ST.with_borrow_mut(|st| { let prev = st.thumbs; st.thumbs = true; (prev, viewmode::list()) });
    THUMBS.store(true, Relaxed);
    viewmode::list_set(true);
    viewmode::size_set(viewmode::LIST_SIZE);
    if !on || !was_list {
        cancel_dir_sizes();
        relist(h);
    }
    choose_again(&keep);
}

/// After another view: the items chosen before it, in view.
fn choose_again(keep: &[PathBuf]) { if !desk() && !keep.is_empty() { unsafe { select_paths(keep) }; } }

/// Thumbnails (true) or details, whichever is not showing yet.
pub(crate) fn set_thumbs(h: HWND, on: bool) { if ST.with_borrow(|st| st.thumbs) != on { toggle_view(h); } }

/// Explorer's "Decrease space between items": remembers the choice for the next windows and lays this one out anew (#1786).
pub(crate) fn toggle_compact() {
    let on = !compact::on();
    compact::set(on);
    let f = compact_marker();
    if on {
        if let Some(d) = f.parent() { let _ = fs::create_dir_all(d); }
        let _ = fs::write(&f, "");
    } else {
        let _ = fs::remove_file(&f);
    }
    if desk() { return; } // the desktop lays its icons out itself
    let (main_list, glist, active) = ST.with_borrow(|st| (st.main_list, st.glist, st.list));
    if main_list.is_null() { return; }
    unsafe {
        let details = put(main_list, LVM_GETVIEW, 0, 0) == LV_VIEW_DETAILS as isize;
        if details { repitch_details(main_list); } else { ui::row_height(main_list, false); }
        if !glist.is_null() { ui::thumb_spacing(glist); InvalidateRect(glist, ptr::null(), 0); } // grouped icons: cells follow the spacing
        if active != glist { InvalidateRect(main_list, ptr::null(), 0); }
    }
    ui::nav_dirty(); // the navigation pane rows are shorter or taller now
}

/// A details list's row pitch is the height of its state image list, and SysListView32 reads that height only when
/// the view changes: after `row_height` installed the new list the rows kept the old pitch until a view switch or the
/// next launch (#1786). Switching away and straight back lays them out at once; the top row and selection stay.
fn repitch_details(list: HWND) {
    let top = put(list, LVM_GETTOPINDEX, 0, 0) as i32;
    ui::row_height(list, true);
    put(list, LVM_SETVIEW, LV_VIEW_ICON as usize, 0);
    put(list, LVM_SETVIEW, LV_VIEW_DETAILS as usize, 0);
    if top > 0 { super::tabs::restore_details_top(list, top); }
}

/// Replaces a ListView's `LVSIL_NORMAL` image list with a fresh `w x h` handle.
/// Calling `ImageList_SetIconSize` in place and passing the same `HIMAGELIST` back to
/// `LVM_SETIMAGELIST` can leave `SysListView32`'s cached icon size stale, clipping zoomed icons (#1111).
pub(crate) unsafe fn replace_normal_imagelist(list: HWND, old: isize, w: i32, h: i32) -> isize {
    unsafe {
        let new = ImageList_Create(w, h, ILC_COLOR32, 64, 64) as isize;
        if new == 0 {
            if old != 0 {
                ImageList_SetIconSize(old as _, w, h);
                if !list.is_null() { put(list, LVM_SETIMAGELIST, LVSIL_NORMAL as usize, old); }
            }
            return old;
        }
        if !list.is_null() { put(list, LVM_SETIMAGELIST, LVSIL_NORMAL as usize, new); }
        if old != 0 { ImageList_Destroy(old as _); }
        new
    }
}

/// The thumbnail view at `size` logical pixels (one of THUMB_SIZES), remembered for this folder.
pub(crate) fn set_thumb_size(h: HWND, size: i32) {
    let keep = chosen();
    let was_list = viewmode::list();
    viewmode::list_set(false);
    VIEW_SIZE.store(size, Relaxed);
    if !ui::searching() && !in_zip() { folders::remember_view(h, &cur_dir(), (true, size)); }
    let (px, on, himl, ghiml, main_list, glist) = ST.with_borrow(|st| (ui::sc(size), st.thumbs, st.himl, st.ghiml, st.main_list, st.glist));
    let mut relisted = false;
    if px != thumb() {
        THUMB_PX.store(px, Relaxed);
        unsafe {
            // Fresh handles force SysListView32 to drop its cached icon size (#1111), and resizing empties both lists.
            let new_himl = replace_normal_imagelist(main_list, himl, px, px);
            let new_ghiml = if ghiml != 0 { replace_normal_imagelist(glist, ghiml, px, px + ui::sc(GROUP_HEAD_PAD)) } else { 0 };
            ST.with_borrow_mut(|st| { st.himl = new_himl; st.ghiml = new_ghiml; });
        }
        viewmode::size_set(size);
        listing::pictures::forget(); // the pictures went with the old lists
        if on { relist(h); relisted = true; } // the pictures again, at the new size, spaced anew
    }
    if !on || (was_list && !relisted) {
        viewmode::size_set(size);
        ST.with_borrow_mut(|st| st.thumbs = true);
        THUMBS.store(true, Relaxed);
        cancel_dir_sizes();
        relist(h);
    }
    choose_again(&keep);
}

/// Wheel `delta` on top of the `rest` of earlier ones -> (whole notches of 120, new rest). Fine wheels and touchpads send
/// parts of a notch; turning the other way starts again from zero.
pub(crate) fn wheel_steps(rest: i32, delta: i32) -> (i32, i32) {
    let sum = if rest.signum() == delta.signum() { rest + delta } else { delta };
    (sum / 120, sum % 120)
}

/// Ctrl+wheel over the icons, as in Explorer: away from you is bigger. The desktop steps through its sizes; a folder goes
/// from details to the small icons and then through the picture sizes, and back.
pub(crate) fn zoom(h: HWND, delta: i32) {
    static REST: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);
    let (steps, rest) = wheel_steps(REST.load(Relaxed), delta);
    REST.store(rest, Relaxed);
    if steps == 0 { return; }
    if !desk() {
        let on = ST.with_borrow(|st| st.thumbs);
        let last = THUMB_SIZES.len() as i32 - 1;
        // -1 = details or list; otherwise the nearest size step to what is shown now
        let level = if on && !viewmode::list() { THUMB_SIZES.iter().position(|&s| ui::sc(s) >= thumb()).map_or(last, |i| i as i32) } else { -1 };
        let next = (level + steps).clamp(-1, last);
        if next == level { return; }
        if next < 0 { return set_thumbs(h, false); }
        return set_thumb_size(h, THUMB_SIZES[next as usize]);
    }
    let size = (0..steps.unsigned_abs()).fold(desktop_scale(), |s, _| desktop_size_step(s, steps > 0));
    if size != desktop_scale() { set_desktop_scale(size); reload(h); }
}


#[cfg(test)]
mod imagelist_resize_tests {
    use super::*;

    /// Toggling compact in Details re-pitches the rows at once (QA on #1786: they kept 41 px until a view switch) and
    /// keeps the selection and the top row where they were.
    #[test]
    fn repitch_details_applies_the_compact_pitch_in_place() {
        let _spacing = compact::TESTING.lock().unwrap_or_else(|e| e.into_inner());
        unsafe {
            InitCommonControlsEx(&INITCOMMONCONTROLSEX { dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32, dwICC: ICC_LISTVIEW_CLASSES });
            let inst = windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(ptr::null());
            let host = CreateWindowExW(0, w("STATIC").as_ptr(), ptr::null(), WS_POPUP, 0, 0, 360, 500, ptr::null_mut(), ptr::null_mut(), inst, ptr::null());
            let lv = CreateWindowExW(0, w("SysListView32").as_ptr(), ptr::null(), WS_CHILD | LVS_REPORT | LVS_OWNERDATA | LVS_SHAREIMAGELISTS, 0, 0, 340, 480, host, ptr::null_mut(), inst, ptr::null());
            assert!(!lv.is_null());
            let il = ImageList_Create(16, 16, ILC_COLOR32, 4, 4) as isize;
            put(lv, LVM_SETIMAGELIST, LVSIL_SMALL as usize, il);
            let h = || { let mut r: RECT = std::mem::zeroed(); assert_ne!(put(lv, LVM_GETITEMRECT, 0, &mut r as *mut _ as isize), 0); r.bottom - r.top };
            compact::set(false);
            ui::row_height(lv, true);
            put(lv, LVM_SETVIEW, LV_VIEW_ICON as usize, 0);
            put(lv, LVM_SETVIEW, LV_VIEW_DETAILS as usize, 0);
            put(lv, LVM_SETITEMCOUNT, 40, 0);
            assert_eq!(h(), 41);
            let mut sel: LVITEMW = std::mem::zeroed();
            sel.stateMask = LVIS_SELECTED;
            sel.state = LVIS_SELECTED;
            put(lv, LVM_SETITEMSTATE, 17, &sel as *const _ as isize);
            put(lv, LVM_ENSUREVISIBLE, 30, 1);
            let (top, selected) = (put(lv, LVM_GETTOPINDEX, 0, 0), put(lv, LVM_GETITEMSTATE, 17, LVIS_SELECTED as isize));
            assert!(top > 0);
            compact::set(true);
            // the state image list alone does not re-measure the rows
            ui::row_height(lv, true);
            assert_eq!(h(), 41);
            repitch_details(lv);
            assert_eq!(h(), 29);
            assert_eq!(put(lv, LVM_GETTOPINDEX, 0, 0), top);
            assert_eq!(put(lv, LVM_GETITEMSTATE, 17, LVIS_SELECTED as isize), selected);
            compact::set(false);
            DestroyWindow(lv);
            DestroyWindow(host);
            ImageList_Destroy(il as _);
        }
    }

    #[test]
    fn replace_normal_imagelist_installs_a_new_handle_with_the_new_size() {
        unsafe {
            let lv = CreateWindowExW(0, w("SysListView32").as_ptr(), ptr::null(), LVS_ICON | LVS_SHAREIMAGELISTS, 0, 0, 100, 100, ptr::null_mut(), ptr::null_mut(), GetModuleHandleW(ptr::null()), ptr::null());
            assert!(!lv.is_null());
            let old = ImageList_Create(64, 64, ILC_COLOR32, 4, 4) as isize;
            assert_ne!(old, 0);
            put(lv, LVM_SETIMAGELIST, LVSIL_NORMAL as usize, old);

            let new = replace_normal_imagelist(lv, old, 128, 128);
            assert_ne!(new, 0);
            assert_ne!(new, old);
            assert_eq!(put(lv, LVM_GETIMAGELIST, LVSIL_NORMAL as usize, 0), new);
            let (mut cx, mut cy) = (0, 0);
            assert_ne!(ImageList_GetIconSize(new as _, &mut cx, &mut cy), 0);
            assert_eq!((cx, cy), (128, 128));

            DestroyWindow(lv);
            ImageList_Destroy(new as _);
        }
    }
}

