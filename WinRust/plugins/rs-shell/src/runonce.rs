use crate::autostart::{exe_exists, expand_env, mark_session_value, session_value, split_exe_command, Values};
use crate::shell::log;
use crate::{NO_WINDOW, quiet};
use std::os::windows::process::CommandExt;
use winrust_common::{reg, startup};

pub(crate) const HKCU_RUN_ONCE: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\RunOnce";
const SESSION_MARKER: &str = "WinRustRunOnceDone";

/// A parsed `HKCU\...\RunOnce` value ready for execution.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RunOnceEntry {
    /// Exact registry value name (including any `!` / `*` prefix) used when deleting the value.
    pub(crate) name: String,
    pub(crate) cmd: String,
    /// `!` prefix: delete the registry value after launch succeeds rather than before launch.
    pub(crate) defer_delete: bool,
    /// `*` prefix: Windows Safe Mode marker (kept for inspection; normal boot runs it as usual).
    pub(crate) safe_mode: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum LaunchTarget {
    /// Explicit `.exe` command (checked with `exe_exists` before launching).
    Exe { exe: String, args: String },
    /// Bare command without `.exe` resolved via `PATH` (e.g. `cmd /c ...`, `msiexec /i ...`, `rundll32 ...`).
    ResolvedExe { exe: String, args: String },
    /// Script, shortcut, or shell target launched through `cmd /d /c start "" ...`.
    ShellCmd(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Outcome {
    Launched,
    LaunchFailed,
    LaunchedDeleteError(u32),
    SkippedSafeMode,
    SkippedAlreadyClaimed,
    SkippedDeleteError(u32),
    RemovedMissingExe,
    DeferredMissingExe,
    DeferredLaunchFailed,
}

/// Parses standard Windows `RunOnce` value-name prefixes (`!` defer delete, `*` safe mode, `*!`, `!*`).
pub(crate) fn parse_prefixes(name: &str) -> (bool, bool) {
    let mut rest = name;
    let (mut defer_delete, mut safe_mode) = (false, false);
    loop {
        if let Some(r) = rest.strip_prefix('!') {
            defer_delete = true;
            rest = r;
        } else if let Some(r) = rest.strip_prefix('*') {
            safe_mode = true;
            rest = r;
        } else {
            break;
        }
    }
    (defer_delete, safe_mode)
}

/// Plans `HKCU\...\RunOnce` entries from raw registry values while preserving value names and order.
/// Drops empty/non-string values and skips `rs-shell` / `\topbar\` safety targets.
pub(crate) fn plan_run_once(vals: &Values) -> Vec<RunOnceEntry> {
    startup::parse_run_values(vals)
        .into_iter()
        .filter(|(_, cmd)| {
            let low = cmd.to_lowercase();
            !low.contains("rs-shell") && !low.contains(r"\topbar\")
        })
        .map(|(name, cmd)| {
            let (defer_delete, safe_mode) = parse_prefixes(&name);
            RunOnceEntry { name, cmd, defer_delete, safe_mode }
        })
        .collect()
}

fn is_non_exe_script(token: &str) -> bool {
    let file = token.rsplit(['\\', '/']).next().unwrap_or(token);
    let Some((_, ext)) = file.rsplit_once('.') else { return false };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "bat" | "cmd" | "vbs" | "vbe" | "js" | "jse" | "wsf" | "ps1" | "msc" | "msi" | "lnk" | "hta" | "reg" | "inf"
    )
}

/// Classifies a `RunOnce` command line into an explicit `.exe`, a `PATH`-resolved bare command, or a shell command.
/// Checks bare commands (`cmd`, `msiexec`, `rundll32`, ...) and script paths before `split_exe_command` so a command
/// such as `cmd /c del C:\Temp\setup.exe` is never misparsed as a single `.exe` path.
pub(crate) fn resolve_command(cmd: &str, mut lookup_path: impl FnMut(&str) -> Option<String>) -> LaunchTarget {
    let trimmed = cmd.trim();
    let expanded = expand_env(trimmed);
    if !expanded.starts_with('"') {
        let (first, rest) = expanded.split_once(char::is_whitespace).map_or((expanded.as_str(), ""), |(a, b)| (a, b.trim()));
        if !first.is_empty() && !first.contains(['\\', '/', '.']) {
            if let Some(exe) = lookup_path(&format!("{first}.exe")) {
                return LaunchTarget::ResolvedExe { exe, args: rest.to_string() };
            }
        } else if is_non_exe_script(first) {
            return LaunchTarget::ShellCmd(expanded);
        }
    }
    if let Some((exe, args)) = split_exe_command(trimmed) {
        return LaunchTarget::Exe { exe, args };
    }
    LaunchTarget::ShellCmd(expanded)
}

/// Executes planned `RunOnce` entries using injected registry/existence/launch hooks.
///
/// - Normal entries delete the registry value **before** launching. A delete returning `Ok(false)` means
///   Explorer already claimed and removed the value, so we skip launching to guarantee at-most-once execution.
///   Missing `.exe` entries are removed without launching so dead installer leftovers do not linger.
/// - `!`-prefixed entries delete the registry value **after** a non-blocking launch succeeds; if the launch
///   fails (or the `.exe` is missing), the entry is left intact.
/// - When `in_safe_mode` is true, only `*`-prefixed entries run; others remain untouched for the next normal boot.
pub(crate) fn run_once_with(
    entries: &[RunOnceEntry],
    in_safe_mode: bool,
    mut delete: impl FnMut(&str) -> Result<bool, u32>,
    mut exe_exists: impl FnMut(&str) -> bool,
    mut lookup_path: impl FnMut(&str) -> Option<String>,
    mut launch: impl FnMut(&LaunchTarget) -> bool,
) -> Vec<(String, Outcome)> {
    let mut out = Vec::with_capacity(entries.len());
    for entry in entries {
        if in_safe_mode && !entry.safe_mode {
            out.push((entry.name.clone(), Outcome::SkippedSafeMode));
            continue;
        }
        let target = resolve_command(&entry.cmd, &mut lookup_path);
        let missing_exe = matches!(&target, LaunchTarget::Exe { exe, .. } if !exe_exists(exe));
        let outcome = if entry.defer_delete {
            if missing_exe {
                Outcome::DeferredMissingExe
            } else if launch(&target) {
                match delete(&entry.name) {
                    Ok(_) => Outcome::Launched,
                    Err(rc) => Outcome::LaunchedDeleteError(rc),
                }
            } else {
                Outcome::DeferredLaunchFailed
            }
        } else {
            match delete(&entry.name) {
                Ok(true) if missing_exe => Outcome::RemovedMissingExe,
                Ok(true) => {
                    if launch(&target) { Outcome::Launched } else { Outcome::LaunchFailed }
                }
                Ok(false) => Outcome::SkippedAlreadyClaimed,
                Err(rc) => Outcome::SkippedDeleteError(rc),
            }
        };
        out.push((entry.name.clone(), outcome));
    }
    out
}

pub(crate) fn should_run_once(replace: bool, handled: bool) -> bool {
    replace && !handled
}

pub(crate) fn pending_hkcu_run_once() -> Vec<RunOnceEntry> {
    plan_run_once(&reg::values(HKCU_RUN_ONCE))
}

pub(crate) fn runonce_handled() -> bool {
    session_value(SESSION_MARKER)
}

fn in_safe_mode() -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::{GetSystemMetrics, SM_CLEANBOOT};
    unsafe { GetSystemMetrics(SM_CLEANBOOT) != 0 }
}

fn find_in_path(exe_name: &str) -> Option<String> {
    std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths)
            .map(|d| d.join(exe_name))
            .find(|p| p.is_file())
            .map(|p| p.to_string_lossy().into_owned())
    })
}

