//! Starting things the way the shell does, without relying on Explorer being the shell.
//!
//! `explorer.exe <target>` is how WinRust hands most targets over: it starts paths, shortcuts, shell addresses and protocol
//! URIs (`ms-settings:`) with the desktop user's normal, unelevated token. A program is the exception — Explorer treats it
//! as a path to show, and when Explorer is not the shell (WinRust replaces it: see `rust-explorer`) the command only opens
//! a folder window and Windows never starts the program. That is why "Terminal" in the Win+X menu opened the file manager,
//! and why the installer's own "start it now" steps started nothing at all.
//!
//! [`program`] starts those the way Explorer would. From an elevated caller (the bar runs as admin, so does the installer)
//! the program gets the session's own token, borrowed from sihost.exe (or Explorer), so it can still ask UAC for more.
//! `runas /trustlevel:0x20000` made a "basic user" token out of the caller's admin one instead, and UAC cannot raise that:
//! an app opened from the bar that asked for admin rights got a copy without them, quietly (WinRust Disk relaunched
//! itself that way forever). Elevated callers only fall back to `runas /trustlevel` when no session token can be
//! borrowed; unelevated callers start executables directly (with ShellExecuteW for apps that ask UAC).

mod as_user;
mod env;
mod job;
mod lnk;
mod paths;
mod session;

pub use as_user::{as_user, user_profile};
pub use env::{system_modules, trust_env};
pub use job::leave_job;
pub use lnk::shortcut_arguments;
pub use paths::{desktop_dir, downloads_dir, file_command_lines, is_program, program_data_dir, program_files_dir, program_files_x86_dir, quoted_arg, system32_dir, system_program, syswow64_dir, windows_dir};
pub use session::has_session_user_token;

use paths::{args_cmdline, cpl_target, exe_target, explorer_select_arg, ext_of, line_params, script_line, shortcut_line};
use session::as_session_user;
use std::{path::Path, process::Command};

/// CreateProcessW flag: no console window for the helper.
const NO_WINDOW: u32 = 0x0800_0000;

/// `std::env::args`, but a name with half a surrogate pair (NTFS allows it) does not end the program: that half becomes U+FFFD.
pub fn args() -> impl Iterator<Item = String> {
    std::env::args_os().map(|a| a.to_string_lossy().into_owned())
}

#[derive(Debug, PartialEq, Eq)]
enum ProgramAction {
    /// Elevated launch: session user token first, then `runas /trustlevel:0x20000` (never `ShellExecuteW`).
    DeElevate { cmdline: String, cwd: Option<std::path::PathBuf> },
    /// Elevated fallback for non-program targets: hand off to `explorer.exe` via `executable_args`.
    Explorer { exe: String, target: String },
    /// Unelevated executable: `CreateProcessW` first, then `ShellExecuteW` for apps that ask UAC.
    CreateProcessOrShell { cmdline: String, target: String, cwd: Option<std::path::PathBuf> },
    /// Unelevated `ShellExecuteW("open", file, args)` (empty `args` for a direct open).
    ShellExecute { file: String, args: String },
}

fn plan_program(target: &str, is_elevated: bool) -> Option<ProgramAction> {
    let target = target.trim().trim_matches('"').trim();
    if target.is_empty() {
        return None;
    }
    let ext = ext_of(target);
    if ext == "cpl" {
        // keep the applet path as the argument: `control.exe "C:\\Windows\\System32\\appwiz.cpl"` works for a full path too
        let cpl = cpl_target(target);
        let control = system_program("control.exe");
        return Some(if is_elevated {
            ProgramAction::DeElevate { cmdline: args_cmdline(Path::new(&control), &[&cpl]), cwd: None }
        } else {
            ProgramAction::ShellExecute { file: control, args: cpl }
        });
    }
    if matches!(ext.as_str(), "exe" | "com" | "scr") {
        let exe = exe_target(target);
        let dir = exe_dir(Path::new(&exe));
        let cmdline = quoted_arg(&exe);
        return Some(if is_elevated {
            ProgramAction::DeElevate { cmdline, cwd: dir }
        } else {
            ProgramAction::CreateProcessOrShell { cmdline, target: exe, cwd: dir }
        });
    }
    if matches!(ext.as_str(), "bat" | "cmd" | "msc") && is_elevated {
        // never with the caller's admin rights: no ShellExecute fallback here
        let line = script_line(&exe_target("cmd.exe"), &exe_target(target), ext == "msc");
        return Some(ProgramAction::DeElevate { cmdline: line, cwd: None });
    }
    Some(if is_elevated {
        ProgramAction::Explorer { exe: system_program("explorer.exe"), target: target.to_string() }
    } else {
        ProgramAction::ShellExecute { file: target.to_string(), args: String::new() }
    })
}

