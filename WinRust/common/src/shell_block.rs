//! Blocks unneeded Windows shell processes configured by rtaskmgr's Speed page while topbar stands in for them.
//!
//! All four processes are packaged AppX apps on Windows 11: `svchost.exe` activates them through the packaged app
//! infrastructure, which ignores their IFEO `Debugger` value (the same behavior found for `SearchHost.exe` in #2788).
//! `rtaskmgr` writes the IFEO `Debugger` values as the source of truth, and `topbar` runs `guard_loop` on a background
//! thread to end any blocked process that Windows still launches. When nothing is blocked, the thread holds no WinEvent
//! hook and sleeps on a registry-change event (zero idle CPU).
use std::{cell::Cell, mem::zeroed, ptr::{null, null_mut}, thread, time::Duration};
use windows_sys::Win32::{
    Foundation::{CloseHandle, HANDLE, HWND, WAIT_FAILED, WAIT_OBJECT_0},
    System::{
        Registry::{HKEY, HKEY_LOCAL_MACHINE, KEY_NOTIFY, REG_NOTIFY_CHANGE_LAST_SET, REG_NOTIFY_CHANGE_NAME, RegCloseKey, RegNotifyChangeKeyValue, RegOpenKeyExW},
        Threading::{CreateEventW, INFINITE, WaitForSingleObject},
    },
    UI::{
        Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent},
        WindowsAndMessaging::{
            DispatchMessageW, EVENT_OBJECT_CREATE, GetWindowThreadProcessId, KillTimer, MSG, MsgWaitForMultipleObjects,
            PM_REMOVE, PeekMessageW, QS_ALLINPUT, SetTimer, TranslateMessage, WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS,
            WM_QUIT, WM_TIMER,
        },
    },
};

pub const SHELL_EXES: [&str; 4] = ["StartMenuExperienceHost.exe", "Widgets.exe", "WidgetService.exe", "PhoneExperienceHost.exe"];
pub const IFEO_SUBKEY: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options";
pub const IFEO_KEY: &str = r"HKLM\SOFTWARE\Microsoft\Windows NT\CurrentVersion\Image File Execution Options";
pub const ALL_MASK: u8 = (1 << SHELL_EXES.len()) - 1;

const SWEEP_MS: u32 = 30_000;
const FOLLOWUP_MS: u32 = 3_000;

/// What Windows runs instead of a blocked exe: `systray.exe` shows nothing and exits immediately.
pub fn noop_debugger() -> String {
    format!(r"{}\System32\systray.exe", crate::launch::windows_dir().trim_end_matches('\\'))
}

/// Full registry path of `exe`'s IFEO key (`HKLM\...\Image File Execution Options\<exe>`).
pub fn ifeo_key(exe: &str) -> String {
    format!(r"{IFEO_KEY}\{exe}")
}

/// Whether an IFEO `Debugger` value was written by WinRust (and not another debugger/tool).
pub fn is_noop_debugger(v: &str) -> bool {
    v.to_lowercase().ends_with(r"\system32\systray.exe")
}

/// Current IFEO `Debugger` string for `exe`, if present.
pub fn debugger(exe: &str) -> Option<String> {
    crate::reg::get_text(&ifeo_key(exe), "Debugger")
}

/// Bitmask over `SHELL_EXES` whose IFEO `Debugger` is ours, computed via `get_debugger`.
pub fn mask_from(mut get_debugger: impl FnMut(&str) -> Option<String>) -> u8 {
    let mut mask = 0u8;
    for (i, exe) in SHELL_EXES.iter().enumerate() {
        if get_debugger(exe).is_some_and(|d| is_noop_debugger(&d)) {
            mask |= 1 << i;
        }
    }
    mask
}

/// Live bitmask of `SHELL_EXES` currently blocked with our IFEO `Debugger`.
pub fn blocked_mask() -> u8 {
    mask_from(debugger)
}

pub fn all_blocked() -> bool {
    blocked_mask() == ALL_MASK
}

pub fn any_blocked() -> bool {
    blocked_mask() != 0
}

