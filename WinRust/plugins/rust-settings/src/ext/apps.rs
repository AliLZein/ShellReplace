//! Installed programs registry enumeration, icon extraction, and uninstallation.

use crate::sys::{self, wide};
use std::{
    path::Path,
    ptr::{null, null_mut},
    sync::Mutex,
};
use windows_sys::Win32::{
    Foundation::*,
    System::Registry::{HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE},
};

pub struct App {
    pub name: String,
    pub search_name: String,
    pub version: String,
    pub uninstall: String,
    pub date: String, // "YYYYMMDD", empty when the program did not say
    pub kb: u32,
    /// InstallLocation as registered (may hold %VARS% or quotes); measured in a thread when EstimatedSize is missing.
    pub location: String,
    /// (file, index) of the program's icon, as Windows' own list finds it; None: the generic program icon.
    pub icon: Option<(String, i32)>,
}

/// `%NAME%` replaced by the environment variable; an unknown one is left as it is.
pub(super) fn expand(s: &str) -> String {
    let (mut out, mut rest) = (String::new(), s);
    while let Some(a) = rest.find('%') {
        let Some(b) = rest[a + 1..].find('%') else { break };
        let name = &rest[a + 1..a + 1 + b];
        match std::env::var(name) {
            Ok(v) if !name.is_empty() => {
                out.push_str(&rest[..a]);
                out.push_str(&v);
            }
            _ => out.push_str(&rest[..a + 2 + b]),
        }
        rest = &rest[a + 2 + b..];
    }
    out.push_str(rest);
    out
}

/// "path,index" split at a trailing integer; a comma inside a folder name is no index.
fn split_index(s: &str) -> (&str, &str) {
    match s.rsplit_once(',') {
        Some((p, i)) if i.trim().parse::<i32>().is_ok() => (p, i),
        _ => (s, ""),
    }
}

/// A DisplayIcon or ProductIcon value: a path, quoted or not, optionally followed by ",index" (negative: a resource id),
/// also written with the index inside the quotes.
pub fn icon_spec(s: &str) -> Option<(String, i32)> {
    let s = s.trim();
    let (path, rest) = if let Some(q) = s.strip_prefix('"') {
        let end = q.find('"')?;
        let after = q[end + 1..].trim().trim_start_matches(',');
        if after.trim().is_empty() { split_index(&q[..end]) } else { (&q[..end], after) }
    } else {
        split_index(s)
    };
    let index = rest.trim().parse().unwrap_or(0);
    let path = expand(path.trim());
    (!path.is_empty()).then_some((path, index))
}

/// The exe an uninstall command starts, unless it is a generic host (msiexec, rundll32 ...) whose icon says nothing.
pub fn uninstaller_exe(cmd: &str) -> Option<String> {
    let c = cmd.trim();
    let exe = if let Some(q) = c.strip_prefix('"') {
        &q[..q.find('"')?]
    } else {
        &c[..c.to_ascii_lowercase().find(".exe")? + 4]
    };
    let name = Path::new(exe).file_name()?.to_string_lossy().to_ascii_lowercase();
    if ["msiexec.exe", "rundll32.exe", "cmd.exe", "powershell.exe", "wscript.exe", "cscript.exe"].contains(&name.as_str()) {
        return None;
    }
    Some(expand(exe))
}

/// Windows Installer's packed form of a product code ({GUID}): the key name under Installer\Products.
pub fn packed_guid(code: &str) -> Option<String> {
    let h: Vec<char> = code.trim_start_matches('{').trim_end_matches('}').chars().filter(|&c| c != '-').collect();
    if h.len() != 32 || !h.iter().all(char::is_ascii_hexdigit) || code.len() != 38 {
        return None;
    }
    let mut s: String = [0..8, 8..12, 12..16].into_iter().flat_map(|r| h[r].iter().rev().copied().collect::<Vec<_>>()).collect();
    for i in (16..32).step_by(2) {
        s.push(h[i + 1]);
        s.push(h[i]);
    }
    Some(s.to_ascii_uppercase())
}

