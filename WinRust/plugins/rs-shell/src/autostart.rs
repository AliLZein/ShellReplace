pub(crate) mod store;

use crate::lnk::lnk_target;
use crate::shell::{log, wide};
use crate::{NO_WINDOW, quiet};
use std::{os::windows::process::CommandExt, ptr};
use winrust_common::{reg, startup};

pub(crate) type Values = [(String, u32, Vec<u8>)];


/// The command of the rust-settings colour filter's Run entry ("WinRustNightLight"), when the filter is on and the entry is
/// not turned off in Task Manager.
pub(crate) fn night_light_cmd(run: &Values, approved: &Values) -> Option<String> {
    let off = startup::parse_disabled(approved);
    startup::parse_run_values(run).into_iter().find(|(n, _)| n.eq_ignore_ascii_case("WinRustNightLight") && !off.contains(&n.to_lowercase())).map(|(_, c)| c)
}

/// The colour filter came up some 30 s after sign-in, with the rest of the Run keys once the bar and the desktop are up (or
/// never, when Explorer crashes before it gets to them): the screen was bright until then. The overlay starts it itself, at
/// once; the helper allows one copy per session (a mutex), so the start from the Run key later quits at once.
pub(crate) fn start_night_light() {
    let Some(c) = night_light_cmd(&reg::values(&format!(r"HKCU\{}", startup::RUN_KEY)), &reg::values(&startup::Scope::HkcuRun.approved_path())) else { return };
    let Some((exe, args)) = split_exe_command(&c) else { return };
    log(&format!("night light spawn -> {:?}", quiet(exe).raw_arg(&args).creation_flags(NO_WINDOW).spawn().map(|p| p.id())));
}

/// Expands `%VAR%` references present in the environment; unknown names are left untouched.
pub(crate) fn expand_env(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(a) = rest.find('%') {
        let after = &rest[a + 1..];
        let Some(b) = after.find('%') else { break; };
        let name = &after[..b];
        if let Some(val) = (!name.is_empty()).then(|| std::env::var(name).ok()).flatten() {
            out.push_str(&rest[..a]);
            out.push_str(&val);
        } else {
            out.push_str(&rest[..a + b + 2]);
        }
        rest = &after[b + 1..];
    }
    out.push_str(rest);
    out
}

/// Splits a Run command line into `(exe_path, raw_args)` with `%VARS%` expanded; None when it is not an .exe we can tell apart (shortcuts, scripts, URIs).
pub(crate) fn split_exe_command(cmd: &str) -> Option<(String, String)> {
    let c = cmd.trim();
    if let Some(rest) = c.strip_prefix('"') {
        let (raw_exe, tail) = rest.split_once('"')?;
        let exe = expand_env(raw_exe.trim());
        return exe.to_ascii_lowercase().ends_with(".exe").then(|| (exe, expand_env(tail.trim())));
    }
    let expanded = expand_env(c);
    let low = expanded.to_ascii_lowercase();
    let mut from = 0;
    while let Some(rel) = low[from..].find(".exe") {
        let end = from + rel + 4;
        let exe = &expanded[..end];
        let tail = &expanded[end..];
        let valid_tail = tail.is_empty() || tail.starts_with(|ch: char| ch.is_ascii_whitespace());
        let valid_exe = !exe.contains('"') && (exe.contains(['\\', '/']) || !exe.chars().any(char::is_whitespace));
        if valid_tail && valid_exe {
            return Some((exe.to_string(), tail.trim().to_string()));
        }
        from = end;
    }
    None
}

/// The exe a Run command line points at, %VARS% expanded; None when it is not an .exe we can tell apart (scripts, URIs).
pub(crate) fn exe_path(cmd: &str) -> Option<String> {
    split_exe_command(cmd).map(|(exe, _)| exe)
}

pub(crate) fn exe_exists(p: &str) -> bool {
    if p.contains(['\\', '/']) {
        return std::path::Path::new(p).exists();
    }
    std::env::var_os("PATH").is_some_and(|paths| std::env::split_paths(&paths).any(|d| d.join(p).exists()))
}