/// Whether `name` matches any exe whose bit is set in `mask` (ASCII case-insensitive).
pub fn matches_mask(mask: u8, name: &str) -> bool {
    mask != 0 && SHELL_EXES.iter().enumerate().any(|(i, exe)| mask & (1 << i) != 0 && name.eq_ignore_ascii_case(exe))
}

/// Ends every running process matching `mask` in a single process snapshot. Returns how many were ended.
pub fn kill_matching(mask: u8) -> usize {
    if mask == 0 {
        return 0;
    }
    let me = std::process::id();
    let mut killed = 0;
    for (pid, name) in crate::proc::list() {
        if pid != me && matches_mask(mask, &name) {
            crate::proc::kill(pid);
            killed += 1;
        }
    }
    killed
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct GuardDiff {
    /// `Some(true)` = install WinEvent hook & periodic sweep; `Some(false)` = unhook & stop timers.
    hook: Option<bool>,
    /// Newly blocked bits that should be swept now (and once more shortly after for packaged respawns).
    sweep: u8,
}

fn transition(prev: u8, next: u8) -> GuardDiff {
    let hook = match (prev != 0, next != 0) {
        (false, true) => Some(true),
        (true, false) => Some(false),
        _ => None,
    };
    GuardDiff { hook, sweep: next & !prev }
}

fn should_check_window(mask: u8, id_object: i32, id_child: i32, pid: u32, last_pid: u32) -> bool {
    mask != 0 && id_object == 0 && id_child == 0 && pid != 0 && pid != last_pid
}

thread_local! {
    static ACTIVE_MASK: Cell<u8> = const { Cell::new(0) };
    static LAST_PID: Cell<u32> = const { Cell::new(0) };
}

unsafe extern "system" fn on_create(_: HWINEVENTHOOK, _: u32, w: HWND, id: i32, child: i32, _: u32, _: u32) {
    let mask = ACTIVE_MASK.with(Cell::get);
    if mask == 0 || id != 0 || child != 0 || w.is_null() {
        return;
    }
    let mut pid = 0u32;
    if unsafe { GetWindowThreadProcessId(w, &mut pid) } == 0 || pid == 0 {
        return;
    }
    let prev = LAST_PID.with(|c| c.replace(pid));
    if !should_check_window(mask, id, child, pid, prev) {
        return;
    }
    if crate::proc::exe_name(pid).is_some_and(|n| matches_mask(mask, &n)) {
        crate::proc::kill(pid);
    }
}

struct IfeoWatch {
    key: HKEY,
    event: HANDLE,
}

impl IfeoWatch {
    fn open() -> Option<Self> {
        let sub: Vec<u16> = IFEO_SUBKEY.encode_utf16().chain([0]).collect();
        let mut key: HKEY = null_mut();
        if unsafe { RegOpenKeyExW(HKEY_LOCAL_MACHINE, sub.as_ptr(), 0, KEY_NOTIFY, &mut key) } != 0 {
            return None;
        }
        let event = unsafe { CreateEventW(null(), 0, 0, null()) };
        if event.is_null() {
            unsafe { RegCloseKey(key) };
            return None;
        }
        let watch = Self { key, event };
        watch.arm().then_some(watch)
    }

    fn arm(&self) -> bool {
        unsafe { RegNotifyChangeKeyValue(self.key, 1, REG_NOTIFY_CHANGE_NAME | REG_NOTIFY_CHANGE_LAST_SET, self.event, 1) == 0 }
    }
}

impl Drop for IfeoWatch {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.event);
            RegCloseKey(self.key);
        }
    }
}

struct GuardRuntime {
    mask: u8,
    hook: HWINEVENTHOOK,
    sweep_timer: usize,
    followup_timer: usize,
}

impl GuardRuntime {
    fn new() -> Self {
        Self { mask: 0, hook: null_mut(), sweep_timer: 0, followup_timer: 0 }
    }

    fn disarm(&mut self) {
        unsafe {
            if !self.hook.is_null() {
                UnhookWinEvent(self.hook);
                self.hook = null_mut();
            }
            if self.sweep_timer != 0 {
                KillTimer(null_mut(), self.sweep_timer);
                self.sweep_timer = 0;
            }
            if self.followup_timer != 0 {
                KillTimer(null_mut(), self.followup_timer);
                self.followup_timer = 0;
            }
        }
    }

