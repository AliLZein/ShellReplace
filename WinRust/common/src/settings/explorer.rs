use crate::proc;
use std::{thread::sleep, time::Duration};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM},
    UI::{
        Input::KeyboardAndMouse::keybd_event,
        WindowsAndMessaging::{
            EnumChildWindows, EnumWindows, FindWindowExW, GA_ROOT, GetAncestor, GetClassNameW,
            GetDesktopWindow, GetShellWindow, GetWindow, GetWindowThreadProcessId, IsHungAppWindow,
            IsIconic, IsWindowVisible, SetForegroundWindow, ShowWindow,
        },
    },
};

pub(super) const SETTINGS: &str = "SystemSettings.exe";
pub(super) const ENROLL: &str = "CredentialEnrollmentManager.exe"; // the PIN / Windows Hello setup dialog

pub(super) fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

fn pid_of(h: HWND) -> u32 {
    let mut p = 0;
    unsafe { GetWindowThreadProcessId(h, &mut p) };
    p
}

fn shell_pid() -> Option<u32> {
    let h = unsafe { GetShellWindow() };
    (!h.is_null()).then(|| pid_of(h))
}

pub fn explorer_shell() -> bool {
    shell_is("explorer.exe")
}

fn shell_is(exe: &str) -> bool {
    shell_pid().is_some_and(|p| proc::list().iter().any(|(i, n)| *i == p && n.eq_ignore_ascii_case(exe)))
}

/// A shell that can show Settings: Explorer, or ShellAppRuntime (since the Windows update of December 2026 it hosts the
/// immersive shell without Explorer; rs-shell starts it once Explorer is gone, #242). With it, Settings opens straight away:
/// lending the shell to Explorer only took our desktop away until Settings was closed.
pub(super) fn settings_shell() -> bool {
    explorer_shell() || shell_is("ShellAppRuntime.exe")
}

/// The shell's own taskbar comes last (the topbar has a Shell_TrayWnd of its own, so only one that belongs to the shell process counts).
pub(super) fn explorer_tray() -> bool {
    let Some(sp) = shell_pid() else { return false };
    let cls = w("Shell_TrayWnd");
    let mut t = std::ptr::null_mut();
    loop {
        t = unsafe { FindWindowExW(std::ptr::null_mut(), t, cls.as_ptr(), std::ptr::null()) };
        if t.is_null() {
            return false;
        }
        if pid_of(t) == sp {
            return true;
        }
    }
}

/// A Settings process's CoreWindow and the top-level frame that shows it. Older builds make the CoreWindow a top-level
/// window owned by the ApplicationFrameWindow; newer ones (26300) make it a child of that frame, so a search of the
/// top-level windows found nothing: Settings opened behind the other windows and the next Win+I ended it as "not showing".
fn settings_window(pid: u32) -> Option<(HWND, HWND)> {
    unsafe extern "system" fn cb(h: HWND, l: LPARAM) -> i32 {
        let d = unsafe { &mut *(l as *mut (u32, HWND)) };
        if pid_of(h) != d.0 {
            return 1;
        }
        let mut buf = [0u16; 64];
        let n = unsafe { GetClassNameW(h, buf.as_mut_ptr(), buf.len() as i32) } as usize;
        if String::from_utf16_lossy(&buf[..n]) == "Windows.UI.Core.CoreWindow" {
            d.1 = h;
            return 0;
        }
        1
    }
    let mut d: (u32, HWND) = (pid, std::ptr::null_mut());
    // from the desktop window down: every top-level window and, recursively, their children
    unsafe { EnumChildWindows(GetDesktopWindow(), Some(cb), &mut d as *mut _ as LPARAM) };
    let core = d.1;
    if core.is_null() {
        return None;
    }
    let root = unsafe { GetAncestor(core, GA_ROOT) };
    let frame = if !root.is_null() && root != core {
        root // newer builds: the frame is the CoreWindow's parent
    } else {
        let o = unsafe { GetWindow(core, 4) }; // GW_OWNER: the frame on older builds
        if o.is_null() { core } else { o }
    };
    Some((core, frame))
}

