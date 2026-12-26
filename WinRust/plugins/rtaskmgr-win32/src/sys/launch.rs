use std::ptr::null_mut;
use winapi::um::{
    errhandlingapi::GetLastError,
    handleapi::CloseHandle,
    winnt::{HANDLE, PROCESS_QUERY_LIMITED_INFORMATION, TOKEN_ELEVATION_TYPE, TokenElevationTypeLimited},
};
use super::{wide, process::with_proc};

#[link(name = "shell32")]
unsafe extern "system" {
    fn IsUserAnAdmin() -> i32;
}

// ---------- администратор ----------
pub fn is_admin() -> bool {
    unsafe { IsUserAnAdmin() != 0 }
}

fn elevation_type() -> Option<TOKEN_ELEVATION_TYPE> {
    use winapi::um::{processthreadsapi::{GetCurrentProcess, OpenProcessToken}, securitybaseapi::GetTokenInformation, winnt::{TOKEN_QUERY, TokenElevationType}};
    let mut token = null_mut();
    let mut kind: TOKEN_ELEVATION_TYPE = 0;
    let mut len = 0;
    unsafe {
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token) == 0 {
            return None;
        }
        let ok = GetTokenInformation(token, TokenElevationType, (&mut kind as *mut TOKEN_ELEVATION_TYPE).cast(), size_of::<TOKEN_ELEVATION_TYPE>() as u32, &mut len);
        CloseHandle(token);
        (ok != 0).then_some(kind)
    }
}

// For a standard user "Highest" starts another standard instance, which would request the task again.
fn can_elevate_via_task(kind: Option<TOKEN_ELEVATION_TYPE>) -> bool {
    kind == Some(TokenElevationTypeLimited)
}

/// Запускает задачу `rtaskmgr` только для администратора с ограниченным токеном.
pub fn run_elevated_task() -> bool {
    use std::os::windows::process::CommandExt;
    if !can_elevate_via_task(elevation_type()) {
        return false;
    }
    std::process::Command::new("schtasks").args(["/run", "/tn", "rtaskmgr"]).creation_flags(0x0800_0000).status().is_ok_and(|s| s.success())
}

/// Запускает себя заново с запросом UAC и аргументами `args`. true — пользователь согласился.
pub fn relaunch_as_admin(args: &str) -> bool {
    let Ok(exe) = std::env::current_exe() else { return false };
    let (verb, path, params) = (wide("runas"), wide(&exe.to_string_lossy()), wide(args));
    unsafe { winapi::um::shellapi::ShellExecuteW(null_mut(), verb.as_ptr(), path.as_ptr(), params.as_ptr(), std::ptr::null(), 1) as usize > 32 }
}

/// The Properties window of a file.
pub fn properties(path: &str) {
    use winapi::um::{shellapi::{SEE_MASK_INVOKEIDLIST, SHELLEXECUTEINFOW, ShellExecuteExW}, winuser::SW_SHOW};
    let (verb, file) = (wide("properties"), wide(path));
    unsafe {
        let mut i: SHELLEXECUTEINFOW = std::mem::zeroed();
        i.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
        i.fMask = SEE_MASK_INVOKEIDLIST;
        (i.lpVerb, i.lpFile, i.nShow) = (verb.as_ptr(), file.as_ptr(), SW_SHOW);
        ShellExecuteExW(&mut i);
    }
}

// ---------- системный диспетчер задач ----------

/// Запуск через IFEO: Windows передаёт первым аргументом путь к taskmgr.exe, дальше — его собственные аргументы
/// (например `/0 /startup` из «Параметров»). Возвращает эти аргументы; None — нас запустили напрямую.
pub fn taskmgr_args(args: &[String]) -> Option<String> {
    let first = args.first()?;
    first.to_lowercase().trim_matches('"').ends_with("taskmgr.exe").then(|| args[1..].join(" "))
}

