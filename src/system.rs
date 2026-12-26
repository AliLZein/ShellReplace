use std::{ptr::{null, null_mut}, sync::OnceLock};
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use windows::Win32::{Media::Audio::{Endpoints::IAudioEndpointVolume, *}, System::Com::*};
use windows_sys::Win32::{Foundation::*, System::LibraryLoader::GetModuleHandleW, UI::Input::KeyboardAndMouse::*, UI::Shell::*, UI::WindowsAndMessaging::*};

fn endpoint() -> Option<IAudioEndpointVolume> {
    unsafe {
        let all: IMMDeviceEnumerator = CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL).ok()?;
        all.GetDefaultAudioEndpoint(eRender, eConsole).ok()?.Activate(CLSCTX_ALL, None).ok()
    }
}
pub fn volume() -> f32 {
    endpoint().and_then(|e| unsafe { e.GetMasterVolumeLevelScalar().ok() }).unwrap_or(0.0)
}
pub fn set_volume(level: f32) {
    if let Some(e) = endpoint() {
        unsafe { let _ = e.SetMasterVolumeLevelScalar(level, std::ptr::null()); }
    }
}

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

/// Returns the taskbar's setting from before we touched it.
pub fn taskbar_state() -> u32 {
    unsafe {
        let mut data: APPBARDATA = std::mem::zeroed();
        data.cbSize = std::mem::size_of::<APPBARDATA>() as u32;
        SHAppBarMessage(ABM_GETSTATE, &mut data) as u32
    }
}
pub fn taskbar_setting(state: u32) {
    unsafe {
        let mut data: APPBARDATA = std::mem::zeroed();
        data.cbSize = std::mem::size_of::<APPBARDATA>() as u32;
        data.lParam = state as _;
        SHAppBarMessage(ABM_SETSTATE, &mut data);
    }
}
fn saved_taskbar() -> std::path::PathBuf {
    std::path::Path::new(&std::env::var("APPDATA").unwrap_or_default()).join("topbar_taskbar.txt")
}
/// The user's own setting: the one saved before a crash or forced close, if there is one.
pub fn remember_taskbar() -> u32 {
    if let Some(state) = std::fs::read_to_string(saved_taskbar()).ok().and_then(|t| t.trim().parse().ok()) {
        return state;
    }
    let state = taskbar_state();
    let _ = std::fs::write(saved_taskbar(), state.to_string());
    state
}
pub fn forget_taskbar() {
    let _ = std::fs::remove_file(saved_taskbar());
}

pub fn restore_shell() {
    if let Some(state) = std::fs::read_to_string(saved_taskbar())
        .ok()
        .and_then(|text| text.trim().parse().ok())
    {
        taskbar_setting(state);
    }
    show_taskbar(true);
    forget_taskbar();
}

pub fn show_taskbar(show: bool) {
    for class in ["Shell_TrayWnd", "Shell_SecondaryTrayWnd"] {
        unsafe {
            let bar = FindWindowW(wide(class).as_ptr(), null());
            if bar.is_null() {
                continue;
            }
            // Never hide our own fallback tray message window when explorer.exe is off.
            let mut pid = 0u32;
            GetWindowThreadProcessId(bar, &mut pid);
            if pid == std::process::id() {
                continue;
            }
            if (IsWindowVisible(bar) != 0) != show {
                ShowWindow(bar, if show { SW_SHOW } else { SW_HIDE });
            }
        }
    }
}
pub fn find(title: &str) -> HWND {
    unsafe { FindWindowW(null(), wide(title).as_ptr()) }
}

static ON_WIN: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();
static ON_FILE_KEY: OnceLock<Box<dyn Fn(isize, bool) + Send + Sync>> = OnceLock::new();
static ON_CLOSE: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();
static ON_SNIP: OnceLock<Box<dyn Fn() + Send + Sync>> = OnceLock::new();
static ON_SHORTCUT: OnceLock<Box<dyn Fn(ShortcutAction) + Send + Sync>> = OnceLock::new();
static ON_ALT_TAB: OnceLock<Box<dyn Fn(AltTabAction) + Send + Sync>> = OnceLock::new();
static SHOWING: AtomicBool = AtomicBool::new(false);
static SNIP_HELD: AtomicBool = AtomicBool::new(false);
static ALT_TAB_ACTIVE: AtomicBool = AtomicBool::new(false);

