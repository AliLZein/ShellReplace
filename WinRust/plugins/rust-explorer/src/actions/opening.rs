//! What Enter and a double click open, as in Explorer: Enter everything that is selected, with Ctrl folders in new tabs,
//! with Alt the properties.

use super::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetKeyState, VK_RETURN};

pub(crate) const MOST: usize = 15; // Windows does not open more at once either

/// Row `i` was activated; `keys` is LVKF_*.
pub(crate) unsafe fn open_row(h: HWND, i: i32, keys: u32) {
    // single-click mode: Ctrl / Shift clicks only extend the selection
    let enter = unsafe { GetKeyState(VK_RETURN as i32) } < 0;
    if !desk() && !enter && keys & (LVKF_CONTROL | LVKF_SHIFT) != 0 && single_click() { return; }
    let row = ST.with_borrow(|st| usize::try_from(i).ok().and_then(|i| st.rows.get(i)).filter(|r| !r.hdr).map(|r| (exact::row_path(&st.dir, &r.name), r.dir)));
    let Some(row) = row else { return };
    if keys & LVKF_ALT != 0 {
        unsafe { PostMessageW(h, WM_NAV, 3, 0) };
        return;
    }
    // with the mouse only the row under it: a click with Ctrl has just changed the selection
    let paths = if enter { selected().2 } else { Vec::new() };
    let all = if (2..=MOST).contains(&paths.len()) && paths.contains(&row.0) { with_kind(paths) } else { vec![row] };
    unsafe { open_all(h, all, keys & LVKF_CONTROL != 0) };
}

/// Each path with whether its row is a folder.
fn with_kind(paths: Vec<PathBuf>) -> Vec<(PathBuf, bool)> {
    let folders: std::collections::HashSet<PathBuf> = ST.with_borrow(|st| st.rows.iter().filter(|r| r.dir).map(|r| exact::row_path(&st.dir, &r.name)).collect());
    paths.into_iter().map(|p| { let dir = folders.contains(&p); (p, dir) }).collect()
}

/// Opens every item: the files in their programs, the first folder in this tab (not with `tabs`), the others in tabs of their own.
pub(crate) unsafe fn open_all(h: HWND, items: Vec<(PathBuf, bool)>, tabs: bool) {
    // a zip opens like a folder too
    let folder = |p: &Path, dir: bool| !desk() && !is_bin(p) && (dir || p.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip")) && zip_open(false, zip_default_app()) == ZipOpen::Viewer);
    let (files, mut folders): (Vec<_>, Vec<_>) = items.into_iter().partition(|(p, dir)| !folder(p, *dir));
    let here = first_here(&mut folders, tabs);
    for (p, dir) in files { unsafe { activate(h, p, dir) }; }
    for (p, _) in folders { tab_open(p); }
    if let Some((p, dir)) = here { unsafe { activate(h, p, dir) }; } // last: it leaves the folder the others are in
}

/// Takes the folder for this tab out of `folders`; the rest get tabs.
fn first_here<T>(folders: &mut Vec<T>, tabs: bool) -> Option<T> {
    (!tabs && !folders.is_empty()).then(|| folders.remove(0))
}

#[test]
fn only_one_folder_opens_in_this_tab() {
    let mut folders = vec!["a", "b", "c"];
    assert_eq!((first_here(&mut folders, true), folders.len()), (None, 3));
    assert_eq!((first_here(&mut folders, false), folders), (Some("a"), vec!["b", "c"]));
    assert_eq!(first_here::<u8>(&mut vec![], false), None);
}