/// The icon Windows' list shows: DisplayIcon, else the icon an MSI package registered, else the uninstaller's own.
fn app_icon(root: HKEY, key: &str, sub: &str, cmd: &str) -> Option<(String, i32)> {
    let msi = || {
        let p = packed_guid(sub)?;
        sys::string_long(HKEY_LOCAL_MACHINE, &format!(r"SOFTWARE\Classes\Installer\Products\{p}"), "ProductIcon")
            .or_else(|| sys::string_long(HKEY_CURRENT_USER, &format!(r"Software\Microsoft\Installer\Products\{p}"), "ProductIcon"))
    };
    // a source whose file is missing gives way to the next one; network paths are skipped, so that drawing the list
    // never waits for a share that is offline
    let usable = |(f, i): (String, i32)| (!f.starts_with(r"\\") && Path::new(&f).is_file()).then_some((f, i));
    sys::string_long(root, key, "DisplayIcon")
        .and_then(|s| icon_spec(&s))
        .and_then(usable)
        .or_else(|| msi().and_then(|s| icon_spec(&s)).and_then(usable))
        .or_else(|| uninstaller_exe(cmd).map(|e| (e, 0)).and_then(usable))
}

/// The programs of the classic list (HKLM 64/32-bit and HKCU), by name; components and updates are left out.
pub(super) fn programs() -> Vec<App> {
    use windows_sys::Win32::System::Registry::{KEY_QUERY_VALUE, RegCloseKey, RegOpenKeyExW};
    // Read all fields through one handle per program, including early exits for hidden entries.
    struct Key(HKEY);
    impl Drop for Key {
        fn drop(&mut self) { unsafe { RegCloseKey(self.0) }; }
    }
    let base = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall";
    let wow = r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall";
    let mut out: Vec<App> = vec![];
    for (root, path) in [(HKEY_LOCAL_MACHINE, base), (HKEY_LOCAL_MACHINE, wow), (HKEY_CURRENT_USER, base)] {
        for sub in sys::subkeys(root, path) {
            let mut h = null_mut();
            let path = wide(&format!(r"{path}\{sub}"));
            if unsafe { RegOpenKeyExW(root, path.as_ptr(), 0, KEY_QUERY_VALUE, &mut h) } != ERROR_SUCCESS { continue; }
            let key = Key(h);
            let Some(name) = sys::string_long(key.0, "", "DisplayName").filter(|n| !n.trim().is_empty()) else { continue };
            let Some(cmd) = sys::string_long(key.0, "", "UninstallString").filter(|c| !c.trim().is_empty()) else { continue };
            if sys::dword(key.0, "", "SystemComponent") == Some(1) || sys::string_long(key.0, "", "ParentKeyName").is_some() {
                continue;
            }
            if !out.iter().any(|a| a.name == name) {
                let icon = app_icon(key.0, "", &sub, &cmd);
                out.push(App { date: sys::string(key.0, "", "InstallDate").unwrap_or_default(), kb: sys::dword(key.0, "", "EstimatedSize").unwrap_or(0), location: sys::string_long(key.0, "", "InstallLocation").unwrap_or_default(), version: sys::string_long(key.0, "", "DisplayVersion").unwrap_or_default(), search_name: name.to_lowercase(), name, uninstall: removal_cmd(cmd, &sub), icon });
            }
        }
    }
    out.sort_by(|a, b| a.search_name.cmp(&b.search_name));
    out
}

/// The number of the last read and its list, until the page takes it.
pub(super) type Read = (u32, Option<Vec<App>>);
static READ: Mutex<Read> = Mutex::new((0, None));

pub(super) fn begin_read(read: &Mutex<Read>) -> u32 {
    let mut r = read.lock().unwrap();
    *r = (r.0.wrapping_add(1), None);
    r.0
}

/// Keeps `list` unless the page was opened again since read `n` began.
pub(super) fn finish_read(read: &Mutex<Read>, n: u32, list: Vec<App>) -> bool {
    let mut r = read.lock().unwrap();
    let last = r.0 == n;
    if last { r.1 = Some(list); }
    last
}

