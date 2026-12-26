//! The Recycle Bin of the account the cleaner runs as.
use std::path::PathBuf;
use windows_sys::Win32::Foundation::{CloseHandle, LocalFree};
use windows_sys::Win32::Security::{Authorization::ConvertSidToStringSidW, GetTokenInformation, TOKEN_QUERY, TOKEN_USER, TokenUser};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};

/// `X:\$Recycle.Bin` holds one folder for each account of the PC, and this process may delete in all of them: only our own.
pub(super) fn own_bin(drive: char) -> Option<PathBuf> {
    unsafe {
        let mut token = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 { return None; }
        let mut buf = [0u64; 32]; // TOKEN_USER and the longest SID (68 bytes), aligned
        let mut len = 0;
        let ok = GetTokenInformation(token, TokenUser, buf.as_mut_ptr().cast(), size_of_val(&buf) as u32, &mut len);
        CloseHandle(token);
        let mut text = std::ptr::null_mut();
        if ok == 0 || ConvertSidToStringSidW((*buf.as_ptr().cast::<TOKEN_USER>()).User.Sid, &mut text) == 0 { return None; }
        let n = (0..).take_while(|&i| *text.add(i) != 0).count();
        let sid = String::from_utf16_lossy(std::slice::from_raw_parts(text, n));
        LocalFree(text.cast());
        Some(PathBuf::from(format!("{drive}:\\$Recycle.Bin\\{sid}")))
    }
}

#[test]
fn the_bin_is_the_folder_of_this_account() {
    let bin = own_bin('C').unwrap();
    let sid = bin.file_name().unwrap().to_string_lossy().into_owned();
    assert!(sid.starts_with("S-1-5-"), "{sid}");
    assert!(bin.starts_with(r"C:\$Recycle.Bin"));
}
