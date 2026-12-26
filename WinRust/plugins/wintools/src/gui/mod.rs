//! The few Win32 wrappers every tool here needs: a window, native controls, a list, a tree, dialogs.
//! Rule for callers: never hold a RefCell borrow across a call here that can pump or send messages.
use crate::theme::{self, ui_font};
use std::ptr::{null, null_mut};
pub use windows_sys::Win32::{
    Foundation::*,
    UI::{Controls::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};
use windows_sys::Win32::{
    Graphics::Gdi::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::HiDpi::GetDpiForSystem,
};

/// Resource id of this tool's icon (app.rc), set once by main.
pub static ICON: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(1);

pub fn w(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

pub fn from_w(b: &[u16]) -> String {
    String::from_utf16_lossy(&b[..b.iter().position(|&c| c == 0).unwrap_or(b.len())])
}

/// Logical (96 dpi) pixels to physical.
pub fn px(v: i32) -> i32 {
    v * unsafe { GetDpiForSystem() } as i32 / 96
}

pub fn send(h: HWND, msg: u32, wp: usize, lp: isize) -> isize {
    unsafe { SendMessageW(h, msg, wp, lp) }
}

pub fn text(h: HWND) -> String {
    let n = unsafe { GetWindowTextLengthW(h) } as usize;
    let mut b = vec![0u16; n + 1];
    unsafe { GetWindowTextW(h, b.as_mut_ptr(), b.len() as i32) };
    from_w(&b)
}

pub fn set_text(h: HWND, s: &str) {
    unsafe { SetWindowTextW(h, w(s).as_ptr()) };
}

pub fn msg_box(owner: HWND, s: &str, flags: u32) -> i32 {
    unsafe { MessageBoxW(owner, w(s).as_ptr(), w("WinRust").as_ptr(), flags) }
}

pub fn info(owner: HWND, s: &str) {
    msg_box(owner, s, MB_ICONINFORMATION);
}

pub fn confirm(owner: HWND, s: &str) -> bool {
    msg_box(owner, s, MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2) == IDYES
}

pub fn os_error(owner: HWND, what: &str, code: u32) {
    info(owner, &format!("{what}: {}", std::io::Error::from_raw_os_error(code as i32)));
}

pub fn font(face: &str, pt: i32) -> HFONT {
    unsafe { CreateFontW(-px(pt * 96 / 72), 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET as u32, 0, 0, CLEARTYPE_QUALITY as u32, 0, w(face).as_ptr()) }
}

pub type Proc = unsafe extern "system" fn(HWND, u32, WPARAM, LPARAM) -> LRESULT;

/// A top-level window of `width` x `height` logical pixels; controls are made in WM_CREATE.
pub fn window(class: &str, title: &str, width: i32, height: i32, proc: Proc, style: u32, ex: u32) -> HWND {
    unsafe {
        let icc = INITCOMMONCONTROLSEX { dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32, dwICC: ICC_LISTVIEW_CLASSES | ICC_TREEVIEW_CLASSES | ICC_BAR_CLASSES };
        InitCommonControlsEx(&icc);
        let class = w(class);
        let wc = WNDCLASSW {
            lpfnWndProc: Some(proc),
            hInstance: GetModuleHandleW(null()),
            lpszClassName: class.as_ptr(),
            hIcon: LoadIconW(GetModuleHandleW(null()), ICON.load(std::sync::atomic::Ordering::Relaxed) as *const u16),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: (COLOR_BTNFACE + 1) as usize as HBRUSH,
            ..std::mem::zeroed()
        };
        RegisterClassW(&wc);
        let p = winrust_common::place::centered(px(width), px(height));
        let h = CreateWindowExW(ex, class.as_ptr(), w(title).as_ptr(), style, p.x, p.y, p.w, p.h, null_mut(), null_mut(), wc.hInstance, null());
        assert!(!h.is_null(), "window was not created");
        apply_icon(h);
        h
    }
}

/// (tool, Russian name, English name); the position + 1 is the icon resource id (app.rc).
const TOOLS: [(&str, &str, &str); 8] = [
    ("notepad", "Блокнот WinRust", "WinRust Notepad"),
    ("calc", "Калькулятор WinRust", "WinRust Calculator"),
    ("regedit", "Редактор реестра WinRust", "WinRust Registry Editor"),
    ("events", "Просмотр событий WinRust", "WinRust Event Viewer"),
    ("devices", "Диспетчер устройств WinRust", "WinRust Device Manager"),
    ("disks", "Управление дисками WinRust", "WinRust Disk Management"),
    ("player", "Плеер WinRust", "WinRust Player"),
    ("notify", "Уведомления WinRust", "WinRust Notifications"),
];

/// Sets a text property of a window's property store (PKEY_AppUserModel_* ids: 3 icon, 4 name, 5 app id).
unsafe fn set_prop(store: &windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore, pid: u32, text: &str) {
    let key = windows::Win32::Foundation::PROPERTYKEY { fmtid: windows::core::GUID::from_u128(0x9F4C2855_9F79_4B39_A8D0_E1D42DE1D5F3), pid };
    let pv = windows::Win32::System::Com::StructuredStorage::PROPVARIANT::from(text);
    let _ = unsafe { store.SetValue(&key, &pv) };
}

fn store(h: HWND) -> Option<windows::Win32::UI::Shell::PropertiesSystem::IPropertyStore> {
    use windows::Win32::{Foundation::HWND as WHWND, UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow}};
    unsafe { SHGetPropertyStoreForWindow::<IPropertyStore>(WHWND(h)).ok() }
}

/// The taskbar shows this window as its own app (AppUserModelID, name, icon), not as wintools.exe.
fn set_identity(h: HWND) {
    let id = ICON.load(std::sync::atomic::Ordering::Relaxed);
    let Some(&(tool, ru, en)) = TOOLS.get(id.wrapping_sub(1)) else { return };
    let name = winrust_common::tables::extra(en, winrust_common::t!(ru, en));
    if let Some(s) = store(h) {
        unsafe {
            set_prop(&s, 5, &format!("WinRust.{tool}"));
            set_prop(&s, 4, name);
            let _ = s.Commit();
        }
    }
}

/// PKEY_AppUserModel_RelaunchIconResource: the tool's own icon for the taskbar, also after a style change.
fn set_relaunch_icon(h: HWND, id: u16) {
    let Some(exe) = std::env::current_exe().ok() else { return };
    if let Some(s) = store(h) {
        unsafe {
            set_prop(&s, 3, &format!("{},-{}", exe.display(), winrust_common::icons::resource(id)));
            let _ = s.Commit();
        }
    }
}

/// The tool's icon in the current style (at creation and on a style change).
pub fn apply_icon(h: HWND) {
    let id = ICON.load(std::sync::atomic::Ordering::Relaxed) as u16;
    winrust_common::icons::apply(h, id);
    set_relaunch_icon(h, id);
}

/// Added to the virtual key of a Ctrl+Shift shortcut in `keys`.
pub const SHIFT: u16 = 0x100;

/// Shows the window and pumps messages. `keys`: (Ctrl held, virtual key, command id) sent to the window as WM_COMMAND.
pub fn run(main: HWND, keys: &[(bool, u16, usize)]) {
    set_identity(main);
    theme::attach(main);
    crate::anim::open(main);
    unsafe {
        ShowWindow(main, SW_SHOW);
        let mut m: MSG = std::mem::zeroed();
        while winrust_common::msg::next(&mut m) {
            let ctrl = GetKeyState(VK_CONTROL as i32) < 0 && GetKeyState(VK_MENU as i32) >= 0; // AltGr is Ctrl+Alt: it types letters
            if m.message == WM_KEYDOWN && GetAncestor(m.hwnd, GA_ROOT) == main {
                // Ctrl+Shift+letter or Tab is a shortcut of its own; a digit or a sign needs Shift in some layouts
                let shift = ctrl && GetKeyState(VK_SHIFT as i32) < 0 && (m.wParam == VK_TAB as usize || (0x41..=0x5A).contains(&m.wParam));
                let key = m.wParam | if shift { SHIFT as usize } else { 0 };
                if let Some(k) = keys.iter().find(|k| k.0 == ctrl && k.1 as usize == key) {
                    send(main, WM_COMMAND, k.2, 0);
                    continue;
                }
            }
            if m.message == WM_KEYDOWN && m.wParam == VK_TAB as usize && !ctrl && controls::next_control(main, m.hwnd) {
                continue;
            }
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    }
}

pub fn ctl(parent: HWND, class: &str, label: &str, style: u32, ex: u32, id: usize) -> HWND {
    unsafe {
        let h = CreateWindowExW(ex, w(class).as_ptr(), w(label).as_ptr(), WS_CHILD | WS_VISIBLE | style, 0, 0, 0, 0, parent, id as HMENU, GetModuleHandleW(null()), null());
        send(h, WM_SETFONT, ui_font() as usize, 1);
        h
    }
}

pub fn place(h: HWND, x: i32, y: i32, cx: i32, cy: i32) {
    unsafe { MoveWindow(h, x, y, cx.max(0), cy.max(0), 1) };
}

pub fn client(h: HWND) -> (i32, i32) {
    let mut r: RECT = unsafe { std::mem::zeroed() };
    unsafe { GetClientRect(h, &mut r) };
    (r.right, r.bottom)
}

pub type Item<'a> = (usize, &'a str); // command id and label; id 0 = separator

pub fn menu(h: HWND, items: &[(&str, &[Item])]) {
    theme::hook(h);
    unsafe {
        let bar = CreateMenu();
        for (title, sub) in items {
            let m = CreatePopupMenu();
            for &(id, label) in *sub {
                let kind = MF_OWNERDRAW | if id == 0 { MF_SEPARATOR } else { 0 };
                AppendMenuW(m, kind, id, theme::add_menu_label(label) as *const u16);
            }
            AppendMenuW(bar, MF_POPUP | MF_OWNERDRAW, m as usize, theme::add_menu_label(title) as *const u16);
        }
        SetMenu(h, bar);
    }
}

/// A right-click menu at `pt` (screen) made of commands of the window's menu bar, with the labels they have there; 0 = separator.
/// Returns the chosen command, or 0.
pub fn popup(h: HWND, ids: &[usize], pt: POINT) -> usize {
    unsafe {
        let m = CreatePopupMenu();
        for &id in ids {
            if id == 0 {
                AppendMenuW(m, MF_OWNERDRAW | MF_SEPARATOR, 0, usize::MAX as *const u16); // no such label: theme draws a line
                continue;
            }
            let mut it: MENUITEMINFOW = std::mem::zeroed();
            it.cbSize = size_of::<MENUITEMINFOW>() as u32;
            it.fMask = MIIM_DATA;
            GetMenuItemInfoW(GetMenu(h), id as u32, 0, &mut it);
            AppendMenuW(m, MF_OWNERDRAW, id, it.dwItemData as *const u16);
        }
        theme::menu_bg(m);
        let cmd = TrackPopupMenu(m, TPM_RETURNCMD | TPM_RIGHTBUTTON, pt.x, pt.y, 0, h, null());
        DestroyMenu(m);
        cmd as usize
    }
}


mod controls;
mod dialogs;

pub use controls::*;
pub use dialogs::*;

pub const MAIN: u32 = WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN;

/// How theme paints a push button.
pub const KIND_TAB: usize = 1;
pub const KIND_FLAT: usize = 2;
pub const KIND_FLAT_STRIP: usize = 3; // flat, on the darker tab strip
pub const KIND_ACCENT: usize = 4;

pub fn set_kind(button: HWND, kind: usize) {
    unsafe { SetPropW(button, w("wr-kind").as_ptr(), kind as HANDLE) };
}

/// Restarts this tool as administrator and closes the current window.
pub fn elevate(main: HWND, tool: &str) {
    let Ok(exe) = std::env::current_exe() else { return };
    let (verb, exe, tool) = (w("runas"), w(&exe.display().to_string()), w(tool));
    let code = unsafe { windows_sys::Win32::UI::Shell::ShellExecuteW(main, verb.as_ptr(), exe.as_ptr(), tool.as_ptr(), null(), SW_SHOW) };
    if code as isize > 32 {
        unsafe { DestroyWindow(main) };
    }
}