/// Reads the programs in a thread: hundreds of registry keys and a look at every icon's file would hold up the window (#2183).
pub fn read_programs(done: impl FnOnce() + Send + 'static) {
    let n = begin_read(&READ);
    std::thread::spawn(move || {
        if finish_read(&READ, n, programs()) {
            done();
        }
    });
}

/// The list `read_programs` has read, once.
pub fn take_programs() -> Option<Vec<App>> {
    READ.lock().unwrap().1.take()
}

pub(super) fn split_uninstall_cmd(cmd: &str) -> (String, String) {
    let trimmed = cmd.trim();
    if let Some(rest) = trimmed.strip_prefix('"') {
        if let Some(end) = rest.find('"') {
            return (rest[..end].to_string(), rest[end + 1..].trim().to_string());
        }
        return (rest.to_string(), String::new());
    }
    let lower = trimmed.to_ascii_lowercase();
    if let Some((pos, _)) = lower.match_indices(".exe").find(|&(pos, _)| {
        let end = pos + 4;
        end == trimmed.len() || trimmed.as_bytes()[end].is_ascii_whitespace()
    }) {
        let end = pos + 4;
        return (trimmed[..end].to_string(), trimmed[end..].trim().to_string());
    }
    match trimmed.split_once(char::is_whitespace) {
        Some((exe, args)) => (exe.to_string(), args.trim().to_string()),
        None => (trimmed.to_string(), String::new()),
    }
}

/// Windows Installer registers `MsiExec.exe /I{code}` (install or change) as the uninstall command of a package that can be
/// changed: /X removes it. Only its own entry (the key is the product code) and nothing but that command; the rest stays as registered.
pub(super) fn removal_cmd(cmd: String, key: &str) -> String {
    let bare: String = cmd.chars().filter(|c| !c.is_whitespace() && *c != '"').collect();
    if packed_guid(key).is_some() && bare.eq_ignore_ascii_case(&format!("MsiExec.exe/I{key}")) { format!("MsiExec.exe /X{key}") } else { cmd }
}

/// Starts a program's own uninstaller (the command line it registered, see `removal_cmd` for Windows Installer's).
pub fn uninstall(cmd: &str) -> bool {
    use windows_sys::Win32::{
        Foundation::{ERROR_ELEVATION_REQUIRED, GetLastError},
        System::Threading::*,
        UI::{
            Shell::{SEE_MASK_FLAG_NO_UI, SHELLEXECUTEINFOW, ShellExecuteExW},
            WindowsAndMessaging::SW_SHOWNORMAL,
        },
    };
    unsafe {
        let mut si: STARTUPINFOW = std::mem::zeroed();
        si.cb = size_of::<STARTUPINFOW>() as u32;
        let mut pi: PROCESS_INFORMATION = std::mem::zeroed();
        let mut line = wide(cmd);
        if CreateProcessW(null(), line.as_mut_ptr(), null(), null(), 0, 0, null(), null(), &si, &mut pi) == 0 {
            if GetLastError() == ERROR_ELEVATION_REQUIRED {
                let (exe, args) = split_uninstall_cmd(cmd);
                if !exe.is_empty() {
                    let verb = wide("runas");
                    let file = wide(&exe);
                    let params = wide(&args);
                    let mut sei: SHELLEXECUTEINFOW = std::mem::zeroed();
                    sei.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
                    sei.fMask = SEE_MASK_FLAG_NO_UI;
                    sei.lpVerb = verb.as_ptr();
                    sei.lpFile = file.as_ptr();
                    sei.lpParameters = if args.is_empty() { null() } else { params.as_ptr() };
                    sei.nShow = SW_SHOWNORMAL;
                    return ShellExecuteExW(&mut sei) != 0;
                }
            }
            return false;
        }
        CloseHandle(pi.hThread);
        CloseHandle(pi.hProcess);
        true
    }
}
