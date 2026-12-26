//! Pictures Windows makes later. The first request for one in a cloud folder (OneDrive) is answered with "still being made", also for
//! a file that is on the disk; the shell tells when it is there. Until then, or without that message, the row has its type's icon.

use std::{path::{Path, PathBuf}, sync::Mutex};
use windows::{core::*, Win32::{Foundation::*, Graphics::Gdi::HBITMAP, System::Com::CoTaskMemFree, UI::Shell::{Common::ITEMIDLIST, *}}};
use super::fileop::wide;

/// WTS_E_EXTRACTIONPENDING
const STILL_MADE: HRESULT = HRESULT(0x8004_B205_u32 as i32);

/// The folders listened to for the listing `era`, with the shell's number for each.
struct Heard { era: u32, dirs: Vec<(PathBuf, u32)> }
static HEARD: Mutex<Heard> = Mutex::new(Heard { era: 0, dirs: Vec::new() });

/// Reads the picture of `path`, a row of listing `era`; its type's icon when there is none, or none yet. Without
/// THUMBNAILONLY the shell gives that icon for a picture it is still making and does not say so.
pub(super) unsafe fn make(f: &IShellItemImageFactory, t: i32, main: isize, era: u32, path: &Path) -> Option<HBITMAP> {
    let size = SIZE { cx: t, cy: t };
    unsafe {
        f.GetImage(size, SIIGBF_RESIZETOFIT | SIIGBF_THUMBNAILONLY).or_else(|e| {
            if e.code() == STILL_MADE { listen(main, era, path); }
            f.GetImage(size, SIIGBF_RESIZETOFIT)
        }).ok()
    }
}

/// `main` gets WM_PICTURE when a picture in the folder of `path` is there. Only folders with such pictures are listened to.
fn listen(main: isize, era: u32, path: &Path) {
    let Some(dir) = path.parent() else { return };
    let mut heard = HEARD.lock().unwrap_or_else(|e| e.into_inner());
    if heard.era != era {
        heard.era = era;
        heard.dirs.retain(|(d, id)| d == dir || unsafe { !SHChangeNotifyDeregister(*id).as_bool() });
    }
    if heard.dirs.iter().any(|(d, _)| d == dir) { return; }
    let mut pidl = std::ptr::null_mut();
    unsafe {
        if SHParseDisplayName(PCWSTR(wide(&dir.to_path_buf()).as_ptr()), None, &mut pidl, 0, None).is_err() { return; }
        let entry = SHChangeNotifyEntry { pidl, fRecursive: false.into() };
        let id = SHChangeNotifyRegister(HWND(main as _), SHCNRF_ShellLevel | SHCNRF_NewDelivery, SHCNE_UPDATEITEM.0 as i32, crate::wm::WM_PICTURE, 1, &entry);
        CoTaskMemFree(Some(pidl as _));
        if id != 0 { heard.dirs.push((dir.to_path_buf(), id)); }
    }
}

/// The file a WM_PICTURE is about.
pub unsafe fn picture_path(wp: usize, lp: isize) -> Option<PathBuf> {
    unsafe {
        let mut items: *mut *mut ITEMIDLIST = std::ptr::null_mut();
        let lock = SHChangeNotification_Lock(HANDLE(wp as _), lp as u32, Some(&mut items), None);
        if lock.is_invalid() { return None; }
        let name = if items.is_null() { None } else { SHGetNameFromIDList(*items, SIGDN_FILESYSPATH).ok() };
        let _ = SHChangeNotification_Unlock(HANDLE(lock.0));
        let name = name?;
        let path = name.to_string().ok().map(PathBuf::from);
        CoTaskMemFree(Some(name.0 as _));
        path
    }
}