    fn apply(&mut self, next: u8) {
        let diff = transition(self.mask, next);
        if self.mask != next {
            self.mask = next;
            ACTIVE_MASK.with(|c| c.set(next));
            LAST_PID.with(|c| c.set(0));
        }
        match diff.hook {
            Some(true) => unsafe {
                self.hook = SetWinEventHook(EVENT_OBJECT_CREATE, EVENT_OBJECT_CREATE, null_mut(), Some(on_create), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS);
                self.sweep_timer = SetTimer(null_mut(), 0, SWEEP_MS, None);
            },
            Some(false) => self.disarm(),
            None => {}
        }
        if diff.sweep != 0 {
            kill_matching(diff.sweep);
            unsafe {
                if self.followup_timer != 0 {
                    KillTimer(null_mut(), self.followup_timer);
                }
                // Packaged apps like StartMenuExperienceHost respawn ~2.2 s after termination; catch a headless respawn early.
                self.followup_timer = SetTimer(null_mut(), 0, FOLLOWUP_MS, None);
            }
        }
    }

    fn on_timer(&mut self, id: usize, poll_registry: bool) {
        if id == self.followup_timer && self.followup_timer != 0 {
            unsafe { KillTimer(null_mut(), self.followup_timer) };
            self.followup_timer = 0;
            kill_matching(self.mask);
        } else if id == self.sweep_timer && self.sweep_timer != 0 {
            if poll_registry {
                self.apply(blocked_mask());
            }
            kill_matching(self.mask);
        }
    }
}

impl Drop for GuardRuntime {
    fn drop(&mut self) {
        ACTIVE_MASK.with(|c| c.set(0));
        LAST_PID.with(|c| c.set(0));
        self.disarm();
    }
}