/// Everything the shell should start at logon (Run commands and Startup folder entries).
pub(crate) fn autostart() -> Vec<String> {
    let mut v = vec![];
    for scope in [startup::Scope::HklmRun, startup::Scope::HklmRun32, startup::Scope::HkcuRun] {
        let Some(key) = scope.run_path() else { continue };
        let disabled = startup::disabled_names(scope);
        v.extend(startup::parse_run_values(&reg::values(&key)).into_iter().filter(|(n, _)| !disabled.contains(&n.to_lowercase())).map(|(_, c)| c));
    }
    for scope in [startup::Scope::HkcuStartupFolder, startup::Scope::HklmStartupFolder] {
        let Some(d) = scope.folder_path() else { continue };
        let disabled = startup::disabled_names(scope); // Startup folder items are listed by file name
        for e in std::fs::read_dir(d).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().to_lowercase();
            if name == "desktop.ini" || disabled.contains(&name) || e.path().is_dir() { continue; } // Explorer skips subfolders
            v.push(format!("\"{}\"", e.path().display()));
        }
    }
    let mut v = startup::dedup_commands(v); // the same program in the 64- and 32-bit keys starts once
    v.retain(|c| !c.to_lowercase().contains("rs-shell")); // never start ourselves twice
    // topbar's own helper (reshell) is started from our folder below, not from the Run entry that points into Program Files
    v.retain(|c| !c.to_lowercase().contains(r"\topbar\"));
    // a Run entry whose exe is gone is skipped silently by explorer; `cmd /c start` would pop an error dialog (Rave did)
    v.retain(|c| exe_path(c).is_none_or(|p| exe_exists(&p)));
    v
}


/// True once Explorer has begun this session's Run keys and Startup folder (`RunStuffHasBeenRun` and `StartupHasBeenRun`).
pub(crate) fn startup_run() -> bool {
    let k = format!(r"HKCU\{}", session_info());
    ["RunStuffHasBeenRun", "StartupHasBeenRun"].iter().all(|n| winrust_common::reg::exists(&format!(r"{k}\{n}"), None))
}

fn session_id(pid: u32) -> Option<u32> {
    let mut sid = 0;
    let ok = unsafe { windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId(pid, &mut sid) };
    (ok != 0).then_some(sid)
}

pub(crate) fn same_session(pid: u32) -> bool {
    session_id(pid).is_some_and(|id| Some(id) == session_id(std::process::id()))
}

fn session_info() -> String {
    let sid = session_id(std::process::id()).unwrap_or_default();
    format!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\SessionInfo\{sid}")
}

/// Writes a volatile value in this session's Explorer key: it must be gone at the next sign-in.
pub(crate) fn mark_session_value(name: &str) {
    use windows_sys::Win32::System::Registry::{HKEY_CURRENT_USER, KEY_WRITE, REG_OPTION_VOLATILE, RegCloseKey, RegCreateKeyExW};
    let key = wide(&format!(r"{}\{name}", session_info()));
    let mut h = ptr::null_mut();
    let rc = unsafe { RegCreateKeyExW(HKEY_CURRENT_USER, key.as_ptr(), 0, ptr::null(), REG_OPTION_VOLATILE, KEY_WRITE, ptr::null(), &mut h, ptr::null_mut()) };
    if rc == 0 { unsafe { RegCloseKey(h) }; } else { log(&format!("session marker {name} not written: {rc}")); }
}

pub(crate) fn session_value(name: &str) -> bool {
    winrust_common::reg::exists(&format!(r"HKCU\{}\{name}", session_info()), None)
}

/// True once Explorer has begun this session's Startup-folder pass (`StartupHasBeenRun`).
pub(crate) fn startup_folder_ran() -> bool {
    session_value("StartupHasBeenRun")
}

/// Tells ShellAppRuntime this session's Run keys are done. Without the marker it runs them itself, including the entries
/// turned off in Task Manager. Volatile like Explorer's own: it must be gone at the next sign-in.
pub(crate) fn mark_autostart_done() {
    mark_session_value("RunStuffHasBeenRun");
}

/// Our own volatile marker, written after the overlay ends Explorer and starts any autostart entries it missed.
/// A later overlay start in the same session must not reopen apps the user closed (#1296).
pub(crate) fn autostart_handled() -> bool {
    session_value("WinRustAutostartDone")
}

/// The executable actually dispatched and its raw arguments, including Startup shortcut targets.
pub(crate) fn launch(c: &str) -> Option<(String, String)> {
    if let Some((exe, args)) = split_exe_command(c) {
        let is_we = std::path::Path::new(&exe).file_name().map(|n| {
            let n = n.to_string_lossy().to_lowercase();
            n == "wallpaper32.exe" || n == "wallpaper64.exe"
        }).unwrap_or(false);
        if is_we {
            // WE must run 64-bit with its own install dir as working directory (bare wallpaper32 from System32 cwd stalled
            // at "Detected monitors (Init)"); executable_args sets current_dir = exe dir and drops elevation to session user.
            if let Some(dir) = std::path::Path::new(&exe).parent() {
                let we64 = dir.join("wallpaper64.exe");
                if we64.exists() {
                    let ok = winrust_common::launch::executable_args(&we64, &["-silent"]);
                    log(&format!("start WE wallpaper64 -silent (cwd {}) -> {ok}", dir.display()));
                    return ok.then(|| (we64.to_string_lossy().into_owned(), "-silent".into()));
                }
            }
        }
        // Uses CreateProcessW -> ShellExecuteW (or as_session_user when elevated), avoiding `cmd /c start` space/metacharacter parsing
        let ok = winrust_common::launch::new_instance(&exe, &args, "");
        log(&format!("start {c} -> {ok}"));
        return ok.then_some((exe, args));
    }
    let target = lnk_target(c);
    let r = quiet("cmd").raw_arg(format!("/c start \"\" {c}")).creation_flags(NO_WINDOW).spawn();
    log(&format!("start {c} -> {:?}", r.as_ref().map(|_| ())));
    r.ok().and(target)
}


/// What Explorer's autostart should leave running: the exe names (lowercase) of the entries we can recognise
/// (including Startup folder `.lnk` shortcuts pointing at a local `.exe`), and how many we cannot (scripts, URIs, Store shortcuts).
pub(crate) fn expected_autostart(list: &[String]) -> (Vec<String>, usize) {
    // Script hosts and command shells run their script and quit at once: waiting for them to stay up would hold Explorer
    // until the grace time when Explorer writes no session markers.
    let transient = |name: &str| matches!(name, "wscript.exe" | "cscript.exe" | "mshta.exe" | "cmd.exe" | "powershell.exe" | "pwsh.exe");
    let item_exe = |c: &str| -> Option<String> {
        // Squirrel apps (Discord, Slack...) autostart as `Update.exe --processStart "App.exe"`: Update.exe quits at once,
        // the app is what keeps running
        let lc = c.to_lowercase();
        let name = if let Some(i) = lc.find("--processstart") {
            let after = lc[i + "--processstart".len()..].trim_start();
            let app = if let Some(quoted) = after.strip_prefix('"') {
                quoted.split('"').next()
            } else {
                after.split_whitespace().next()
            };
            app.filter(|a| a.ends_with(".exe")).map(str::to_owned)
        } else {
            split_exe_command(c).or_else(|| lnk_target(c))
                .and_then(|(p, _)| std::path::Path::new(&p).file_name().map(|n| n.to_string_lossy().to_lowercase()))
        }?;
        if transient(&name) { return None; }
        // wallpaper32.exe (Run key) and wallpaper64.exe (Steam/manual) are the same app: track one canonical name
        Some(if name == "wallpaper32.exe" { "wallpaper64.exe".to_string() } else { name })
    };
    let mut exes: Vec<String> = list.iter().filter_map(|c| item_exe(c)).collect();
    exes.sort();
    exes.dedup();
    let untracked = list.iter().filter(|c| item_exe(c).is_none()).count();
    (exes, untracked)
}

/// Records every currently running process name (lowercase) so one-shot helpers and user-closed apps stay marked as started.
pub(crate) fn record_running(seen: &mut std::collections::HashSet<String>, running: &[(u32, String)]) {
    for (_, n) in running {
        let low = n.to_lowercase();
        if low == "wallpaper32.exe" { seen.insert("wallpaper64.exe".to_string()); }
        seen.insert(low);
    }
}

/// The expected exes that have not been seen running yet.
pub(crate) fn missing_autostart<'a>(expected: &'a [String], seen: &std::collections::HashSet<String>) -> Vec<&'a str> {
    expected.iter().filter(|e| !seen.contains(e.as_str())).map(String::as_str).collect()
}

