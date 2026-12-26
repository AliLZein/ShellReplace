//! rust-explorer: a drive that BitLocker keeps locked. Windows' own window asks for its password, as in Explorer (#2456).

use crate::*;

const FVE_E_LOCKED_VOLUME: i32 = 0x8031_0000u32 as i32;

pub(super) fn is_locked(raw_err: Option<i32>) -> bool {
    raw_err == Some(FVE_E_LOCKED_VOLUME)
}

/// Only spawned when opening `dir` already failed with `FVE_E_LOCKED_VOLUME` (no extra thread or re-read for ordinary errors).
pub(super) fn ask(h: HWND, dir: PathBuf, request: u32) {
    let Some(sys) = menus::system32().filter(|_| dir.is_absolute()) else { return };
    let hw = h as isize;
    std::thread::spawn(move || {
        let drive: PathBuf = dir.components().take(2).collect(); // `V:\`
        let asked = std::process::Command::new(sys.join("bdeunlock.exe")).arg(drive).status(); // ends when its window closes
        if asked.is_err() || !dir.is_dir() || !wm::NETWORK_NAV.is_live(request) { return; }
        let _ = wm::NET.post(hw, (request, dir, Ok(())));
        unsafe { PostMessageW(hw as HWND, 0x0219, 0x0007, 0) }; // WM_DEVICECHANGE: the drive has a name, a size and another icon now
    });
}

#[cfg(test)]
#[test]
fn only_a_locked_drive_asks_for_its_password() {
    assert!(is_locked(Some(0x8031_0000u32 as i32)));
    assert!(!is_locked(Some(5)) && !is_locked(Some(3)) && !is_locked(None));
}
