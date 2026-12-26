//! Works around a Windows `SysListView32` (`LVS_OWNERDATA`) bug in icon grid views (`LV_VIEW_ICON`, `LV_VIEW_SMALLICON`):
//! Shift+click and Shift+arrow compute a 2D bounding box of anchor and target and select `top_left..=bottom_right` in 1D
//! index order, overflowing on both ends whenever anchor and target lie on an anti-diagonal (#3058).
#![allow(unsafe_op_in_unsafe_fn)]
use super::*;
use std::cell::{Cell, RefCell};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_SHIFT};

struct PendingShift {
    list: HWND,
    lo: usize,
    hi: usize,
    /// `Some(indices)` for additive Ctrl+Shift+click: only deselect these row-neighbor items that were unselected before.
    /// `None` for plain Shift range selection: deselect every selected item outside `lo..=hi`.
    drop_only: Option<Vec<usize>>,
}

thread_local! {
    static PENDING: RefCell<Option<PendingShift>> = const { RefCell::new(None) };
    static FIXING: Cell<bool> = const { Cell::new(false) };
}

/// True when `vk` is a ListView navigation key whose Shift-modified press extends a range selection.
pub(crate) fn is_nav_key(vk: usize) -> bool {
    matches!(vk, 0x21..=0x28) // VK_PRIOR..=VK_DOWN
}

/// Inclusive 1D range `(lo, hi)` for extending a Shift selection to `target` in a list of `count` items.
/// Matches native non-virtual `SysListView32`: uses `mark`, falling back to `focus`, then `target`.
pub(crate) fn shift_range(mark: isize, focus: isize, target: usize, count: usize) -> Option<(usize, usize)> {
    if count == 0 || target >= count { return None; }
    let valid = |i: isize| usize::try_from(i).ok().filter(|&u| u < count);
    let anchor = valid(mark).or_else(|| valid(focus)).unwrap_or(target);
    Some((anchor.min(target), anchor.max(target)))
}

/// True when `list` is a virtual (`LVS_OWNERDATA`) ListView in a 2D icon grid view (`LV_VIEW_ICON` or `LV_VIEW_SMALLICON`).
pub(crate) unsafe fn virtual_grid(list: HWND) -> bool {
    if list.is_null() { return false; }
    if (GetWindowLongW(list, GWL_STYLE) as u32) & LVS_OWNERDATA == 0 { return false; }
    let view = SendMessageW(list, LVM_GETVIEW, 0, 0) as u32;
    view == LV_VIEW_ICON || view == LV_VIEW_SMALLICON
}

/// Unselected items sharing the visual row of `lo` (left of `lo`) or `hi` (right of `hi`).
/// Those are the only items `comctl32`'s 2D bounding-box bug can spuriously add outside `lo..=hi`.
unsafe fn unselected_row_neighbors(list: HWND, lo: usize, hi: usize, count: usize) -> Vec<usize> {
    let pos_y = |i: usize| -> Option<i32> {
        let mut p = POINT { x: 0, y: 0 };
        (SendMessageW(list, LVM_GETITEMPOSITION, i, &mut p as *mut _ as isize) != 0).then_some(p.y)
    };
    let mut out = Vec::new();
    if let Some(y_lo) = pos_y(lo) {
        let mut i = lo;
        while i > 0 {
            i -= 1;
            if pos_y(i) != Some(y_lo) { break; }
            if SendMessageW(list, LVM_GETITEMSTATE, i, LVIS_SELECTED as isize) == 0 { out.push(i); }
        }
    }
    if let Some(y_hi) = pos_y(hi) {
        let mut i = hi + 1;
        while i < count {
            if pos_y(i) != Some(y_hi) { break; }
            if SendMessageW(list, LVM_GETITEMSTATE, i, LVIS_SELECTED as isize) == 0 { out.push(i); }
            i += 1;
        }
    }
    out
}