/// Run commands Explorer never started that we must start ourselves after ending Explorer.
pub(crate) fn fallback_commands(list: &[String], seen: &std::collections::HashSet<String>, relaunch: bool, include_untracked_startup: bool) -> Vec<String> {
    if !relaunch { return Vec::new(); }
    list.iter()
        .filter(|c| {
            let (exe, _) = expected_autostart(std::slice::from_ref(*c));
            if !exe.is_empty() {
                return !missing_autostart(&exe, seen).is_empty();
            }
            // Untracked entries (e.g. Startup-folder .lnk whose LinkInfo could not be read): if Explorer was killed
            // before it ever began its Startup-folder pass, launch local Startup-folder shortcuts so they are never lost.
            include_untracked_startup && c.to_lowercase().contains("\\startup\\")
        })
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn squirrel_process_start_handles_unicode_case_expansion() {
        // U+0130 ('İ') is 2 UTF-8 bytes but lowercases to 3 bytes ("i\u{0307}"), shifting byte offsets in `to_lowercase()`.
        let cases = [
            // Multiple 'İ's before --processStart: shifted offset would skip characters in the original string.
            r"C:\Users\İİ\AppData\Local\Discord\Update.exe --processStart Discord.exe".to_string(),
            // Quoted entry with 'İ' in path and trailing arguments.
            r#""C:\Users\İsmail\AppData\Local\Slack\Update.exe" --processStart "Slack.exe" --process-start-args "--startup""#.to_string(),
            // Quoted app name with spaces and enough 'İ's that a shifted offset would pass the end of the original string.
            r#""C:\Users\İİİİİİİİİİİİİİİİ\Update.exe" --processStart "My App.exe""#.to_string(),
            // Shifted offset lands mid-char inside a multi-byte UTF-8 character ('İ') in the original string.
            r"C:\Users\İİ\Update.exe --processStart İletişim.exe".to_string(),
            // Unquoted entry with enough 'İ's that the shifted offset would exceed `c.len()`.
            r"C:\İİİİİİİİİİİİİİİ\Update.exe --processStart a.exe".to_string(),
        ];
        let (exes, untracked) = expected_autostart(&cases);
        let mut expected = vec![
            "a.exe".to_string(),
            "discord.exe".to_string(),
            "İletişim.exe".to_lowercase(),
            "my app.exe".to_string(),
            "slack.exe".to_string(),
        ];
        expected.sort();
        assert_eq!((exes, untracked), (expected, 0));
    }
}