/// Starts a program with the desktop user's normal token, without a UAC prompt: true when something was started.
/// From an elevated caller every target stays de-elevated: `.cpl` goes through `control.exe`, scripts through `cmd.exe`,
/// executables directly via the session user token (falling back to `runas /trustlevel:0x20000`), and any other target
/// through `explorer.exe` via [`executable_args`] — never direct elevated `ShellExecuteW`.
/// `control.exe appwiz.cpl` finds the applet in System32 and hosts it the way the Run box does; a bare `.cpl` file
/// handed to ShellExecuteW has no "open" verb on Windows 11 (SE_ERR_NOASSOC, returns 31), so it is mapped to `control.exe`.
pub fn program(target: &str) -> bool {
    match plan_program(target, elevated()) {
        None => false,
        Some(ProgramAction::DeElevate { cmdline, cwd }) => as_session_user(&cmdline, cwd.as_deref()) || runas_basic(&cmdline, cwd.as_deref()),
        Some(ProgramAction::Explorer { exe, target }) => executable_args(Path::new(&exe), &[target.as_str()]),
        Some(ProgramAction::CreateProcessOrShell { cmdline, target, cwd }) => create_process(&cmdline, cwd.as_deref()) || shell_execute(&target),
        Some(ProgramAction::ShellExecute { file, args }) => shell_execute_args(&file, &args),
    }
}

/// Starts an executable with arguments using the desktop user's normal token.
pub fn executable_args(exe: &Path, args: &[&str]) -> bool {
    use std::process::Stdio;
    let dir = exe_dir(exe);
    if elevated() {
        let cmdline = args_cmdline(exe, args);
        return as_session_user(&cmdline, dir.as_deref()) || runas_basic(&cmdline, dir.as_deref());
    }
    let mut c = Command::new(exe);
    c.args(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    if let Some(d) = &dir {
        c.current_dir(d);
    }
    c.spawn().is_ok()
}

/// Opens `path` selected in Windows Explorer using the desktop user's normal token.
pub fn explorer_select(path: &str) -> bool {
    let Some(arg) = explorer_select_arg(path) else { return false; };
    let explorer = system_program("explorer.exe");
    executable_cmdline(Path::new(&explorer), &arg)
}

trait CommandDirExt {
    fn current_dir_opt(&mut self, dir: Option<&std::path::Path>) -> &mut Self;
}
impl CommandDirExt for std::process::Command {
    fn current_dir_opt(&mut self, dir: Option<&std::path::Path>) -> &mut Self {
        if let Some(d) = dir { self.current_dir(d); }
        self
    }
}

/// Directory an executable expects as its working directory: its own folder for a windowed program, since tools like
/// Wallpaper Engine resolve `bin/...` relative to it and misreport "missing file" otherwise. Console programs (cmd.exe,
/// PowerShell) keep the user home folder instead, as the elevated path started them before.
fn exe_dir(exe: &Path) -> Option<std::path::PathBuf> {
    if console_exe(exe) { return None; }
    exe.parent().filter(|p| !p.as_os_str().is_empty()).map(Path::to_path_buf)
}

/// True for a console program: the PE optional header says subsystem 3 (IMAGE_SUBSYSTEM_WINDOWS_CUI).
fn console_exe(exe: &Path) -> bool {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut f) = std::fs::File::open(exe) else { return false };
    let mut dos = [0u8; 0x40];
    if f.read_exact(&mut dos).is_err() { return false; }
    let pe = u32::from_le_bytes([dos[0x3C], dos[0x3D], dos[0x3E], dos[0x3F]]) as u64;
    if f.seek(SeekFrom::Start(pe)).is_err() { return false; }
    let mut header = [0u8; 94];
    if f.read_exact(&mut header).is_err() { return false; }
    subsystem_at(&header) == Some(3)
}

