//! Standing in for Windows' programs (IFEO Debugger): which tool opens, and passing everything else to the real one.
use crate::gui::*;
use std::ptr::{null, null_mut};
use windows_sys::Win32::{
    System::{Diagnostics::Debug::DebugActiveProcessStop, Diagnostics::Debug::DebugSetProcessKillOnExit, Environment::GetCommandLineW, Threading::*},
    UI::Shell::*,
};
use winrust_common::{assoc::WT_REPLACES, launch, wintools::{WtSelection, WtTool}};

#[derive(PartialEq, Debug)]
pub enum To {
    Tool(&'static str, Option<String>),
    Windows,
    /// A COM/OLE server start of a program we only stand in for: nothing to show, end at once.
    Exit,
}

/// Canonical redirected Windows executable name for `tool`, if it is one of [`WT_REPLACES`].
fn allowed_exe(tool: &str) -> Option<&'static str> {
    let name = tool.rsplit(['\\', '/']).next()?;
    WT_REPLACES.into_iter().find(|&exe| {
        name.eq_ignore_ascii_case(exe) || exe.strip_suffix(".exe").is_some_and(|stem| name.eq_ignore_ascii_case(stem))
    })
}

/// The Windows program `tool` stands for, if it is one of the redirected tools ([`WT_REPLACES`]).
/// cmd hands a name on as it was typed: "regedit /s x.reg" comes without a folder and ".exe".
pub fn program(tool: &str) -> Option<String> {
    let exe = allowed_exe(tool)?;
    let name = tool.rsplit(['\\', '/']).next()?;
    Some(if name.eq_ignore_ascii_case(exe) { tool.to_string() } else { format!("{tool}.exe") })
}

struct TrustedDirs {
    windows: String,
    system32: String,
    syswow64: Option<String>,
    program_files: String,
    program_files_x86: Option<String>,
}

impl TrustedDirs {
    fn system() -> Self {
        Self {
            windows: launch::windows_dir(),
            system32: launch::system32_dir(),
            syswow64: launch::syswow64_dir(),
            program_files: launch::program_files_dir(),
            program_files_x86: launch::program_files_x86_dir(),
        }
    }
}

/// Trusted Windows paths for a redirected executable, in resolution order for bare names.
fn trusted_candidates(exe: &str, dirs: &TrustedDirs) -> Vec<String> {
    let mut out = Vec::new();
    let push = |out: &mut Vec<String>, dir: &str, name: &str| {
        let dir = dir.trim_end_matches(['\\', '/']);
        if !dir.is_empty() {
            out.push(format!(r"{dir}\{name}"));
        }
    };
    match exe {
        "notepad.exe" => {
            push(&mut out, &dirs.system32, "notepad.exe");
            push(&mut out, &dirs.windows, "notepad.exe");
            if let Some(wow) = &dirs.syswow64 { push(&mut out, wow, "notepad.exe"); }
        }
        "calc.exe" => {
            push(&mut out, &dirs.system32, "calc.exe");
            if let Some(wow) = &dirs.syswow64 { push(&mut out, wow, "calc.exe"); }
        }
        "regedit.exe" => {
            push(&mut out, &dirs.windows, "regedit.exe");
            if let Some(wow) = &dirs.syswow64 { push(&mut out, wow, "regedit.exe"); }
            push(&mut out, &dirs.system32, "regedit.exe");
        }
        "mmc.exe" => {
            push(&mut out, &dirs.system32, "mmc.exe");
            if let Some(wow) = &dirs.syswow64 { push(&mut out, wow, "mmc.exe"); }
        }
        "wmplayer.exe" => {
            let pf = dirs.program_files.trim_end_matches(['\\', '/']);
            if !pf.is_empty() {
                out.push(format!(r"{pf}\Windows Media Player\wmplayer.exe"));
            }
            if let Some(pf86) = dirs.program_files_x86.as_deref().map(|d| d.trim_end_matches(['\\', '/'])).filter(|d| !d.is_empty()) {
                out.push(format!(r"{pf86}\Windows Media Player\wmplayer.exe"));
            }
        }
        _ => {}
    }
    out
}