/// Endless background guard for `topbar`: keeps packaged shell processes blocked while their IFEO entries are set.
pub fn guard_loop() {
    let mut watch = IfeoWatch::open();
    let mut rt = GuardRuntime::new();
    rt.apply(blocked_mask());

    loop {
        if rt.mask == 0 {
            if let Some(ref w) = watch {
                if unsafe { WaitForSingleObject(w.event, INFINITE) } == WAIT_OBJECT_0 {
                    if !w.arm() { watch = None; }
                    rt.apply(blocked_mask());
                } else {
                    thread::sleep(Duration::from_millis(100));
                }
            } else {
                thread::sleep(Duration::from_millis(SWEEP_MS as u64));
                rt.apply(blocked_mask());
            }
            continue;
        }

        let mut msg: MSG = unsafe { zeroed() };
        while unsafe { PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) } != 0 {
            if msg.message == WM_QUIT { return; }
            if msg.message == WM_TIMER { rt.on_timer(msg.wParam, watch.is_none()); }
            unsafe { TranslateMessage(&msg); DispatchMessageW(&msg); }
        }
        if rt.mask == 0 { continue; }

        if let Some(ref w) = watch {
            let r = unsafe { MsgWaitForMultipleObjects(1, &w.event, 0, INFINITE, QS_ALLINPUT) };
            if r == WAIT_OBJECT_0 {
                if !w.arm() { watch = None; }
                rt.apply(blocked_mask());
            } else if r == WAIT_FAILED {
                thread::sleep(Duration::from_millis(100));
            }
        } else {
            if !crate::msg::next(&mut msg) { return; }
            if msg.message == WM_TIMER { rt.on_timer(msg.wParam, true); }
            unsafe { TranslateMessage(&msg); DispatchMessageW(&msg); }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debugger_detection_and_paths() {
        let dbg = noop_debugger();
        assert!(is_noop_debugger(&dbg), "our own noop debugger must match: {dbg}");
        assert!(is_noop_debugger(r"C:\WINDOWS\System32\systray.exe"));
        assert!(is_noop_debugger(r"D:\Win\SYSTEM32\SYSTRAY.EXE"));
        assert!(!is_noop_debugger("cmd.exe /c exit"));
        assert!(!is_noop_debugger(r"C:\Tools\systray.exe"));
        assert!(!is_noop_debugger(""));
        assert_eq!(ifeo_key("StartMenuExperienceHost.exe"), format!(r"{IFEO_KEY}\StartMenuExperienceHost.exe"));
    }

    #[test]
    fn mask_counts_only_our_debugger_and_matches_case_insensitively() {
        assert_eq!(mask_from(|_| None), 0);
        assert_eq!(mask_from(|_| Some("cmd.exe /c exit".into())), 0);
        let full = mask_from(|_| Some(r"C:\Windows\System32\systray.exe".into()));
        assert_eq!(full, ALL_MASK);

        let partial = mask_from(|exe| match exe {
            "StartMenuExperienceHost.exe" => Some(r"C:\Windows\System32\systray.exe".into()),
            "Widgets.exe" => Some(r"C:\Debuggers\windbg.exe".into()), // foreign debugger: must not be guarded
            "PhoneExperienceHost.exe" => Some(r"c:\windows\system32\systray.exe".into()),
            _ => None,
        });
        assert_eq!(partial, 0b1001);
        assert!(matches_mask(partial, "StartMenuExperienceHost.exe"));
        assert!(matches_mask(partial, "startmenuexperiencehost.exe"));
        assert!(matches_mask(partial, "PHONEEXPERIENCEHOST.EXE"));
        assert!(!matches_mask(partial, "Widgets.exe"));
        assert!(!matches_mask(partial, "WidgetService.exe"));
        assert!(!matches_mask(partial, "SearchHost.exe"));
        assert!(!matches_mask(partial, "MyStartMenuExperienceHost.exe"));
        assert!(!matches_mask(0, "StartMenuExperienceHost.exe"));
    }

    #[test]
    fn transitions_install_sweep_and_disarm_cleanly() {
        assert_eq!(transition(0, 0), GuardDiff { hook: None, sweep: 0 });
        assert_eq!(transition(0, ALL_MASK), GuardDiff { hook: Some(true), sweep: ALL_MASK });
        // Incremental writes while rtaskmgr sets keys one by one: hook installs once, each new bit is swept once.
        assert_eq!(transition(0, 0b0001), GuardDiff { hook: Some(true), sweep: 0b0001 });
        assert_eq!(transition(0b0001, 0b0011), GuardDiff { hook: None, sweep: 0b0010 });
        assert_eq!(transition(0b0011, ALL_MASK), GuardDiff { hook: None, sweep: 0b1100 });
        assert_eq!(transition(ALL_MASK, ALL_MASK), GuardDiff { hook: None, sweep: 0 });
        // Turning off: unblocking some keys keeps the hook until the last one is removed, then disarms completely.
        assert_eq!(transition(ALL_MASK, 0b0001), GuardDiff { hook: None, sweep: 0 });
        assert_eq!(transition(0b0001, 0), GuardDiff { hook: Some(false), sweep: 0 });
        assert_eq!(transition(ALL_MASK, 0), GuardDiff { hook: Some(false), sweep: 0 });
    }

    #[test]
    fn window_event_filter_skips_inactive_non_windows_and_duplicate_pids() {
        assert!(should_check_window(0b0001, 0, 0, 42, 0));
        assert!(should_check_window(0b0001, 0, 0, 43, 42));
        assert!(!should_check_window(0, 0, 0, 42, 0), "inactive guard must not inspect windows");
        assert!(!should_check_window(0b0001, -4, 0, 42, 0), "non-OBJID_WINDOW event");
        assert!(!should_check_window(0b0001, 0, 1, 42, 0), "child element event");
        assert!(!should_check_window(0b0001, 0, 0, 0, 0), "pid 0");
        assert!(!should_check_window(0b0001, 0, 0, 42, 42), "consecutive window of same pid");
    }

    #[test]
    fn ifeo_watch_opens_read_only_on_windows() {
        let watch = IfeoWatch::open();
        assert!(watch.is_some(), "KEY_NOTIFY on HKLM IFEO should succeed for normal users");
    }
}