#[derive(Clone, Copy, Debug)]
pub enum ShortcutAction {
    ShowDesktop,
    MinimizeAll,
    OpenExplorer,
    OpenSettings,
    OpenRun,
    OpenWinX,
    OpenQuickSettings,
    OpenNotifications,
    OpenTaskManager,
    SnapLeft,
    SnapRight,
    SnapUp,
    SnapDown,
}

#[derive(Clone, Copy, Debug)]
pub enum AltTabAction {
    StepForward,
    StepBackward,
    Commit,
    Cancel,
}

pub fn set_showing(on: bool) {
    SHOWING.store(on, SeqCst);
}
static HELD: AtomicBool = AtomicBool::new(false);
static COMBO: AtomicBool = AtomicBool::new(false);
static WIN_INJECTED: AtomicBool = AtomicBool::new(false);
static WIN_VK: std::sync::atomic::AtomicU16 = std::sync::atomic::AtomicU16::new(VK_LWIN);

unsafe fn send_keys(events: &[(u16, u16, u32)]) {
    let inputs: Vec<INPUT> = events
        .iter()
        .map(|&(vk, scan, flags)| INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: vk,
                    wScan: scan,
                    dwFlags: flags,
                    time: 0,
                    dwExtraInfo: 0,
                },
            },
        })
        .collect();
    SendInput(
        inputs.len() as u32,
        inputs.as_ptr(),
        std::mem::size_of::<INPUT>() as i32,
    );
}

