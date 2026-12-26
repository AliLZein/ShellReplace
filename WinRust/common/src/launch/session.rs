//! Borrowing the session user's token for starting programs (see mod.rs).
//!
//! A program started from the desktop runs with the token of sihost.exe (or Explorer when it is missing), which is
//! never elevated: an elevated bar or installer must not hand admin rights to the apps it opens. With UAC turned off
//! every process of an administrator is elevated, so then there is no such token to borrow.

use std::path::Path;
use windows_sys::Win32::Foundation::CloseHandle;

/// Processes in this session whose token a program started from the desktop gets: sihost.exe first, Explorer after it.
pub(super) fn session_donors() -> Vec<u32> {
    use windows_sys::Win32::System::{
        Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS},
        RemoteDesktop::ProcessIdToSessionId,
    };
    unsafe {
        let mut mine = 0u32;
        ProcessIdToSessionId(std::process::id(), &mut mine);
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap.is_null() || snap as isize == -1 {
            return vec![];
        }
        let mut pe: PROCESSENTRY32W = std::mem::zeroed();
        pe.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut donors: Vec<(u8, u32)> = vec![];
        let mut more = Process32FirstW(snap, &mut pe) != 0;
        while more {
            let name = String::from_utf16_lossy(&pe.szExeFile[..pe.szExeFile.iter().position(|&c| c == 0).unwrap_or(0)]).to_lowercase();
            let rank = match name.as_str() {
                "sihost.exe" => Some(0),
                "explorer.exe" => Some(1),
                _ => None,
            };
            let mut s = u32::MAX;
            if let Some(r) = rank
                && ProcessIdToSessionId(pe.th32ProcessID, &mut s) != 0
                && s == mine
            {
                donors.push((r, pe.th32ProcessID));
            }
            more = Process32NextW(snap, &mut pe) != 0;
        }
        CloseHandle(snap);
        donors.sort();
        donors.into_iter().map(|(_, pid)| pid).collect()
    }
}

/// Whether the token is elevated (an administrator's full token, as every process has with UAC turned off); None when
/// Windows would not say.
pub(super) fn token_elevation(tok: windows_sys::Win32::Foundation::HANDLE) -> Option<bool> {
    use windows_sys::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TokenElevation};
    let mut elev = TOKEN_ELEVATION { TokenIsElevated: 0 };
    let mut len = 0u32;
    let ok = unsafe { GetTokenInformation(tok, TokenElevation, &mut elev as *mut _ as *mut _, size_of::<TOKEN_ELEVATION>() as u32, &mut len) };
    (ok != 0).then_some(elev.TokenIsElevated != 0)
}

/// True when this session has a non-elevated token to borrow (sihost.exe or Explorer not running elevated). With UAC
/// turned off every process of an administrator is elevated, these included, so there is none to borrow.
pub fn has_session_user_token() -> bool {
    use windows_sys::Win32::{
        Security::TOKEN_QUERY,
        System::Threading::{OpenProcess, OpenProcessToken, PROCESS_QUERY_LIMITED_INFORMATION},
    };
    session_donors().into_iter().any(|pid| unsafe {
        let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
        if p.is_null() {
            return false;
        }
        let mut tok = std::ptr::null_mut();
        let got = OpenProcessToken(p, TOKEN_QUERY, &mut tok) != 0;
        CloseHandle(p);
        if !got {
            return false;
        }
        let elevation = token_elevation(tok);
        CloseHandle(tok);
        elevation == Some(false)
    })
}

#[link(name = "userenv")]
unsafe extern "system" {
    fn CreateEnvironmentBlock(env: *mut *mut core::ffi::c_void, token: windows_sys::Win32::Foundation::HANDLE, inherit: i32) -> i32;
    fn DestroyEnvironmentBlock(env: *mut core::ffi::c_void) -> i32;
    fn GetUserProfileDirectoryW(token: windows_sys::Win32::Foundation::HANDLE, dir: *mut u16, len: *mut u32) -> i32;
}