fn normalize_win_path(path: &str) -> Option<String> {
    let p = path.strip_prefix(r"\\?\").unwrap_or(path);
    if p.starts_with(r"\\") || p.starts_with("//") {
        return None;
    }
    let mut out = String::with_capacity(p.len());
    let mut prev_sep = false;
    for ch in p.chars() {
        let ch = if ch == '/' { '\\' } else { ch };
        if ch == '\\' {
            if !prev_sep { out.push('\\'); }
            prev_sep = true;
        } else {
            out.push(ch);
            prev_sep = false;
        }
    }
    Some(out)
}

fn full_path_with(program: &str, dirs: &TrustedDirs, is_file: impl Fn(&str) -> bool) -> Option<String> {
    let exe = allowed_exe(program)?;
    let candidates = trusted_candidates(exe, dirs);
    if !program.contains(['\\', '/', ':']) {
        return candidates.iter().find(|p| is_file(p)).cloned().or_else(|| candidates.into_iter().next());
    }
    let mut normalized = normalize_win_path(program)?;
    let name = normalized.rsplit('\\').next()?;
    if !name.eq_ignore_ascii_case(exe) {
        normalized.push_str(".exe");
    }
    if let Some(found) = candidates.iter().find(|c| normalized.eq_ignore_ascii_case(c)) {
        return Some(found.clone());
    }
    // 32-bit processes may invoke 64-bit System32 tools via <Windows>\Sysnative\<exe>; map to System32 (or Windows for regedit.exe).
    if matches!(exe, "notepad.exe" | "calc.exe" | "mmc.exe" | "regedit.exe") {
        let win = dirs.windows.trim_end_matches(['\\', '/']);
        let sys32 = dirs.system32.trim_end_matches(['\\', '/']);
        if !win.is_empty() && !sys32.is_empty() && normalized.eq_ignore_ascii_case(&format!(r"{win}\Sysnative\{exe}")) {
            let s32 = format!(r"{sys32}\{exe}");
            return Some(if exe == "regedit.exe" && !is_file(&s32) { format!(r"{win}\{exe}") } else { s32 });
        }
    }
    None
}

/// Trusted Windows path for a redirected tool: never searches CWD or `%PATH%`, and rejects untrusted folders.
fn full_path(program: &str) -> Option<String> {
    let exe = allowed_exe(program)?;
    if !program.contains(['\\', '/', ':']) && exe != "wmplayer.exe" {
        let primary = launch::system_program(exe);
        if std::path::Path::new(&primary).is_file() {
            return Some(primary);
        }
    }
    full_path_with(program, &TrustedDirs::system(), |p| std::path::Path::new(p).is_file())
}

#[cfg(test)]
pub fn route(program: &str, args: &[String]) -> To {
    route_with(program, args, WtSelection::ALL)
}

pub fn route_with(program: &str, args: &[String], enabled: WtSelection) -> To {
    let name = |p: &str| p.rsplit(['\\', '/']).next().unwrap_or("").to_lowercase();
    match name(program).as_str() {
        // Notepad takes an unquoted path with spaces; its switches (/p prints) stay Windows'
        "notepad.exe" if enabled.has(WtTool::Notepad) && !args.iter().any(|a| a.starts_with('/')) => {
            To::Tool("notepad", (!args.is_empty()).then(|| args.join(" ")))
        }
        "calc.exe" if enabled.has(WtTool::Calc) => To::Tool("calc", None),
        // silent imports and exports (/s, /e, file.reg) must keep working
        "regedit.exe" if enabled.has(WtTool::Regedit) && args.iter().all(|a| a.eq_ignore_ascii_case("-m") || a.eq_ignore_ascii_case("/m")) => {
            To::Tool("regedit", None)
        }
        // another computer, or eventvwr's switches for a saved log (/l: opens an .evtx file), a channel or a query: ours has none of these
        "mmc.exe" if !args.iter().any(|a| ["/computer", "/l:", "/c:", "/f:", "/q:", "/v:"].iter().any(|s| a.to_lowercase().starts_with(s))) => {
            match args.iter().map(|a| name(a)).find(|a| a.ends_with(".msc")).as_deref() {
                Some("eventvwr.msc") if enabled.mmc_snapin_enabled("eventvwr.msc") => To::Tool("events", None),
                Some("devmgmt.msc") if enabled.mmc_snapin_enabled("devmgmt.msc") => To::Tool("devices", None),
                Some("diskmgmt.msc") if enabled.mmc_snapin_enabled("diskmgmt.msc") => To::Tool("disks", None),
                _ => To::Windows,
            }
        }
        // Windows also starts Media Player as its OLE server (`wmplayer.exe /Play -Embedding`) for its own
        // file types: the file is not on the command line, it comes through COM. wintools cannot be that
        // server, and an empty Player window would leave the program that asked for it waiting.
        "wmplayer.exe" if enabled.has(WtTool::Player) => {
            let embedding = args.iter().any(|a| matches!(a.to_ascii_lowercase().as_str(), "-embedding" | "/embedding" | "-automation" | "/automation"));
            match args.iter().find(|a| std::path::Path::new(a).is_file()) {
                _ if embedding => To::Exit,
                Some(f) => To::Tool("player", Some(f.clone())),
                None => To::Tool("player", None),
            }
        }
        _ => To::Windows,
    }
}

/// The command line without its first (our own) word.
pub fn tail(line: &str) -> &str {
    let line = line.trim_start();
    let end = match line.strip_prefix('"') {
        Some(rest) => rest.find('"').map_or(line.len(), |i| i + 2),
        None => line.find([' ', '\t']).unwrap_or(line.len()),
    };
    line[end..].trim_start()
}

/// The caller waits on us (`regedit /s`, `start /wait`): wait too and hand on the exit code.
fn wait(process: HANDLE) -> u32 {
    let mut code = 0;
    unsafe {
        WaitForSingleObject(process, INFINITE);
        GetExitCodeProcess(process, &mut code);
        CloseHandle(process);
    }
    code
}

fn is_reg_file(arg: &str) -> bool {
    std::path::Path::new(arg).extension().is_some_and(|e| e.eq_ignore_ascii_case("reg"))
}

/// True when `wintools.exe` was invoked directly with `.reg` file(s) (e.g. "Open with" or `wintools /s foo.reg`).
pub fn is_reg_invocation(first: &str, rest: &[String]) -> bool {
    is_reg_file(first)
        || (matches!(first.to_ascii_lowercase().as_str(), "/s" | "-s" | "/i" | "-i" | "/e" | "-e" | "/a" | "-a" | "/c" | "-c")
            && rest.iter().any(|a| is_reg_file(a)))
}

/// Starts `exe` through the shell ("runas" asks UAC) and waits for it: its exit code, or the Win32 error if it did not start.
fn run_and_wait(verb: &str, exe: &str, args: &str, dir: Option<&str>, show: i32) -> Result<u32, u32> {
    let ((verb, exe, args), dir) = ((w(verb), w(exe), w(args)), dir.map(w));
    unsafe {
        let mut sei: SHELLEXECUTEINFOW = std::mem::zeroed();
        sei.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
        sei.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_FLAG_NO_UI; // the caller reports the error
        (sei.lpVerb, sei.lpFile, sei.lpParameters, sei.nShow) = (verb.as_ptr(), exe.as_ptr(), args.as_ptr(), show);
        sei.lpDirectory = dir.as_ref().map_or(null(), |d| d.as_ptr());
        if ShellExecuteExW(&mut sei) == 0 {
            return Err(GetLastError());
        }
        // the shell may start something without giving us a process to wait for
        Ok(if sei.hProcess.is_null() { 0 } else { wait(sei.hProcess) })
    }
}

fn command_line() -> String {
    unsafe {
        let p = GetCommandLineW();
        let n = (0..).take_while(|&i| *p.add(i) != 0).count();
        String::from_utf16_lossy(std::slice::from_raw_parts(p, n))
    }
}

/// Starts `exe` with `cmd_line` under `DEBUG_ONLY_THIS_PROCESS` (skipping IFEO), detaches, and waits for its exit code.
fn spawn_unredirected(exe: &str, cmd_line: &str) -> Result<u32, u32> {
    let mut cmd = w(cmd_line);
    unsafe {
        let mut si: STARTUPINFOW = std::mem::zeroed();
        si.cb = size_of::<STARTUPINFOW>() as u32;
        let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
        if CreateProcessW(w(exe).as_ptr(), cmd.as_mut_ptr(), null(), null(), 0, DEBUG_ONLY_THIS_PROCESS, null(), null(), &si, &mut pi) == 0 {
            return Err(GetLastError());
        }
        DebugSetProcessKillOnExit(0);
        DebugActiveProcessStop(pi.dwProcessId);
        CloseHandle(pi.hThread);
        Ok(wait(pi.hProcess))
    }
}

fn pass_through_cmd(program: &str, cmd_line: &str) {
    let Some(resolved) = full_path(program) else { std::process::exit(ERROR_ACCESS_DENIED as i32) };
    let mut error = match spawn_unredirected(&resolved, cmd_line) {
        Ok(code) => std::process::exit(code as i32),
        Err(e) => e,
    };
    if error == ERROR_ELEVATION_REQUIRED && let Ok(me) = std::env::current_exe() {
        // ask UAC for ourselves with the same arguments and working directory; elevated, the start above succeeds
        let cwd = std::env::current_dir().ok().map(|d| d.display().to_string());
        match run_and_wait("runas", &me.display().to_string(), cmd_line, cwd.as_deref(), SW_SHOW) {
            Ok(code) => std::process::exit(code as i32),
            Err(e) => error = e,
        }
    }
    if error != ERROR_CANCELLED { // "No" in the UAC prompt needs no message
        os_error(null_mut(), program, error);
    }
    std::process::exit(error as i32); // a script must not take this for success
}

/// Starts the real program with the same command line. A process created for debugging skips IFEO.
pub fn pass_through(program: &str) {
    pass_through_cmd(program, tail(&command_line()));
}

/// Passes a direct `.reg` invocation (`wintools.exe foo.reg`) through to Windows' `regedit.exe`.
pub fn pass_through_reg() {
    pass_through_cmd("regedit.exe", &format!("regedit.exe {}", tail(&command_line())));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shell_start_is_waited_for_and_hands_on_its_exit_code() {
        let cmd = std::env::var("ComSpec").unwrap();
        assert_eq!(run_and_wait("open", &cmd, "/c exit 7", None, SW_HIDE), Ok(7));
        let missing = std::env::temp_dir().join(format!("wintools-missing-{}.exe", std::process::id()));
        assert_eq!(run_and_wait("open", &missing.display().to_string(), "", None, SW_HIDE), Err(ERROR_FILE_NOT_FOUND));
        let tmp = std::env::temp_dir().join(format!("wintools-cwd-dir-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&tmp);
        std::fs::write(tmp.join("marker.reg"), b"").unwrap();
        let res = run_and_wait("open", &cmd, "/c if exist marker.reg (exit 0) else (exit 3)", Some(&tmp.display().to_string()), SW_HIDE);
        let _ = std::fs::remove_dir_all(&tmp);
        assert_eq!(res, Ok(0));
    }

    #[test]
    fn spawn_unredirected_runs_child_and_returns_exit_code() {
        let cmd = std::env::var("ComSpec").unwrap();
        assert_eq!(spawn_unredirected(&cmd, "cmd.exe /c exit 7"), Ok(7));
    }

    #[test]
    fn reg_invocations_and_cli_routing_cover_double_click_and_switches() {
        let r = |p: &str, a: &[&str]| route(p, &a.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert_eq!(r("regedit.exe", &[]), To::Tool("regedit", None));
        assert_eq!(r("regedit.exe", &["/m"]), To::Tool("regedit", None));
        assert_eq!(r("regedit.exe", &["-m"]), To::Tool("regedit", None));
        assert_eq!(r("regedit.exe", &[r"C:\my folder\test.reg"]), To::Windows);
        assert_eq!(r(r"C:\Windows\regedit.exe", &[r"C:\my folder\test.reg"]), To::Windows);
        assert_eq!(r("regedit.exe", &["/s", r"C:\my folder\test.reg"]), To::Windows);
        assert_eq!(r("regedit.exe", &["-s", "test.reg"]), To::Windows);
        assert_eq!(r("regedit.exe", &["/e", "out.reg", r"HKCU\Software"]), To::Windows);
        assert_eq!(r("regedit.exe", &["/a", "out.reg", r"HKCU\Software"]), To::Windows);
        assert_eq!(r("regedit.exe", &["/c", "in.reg"]), To::Windows);
        assert_eq!(r("regedit.exe", &["/m", "test.reg"]), To::Windows);

        let inv = |f: &str, a: &[&str]| is_reg_invocation(f, &a.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        assert!(inv(r"C:\my folder\test.reg", &[]));
        assert!(inv("TEST.REG", &[]));
        assert!(inv("/s", &[r"C:\my folder\test.reg"]));
        assert!(inv("-s", &["test.reg"]));
        assert!(inv("/i", &["test.reg"]));
        assert!(inv("/e", &["out.reg", r"HKCU\Software"]));
        assert!(inv("/a", &["out.reg", r"HKCU\Software"]));
        assert!(inv("/c", &["in.reg"]));
        assert!(!inv("regedit", &[]));
        assert!(!inv("notepad", &["test.reg"]));
        assert!(!inv("/s", &[]));
        assert!(!inv("/s", &["notes.txt"]));
        assert!(!inv("notes.txt", &[]));
    }

    fn fake_dirs() -> TrustedDirs {
        TrustedDirs {
            windows: r"C:\Windows".into(),
            system32: r"C:\Windows\System32".into(),
            syswow64: Some(r"C:\Windows\SysWOW64".into()),
            program_files: r"C:\Program Files".into(),
            program_files_x86: Some(r"C:\Program Files (x86)".into()),
        }
    }

    #[test]
    fn a_name_typed_without_its_ending_is_the_program() {
        assert_eq!(program("regedit").as_deref(), Some("regedit.exe"));
        assert_eq!(program(r"C:\Windows\Regedit").as_deref(), Some(r"C:\Windows\Regedit.exe"));
        assert_eq!(program("MMC.EXE").as_deref(), Some("MMC.EXE"));
        assert_eq!(program("notepad").as_deref(), Some("notepad.exe"));
        assert_eq!(program("NOTEPAD.EXE").as_deref(), Some("NOTEPAD.EXE"));
        assert_eq!(program("calc").as_deref(), Some("calc.exe"));
        assert_eq!(program("Calc.Exe").as_deref(), Some("Calc.Exe"));
        assert_eq!(program("wmplayer").as_deref(), Some("wmplayer.exe"));
        assert_eq!(program(r"C:\Program Files\Windows Media Player\wmplayer.exe").as_deref(), Some(r"C:\Program Files\Windows Media Player\wmplayer.exe"));
        assert_eq!(program("events"), None);
    }

    #[test]
    fn arbitrary_executables_are_rejected_by_program_and_full_path() {
        for bad in [
            r"C:\Users\me\evil.exe",
            "evil.exe",
            "cmd.exe",
            "powershell.exe",
            r"C:\Windows\System32\cmd.exe",
            r"C:\x\cmd.exe",
            "C:regedit.exe",
            "notepad.exe ",
            "notepad.exe.",
            "notepad.exe:stream",
            "",
        ] {
            assert_eq!(program(bad), None, "{bad} must not be treated as a redirected program");
            assert_eq!(full_path(bad), None, "{bad} must not resolve to a pass-through target");
        }
    }

    #[test]
    fn full_path_resolves_only_trusted_windows_locations() {
        let dirs = fake_dirs();
        let all_exist = |_: &str| true;
        assert_eq!(full_path_with("notepad", &dirs, all_exist).as_deref(), Some(r"C:\Windows\System32\notepad.exe"));
        assert_eq!(full_path_with("calc.exe", &dirs, all_exist).as_deref(), Some(r"C:\Windows\System32\calc.exe"));
        assert_eq!(full_path_with("regedit", &dirs, all_exist).as_deref(), Some(r"C:\Windows\regedit.exe"));
        assert_eq!(full_path_with("MMC.EXE", &dirs, all_exist).as_deref(), Some(r"C:\Windows\System32\mmc.exe"));
        assert_eq!(full_path_with("wmplayer", &dirs, all_exist).as_deref(), Some(r"C:\Program Files\Windows Media Player\wmplayer.exe"));
        // Falls back to Program Files (x86) when 64-bit Windows Media Player is absent
        assert_eq!(
            full_path_with("wmplayer.exe", &dirs, |p| p.contains("(x86)")).as_deref(),
            Some(r"C:\Program Files (x86)\Windows Media Player\wmplayer.exe")
        );

        // Trusted explicit paths (including SysWOW64, Sysnative, forward slashes, \\?\, missing .exe)
        assert_eq!(full_path_with(r"C:\Windows\Regedit", &dirs, all_exist).as_deref(), Some(r"C:\Windows\regedit.exe"));
        assert_eq!(full_path_with(r"C:\Windows\SysWOW64\regedit.exe", &dirs, all_exist).as_deref(), Some(r"C:\Windows\SysWOW64\regedit.exe"));
        assert_eq!(full_path_with(r"C:\Windows\notepad.exe", &dirs, all_exist).as_deref(), Some(r"C:\Windows\notepad.exe"));
        assert_eq!(full_path_with(r"C:/Windows/System32/mmc.exe", &dirs, all_exist).as_deref(), Some(r"C:\Windows\System32\mmc.exe"));
        assert_eq!(full_path_with(r"\\?\C:\Windows\System32\calc.exe", &dirs, all_exist).as_deref(), Some(r"C:\Windows\System32\calc.exe"));
        assert_eq!(full_path_with(r"C:\Windows\Sysnative\mmc.exe", &dirs, all_exist).as_deref(), Some(r"C:\Windows\System32\mmc.exe"));
        assert_eq!(full_path_with(r"C:\Windows\Sysnative\regedit.exe", &dirs, all_exist).as_deref(), Some(r"C:\Windows\System32\regedit.exe"));
        assert_eq!(
            full_path_with(r"C:\Windows\Sysnative\regedit.exe", &dirs, |p| !p.contains("System32")).as_deref(),
            Some(r"C:\Windows\regedit.exe")
        );
        assert_eq!(
            full_path_with(r"C:\Program Files (x86)\Windows Media Player\wmplayer.exe", &dirs, all_exist).as_deref(),
            Some(r"C:\Program Files (x86)\Windows Media Player\wmplayer.exe")
        );

        // Untrusted directories with an allowlisted basename must be refused
        for untrusted in [
            r"C:\Users\attacker\regedit.exe",
            r"C:\Users\attacker\mmc.exe",
            r"C:\Users\attacker\notepad",
            r"C:\Windows\Temp\regedit.exe",
            r"C:\Windows\..\Users\attacker\regedit.exe",
            r"C:\Program Files\Evil\wmplayer.exe",
            r".\regedit.exe",
            r"..\mmc.exe",
            r"\\attacker\share\regedit.exe",
            r"\\?\UNC\attacker\share\regedit.exe",
        ] {
            assert_eq!(full_path_with(untrusted, &dirs, all_exist), None, "{untrusted} must be rejected");
        }
    }

    #[test]
    fn bare_names_ignore_planted_binaries_in_cwd() {
        struct RestoreDir(std::path::PathBuf, std::path::PathBuf);
        impl Drop for RestoreDir {
            fn drop(&mut self) {
                let _ = std::env::set_current_dir(&self.0);
                let _ = std::fs::remove_dir_all(&self.1);
            }
        }
        let orig = std::env::current_dir().unwrap();
        let tmp = std::env::temp_dir().join(format!("wintools-cwd-plant-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&tmp);
        let _guard = RestoreDir(orig, tmp.clone());
        for exe in WT_REPLACES {
            std::fs::write(tmp.join(exe), b"planted").unwrap();
        }
        std::env::set_current_dir(&tmp).unwrap();

        let tmp_lower = tmp.display().to_string().to_lowercase();
        let win_lower = launch::windows_dir().to_lowercase();
        let pf_lower = launch::program_files_dir().to_lowercase();
        for (input, expected_prefix) in [
            ("notepad", &win_lower),
            ("notepad.exe", &win_lower),
            ("calc", &win_lower),
            ("calc.exe", &win_lower),
            ("regedit", &win_lower),
            ("regedit.exe", &win_lower),
            ("mmc", &win_lower),
            ("mmc.exe", &win_lower),
            ("wmplayer", &pf_lower),
            ("wmplayer.exe", &pf_lower),
        ] {
            let resolved = full_path(input).unwrap_or_else(|| panic!("{input} should resolve"));
            let resolved_lower = resolved.to_lowercase();
            assert!(!resolved_lower.starts_with(&tmp_lower), "{input} resolved to planted CWD file: {resolved}");
            assert!(
                resolved_lower.starts_with(expected_prefix)
                    || launch::program_files_x86_dir().is_some_and(|p| resolved_lower.starts_with(&p.to_lowercase())),
                "{input} resolved outside trusted Windows directory: {resolved}"
            );
        }
        assert!(std::path::Path::new(&full_path("regedit").unwrap()).is_file());
        assert!(std::path::Path::new(&full_path("notepad").unwrap()).is_file());
        assert!(std::path::Path::new(&full_path("calc").unwrap()).is_file());
        assert!(std::path::Path::new(&full_path("mmc").unwrap()).is_file());
    }

    #[test]
    fn only_what_we_replace_is_taken_over() {
        let r = |p: &str, a: &[&str]| route(p, &a.iter().map(|s| s.to_string()).collect::<Vec<_>>());
        let sys = r"C:\Windows\System32\";
        assert_eq!(r(&format!("{sys}NOTEPAD.EXE"), &["C:\\my", "file.txt"]), To::Tool("notepad", Some("C:\\my file.txt".into())));
        assert_eq!(r("notepad.exe", &["/p", "a.txt"]), To::Windows);
        assert_eq!(r("calc.exe", &[]), To::Tool("calc", None));
        assert_eq!(r(&format!("{sys}CALC.EXE"), &[]), To::Tool("calc", None));
        assert_eq!(r("regedit.exe", &[]), To::Tool("regedit", None));
        assert_eq!(r("regedit.exe", &["/s", "x.reg"]), To::Windows);
        assert_eq!(r("mmc.exe", &[&format!("{sys}devmgmt.msc")]), To::Tool("devices", None));
        assert_eq!(r("mmc.exe", &["services.msc"]), To::Windows);
        assert_eq!(r("mmc.exe", &["eventvwr.msc", "/computer=srv"]), To::Windows);
        assert_eq!(r("mmc.exe", &["eventvwr.msc", r"/l:C:\saved.evtx"]), To::Windows);
        assert_eq!(r("mmc.exe", &["eventvwr.msc", "/s"]), To::Tool("events", None));
        let media = format!(r"{}\Cargo.toml", env!("CARGO_MANIFEST_DIR"));
        assert_eq!(r("wmplayer.exe", &["/prefetch:6", "/Open", &media]), To::Tool("player", Some(media)));
        assert_eq!(r("wmplayer.exe", &["/Play", "-Embedding"]), To::Exit);
        assert_eq!(r("wmplayer.exe", &["/Enqueue", "-Embedding"]), To::Exit);
        assert_eq!(r("wmplayer.exe", &[]), To::Tool("player", None));
        assert_eq!(tail(r#""C:\a b\wintools.exe"  "C:\x\mmc.exe" gpedit.msc"#), r#""C:\x\mmc.exe" gpedit.msc"#);
        assert_eq!(tail("w.exe"), "");
    }

    #[test]
    fn deselected_mmc_snapins_and_tools_pass_through_to_windows() {
        let rw = |p: &str, a: &[&str], sel: WtSelection| {
            route_with(p, &a.iter().map(|s| s.to_string()).collect::<Vec<_>>(), sel)
        };
        let events_only = WtSelection::EMPTY.with(WtTool::Events, true);
        assert_eq!(rw("mmc.exe", &["eventvwr.msc"], events_only), To::Tool("events", None));
        assert_eq!(rw("mmc.exe", &["devmgmt.msc"], events_only), To::Windows);
        assert_eq!(rw("mmc.exe", &["diskmgmt.msc"], events_only), To::Windows);
        assert_eq!(rw("notepad.exe", &["a.txt"], events_only), To::Windows);
        assert_eq!(rw("calc.exe", &[], events_only), To::Windows);
        assert_eq!(rw("regedit.exe", &[], events_only), To::Windows);
        assert_eq!(rw("wmplayer.exe", &[], events_only), To::Windows);
        assert_eq!(rw("wmplayer.exe", &["/Play", "-Embedding"], events_only), To::Windows);

        let dev_disk = WtSelection::EMPTY.with(WtTool::Devices, true).with(WtTool::Disks, true);
        assert_eq!(rw("mmc.exe", &["eventvwr.msc"], dev_disk), To::Windows);
        assert_eq!(rw("mmc.exe", &[r"C:\Windows\System32\DEVMGMT.MSC"], dev_disk), To::Tool("devices", None));
        assert_eq!(rw("mmc.exe", &["diskmgmt.msc"], dev_disk), To::Tool("disks", None));
    }
}