/// PE subsystem from the start of the PE header (signature, COFF header, optional header): 2 windowed, 3 console.
fn subsystem_at(pe: &[u8]) -> Option<u16> {
    if pe.get(..4)? != b"PE\0\0" { return None; }
    let s = pe.get(92..94)?;
    Some(u16::from_le_bytes([s[0], s[1]]))
}

/// Shift+click starts one instance, even with no files. A non-program shortcut goes to the shell as a shortcut,
/// never as the executable its icon may have come from. Neither path falls back to the elevated bar's own token.
pub fn new_instance(exe: &str, args: &str, shortcut: &str) -> bool {
    if !exe.is_empty() && start_line(&shortcut_line(exe, args), exe, args, shortcut_dir(shortcut).as_deref()) {
        return true;
    }
    let explorer = system_program("explorer.exe");
    !shortcut.is_empty() && executable_args(Path::new(explorer.as_str()), &[shortcut])
}

/// The "Start in" folder a `.lnk` sets, which the shell would apply to what it starts.
fn shortcut_dir(shortcut: &str) -> Option<std::path::PathBuf> {
    let p = Path::new(shortcut);
    p.extension().is_some_and(|e| e.eq_ignore_ascii_case("lnk")).then(|| lnk::working_dir(p)).flatten()
}

/// Opens `files` with the program `exe` (and the `args` its shortcut passes), as a drop on its taskbar button does, using the
/// desktop user's normal token: from an elevated bar the app must not come up elevated with a file that was dragged in from
/// a normal window. True when something was started.
pub fn open_files_with(exe: &str, args: &str, files: &[String]) -> bool {
    let mut started = false;
    for line in file_command_lines(exe, args, files) {
        started |= start_line(&line, exe, &line_params(&line), None);
    }
    started
}

/// Elevated fallback when no session token can be borrowed: `runas /trustlevel:0x20000` with detached stdio so
/// callers that ran `FreeConsole()` do not fail `Command::spawn` with `ERROR_INVALID_HANDLE`.
fn runas_basic(arg: &str, dir: Option<&Path>) -> bool {
    use std::{os::windows::process::CommandExt, process::Stdio};
    Command::new(system_program("runas"))
        .args(["/trustlevel:0x20000", arg])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(NO_WINDOW)
        .current_dir_opt(dir)
        .spawn()
        .is_ok()
}

fn start_line(line: &str, exe: &str, params: &str, start_in: Option<&Path>) -> bool {
    // a shortcut's Start in wins over the program's own folder; a console program gets neither
    let dir = start_in.map(Path::to_path_buf).or_else(|| exe_dir(Path::new(exe)));
    if elevated() {
        // never the bar's own rights, and no ShellExecute fallback (it would start an app that wants admin silently elevated)
        return as_session_user(line, dir.as_deref()) || runas_basic(line, dir.as_deref());
    }
    // an app that asks for admin rights cannot be created with CreateProcessW; the shell starts it (and asks UAC)
    create_process(line, dir.as_deref()) || shell_execute_args(exe, params)
}

/// CreateProcessW on a complete command line, with the caller's own token and working directory.
fn create_process(line: &str, cwd: Option<&Path>) -> bool {
    use windows_sys::Win32::{
        Foundation::CloseHandle,
        System::Threading::{CreateProcessW, PROCESS_INFORMATION, STARTUPINFOW},
    };
    unsafe {
        let mut si: STARTUPINFOW = std::mem::zeroed();
        si.cb = size_of::<STARTUPINFOW>() as u32;
        let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
        let mut cmd: Vec<u16> = line.encode_utf16().chain([0]).collect();
        let dir_w = session::cwd_wide(cwd);
        let dir_ptr = dir_w.as_ref().map_or(std::ptr::null(), |d| d.as_ptr());
        let ok = CreateProcessW(std::ptr::null(), cmd.as_mut_ptr(), std::ptr::null(), std::ptr::null(), 0, 0, std::ptr::null(), dir_ptr, &si, &mut pi) != 0;
        if ok {
            CloseHandle(pi.hProcess);
            CloseHandle(pi.hThread);
        }
        ok
    }
}