fn launch_target(target: &LaunchTarget) -> bool {
    match target {
        LaunchTarget::Exe { exe, args } | LaunchTarget::ResolvedExe { exe, args } => {
            winrust_common::launch::new_instance(exe, args, "")
        }
        LaunchTarget::ShellCmd(cmd) => {
            quiet("cmd").raw_arg(format!("/d /c start \"\" {cmd}")).creation_flags(NO_WINDOW).spawn().is_ok()
        }
    }
}

/// Runs all pending `HKCU\...\RunOnce` entries once and removes each value.
pub(crate) fn run_hkcu_run_once() {
    let entries = pending_hkcu_run_once();
    if entries.is_empty() {
        return;
    }
    let safe = in_safe_mode();
    log(&format!("runonce: {} HKCU entries (safe_mode={safe})", entries.len()));
    let results = run_once_with(
        &entries,
        safe,
        |name| reg::delete_existing_value(HKCU_RUN_ONCE, name),
        exe_exists,
        find_in_path,
        launch_target,
    );
    for (name, outcome) in results {
        log(&format!("runonce {name} -> {outcome:?}"));
    }
}

/// Marks this session's `HKCU\...\RunOnce` pass as handled and runs pending entries on a background thread.
pub(crate) fn start_hkcu_run_once(replace: bool) {
    if !should_run_once(replace, runonce_handled()) {
        return;
    }
    mark_session_value(SESSION_MARKER);
    std::thread::spawn(run_hkcu_run_once);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utf16(s: &str) -> Vec<u8> {
        s.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
    }

    fn entry(name: &str, cmd: &str) -> RunOnceEntry {
        let (defer_delete, safe_mode) = parse_prefixes(name);
        RunOnceEntry { name: name.into(), cmd: cmd.into(), defer_delete, safe_mode }
    }

    fn sys_path(name: &str) -> Option<String> {
        match name.to_ascii_lowercase().as_str() {
            "cmd.exe" => Some(r"C:\Windows\System32\cmd.exe".into()),
            "msiexec.exe" => Some(r"C:\Windows\System32\msiexec.exe".into()),
            "rundll32.exe" => Some(r"C:\Windows\System32\rundll32.exe".into()),
            _ => None,
        }
    }

    #[test]
    fn key_constant_matches_common_startup_run_once_key() {
        assert_eq!(HKCU_RUN_ONCE, format!(r"HKCU\{}", startup::RUN_ONCE_KEY));
    }

    #[test]
    fn parses_prefixes_order_and_safety_filters() {
        let vals = vec![
            ("Normal".into(), 1, utf16(r#""C:\Setup\a.exe" /finish"#)),
            ("!Deferred".into(), 2, utf16(r"%TEMP%\b.exe /cleanup")),
            ("*Safe".into(), 1, utf16(r"C:\Setup\safe.exe")),
            ("*!SafeDefer".into(), 1, utf16(r"cmd /c echo hi")),
            ("!*DeferSafe".into(), 1, utf16(r"msiexec /i app.msi /qn")),
            ("Mid!Bang*Star".into(), 1, utf16(r"C:\Setup\mid.exe")),
            ("Empty".into(), 1, utf16("   ")),
            ("Binary".into(), 3, vec![1, 2, 3, 4]),
            ("Self".into(), 1, utf16(r#""C:\Program Files\WinRust\rs-shell.exe" --overlay"#)),
            ("TopbarHelper".into(), 1, utf16(r#""C:\Program Files\topbar\reshell.exe""#)),
        ];
        let plan = plan_run_once(&vals);
        assert_eq!(
            plan,
            vec![
                RunOnceEntry { name: "Normal".into(), cmd: r#""C:\Setup\a.exe" /finish"#.into(), defer_delete: false, safe_mode: false },
                RunOnceEntry { name: "!Deferred".into(), cmd: r"%TEMP%\b.exe /cleanup".into(), defer_delete: true, safe_mode: false },
                RunOnceEntry { name: "*Safe".into(), cmd: r"C:\Setup\safe.exe".into(), defer_delete: false, safe_mode: true },
                RunOnceEntry { name: "*!SafeDefer".into(), cmd: r"cmd /c echo hi".into(), defer_delete: true, safe_mode: true },
                RunOnceEntry { name: "!*DeferSafe".into(), cmd: r"msiexec /i app.msi /qn".into(), defer_delete: true, safe_mode: true },
                RunOnceEntry { name: "Mid!Bang*Star".into(), cmd: r"C:\Setup\mid.exe".into(), defer_delete: false, safe_mode: false },
            ]
        );
    }

    #[test]
    fn normal_entry_deletes_before_launch_and_skips_when_already_claimed() {
        let entries = vec![
            entry("First", r#""C:\App\setup.exe" /step1"#),
            entry("RacedByExplorer", r#""C:\App\other.exe" /step2"#),
            entry("Denied", r#""C:\App\denied.exe""#),
        ];
        let trace = std::cell::RefCell::new(Vec::new());
        let results = run_once_with(
            &entries,
            false,
            |name| {
                trace.borrow_mut().push(format!("delete:{name}"));
                match name {
                    "First" => Ok(true),
                    "RacedByExplorer" => Ok(false),
                    "Denied" => Err(5),
                    _ => unreachable!(),
                }
            },
            |_| true,
            sys_path,
            |target| {
                trace.borrow_mut().push(format!("launch:{target:?}"));
                true
            },
        );
        assert_eq!(
            results,
            vec![
                ("First".into(), Outcome::Launched),
                ("RacedByExplorer".into(), Outcome::SkippedAlreadyClaimed),
                ("Denied".into(), Outcome::SkippedDeleteError(5)),
            ]
        );
        assert_eq!(
            trace.into_inner(),
            vec![
                "delete:First".to_string(),
                format!(r#"launch:{:?}"#, LaunchTarget::Exe { exe: r"C:\App\setup.exe".into(), args: "/step1".into() }),
                "delete:RacedByExplorer".to_string(),
                "delete:Denied".to_string(),
            ]
        );
    }

    #[test]
    fn defer_delete_prefix_deletes_only_after_successful_launch() {
        let entries = vec![
            entry("!OkSetup", r#""C:\App\ok.exe" /done"#),
            entry("*!FailSetup", r#""C:\App\fail.exe" /retry"#),
            entry("!*OkMsi", r#"msiexec /i "C:\Temp\pkg.msi" /qn"#),
            entry("!DeleteErr", r#""C:\App\ok2.exe""#),
        ];
        let trace = std::cell::RefCell::new(Vec::new());
        let results = run_once_with(
            &entries,
            false,
            |name| {
                trace.borrow_mut().push(format!("delete:{name}"));
                if name == "!DeleteErr" { Err(5) } else { Ok(true) }
            },
            |_| true,
            sys_path,
            |target| {
                let ok = !matches!(target, LaunchTarget::Exe { exe, .. } if exe.contains("fail.exe"));
                trace.borrow_mut().push(format!("launch:{ok}:{target:?}"));
                ok
            },
        );
        assert_eq!(
            results,
            vec![
                ("!OkSetup".into(), Outcome::Launched),
                ("*!FailSetup".into(), Outcome::DeferredLaunchFailed),
                ("!*OkMsi".into(), Outcome::Launched),
                ("!DeleteErr".into(), Outcome::LaunchedDeleteError(5)),
            ]
        );
        assert_eq!(
            trace.into_inner(),
            vec![
                format!(r#"launch:true:{:?}"#, LaunchTarget::Exe { exe: r"C:\App\ok.exe".into(), args: "/done".into() }),
                "delete:!OkSetup".to_string(),
                format!(r#"launch:false:{:?}"#, LaunchTarget::Exe { exe: r"C:\App\fail.exe".into(), args: "/retry".into() }),
                format!(
                    r#"launch:true:{:?}"#,
                    LaunchTarget::ResolvedExe { exe: r"C:\Windows\System32\msiexec.exe".into(), args: r#"/i "C:\Temp\pkg.msi" /qn"#.into() }
                ),
                "delete:!*OkMsi".to_string(),
                format!(r#"launch:true:{:?}"#, LaunchTarget::Exe { exe: r"C:\App\ok2.exe".into(), args: String::new() }),
                "delete:!DeleteErr".to_string(),
            ]
        );
    }

    #[test]
    fn cleans_up_missing_exe_without_launching_and_runs_non_exe_commands() {
        let entries = vec![
            entry("DeadNormal", r#""C:\Gone\old.exe" /clean"#),
            entry("!DeadDefer", r"C:\Gone\retry.exe"),
            entry("CmdCleanup", r"cmd /c del /f C:\Temp\installer.exe"),
            entry("MsiFinish", r#"msiexec /i "C:\Temp\app.msi" /qn"#),
            entry("Rundll", r"rundll32 advpack.dll,DelNodeRunDLL32 C:\Temp\old.exe"),
            entry("BatchScript", r"C:\Temp\finish.bat C:\Temp\old.exe"),
            entry("VbsScript", r#""C:\My Scripts\finish.vbs" /s"#),
        ];
        let mut deleted = Vec::new();
        let mut launched = Vec::new();
        let results = run_once_with(
            &entries,
            false,
            |name| {
                deleted.push(name.to_string());
                Ok(true)
            },
            |p| !p.contains("Gone"),
            sys_path,
            |target| {
                launched.push(target.clone());
                true
            },
        );
        assert_eq!(
            results,
            vec![
                ("DeadNormal".into(), Outcome::RemovedMissingExe),
                ("!DeadDefer".into(), Outcome::DeferredMissingExe),
                ("CmdCleanup".into(), Outcome::Launched),
                ("MsiFinish".into(), Outcome::Launched),
                ("Rundll".into(), Outcome::Launched),
                ("BatchScript".into(), Outcome::Launched),
                ("VbsScript".into(), Outcome::Launched),
            ]
        );
        assert_eq!(deleted, vec!["DeadNormal", "CmdCleanup", "MsiFinish", "Rundll", "BatchScript", "VbsScript"]);
        assert_eq!(
            launched,
            vec![
                LaunchTarget::ResolvedExe { exe: r"C:\Windows\System32\cmd.exe".into(), args: r"/c del /f C:\Temp\installer.exe".into() },
                LaunchTarget::ResolvedExe { exe: r"C:\Windows\System32\msiexec.exe".into(), args: r#"/i "C:\Temp\app.msi" /qn"#.into() },
                LaunchTarget::ResolvedExe { exe: r"C:\Windows\System32\rundll32.exe".into(), args: r"advpack.dll,DelNodeRunDLL32 C:\Temp\old.exe".into() },
                LaunchTarget::ShellCmd(r"C:\Temp\finish.bat C:\Temp\old.exe".into()),
                LaunchTarget::ShellCmd(r#""C:\My Scripts\finish.vbs" /s"#.into()),
            ]
        );
    }

    #[test]
    fn safe_mode_runs_only_star_prefixed_entries() {
        let entries = vec![
            entry("Normal", r"C:\App\normal.exe"),
            entry("*Safe", r"C:\App\safe.exe"),
            entry("!DeferOnly", r"C:\App\defer.exe"),
            entry("*!SafeDefer", r"C:\App\safedefer.exe"),
        ];
        let mut deleted = Vec::new();
        let mut launched = Vec::new();
        let results = run_once_with(
            &entries,
            true,
            |name| {
                deleted.push(name.to_string());
                Ok(true)
            },
            |_| true,
            sys_path,
            |target| {
                launched.push(target.clone());
                true
            },
        );
        assert_eq!(
            results,
            vec![
                ("Normal".into(), Outcome::SkippedSafeMode),
                ("*Safe".into(), Outcome::Launched),
                ("!DeferOnly".into(), Outcome::SkippedSafeMode),
                ("*!SafeDefer".into(), Outcome::Launched),
            ]
        );
        assert_eq!(deleted, vec!["*Safe", "*!SafeDefer"]);
        assert_eq!(launched.len(), 2);
    }

    #[test]
    fn only_runs_when_replacing_and_not_yet_handled() {
        assert!(!should_run_once(false, false));
        assert!(!should_run_once(false, true));
        assert!(should_run_once(true, false));
        assert!(!should_run_once(true, true));
    }
}