unsafe extern "system" fn hook(code: i32, message: WPARAM, data: LPARAM) -> LRESULT {
    let key = &*(data as *const KBDLLHOOKSTRUCT);
    if code >= 0 && key.flags & LLKHF_INJECTED == 0 {
        let is_win = key.vkCode == VK_LWIN as u32 || key.vkCode == VK_RWIN as u32;
        let down = message as u32 == WM_KEYDOWN || message as u32 == WM_SYSKEYDOWN;
        let up = message as u32 == WM_KEYUP || message as u32 == WM_SYSKEYUP;

        // Win+L and the like can swallow the key release after Win was injected: don't stay "held" forever.
        if !is_win
            && WIN_INJECTED.load(SeqCst)
            && GetAsyncKeyState(VK_LWIN as i32) >= 0
            && GetAsyncKeyState(VK_RWIN as i32) >= 0
        {
            HELD.store(false, SeqCst);
            COMBO.store(false, SeqCst);
            WIN_INJECTED.store(false, SeqCst);
            let wvk = WIN_VK.load(SeqCst);
            send_keys(&[(wvk, 0, KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP)]);
        }
        if !down && key.vkCode == 'S' as u32 {
            SNIP_HELD.store(false, SeqCst);
        }

        // Alt+Tab custom window switcher (works without explorer.exe).
        let alt_down = GetAsyncKeyState(VK_MENU as i32) < 0;
        let ctrl_down = GetAsyncKeyState(VK_CONTROL as i32) < 0;
        let shift_down = GetAsyncKeyState(VK_SHIFT as i32) < 0;
        if (key.vkCode == VK_LMENU as u32 || key.vkCode == VK_RMENU as u32)
            && up
            && ALT_TAB_ACTIVE.swap(false, SeqCst)
        {
            if let Some(cb) = ON_ALT_TAB.get() {
                cb(AltTabAction::Commit);
            }
        } else if down && ALT_TAB_ACTIVE.load(SeqCst) && key.vkCode == VK_ESCAPE as u32 {
            ALT_TAB_ACTIVE.store(false, SeqCst);
            if let Some(cb) = ON_ALT_TAB.get() {
                cb(AltTabAction::Cancel);
            }
            return 1;
        } else if down && alt_down && !ctrl_down && !HELD.load(SeqCst) && key.vkCode == VK_TAB as u32 {
            ALT_TAB_ACTIVE.store(true, SeqCst);
            if let Some(cb) = ON_ALT_TAB.get() {
                cb(if shift_down {
                    AltTabAction::StepBackward
                } else {
                    AltTabAction::StepForward
                });
            }
            return 1;
        }

        // Ctrl+Shift+Esc launches Task Manager even when explorer.exe is off.
        if down && ctrl_down && shift_down && !alt_down && !HELD.load(SeqCst) && key.vkCode == VK_ESCAPE as u32 {
            if let Some(cb) = ON_SHORTCUT.get() {
                cb(ShortcutAction::OpenTaskManager);
                return 1;
            }
        }

        if is_win {
            // Completely swallow the real Win key so Windows' own Start menu never pops up.
            // If another key is pressed while Win is held, we intercept shell combos directly
            // or re-inject Win+key in order below.
            if down {
                if !HELD.swap(true, SeqCst) {
                    WIN_VK.store(key.vkCode as u16, SeqCst);
                    COMBO.store(false, SeqCst);
                    WIN_INJECTED.store(false, SeqCst);
                }
            } else if up {
                HELD.store(false, SeqCst);
                let was_injected = WIN_INJECTED.swap(false, SeqCst);
                let was_combo = COMBO.swap(false, SeqCst);
                if was_injected {
                    let wvk = key.vkCode as u16;
                    send_keys(&[(wvk, 0, KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP)]);
                } else if !was_combo {
                    if let Some(open) = ON_WIN.get() {
                        open();
                    }
                }
            }
            return 1;
        } else if down && HELD.load(SeqCst) && !WIN_INJECTED.load(SeqCst) {
            // Handle shell shortcuts natively so they work even when explorer.exe is turned off.
            let handled = if shift_down && !ctrl_down && !alt_down && key.vkCode == 'S' as u32 {
                if !SNIP_HELD.swap(true, SeqCst) {
                    if let Some(snip) = ON_SNIP.get() {
                        snip();
                    }
                }
                true
            } else if !shift_down && !ctrl_down && !alt_down {
                let action = match key.vkCode {
                    x if x == 'D' as u32 => Some(ShortcutAction::ShowDesktop),
                    x if x == 'M' as u32 => Some(ShortcutAction::MinimizeAll),
                    x if x == 'E' as u32 => Some(ShortcutAction::OpenExplorer),
                    x if x == 'I' as u32 => Some(ShortcutAction::OpenSettings),
                    x if x == 'R' as u32 => Some(ShortcutAction::OpenRun),
                    x if x == 'X' as u32 => Some(ShortcutAction::OpenWinX),
                    x if x == 'A' as u32 => Some(ShortcutAction::OpenQuickSettings),
                    x if x == 'N' as u32 => Some(ShortcutAction::OpenNotifications),
                    x if x == VK_LEFT as u32 => Some(ShortcutAction::SnapLeft),
                    x if x == VK_RIGHT as u32 => Some(ShortcutAction::SnapRight),
                    x if x == VK_UP as u32 => Some(ShortcutAction::SnapUp),
                    x if x == VK_DOWN as u32 => Some(ShortcutAction::SnapDown),
                    _ => None,
                };
                if let (Some(act), Some(cb)) = (action, ON_SHORTCUT.get()) {
                    cb(act);
                    true
                } else {
                    false
                }
            } else {
                false
            };

            COMBO.store(true, SeqCst);
            if handled {
                return 1;
            }
            // Otherwise replay Win DOWN followed by <key> DOWN in strict order (e.g. Win+L, Win+V, Win+Tab).
            WIN_INJECTED.store(true, SeqCst);
            let wvk = WIN_VK.load(SeqCst);
            let ext = if key.flags & LLKHF_EXTENDED != 0 {
                KEYEVENTF_EXTENDEDKEY
            } else {
                0
            };
            send_keys(&[
                (wvk, 0, KEYEVENTF_EXTENDEDKEY),
                (key.vkCode as u16, key.scanCode as u16, ext),
            ]);
            return 1;
        } else if down && SHOWING.load(SeqCst) && (key.vkCode == VK_ESCAPE as u32 || key.vkCode == VK_SPACE as u32) {
            if let Some(close) = ON_CLOSE.get() {
                SHOWING.store(false, SeqCst);
                close();
                return 1;
            }
        } else if down
            && !HELD.load(SeqCst)
            && key.vkCode == 'S' as u32
            && GetAsyncKeyState(VK_CONTROL as i32) < 0
            && GetAsyncKeyState(VK_SHIFT as i32) < 0
            && GetAsyncKeyState(VK_MENU as i32) >= 0
        {
            if !SNIP_HELD.swap(true, SeqCst) {
                if let Some(snip) = ON_SNIP.get() {
                    snip();
                }
            }
            return 1;
        } else if down && !HELD.load(SeqCst) && (key.vkCode == VK_SPACE as u32 || key.vkCode == 'F' as u32)
            && GetAsyncKeyState(VK_CONTROL as i32) >= 0 && GetAsyncKeyState(VK_MENU as i32) >= 0
        {
            if let (Some(window), Some(act)) = (file_list(), ON_FILE_KEY.get()) {
                act(window, key.vkCode == 'F' as u32);
                return 1;
            }
        } else if down {
            COMBO.store(true, SeqCst);
        }
    }
    CallNextHookEx(null_mut(), code, message, data)
}