/// Removes only the spurious overflow items outside `p.lo..=p.hi` in O(columns).
unsafe fn trim(p: &PendingShift) {
    if FIXING.replace(true) { return; }
    let mut off: LVITEMW = std::mem::zeroed();
    off.stateMask = LVIS_SELECTED;
    if let Some(drop) = &p.drop_only {
        for &i in drop {
            if SendMessageW(p.list, LVM_GETITEMSTATE, i, LVIS_SELECTED as isize) != 0 {
                SendMessageW(p.list, LVM_SETITEMSTATE, i, &off as *const _ as isize);
            }
        }
    } else {
        if p.lo > 0 {
            let mut i = -1isize;
            loop {
                i = SendMessageW(p.list, LVM_GETNEXTITEM, i as usize, LVNI_SELECTED as isize);
                let Ok(u) = usize::try_from(i) else { break };
                if u >= p.lo { break; }
                SendMessageW(p.list, LVM_SETITEMSTATE, u, &off as *const _ as isize);
            }
        }
        let mut i = p.hi as isize;
        loop {
            i = SendMessageW(p.list, LVM_GETNEXTITEM, i as usize, LVNI_SELECTED as isize);
            let Ok(u) = usize::try_from(i) else { break };
            SendMessageW(p.list, LVM_SETITEMSTATE, u, &off as *const _ as isize);
        }
    }
    FIXING.set(false);
}

/// Called from `WM_NOTIFY` on `LVN_ODSTATECHANGED` / `LVN_ITEMCHANGED` so overflow is trimmed before `DragDetect` paints or drags.
pub(crate) unsafe fn trim_pending_shift(list: HWND) {
    if FIXING.get() { return; }
    let active = PENDING.with_borrow(|p| p.as_ref().is_some_and(|p| p.list == list));
    if !active { return; }
    let p = PENDING.with_borrow_mut(|p| p.take());
    if let Some(p) = p {
        trim(&p);
        PENDING.with_borrow_mut(|slot| if slot.is_none() { *slot = Some(p); });
    }
}

/// Finalizes and clears any pending Shift fix before a nested modal loop (such as OLE `LVN_BEGINDRAG`).
pub(crate) unsafe fn finish_pending_shift(list: HWND) {
    let p = PENDING.with_borrow_mut(|slot| slot.as_ref().is_some_and(|p| p.list == list).then(|| slot.take()).flatten());
    if let Some(p) = p { trim(&p); }
}

struct PendingGuard(HWND);
impl Drop for PendingGuard {
    fn drop(&mut self) { unsafe { finish_pending_shift(self.0); } }
}

/// Intercepts Shift+left-click in a virtual icon grid so `SysListView32` keeps exact 1D range selection.
pub(crate) unsafe fn on_lbutton_down(h: HWND, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    if GetKeyState(VK_SHIFT as i32) >= 0 || !virtual_grid(h) { return None; }
    let mut ht: LVHITTESTINFO = std::mem::zeroed();
    ht.pt = POINT { x: (lp & 0xFFFF) as i16 as i32, y: ((lp >> 16) & 0xFFFF) as i16 as i32 };
    let Ok(target) = usize::try_from(SendMessageW(h, LVM_HITTEST, 0, &mut ht as *mut _ as isize)) else { return None };
    let Ok(count) = usize::try_from(SendMessageW(h, LVM_GETITEMCOUNT, 0, 0)) else { return None };
    let mark = SendMessageW(h, LVM_GETSELECTIONMARK, 0, 0);
    let focus = SendMessageW(h, LVM_GETNEXTITEM, usize::MAX, LVNI_FOCUSED as isize);
    let (lo, hi) = shift_range(mark, focus, target, count)?;
    let ctrl = GetKeyState(VK_CONTROL as i32) < 0;
    let drop_only = ctrl.then(|| unselected_row_neighbors(h, lo, hi, count));
    PENDING.with_borrow_mut(|slot| *slot = Some(PendingShift { list: h, lo, hi, drop_only }));
    let _guard = PendingGuard(h);
    Some(DefSubclassProc(h, WM_LBUTTONDOWN, wp, lp))
}

