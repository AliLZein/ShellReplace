//! Leaving the scheduled task's job. The Task Scheduler puts what it starts in a job that lets nothing out, and every
//! program opened from the bar, the desktop or the launcher landed in it too: one that starts another program with
//! CREATE_BREAKAWAY_FROM_JOB (Mod Organizer 2, some game launchers) got "access denied" (#2203). No task setting avoids it,
//! and CreateProcessWithTokenW stays in the caller's job; a process created as a child of sihost.exe is in none.

use super::{elevated, session::session_donors};
use std::ptr::{null, null_mut};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE},
    Security::{TOKEN_DUPLICATE, TOKEN_QUERY},
    System::{
        Environment::{CreateEnvironmentBlock, DestroyEnvironmentBlock, GetCommandLineW},
        JobObjects::{
            IsProcessInJob, JOB_OBJECT_LIMIT_BREAKAWAY_OK, JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK, JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation,
            QueryInformationJobObject,
        },
        Threading::{
            CREATE_NEW_CONSOLE, CREATE_NO_WINDOW, CREATE_UNICODE_ENVIRONMENT, CreateProcessW, DeleteProcThreadAttributeList, EXTENDED_STARTUPINFO_PRESENT, GetCurrentProcess,
            InitializeProcThreadAttributeList, OpenProcess, OpenProcessToken, PROC_THREAD_ATTRIBUTE_PARENT_PROCESS, PROCESS_CREATE_PROCESS, PROCESS_INFORMATION,
            PROCESS_QUERY_LIMITED_INFORMATION, STARTUPINFOEXW, UpdateProcThreadAttribute,
        },
    },
};

/// Starts this program again outside the scheduled task's job, with the same command line: true when the caller has to
/// exit and leave the work to the new copy. False outside such a job, and for an elevated process: the copy would lose its
/// admin rights (what an elevated bar opens leaves the job through `as_session_user`).
pub fn leave_job() -> bool {
    if elevated() || !closed() {
        return false;
    }
    let line = unsafe {
        let p = GetCommandLineW();
        let len = (0..).take_while(|&i| *p.add(i) != 0).count();
        String::from_utf16_lossy(std::slice::from_raw_parts(p, len))
    };
    session_donors().into_iter().any(|pid| start_outside(pid, &line, false, None))
}

/// This process is in a job its children cannot leave.
pub(super) fn closed() -> bool {
    unsafe {
        let mut inside = 0;
        if IsProcessInJob(GetCurrentProcess(), null_mut(), &mut inside) == 0 || inside == 0 {
            return false;
        }
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        let size = size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32;
        QueryInformationJobObject(null_mut(), JobObjectExtendedLimitInformation, (&raw mut info).cast(), size, null_mut()) != 0
            && info.BasicLimitInformation.LimitFlags & (JOB_OBJECT_LIMIT_BREAKAWAY_OK | JOB_OBJECT_LIMIT_SILENT_BREAKAWAY_OK) == 0
    }
}

/// Starts `line` as a child of the process `host`, with that one's token and outside our job. An `app` gets what
/// CreateProcessWithTokenW gives one (a fresh environment, the user's folder, its own console); our own copy keeps ours,
/// without a console window. False when nothing was started, also when `host` is in a job itself.
pub(super) fn start_outside(host: u32, line: &str, app: bool, cwd: Option<&std::path::Path>) -> bool {
    unsafe {
        let parent = OpenProcess(PROCESS_CREATE_PROCESS | PROCESS_QUERY_LIMITED_INFORMATION, 0, host);
        if parent.is_null() {
            return false;
        }
        let mut inside = 0;
        let ok = IsProcessInJob(parent, null_mut(), &mut inside) != 0 && inside == 0 && create_under(parent, line, app, cwd);
        CloseHandle(parent);
        ok
    }
}

unsafe fn create_under(parent: HANDLE, line: &str, app: bool, cwd: Option<&std::path::Path>) -> bool {
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    unsafe {
        let mut size = 0;
        InitializeProcThreadAttributeList(null_mut(), 1, 0, &mut size);
        let mut list = vec![0usize; size.div_ceil(size_of::<usize>())]; // usize: the list wants pointer alignment
        let mut si: STARTUPINFOEXW = std::mem::zeroed();
        si.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
        si.lpAttributeList = list.as_mut_ptr().cast();
        if InitializeProcThreadAttributeList(si.lpAttributeList, 1, 0, &mut size) == 0 {
            return false;
        }
        // the program's own folder when the caller has one (#2510), else the target user's, as CreateProcessWithTokenW would
        let mut dir = super::session::cwd_wide(cwd);
        let mut env = null_mut();
        let mut tok: HANDLE = null_mut();
        if app && OpenProcessToken(parent, TOKEN_QUERY | TOKEN_DUPLICATE, &mut tok) != 0 {
            CreateEnvironmentBlock(&mut env, tok, 0);
            if dir.is_none() {
                dir = super::session::token_profile_dir(tok);
            }
            CloseHandle(tok);
        }
        let flags = EXTENDED_STARTUPINFO_PRESENT | CREATE_UNICODE_ENVIRONMENT | if app { CREATE_NEW_CONSOLE } else { CREATE_NO_WINDOW };
        let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
        let ok = UpdateProcThreadAttribute(si.lpAttributeList, 0, PROC_THREAD_ATTRIBUTE_PARENT_PROCESS as usize, (&raw const parent).cast(), size_of::<HANDLE>(), null_mut(), null()) != 0
            && CreateProcessW(null(), wide(line).as_mut_ptr(), null(), null(), 0, flags, env, dir.as_ref().map_or(null(), |d| d.as_ptr()), &si.StartupInfo, &mut pi) != 0;
        DeleteProcThreadAttributeList(si.lpAttributeList);
        if !env.is_null() {
            DestroyEnvironmentBlock(env);
        }
        if ok {
            CloseHandle(pi.hProcess);
            CloseHandle(pi.hThread);
        }
        ok
    }
}