/// A fullscreen game keeps the screen: Settings opens behind it unless it is brought to the front.
pub(super) fn raise() {
    let Some((_, frame)) = proc::pids(SETTINGS).into_iter().find_map(settings_window) else { return };
    unsafe {
        keybd_event(0x12, 0, 0, 0); // an Alt tap lets SetForegroundWindow through
        keybd_event(0x12, 0, 2, 0);
        if IsIconic(frame) != 0 {
            ShowWindow(frame, 9); // SW_RESTORE, only when minimized: a maximized window stays maximized
        }
        SetForegroundWindow(frame);
    }
}

unsafe extern "system" fn hung_cb(h: HWND, l: LPARAM) -> i32 {
    let d = unsafe { &mut *(l as *mut (u32, bool)) };
    if pid_of(h) == d.0 && unsafe { IsWindowVisible(h) != 0 && IsHungAppWindow(h) != 0 } {
        d.1 = true;
    }
    1
}

fn hung(pid: u32) -> bool {
    let mut d = (pid, false);
    unsafe { EnumWindows(Some(hung_cb), &mut d as *mut _ as LPARAM) };
    d.1
}

/// A window the user can see: visible and not cloaked by the shell (a minimized frame counts too).
fn seen(h: HWND) -> bool {
    use windows_sys::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
    let mut cloaked = 0u32;
    unsafe { IsWindowVisible(h) != 0 && (IsIconic(h) != 0 || DwmGetWindowAttribute(h, DWMWA_CLOAKED as u32, &mut cloaked as *mut u32 as _, 4) != 0 || cloaked == 0) }
}

/// Whether a Settings process shows a window. A child CoreWindow is judged by its frame only: the cloak is on the frame,
/// and asking a child window for it fails, which `seen` would take as "not cloaked".
pub(super) fn showing(pid: u32) -> bool {
    settings_window(pid).is_some_and(|(core, frame)| if frame == core { seen(core) } else { seen(frame) || (unsafe { GetAncestor(core, GA_ROOT) } == core && seen(core)) })
}

/// A Settings process that is no use: hung (opened before the shell was ready), or closed but kept alive suspended with
/// its window cloaked. Either swallows every later launch, so the page never shows, and a closed one never exits, so the
/// Explorer started for it was never ended.
fn stale(pid: u32) -> bool {
    hung(pid) || !showing(pid)
}

pub(super) fn any_hung() -> bool {
    proc::pids(SETTINGS).into_iter().any(hung)
}

/// Before a launch: every Settings process that does not show a window. After it: only hung ones (a fresh one has no window yet).
pub(super) fn kill_stale() {
    proc::pids(SETTINGS).into_iter().filter(|&p| stale(p)).for_each(proc::kill);
}

pub(super) fn kill_hung() {
    proc::pids(SETTINGS).into_iter().filter(|&p| hung(p)).for_each(proc::kill);
}

pub(super) fn wait(n: u32, mut done: impl FnMut() -> bool) {
    for _ in 0..n {
        if done() {
            return;
        }
        sleep(Duration::from_millis(100));
    }
}