/// Intercepts Shift+navigation keys in a virtual icon grid so `SysListView32` keeps exact 1D range selection.
pub(crate) unsafe fn on_key_down(h: HWND, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    if !is_nav_key(wp) || GetKeyState(VK_SHIFT as i32) >= 0 || !virtual_grid(h) { return None; }
    let raw_mark = SendMessageW(h, LVM_GETSELECTIONMARK, 0, 0);
    let raw_focus = SendMessageW(h, LVM_GETNEXTITEM, usize::MAX, LVNI_FOCUSED as isize);
    let res = DefSubclassProc(h, WM_KEYDOWN, wp, lp);
    let Ok(count) = usize::try_from(SendMessageW(h, LVM_GETITEMCOUNT, 0, 0)) else { return Some(res) };
    let Ok(target) = usize::try_from(SendMessageW(h, LVM_GETNEXTITEM, usize::MAX, LVNI_FOCUSED as isize)) else { return Some(res) };
    let new_mark = SendMessageW(h, LVM_GETSELECTIONMARK, 0, 0);
    let anchor_mark = if new_mark >= 0 { new_mark } else { raw_mark };
    if let Some((lo, hi)) = shift_range(anchor_mark, raw_focus, target, count) {
        trim(&PendingShift { list: h, lo, hi, drop_only: None });
    }
    Some(res)
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetKeyboardState, SetKeyboardState};

    #[test]
    fn shift_range_uses_mark_then_focus_then_target() {
        assert_eq!(shift_range(18, 18, 11, 20), Some((11, 18)));
        assert_eq!(shift_range(11, 11, 18, 20), Some((11, 18)));
        assert_eq!(shift_range(-1, 18, 11, 20), Some((11, 18)));
        assert_eq!(shift_range(-1, -1, 11, 20), Some((11, 11)));
        assert_eq!(shift_range(99, 18, 11, 20), Some((11, 18))); // out-of-bounds mark falls back to focus
        assert_eq!(shift_range(99, 99, 11, 20), Some((11, 11)));
        assert_eq!(shift_range(0, 0, 20, 20), None);
        assert_eq!(shift_range(0, 0, 0, 0), None);
    }

    #[test]
    fn nav_keys_cover_arrows_home_end_and_page_keys() {
        for vk in [0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27, 0x28] {
            assert!(is_nav_key(vk));
        }
        for vk in [0x0D, 0x1B, 0x20, 0x2E, 0x41] {
            assert!(!is_nav_key(vk));
        }
    }

    /// Reproduces #3058 on a real virtual `SysListView32` (`LVS_OWNERDATA`) in both `LV_VIEW_ICON` and `LV_VIEW_SMALLICON`:
    /// anti-diagonal Shift+click, Ctrl+Shift+click, shrinking Shift+click, and Shift+arrows must select the exact 1D range.
    #[test]
    fn virtual_icon_grid_shift_selection_never_overflows_on_anti_diagonal() {
        unsafe extern "system" fn notify_host(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
            if m == WM_NOTIFY {
                let nm = &*(lp as *const NMHDR);
                if matches!(nm.code, LVN_ITEMCHANGED | LVN_ODSTATECHANGED) {
                    trim_pending_shift(nm.hwndFrom);
                }
            }
            DefWindowProcW(h, m, wp, lp)
        }
        unsafe {
            init_scale();
            InitCommonControlsEx(&INITCOMMONCONTROLSEX { dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32, dwICC: ICC_LISTVIEW_CLASSES });
            let inst = GetModuleHandleW(ptr::null());
            let cls = w("RustExplorerShiftRangeTest");
            let mut wc: WNDCLASSW = std::mem::zeroed();
            wc.lpfnWndProc = Some(notify_host);
            wc.hInstance = inst;
            wc.lpszClassName = cls.as_ptr();
            RegisterClassW(&wc);
            let mut saved_ks = [0u8; 256];
            GetKeyboardState(saved_ks.as_mut_ptr());

            for view in [LV_VIEW_ICON, LV_VIEW_SMALLICON] {
                let host = CreateWindowExW(0, cls.as_ptr(), ptr::null(), WS_POPUP, 0, 0, 900, 500, ptr::null_mut(), ptr::null_mut(), inst, ptr::null());
                let list = CreateWindowExW(0, w("SysListView32").as_ptr(), ptr::null(), WS_CHILD | WS_VISIBLE | LVS_REPORT | LVS_OWNERDATA | LVS_SHOWSELALWAYS, 0, 0, 820, 460, host, ptr::null_mut(), inst, ptr::null());
                let il = ImageList_Create(64, 64, ILC_COLOR32, 4, 4);
                SendMessageW(list, LVM_SETIMAGELIST, LVSIL_NORMAL as usize, il as isize);
                SendMessageW(list, LVM_SETVIEW, view as usize, 0);
                if view == LV_VIEW_ICON {
                    SendMessageW(list, LVM_SETICONSPACING, 0, ((100isize) << 16) | 100isize);
                }
                SetWindowSubclass(list, Some(list_sub), 1, 0);
                SendMessageW(list, LVM_SETITEMCOUNT, 20, 0);

                let item_lp = |i: usize| {
                    let mut r = RECT { left: LVIR_ICON as i32, ..std::mem::zeroed() };
                    SendMessageW(list, LVM_GETITEMRECT, i, &mut r as *mut _ as isize);
                    ((((r.top + r.bottom) / 2) as u16 as isize) << 16) | (((r.left + r.right) / 2) as u16 as isize)
                };
                let selected = || -> Vec<usize> {
                    (0..20).filter(|&i| SendMessageW(list, LVM_GETITEMSTATE, i, LVIS_SELECTED as isize) != 0).collect()
                };
                let click = |i: usize, shift: bool, ctrl: bool| {
                    let mut ks = saved_ks;
                    ks[VK_SHIFT as usize] = if shift { 0x80 } else { 0 };
                    ks[VK_CONTROL as usize] = if ctrl { 0x80 } else { 0 };
                    SetKeyboardState(ks.as_ptr());
                    let mods = (if shift { 4 } else { 0 }) | (if ctrl { 8 } else { 0 });
                    let lp = item_lp(i);
                    PostMessageW(list, WM_LBUTTONUP, mods, lp);
                    SendMessageW(list, WM_LBUTTONDOWN, 1 | mods, lp);
                };

                // Exact #3058 repro: 8 columns per row, click row 2 col 2 (18), Shift+click row 1 col 3 (11).
                // Without the fix, SysListView32 overflows to 10..=19 (10 items).
                click(18, false, false);
                click(11, true, false);
                assert_eq!(selected(), (11..=18).collect::<Vec<_>>(), "view={view} anti-diagonal up");

                // Reverse anti-diagonal: click 11, Shift+click 18.
                click(11, false, false);
                click(18, true, false);
                assert_eq!(selected(), (11..=18).collect::<Vec<_>>(), "view={view} anti-diagonal down");

                // Extreme anti-diagonal across row wrap: row 2 col 0 (16) -> row 1 col 7 (15).
                click(16, false, false);
                click(15, true, false);
                assert_eq!(selected(), vec![15, 16], "view={view} row-wrap adjacent");

                // Shrinking an existing Shift selection keeps the anchor and drops the previous edge.
                click(18, false, false);
                click(10, true, false);
                assert_eq!(selected(), (10..=18).collect::<Vec<_>>());
                click(11, true, false);
                assert_eq!(selected(), (11..=18).collect::<Vec<_>>(), "view={view} shrink");

                // Ctrl+Shift+click preserves previously selected items (including row-neighbor 10) without adding 19.
                click(0, false, false);
                click(10, false, true);
                click(18, false, true);
                click(11, true, true);
                assert_eq!(selected(), vec![0, 10, 11, 12, 13, 14, 15, 16, 17, 18], "view={view} ctrl+shift keeps prior neighbor");

                // Shift+arrows from 18: Shift+Up then Shift+Right must shrink by one, not expand to the bounding box.
                // The row above depends on how many columns this screen fits, so ask the list where the focus went.
                click(18, false, false);
                let mut ks = saved_ks;
                ks[VK_SHIFT as usize] = 0x80;
                ks[VK_CONTROL as usize] = 0;
                SetKeyboardState(ks.as_ptr());
                SendMessageW(list, WM_KEYDOWN, 0x26, 0); // VK_UP
                let up = SendMessageW(list, LVM_GETNEXTITEM, usize::MAX, LVNI_FOCUSED as isize) as usize;
                assert!(up < 17, "view={view} shift+up went a row up, not to {up}");
                assert_eq!(selected(), (up..=18).collect::<Vec<_>>(), "view={view} shift+up");
                SendMessageW(list, WM_KEYDOWN, 0x27, 0); // VK_RIGHT
                assert_eq!(selected(), (up + 1..=18).collect::<Vec<_>>(), "view={view} shift+up then shift+right");

                // Scrolled large folder (356 items, 8 cols/row — exact #3058 screenshot): click 354, Shift+click 347 -> 8 items.
                SendMessageW(list, LVM_SETITEMCOUNT, 356, 0);
                SendMessageW(list, LVM_ENSUREVISIBLE, 355, 0);
                click(354, false, false);
                click(347, true, false);
                let sel356: Vec<usize> = (0..356).filter(|&i| SendMessageW(list, LVM_GETITEMSTATE, i, LVIS_SELECTED as isize) != 0).collect();
                assert_eq!(sel356, (347..=354).collect::<Vec<_>>(), "view={view} scrolled 356-item anti-diagonal");

                DestroyWindow(host);
                ImageList_Destroy(il);
            }
            SetKeyboardState(saved_ks.as_ptr());
        }
    }
}