/// Encodes a non-empty working directory as NUL-terminated UTF-16, or `None` so callers pass `NULL` (never `""`).
pub(super) fn cwd_wide(cwd: Option<&Path>) -> Option<Vec<u16>> {
    use std::os::windows::ffi::OsStrExt;
    let dir = cwd.filter(|p| !p.as_os_str().is_empty())?;
    let mut wide: Vec<u16> = dir.as_os_str().encode_wide().collect();
    if wide.is_empty() || wide[0] == 0 {
        return None;
    }
    wide.push(0);
    Some(wide)
}

/// Profile folder of the user identified by `tok` as NUL-terminated UTF-16, or `None` if unavailable.
pub(super) fn token_profile_dir(tok: windows_sys::Win32::Foundation::HANDLE) -> Option<Vec<u16>> {
    if tok.is_null() {
        return None;
    }
    let mut len = 0u32;
    unsafe {
        GetUserProfileDirectoryW(tok, std::ptr::null_mut(), &mut len);
        if len <= 1 {
            return None;
        }
        let mut buf = vec![0u16; len as usize];
        if GetUserProfileDirectoryW(tok, buf.as_mut_ptr(), &mut len) == 0 {
            return None;
        }
        let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        if end == 0 {
            return None;
        }
        buf.truncate(end);
        buf.push(0);
        Some(buf)
    }
}

fn enable_privilege(name: &str) {
    use windows_sys::Win32::{
        Foundation::{CloseHandle, LUID},
        Security::{AdjustTokenPrivileges, LUID_AND_ATTRIBUTES, LookupPrivilegeValueW, SE_PRIVILEGE_ENABLED, TOKEN_ADJUST_PRIVILEGES, TOKEN_PRIVILEGES, TOKEN_QUERY},
        System::Threading::{GetCurrentProcess, OpenProcessToken},
    };
    unsafe {
        let mut tok = std::ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY, &mut tok) == 0 {
            return;
        }
        let mut luid = LUID { LowPart: 0, HighPart: 0 };
        let name_w: Vec<u16> = name.encode_utf16().chain([0]).collect();
        if LookupPrivilegeValueW(std::ptr::null(), name_w.as_ptr(), &mut luid) != 0 {
            let tp = TOKEN_PRIVILEGES { PrivilegeCount: 1, Privileges: [LUID_AND_ATTRIBUTES { Luid: luid, Attributes: SE_PRIVILEGE_ENABLED }] };
            AdjustTokenPrivileges(tok, 0, &tp, 0, std::ptr::null_mut(), std::ptr::null_mut());
        }
        CloseHandle(tok);
    }
}