/// Marks this session's autostart as done, the way Explorer did itself on older builds: an Explorer started as the shell
/// runs the Run keys and the Startup folder again otherwise (a second Chrome window each time Settings opened). The keys
/// are volatile: they go with the session.
pub fn mark_autostart_done() {
    use windows_sys::Win32::System::{Registry::*, RemoteDesktop::ProcessIdToSessionId};
    let mut sid = 0u32;
    unsafe { ProcessIdToSessionId(std::process::id(), &mut sid) };
    for name in ["RunStuffHasBeenRun", "StartupHasBeenRun"] {
        let key = w(&format!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\SessionInfo\{sid}\{name}"));
        let mut h: HKEY = std::ptr::null_mut();
        if unsafe { RegCreateKeyExW(HKEY_CURRENT_USER, key.as_ptr(), 0, std::ptr::null(), REG_OPTION_VOLATILE, KEY_WRITE, std::ptr::null(), &mut h, std::ptr::null_mut()) } == 0 {
            unsafe { RegCloseKey(h) };
        }
    }
}

/// After WinRust's shell parts are gone: makes sure Explorer is the shell with its taskbar. An explorer.exe started while
/// our desktop (a Progman window) was up stays a plain folder host, and the user was left with no taskbar (#324).
pub fn ensure_explorer_shell() {
    let up = || explorer_shell() && explorer_tray();
    wait(30, up);
    if up() {
        return;
    }
    proc::kill_shell_explorers();
    mark_autostart_done();
    let _ = proc::start_shell_explorer();
    wait(200, up);
}

/// Whether Windows starts Explorer as this user's shell (HKCU Winlogon\Shell overrides HKLM; rs-shell's user mode sets it).
fn explorer_is_configured_shell() -> bool {
    const WL: &str = r"Software\Microsoft\Windows NT\CurrentVersion\Winlogon";
    let shell = crate::reg::get_text(&format!(r"HKCU\{WL}"), "Shell").or_else(|| crate::reg::get_text(&format!(r"HKLM\{WL}"), "Shell"));
    shell.is_none_or(|s| s.trim().is_empty() || s.to_ascii_lowercase().trim_matches('"').ends_with("explorer.exe"))
}

/// Explorer is the shell and its own taskbar is up.
pub fn explorer_ready() -> bool {
    explorer_shell() && explorer_tray()
}

/// Windows starts Explorer as the shell: at sign-in, and again at once when it crashes or is killed (Winlogon restarts it),
/// unless rs-shell replaces it (ReplaceExplorer) or another shell is configured.
pub fn explorer_comes() -> bool {
    (crate::reg::get_dword(r"HKCU\Software\rs-shell", "ReplaceExplorer") != Some(1) || crate::reg::get_dword(r"HKCU\Software\rs-shell", "NativeDesktop") == Some(1))
        && explorer_is_configured_shell()
}

/// Pure gate for [`wait_for_explorer`]: matches `rs-shell`'s `DesktopPolicy` where `NativeDesktop = 1`
/// overrides `ReplaceExplorer = 1` and keeps Windows Explorer alive as the real desktop shell.
pub(super) fn should_wait_for_explorer(explorer_up: bool, replace_explorer: bool, native_desktop: bool, explorer_configured: bool) -> bool {
    !explorer_up && (!replace_explorer || native_desktop) && explorer_configured
}

/// At sign-in Explorer and WinRust start together, and Explorer becomes the shell only if no other desktop (Progman) or
/// taskbar (Shell_TrayWnd) is there yet: with the bar or the rust-explorer desktop up first, the session had no shell
/// Explorer at all, and so no Settings or Game Bar (COM activation fails with 0x80040900). While Explorer is meant to stay
/// the shell (`ReplaceExplorer` off, or `NativeDesktop = 1` overriding replacement), our windows wait for it. Returns at
/// once in every other case, gives up when no explorer.exe has appeared within 10 s (it is not coming) and after `max` in
/// any case. True when Explorer is the shell.
pub fn wait_for_explorer(max: Duration) -> bool {
    let up = || explorer_shell() && explorer_tray();
    let already_up = up();
    if already_up {
        return true;
    }
    let replace = crate::reg::get_dword(r"HKCU\Software\rs-shell", "ReplaceExplorer") == Some(1);
    let native = crate::reg::get_dword(r"HKCU\Software\rs-shell", "NativeDesktop") == Some(1);
    if !should_wait_for_explorer(already_up, replace, native, explorer_is_configured_shell()) {
        return false;
    }
    let t = std::time::Instant::now();
    while !explorer_ready() {
        let e = t.elapsed();
        if e >= max || (e >= Duration::from_secs(10) && proc::pids("explorer.exe").is_empty()) {
            return false;
        }
        sleep(Duration::from_millis(250));
    }
    true
}

pub(super) fn has_desktop(p: u32) -> bool {
    proc::cmdline(p).is_some_and(|c| c.contains("--desktop"))
}

pub(super) const LENT: &str = "Local\\WinRust-ExplorerLent";

/// True while a Settings page holds Explorer as the shell (rs-shell must not raise our desktop then: a desktop raised under it
/// leaves Settings cloaked, and Explorer stays forever waiting for a window that never shows). A named object, set before our
/// desktop is ended, so there is no moment where the desktop is gone and Explorer not yet visible as the shell.
pub fn explorer_lent() -> bool {
    use windows_sys::Win32::{Foundation::{CloseHandle, ERROR_ACCESS_DENIED, GetLastError}, System::Threading::OpenMutexW};
    let h = unsafe { OpenMutexW(0x0010_0000 /* SYNCHRONIZE */, 0, w(LENT).as_ptr()) };
    if h.is_null() {
        return unsafe { GetLastError() } == ERROR_ACCESS_DENIED; // made by the elevated bar: exists, just not ours to open
    }
    unsafe { CloseHandle(h) };
    true
}