/// [`executable_args`] with the arguments as one command line, kept as written (a jump list task's own, such as
/// `--incognito` or `--profile-directory="Profile 1"`), again with the desktop user's normal token.
pub fn executable_cmdline(exe: &Path, args: &str) -> bool {
    use std::{os::windows::process::CommandExt, process::Stdio};
    if args.trim().is_empty() {
        return executable_args(exe, &[]);
    }
    let dir = exe_dir(exe);
    if elevated() {
        let cmdline = format!("{} {args}", quoted_arg(&exe.to_string_lossy()));
        return as_session_user(&cmdline, dir.as_deref()) || runas_basic(&cmdline, dir.as_deref());
    }
    let mut c = Command::new(exe);
    c.raw_arg(args).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    if let Some(d) = &dir {
        c.current_dir(d);
    }
    c.spawn().is_ok()
}

/// This process really has admin rights: the Administrators group is on. The "basic user" token says it is elevated too
/// (High integrity), but there the group is deny-only.
fn elevated() -> bool {
    unsafe { windows_sys::Win32::UI::Shell::IsUserAnAdmin() != 0 }
}

/// The shell's own "open" association: the last resort, and the normal way for `.msc` / `.bat`.
fn shell_execute(target: &str) -> bool {
    shell_execute_args(target, "")
}

/// Open a URL with the shell's default handler, without cmd.exe parsing it.
/// Only `http`/`https` and `mailto` targets are accepted.
pub fn url(target: &str) -> bool {
    let t = target.trim();
    let ok = ["https://", "http://", "mailto:"].iter().any(|p| t.len() > p.len() && t.get(..p.len()).is_some_and(|s| s.eq_ignore_ascii_case(p)));
    ok && shell_execute(t)
}

/// `ShellExecuteW("open", file, args)`: true when the shell started it.
fn shell_execute_args(file: &str, args: &str) -> bool {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::{UI::Shell::ShellExecuteW, UI::WindowsAndMessaging::SW_SHOWNORMAL};
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let (verb, file_w, args_w) = (wide("open"), wide(file), wide(args));
    unsafe { ShellExecuteW(null_mut(), verb.as_ptr(), file_w.as_ptr(), if args.is_empty() { null() } else { args_w.as_ptr() }, null(), SW_SHOWNORMAL) as isize > 32 }
}

#[cfg(test)]
mod tests {
    use super::{
        ProgramAction, console_exe, exe_dir, file_command_lines, is_program, plan_program, subsystem_at,
        paths::{args_cmdline, cpl_target, exe_target, explorer_select_arg, line_params, script_line, shortcut_line, system32_dir, system_program_with, windows_dir},
        system_program, url,
    };
    use std::path::Path;

    #[test]
    fn console_programs_keep_the_home_folder() {
        let cmd = system_program("cmd.exe");
        assert!(console_exe(Path::new(&cmd)), "{cmd} is a console program");
        assert_eq!(exe_dir(Path::new(&cmd)), None, "cmd.exe must not start in System32");
        let explorer = system_program("explorer.exe");
        assert!(!console_exe(Path::new(&explorer)), "{explorer} is a windowed program");
        assert!(exe_dir(Path::new(&explorer)).is_some());
    }

    #[test]
    fn pe_subsystem_is_read_from_the_optional_header() {
        let mut pe = vec![0u8; 94];
        pe[..4].copy_from_slice(b"PE\0\0");
        pe[92..94].copy_from_slice(&3u16.to_le_bytes());
        assert_eq!(subsystem_at(&pe), Some(3));
        assert_eq!(subsystem_at(b"PE\0\0"), None);
    }

    #[test]
    fn url_accepts_only_web_and_mail_targets() {
        assert!(!url("file:///C:/Windows/System32/cmd.exe"));
        assert!(!url("cmd.exe"));
        assert!(!url("https://"));
        assert!(!url(""));
        // a non-ASCII target must be refused, not panic on a byte slice
        assert!(!url("https\u{e9}x"));
    }