/// The Explorer window, but only while its file list has the keyboard (not while typing a name).
unsafe fn file_list() -> Option<isize> {
    let class = |window: HWND| {
        let mut name = [0u16; 64];
        let n = GetClassNameW(window, name.as_mut_ptr(), 64);
        String::from_utf16_lossy(&name[..n.max(0) as usize])
    };
    let front = GetForegroundWindow();
    if class(front) != "CabinetWClass" {
        return None;
    }
    let mut info: GUITHREADINFO = std::mem::zeroed();
    info.cbSize = std::mem::size_of::<GUITHREADINFO>() as u32;
    GetGUIThreadInfo(GetWindowThreadProcessId(front, std::ptr::null_mut()), &mut info);
    (class(info.hwndFocus) == "DirectUIHWND").then_some(front as isize)
}

/// (left mouse button down, Ctrl down)
pub fn held() -> (bool, bool) {
    unsafe { (GetAsyncKeyState(VK_LBUTTON as i32) < 0, GetAsyncKeyState(VK_CONTROL as i32) < 0) }
}
/// The Explorer window, if its file list is in use.
pub fn explorer() -> Option<isize> {
    unsafe { file_list() }
}
pub fn on_file_key(action: impl Fn(isize, bool) + Send + Sync + 'static) {
    let _ = ON_FILE_KEY.set(Box::new(action));
}
pub fn on_close_key(action: impl Fn() + Send + Sync + 'static) {
    let _ = ON_CLOSE.set(Box::new(action));
}

/// Runs `action` when Ctrl+Shift+S (or Win+Shift+S) is pressed.
pub fn on_snip_key(action: impl Fn() + Send + Sync + 'static) {
    let _ = ON_SNIP.set(Box::new(action));
}

pub fn on_shortcut(action: impl Fn(ShortcutAction) + Send + Sync + 'static) {
    let _ = ON_SHORTCUT.set(Box::new(action));
}

pub fn on_alt_tab(action: impl Fn(AltTabAction) + Send + Sync + 'static) {
    let _ = ON_ALT_TAB.set(Box::new(action));
}

/// Runs `action` when the Windows key is tapped on its own.
pub fn on_windows_key(action: impl Fn() + Send + Sync + 'static) {
    let _ = ON_WIN.set(Box::new(action));
    unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook), GetModuleHandleW(null()), 0) };
}