/// Starts cmdline with the token of the session's own shell host (sihost.exe, or Explorer when it is missing): the
/// token a program started from the desktop gets. Only a token that is not elevated is borrowed (with UAC turned off
/// there is none). Needs an elevated caller. Prefers the local CreateProcessAsUserW call over CreateProcessWithTokenW
/// (which makes a Secondary Logon service RPC that adds hundreds of milliseconds on a loaded machine), and passes the
/// target user's own environment block. False when nothing was started.
pub(super) fn as_session_user(cmdline: &str, cwd: Option<&Path>) -> bool {
    use windows_sys::Win32::{
        Foundation::HANDLE,
        Security::{DuplicateTokenEx, SecurityImpersonation, TOKEN_ASSIGN_PRIMARY, TOKEN_DUPLICATE, TOKEN_QUERY, TokenPrimary},
        System::Threading::{CREATE_UNICODE_ENVIRONMENT, CreateProcessAsUserW, CreateProcessWithTokenW, OpenProcess, OpenProcessToken, PROCESS_INFORMATION, PROCESS_QUERY_LIMITED_INFORMATION, STARTUPINFOW},
    };
    const MAXIMUM_ALLOWED: u32 = 0x0200_0000;
    static PRIVS: std::sync::Once = std::sync::Once::new();
    PRIVS.call_once(|| {
        enable_privilege("SeAssignPrimaryTokenPrivilege");
        enable_privilege("SeIncreaseQuotaPrivilege");
        enable_privilege("SeImpersonatePrivilege");
    });
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let leave = super::job::closed();
    let explicit_dir = cwd_wide(cwd);
    unsafe {
        for pid in session_donors() {
            let p = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
            if p.is_null() {
                continue;
            }
            let (mut tok, mut prim): (HANDLE, HANDLE) = (std::ptr::null_mut(), std::ptr::null_mut());
            let got = OpenProcessToken(p, TOKEN_DUPLICATE | TOKEN_QUERY | TOKEN_ASSIGN_PRIMARY, &mut tok) != 0;
            CloseHandle(p);
            if !got {
                continue;
            }
            if token_elevation(tok) == Some(true) {
                CloseHandle(tok);
                continue;
            }
            if leave && super::job::start_outside(pid, cmdline, true, cwd) {
                CloseHandle(tok);
                return true;
            }
            let dup = DuplicateTokenEx(tok, MAXIMUM_ALLOWED, std::ptr::null(), SecurityImpersonation, TokenPrimary, &mut prim) != 0;
            CloseHandle(tok);
            if !dup {
                continue;
            }
            let mut si: STARTUPINFOW = std::mem::zeroed();
            si.cb = size_of::<STARTUPINFOW>() as u32;
            let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
            let mut env: *mut core::ffi::c_void = std::ptr::null_mut();
            let has_env = CreateEnvironmentBlock(&mut env, prim, 0) != 0;
            let env_ptr = if has_env { env } else { std::ptr::null_mut() };
            let profile_dir = explicit_dir.is_none().then(|| token_profile_dir(prim)).flatten();
            let dir_ptr = explicit_dir.as_ref().or(profile_dir.as_ref()).map_or(std::ptr::null(), |d| d.as_ptr());
            let mut cmd = wide(cmdline);
            let mut ok = CreateProcessAsUserW(prim, std::ptr::null(), cmd.as_mut_ptr(), std::ptr::null(), std::ptr::null(), 0, CREATE_UNICODE_ENVIRONMENT, env_ptr, dir_ptr, &si, &mut pi) != 0;
            if !ok {
                cmd = wide(cmdline);
                ok = CreateProcessWithTokenW(prim, 0, std::ptr::null(), cmd.as_mut_ptr(), CREATE_UNICODE_ENVIRONMENT, env_ptr, dir_ptr, &si, &mut pi) != 0;
            }
            if has_env {
                DestroyEnvironmentBlock(env);
            }
            CloseHandle(prim);
            if ok {
                CloseHandle(pi.hProcess);
                CloseHandle(pi.hThread);
                return true;
            }
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::{cwd_wide, token_profile_dir};
    use std::path::Path;
    use windows_sys::Win32::{
        Foundation::CloseHandle,
        Security::TOKEN_QUERY,
        System::Threading::{GetCurrentProcess, OpenProcessToken},
    };

    #[test]
    fn cwd_wide_returns_none_for_missing_or_empty_path() {
        assert_eq!(cwd_wide(None), None);
        assert_eq!(cwd_wide(Some(Path::new(""))), None);
        let w = cwd_wide(Some(Path::new(r"C:\Windows"))).expect("non-empty cwd");
        assert_eq!(w.last(), Some(&0));
        assert_eq!(String::from_utf16_lossy(&w[..w.len() - 1]), r"C:\Windows");
    }

    #[test]
    fn token_profile_dir_resolves_current_process_token_and_rejects_null() {
        assert_eq!(token_profile_dir(std::ptr::null_mut()), None);
        unsafe {
            let mut tok = std::ptr::null_mut();
            assert_ne!(OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok), 0);
            let dir = token_profile_dir(tok).expect("current token has a profile directory");
            CloseHandle(tok);
            assert_eq!(dir.last(), Some(&0));
            let path = String::from_utf16_lossy(&dir[..dir.len() - 1]);
            assert!(!path.is_empty());
            assert!(Path::new(&path).is_dir(), "profile directory does not exist: {path}");
        }
    }
}