    #[test]
    fn new_instance_keeps_shortcut_arguments_without_an_empty_file() {
        let exe = r"C:\Program Files\App\App.exe";
        assert_eq!(shortcut_line(exe, ""), r#""C:\Program Files\App\App.exe""#);
        let args = r#"--profile-directory="Profile 1" --new-window"#;
        assert_eq!(shortcut_line(exe, args), r#""C:\Program Files\App\App.exe" --profile-directory="Profile 1" --new-window"#);
    }

    #[test]
    fn scripts_are_quoted_for_cmd() {
        assert_eq!(script_line("c.exe", r"C:\a b\x.bat", false), r#""c.exe" /d /s /c ""C:\a b\x.bat"""#);
        assert_eq!(script_line("c.exe", "x.msc", true), r#""c.exe" /d /c start "" "x.msc""#);
    }

    #[test]
    fn system_programs_come_from_windows_folders() {
        let f = |prog: &str| system_program_with(prog, || r"C:\Windows".into(), || r"C:\Windows\System32".into(), || r"C:\Program Files".into());
        assert_eq!(f("reg"), r"C:\Windows\System32\reg.exe");
        assert_eq!(f("sc.exe"), r"C:\Windows\System32\sc.exe");
        assert_eq!(f("taskkill"), r"C:\Windows\System32\taskkill.exe");
        // the shell and regedit sit in the Windows folder, PowerShell 5.1 and 7 in their own ones
        assert_eq!(f("explorer.exe"), r"C:\Windows\explorer.exe");
        assert_eq!(f("regedit"), r"C:\Windows\regedit.exe");
        assert_eq!(f("regedit.exe"), r"C:\Windows\regedit.exe");
        assert_eq!(f("powershell"), r"C:\Windows\System32\WindowsPowerShell\v1.0\powershell.exe");
        assert_eq!(f("pwsh"), r"C:\Program Files\PowerShell\7\pwsh.exe");
        // a folder is only asked for when the name needs it
        let never = || -> String { panic!("not asked") };
        assert_eq!(system_program_with("reg", never, || r"C:\Win\Sys32".into(), never), r"C:\Win\Sys32\reg.exe");
        // anything that already carries a path is not rewritten
        for p in [r"C:\Tools\reg.exe", r"sub\reg.exe", "/usr/bin/reg"] {
            assert_eq!(f(p), p);
        }
        // the real folders come from Windows: the tools are found where it says
        assert!(std::path::Path::new(&system_program("reg")).is_file(), "{}", system_program("reg"));
        assert!(std::path::Path::new(&system_program("explorer.exe")).is_file());
        assert!(std::path::Path::new(&system_program("regedit.exe")).is_file(), "{}", system_program("regedit.exe"));
        assert!(std::path::Path::new(&super::windows_dir()).is_dir(), "{}", super::windows_dir());
        assert!(std::path::Path::new(&super::program_files_dir()).is_dir(), "{}", super::program_files_dir());
        assert!(std::path::Path::new(&super::program_data_dir()).is_dir(), "{}", super::program_data_dir());
        for dir in [super::desktop_dir(), super::downloads_dir()] { assert!(dir.is_empty() || std::path::Path::new(&dir).is_dir(), "{dir}"); }
    }

    #[test]
    fn programs_are_told_from_shell_targets() {
        for p in ["wt.exe", "taskmgr.exe", r"C:\Windows\System32\taskmgr.exe", "devmgmt.msc", "powercfg.cpl"] {
            assert!(is_program(p), "{p} is a program");
        }
        // these go through explorer.exe like before: it hands them to the shell without needing to be the shell
        for p in ["shell:MyComputerFolder", "ms-settings:", "https://example.com", r"C:\Users", "app.lnk", "regedit"] {
            assert!(!is_program(p), "{p} is not a program");
        }
    }

    #[test]
    fn bare_program_names_resolve_to_windows_folders() {
        let p = exe_target("taskmgr.exe");
        assert!(p.to_lowercase().ends_with(r"\system32\taskmgr.exe"), "{p}");
        let e = exe_target("explorer.exe");
        assert!(std::path::Path::new(&e).is_file(), "{e}");
        assert_eq!(std::path::Path::new(&e).parent().and_then(|p| p.to_str()).map(str::to_lowercase), Some(windows_dir().to_lowercase()), "{e}");
        assert_eq!(exe_target(r"C:\Windows\System32\taskmgr.exe"), r"C:\Windows\System32\taskmgr.exe");
        assert_eq!(exe_target("no-such-winrust-tool.exe"), "no-such-winrust-tool.exe");
    }

    #[test]
    fn cpl_targets_become_control_args() {
        // the Start list holds C:\Windows\System32\appwiz.cpl; the shell has no "open" verb for a raw .cpl, so it
        // must go to control.exe (see program()): a full path stays as it is, a bare name gets System32
        assert_eq!(cpl_target("appwiz.cpl").to_lowercase(), format!("{}\\appwiz.cpl", system32_dir()).to_lowercase());
        assert_eq!(cpl_target(r"C:\Windows\System32\appwiz.cpl"), r"C:\Windows\System32\appwiz.cpl");
        assert_eq!(cpl_target(r"D:\tools\test.cpl"), r"D:\tools\test.cpl");
    }

    #[test]
    fn dropped_files_follow_the_program_and_its_arguments() {
        let files = vec![r"C:\Users\me\a b.txt".to_string(), r"D:\x\".to_string()];
        let lines = file_command_lines(r"c:\app\app.exe", r#"--profile-directory="Profile 1""#, &files);
        assert_eq!(lines, vec![r#""c:\app\app.exe" --profile-directory="Profile 1" "C:\Users\me\a b.txt" "D:\x\\""#.to_string()]);
        assert_eq!(line_params(&lines[0]), r#"--profile-directory="Profile 1" "C:\Users\me\a b.txt" "D:\x\\""#);
    }

    #[test]
    fn no_files_no_command_line() {
        assert!(file_command_lines(r"c:\app\app.exe", "", &[]).is_empty());
    }

    #[test]
    fn a_long_drop_is_split_below_the_limit_and_loses_no_file() {
        let files: Vec<String> = (0..2000).map(|i| format!(r"C:\some\folder\with\a\long\path\file number {i}.txt")).collect();
        let lines = file_command_lines(r"c:\app\app.exe", "", &files);
        assert!(lines.len() > 1, "2000 files cannot fit one command line");
        assert!(lines.iter().all(|l| l.encode_utf16().count() <= 32_000));
        let count: usize = lines.iter().map(|l| l.matches("file number").count()).sum();
        assert_eq!(count, files.len());
    }

    #[test]
    fn one_huge_file_name_is_not_split() {
        let file = format!(r"C:\{}.txt", "x".repeat(33_000));
        let lines = file_command_lines(r"c:\app\app.exe", "", &[file, "second.txt".to_string()]);
        assert_eq!(lines.len(), 2, "each of the two goes on its own line");
    }

    #[test]
    fn explorer_select_arg_handles_spaces_trailing_slashes_roots_and_quotes() {
        assert_eq!(explorer_select_arg(r"C:\Windows\notepad.exe").as_deref(), Some(r#"/select,"C:\Windows\notepad.exe""#));
        assert_eq!(explorer_select_arg(r"C:\Program Files\My App\app.exe").as_deref(), Some(r#"/select,"C:\Program Files\My App\app.exe""#));
        assert_eq!(explorer_select_arg(r"C:\Users\Alice\a, b\file.txt").as_deref(), Some(r#"/select,"C:\Users\Alice\a, b\file.txt""#));
        assert_eq!(explorer_select_arg(r"C:\Users\Alice\My Folder\").as_deref(), Some(r#"/select,"C:\Users\Alice\My Folder""#));
        assert_eq!(explorer_select_arg(r"D:\Projects\WinRust\\\").as_deref(), Some(r#"/select,"D:\Projects\WinRust""#));
        assert_eq!(explorer_select_arg(r"C:\").as_deref(), Some(r"/select,C:\"));
        assert_eq!(explorer_select_arg(r"C:\\").as_deref(), Some(r"/select,C:\"));
        assert_eq!(explorer_select_arg(r"\\?\C:\").as_deref(), Some(r"/select,\\?\C:\"));
        assert_eq!(explorer_select_arg(r#"C:\Users\Alice\bad"name\file.txt"#).as_deref(), Some(r#"/select,"C:\Users\Alice\badname\file.txt""#));
        assert_eq!(explorer_select_arg(r#""C:\Users\Alice\My Folder\""#).as_deref(), Some(r#"/select,"C:\Users\Alice\My Folder""#));
        assert_eq!(explorer_select_arg(r#"C:\foo" /e,"C:\Windows"#).as_deref(), Some(r#"/select,"C:\foo /e,C:\Windows""#));
        assert_eq!(explorer_select_arg(r"\\server\share\dir\").as_deref(), Some(r#"/select,"\\server\share\dir""#));
        assert_eq!(explorer_select_arg(r"\").as_deref(), Some(r"/select,\"));
        assert_eq!(explorer_select_arg(""), None);
        assert_eq!(explorer_select_arg("   "), None);
        assert_eq!(explorer_select_arg(r#"" ""#), None);
    }

    #[test]
    fn args_cmdline_quotes_rust_explorer_select_targets() {
        let rx = Path::new(r"C:\Program Files\rust-explorer\rust-explorer.exe");
        assert_eq!(
            args_cmdline(rx, &["--select", r"C:\Program Files\My App\app.exe"]),
            r#""C:\Program Files\rust-explorer\rust-explorer.exe" "--select" "C:\Program Files\My App\app.exe""#
        );
        assert_eq!(
            args_cmdline(rx, &["--select", r"C:\Users\Alice\My Folder\"]),
            r#""C:\Program Files\rust-explorer\rust-explorer.exe" "--select" "C:\Users\Alice\My Folder\\""#
        );
        assert_eq!(
            args_cmdline(rx, &["--select", r"C:\"]),
            r#""C:\Program Files\rust-explorer\rust-explorer.exe" "--select" "C:\\""#
        );
        assert_eq!(
            args_cmdline(rx, &["--select", r#"C:\Users\Alice\a"b\file.txt"#]),
            r#""C:\Program Files\rust-explorer\rust-explorer.exe" "--select" "C:\Users\Alice\a\"b\file.txt""#
        );
    }

    #[test]
    fn elevated_program_plan_never_uses_direct_shell_execute() {
        let control = system_program("control.exe");
        let explorer = system_program("explorer.exe");
        let cmd = exe_target("cmd.exe");

        // .cpl: bare name, full path with spaces, quoted, uppercase — all de-elevate through control.exe (no ShellExecute fallback)
        assert_eq!(
            plan_program("appwiz.cpl", true),
            Some(ProgramAction::DeElevate {
                cmdline: args_cmdline(Path::new(&control), &[&cpl_target("appwiz.cpl")]),
                cwd: None,
            })
        );
        assert_eq!(
            plan_program(r#" "C:\Program Files\My App\custom applet.CPL" "#, true),
            Some(ProgramAction::DeElevate {
                cmdline: format!("\"{control}\" \"C:\\Program Files\\My App\\custom applet.CPL\""),
                cwd: None,
            })
        );

        // .exe / .com / .scr: de-elevate directly (console keeps None cwd, windowed gets parent dir)
        assert_eq!(
            plan_program("cmd.exe", true),
            Some(ProgramAction::DeElevate { cmdline: format!("\"{cmd}\""), cwd: None })
        );
        assert_eq!(
            plan_program("explorer.exe", true),
            Some(ProgramAction::DeElevate {
                cmdline: format!("\"{explorer}\""),
                cwd: exe_dir(Path::new(&explorer)),
            })
        );
        assert_eq!(
            plan_program(r"C:\Program Files\My App\tool.com", true),
            Some(ProgramAction::DeElevate {
                cmdline: r#""C:\Program Files\My App\tool.com""#.into(),
                cwd: Some(Path::new(r"C:\Program Files\My App").to_path_buf()),
            })
        );
        assert_eq!(
            plan_program(r"C:\Windows\System32\mystify.scr", true),
            Some(ProgramAction::DeElevate {
                cmdline: r#""C:\Windows\System32\mystify.scr""#.into(),
                cwd: Some(Path::new(r"C:\Windows\System32").to_path_buf()),
            })
        );

        // .bat / .cmd / .msc: de-elevate through cmd.exe
        assert_eq!(
            plan_program(r"C:\Scripts\build app.bat", true),
            Some(ProgramAction::DeElevate {
                cmdline: script_line(&cmd, r"C:\Scripts\build app.bat", false),
                cwd: None,
            })
        );
        assert_eq!(
            plan_program(r"C:\Scripts\run.cmd", true),
            Some(ProgramAction::DeElevate {
                cmdline: script_line(&cmd, r"C:\Scripts\run.cmd", false),
                cwd: None,
            })
        );
        assert_eq!(
            plan_program("devmgmt.msc", true),
            Some(ProgramAction::DeElevate {
                cmdline: script_line(&cmd, &exe_target("devmgmt.msc"), true),
                cwd: None,
            })
        );

        // Unlisted extensions & extensionless targets: route through explorer.exe via executable_args, never ShellExecuteW
        let shell_targets = [
            r"C:\Users\me\Desktop\App.lnk",
            r"C:\Scripts\setup.ps1",
            r"C:\Scripts\helper.vbs",
            r"C:\Tools\panel.hta",
            r"C:\Installers\setup.msi",
            r"C:\Users\me\README",
            "regedit",
            r"C:\Users",
            "ms-settings:",
            "shell:MyComputerFolder",
        ];
        for target in shell_targets {
            assert_eq!(
                plan_program(target, true),
                Some(ProgramAction::Explorer { exe: explorer.clone(), target: target.to_string() }),
                "elevated target {target:?} must route through explorer.exe"
            );
        }

        // Invariant across every target kind: elevated mode never produces ShellExecute or CreateProcessOrShell
        let all_targets = [
            "appwiz.cpl",
            r"C:\Program Files\App\x.cpl",
            "cmd.exe",
            "notepad.exe",
            r"C:\Tools\a.com",
            r"C:\Tools\b.scr",
            r"C:\Tools\c.bat",
            r"C:\Tools\d.cmd",
            "devmgmt.msc",
            r"C:\Users\me\App.lnk",
            r"C:\Scripts\a.ps1",
            r"C:\Scripts\b.vbs",
            r"C:\Tools\c.hta",
            r"C:\Setup\d.msi",
            r"C:\Tools\extensionless",
            "regedit",
        ];
        for target in all_targets {
            let action = plan_program(target, true).expect("non-empty target has a plan");
            assert!(
                !matches!(action, ProgramAction::ShellExecute { .. } | ProgramAction::CreateProcessOrShell { .. }),
                "elevated plan for {target:?} must not use ShellExecute: {action:?}"
            );
        }
    }

    #[test]
    fn unelevated_program_plan_preserves_normal_paths_and_rejects_empty() {
        let control = system_program("control.exe");
        let cmd = exe_target("cmd.exe");
        let explorer = system_program("explorer.exe");

        for empty in ["", "   ", r#""""#, r#""   ""#] {
            assert_eq!(plan_program(empty, true), None);
            assert_eq!(plan_program(empty, false), None);
        }

        // .cpl maps to control.exe via ShellExecuteW
        assert_eq!(
            plan_program("appwiz.cpl", false),
            Some(ProgramAction::ShellExecute { file: control.clone(), args: cpl_target("appwiz.cpl") })
        );
        assert_eq!(
            plan_program(r"C:\Program Files\App\test.cpl", false),
            Some(ProgramAction::ShellExecute { file: control, args: r"C:\Program Files\App\test.cpl".into() })
        );

        // .exe / .com / .scr try CreateProcessW first, falling back to ShellExecuteW for UAC manifests
        assert_eq!(
            plan_program("cmd.exe", false),
            Some(ProgramAction::CreateProcessOrShell { cmdline: format!("\"{cmd}\""), target: cmd, cwd: None })
        );
        assert_eq!(
            plan_program("explorer.exe", false),
            Some(ProgramAction::CreateProcessOrShell {
                cmdline: format!("\"{explorer}\""),
                target: explorer.clone(),
                cwd: exe_dir(Path::new(&explorer)),
            })
        );

        // scripts, .msc, and other shell targets open directly via ShellExecuteW when unelevated
        for target in [r"C:\Scripts\a.bat", r"C:\Scripts\b.cmd", "devmgmt.msc", r"C:\App.lnk", r"C:\a.ps1", r"C:\a.msi", "regedit"] {
            assert_eq!(
                plan_program(target, false),
                Some(ProgramAction::ShellExecute { file: target.to_string(), args: String::new() }),
                "unelevated target {target:?} should use ShellExecute"
            );
        }
    }
}