/// Создаёт процесс под отладкой и сразу отпускает: такой запуск проходит мимо IFEO "Debugger".
/// Возвращает (дескриптор процесса, код ошибки CreateProcess).
pub(super) fn spawn_past_ifeo(exe: &str, cmdline: &str) -> Result<HANDLE, u32> {
    use winapi::um::{debugapi::DebugActiveProcessStop, processthreadsapi::*, winbase::{DEBUG_ONLY_THIS_PROCESS, DebugSetProcessKillOnExit}};
    unsafe {
        let mut si: STARTUPINFOW = std::mem::zeroed();
        si.cb = std::mem::size_of::<STARTUPINFOW>() as u32;
        let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
        let mut cmd = wide(cmdline);
        let ok = CreateProcessW(wide(exe).as_ptr(), cmd.as_mut_ptr(), null_mut(), null_mut(), 0, DEBUG_ONLY_THIS_PROCESS, null_mut(), null_mut(), &mut si, &mut pi);
        if ok == 0 {
            return Err(GetLastError());
        }
        DebugSetProcessKillOnExit(0); // our exit must not take it down
        DebugActiveProcessStop(pi.dwProcessId);
        CloseHandle(pi.hThread);
        Ok(pi.hProcess)
    }
}

/// Открывает настоящий диспетчер задач Windows (обходя наш собственный IFEO-перехват, иначе снова запустились бы мы).
/// Без прав администратора Taskmgr.exe не стартует (ERROR_ELEVATION_REQUIRED): тогда просим UAC для себя
/// с `--real-taskmgr` и делаем это уже оттуда; `elevate` = false не даёт этому зациклиться.
pub fn start_real_taskmgr(args: &str, elevate: bool) -> bool {
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    let exe = format!(r"{root}\System32\Taskmgr.exe");
    match spawn_past_ifeo(&exe, &format!("\"{exe}\" {args}")) {
        Ok(h) => {
            unsafe { CloseHandle(h) };
            true
        }
        Err(740) if elevate => relaunch_as_admin(&format!("--real-taskmgr {args}")),
        Err(_) => false,
    }
}


/// Запускает команду так, как её ввели: сначала целой командной строкой (аргументы сохраняются),
/// при неудаче — через ShellExecute (URL, документы, ассоциации, переменные окружения).
/// Окно «Выполнить» самого проводника здесь не используется: оно живёт в отдельном COM-процессе
/// explorer.exe, который после закрытия диалога висит ещё десятки секунд (своё время жизни COM-сервера).
pub fn run_task(cmd: &str) -> bool {
    use winapi::um::processthreadsapi::{CreateProcessW, PROCESS_INFORMATION, STARTUPINFOW};
    let cmd = &expand(cmd.trim());
    if cmd.is_empty() {
        return false;
    }
    unsafe {
        let mut si: STARTUPINFOW = std::mem::zeroed();
        si.cb = size_of::<STARTUPINFOW>() as u32;
        let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
        let mut line = wide(cmd);
        let ok = CreateProcessW(std::ptr::null(), line.as_mut_ptr(), null_mut(), null_mut(), 0, 0, null_mut(), null_mut(), &mut si, &mut pi) != 0;
        if ok {
            CloseHandle(pi.hProcess);
            CloseHandle(pi.hThread);
            return true;
        }
        let open = |file: &str, args: &str| {
            let (op, file, args) = (wide("open"), wide(file), wide(args));
            winapi::um::shellapi::ShellExecuteW(null_mut(), op.as_ptr(), file.as_ptr(), args.as_ptr(), std::ptr::null(), 1) as usize > 32
        };
        // "chrome https://…": only the shell knows where such a program is (App Paths), and it wants its arguments apart
        open(cmd, "") || split_args(cmd).is_some_and(|(file, args)| open(file, args))
    }
}

/// The program and its arguments, when there are any.
fn split_args(cmd: &str) -> Option<(&str, &str)> {
    let (file, args) = match cmd.strip_prefix('"') {
        Some(rest) => rest.split_once('"')?,
        None => cmd.split_once(' ')?,
    };
    let args = args.trim();
    (!args.is_empty()).then_some((file, args))
}

/// `%VARIABLES%` put in; unknown ones stay as typed.
fn expand(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some((before, after)) = rest.split_once('%') {
        out += before;
        match after.split_once('%').and_then(|(name, tail)| Some((std::env::var(name).ok().filter(|_| !name.is_empty())?, tail))) {
            Some((value, tail)) => { out += &value; rest = tail; }
            None => { out.push('%'); rest = after; }
        }
    }
    out + rest
}

// ---------- запуск с обычными правами ----------
/// Запускает `cmdline` с токеном процесса-донора из нашего сеанса (sihost.exe: есть всегда и работает без повышения).
/// Иначе программа, закрытая профилем и запущенная обратно отсюда, унаследовала бы права администратора.
pub fn run_unelevated(donors: &[u32], cmdline: &str) -> bool {
    use winapi::um::{
        processthreadsapi::{OpenProcessToken, PROCESS_INFORMATION, ProcessIdToSessionId, STARTUPINFOW},
        securitybaseapi::DuplicateTokenEx,
        winnt::{SecurityImpersonation, TOKEN_ASSIGN_PRIMARY, TOKEN_DUPLICATE, TOKEN_QUERY, TokenPrimary, MAXIMUM_ALLOWED},
    };
    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn CreateProcessWithTokenW(tok: HANDLE, logon: u32, app: *const u16, cmd: *mut u16, flags: u32, env: *mut std::ffi::c_void, dir: *const u16, si: *mut STARTUPINFOW, pi: *mut PROCESS_INFORMATION) -> i32;
    }
    let mut mine = 0u32;
    unsafe { ProcessIdToSessionId(std::process::id(), &mut mine) };
    for &pid in donors {
        let mut s = u32::MAX;
        if unsafe { ProcessIdToSessionId(pid, &mut s) } == 0 || s != mine {
            continue;
        }
        let ok = with_proc(pid, PROCESS_QUERY_LIMITED_INFORMATION, |h| unsafe {
            let mut tok: HANDLE = null_mut();
            if OpenProcessToken(h, TOKEN_DUPLICATE | TOKEN_QUERY | TOKEN_ASSIGN_PRIMARY, &mut tok) == 0 {
                return false;
            }
            let mut prim: HANDLE = null_mut();
            let dup = DuplicateTokenEx(tok, MAXIMUM_ALLOWED, null_mut(), SecurityImpersonation, TokenPrimary, &mut prim) != 0;
            CloseHandle(tok);
            if !dup {
                return false;
            }
            let mut si: STARTUPINFOW = std::mem::zeroed();
            si.cb = size_of::<STARTUPINFOW>() as u32;
            let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
            let mut cmd = wide(cmdline);
            let r = CreateProcessWithTokenW(prim, 0, std::ptr::null(), cmd.as_mut_ptr(), 0x0400 /*CREATE_UNICODE_ENVIRONMENT*/, null_mut(), std::ptr::null(), &mut si, &mut pi) != 0;
            if r {
                CloseHandle(pi.hProcess);
                CloseHandle(pi.hThread);
            }
            CloseHandle(prim);
            r
        });
        if ok == Some(true) {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_limited_split_token_can_use_the_highest_task() {
        use winapi::um::winnt::{TokenElevationTypeDefault, TokenElevationTypeFull};
        assert!(!can_elevate_via_task(Some(TokenElevationTypeDefault)));
        assert!(!can_elevate_via_task(Some(TokenElevationTypeFull)));
        assert!(!can_elevate_via_task(None));
        assert!(can_elevate_via_task(Some(TokenElevationTypeLimited)));
    }

    #[test]
    fn a_typed_line_is_split_into_program_and_arguments() {
        assert_eq!(split_args("msedge https://example.com /x"), Some(("msedge", "https://example.com /x")));
        assert_eq!(split_args(r#""C:\My Apps\a.exe"  -v"#), Some((r"C:\My Apps\a.exe", "-v")));
        assert_eq!(split_args("msedge"), None);
        assert_eq!(split_args(r#""C:\My Apps\a.exe""#), None);
    }

    #[test]
    fn known_variables_are_put_in() {
        let path = std::env::var("PATH").unwrap();
        assert_eq!(expand("a %PATH% b"), format!("a {path} b"));
        assert_eq!(expand("50% %no such one% %%"), "50% %no such one% %%");
    }
}
