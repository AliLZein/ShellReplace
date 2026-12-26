//! Paints every window in the style picked in the bar's menu (common::style), live. One subclass per top-level window,
//! so the tools themselves know nothing about colours. Message boxes and file dialogs are Windows' own and stay so.
use crate::gui::*;
use std::cell::{Cell, RefCell};
use std::ptr::{null, null_mut};
use windows_sys::Win32::{
    Graphics::{Dwm::DwmSetWindowAttribute, Gdi::*},
    System::Threading::GetCurrentThreadId,
    UI::Shell::{DefSubclassProc, SetWindowSubclass},
};
use winrust_common::style::{self, Style, pal};

thread_local! {
    static BG: Cell<(u32, isize)> = const { Cell::new((0, 0)) };
    static FONT: Cell<isize> = const { Cell::new(0) };
    pub(super) static MENU: RefCell<Vec<(String, bool)>> = const { RefCell::new(Vec::new()) }; // (label, checkmark gutter) of owner-drawn menu items
}

/// The interface face of the current style (for hand-painted text drawn with draw::Font).
pub fn ui_face() -> &'static str {
    face(style::style())
}

/// The interface font of the current style.
pub fn ui_font() -> HFONT {
    FONT.with(|f| {
        if f.get() == 0 {
            f.set(font(face(style::style()), 9) as isize);
        }
        f.get() as HFONT
    })
}

fn face(s: Style) -> &'static str {
    match s {
        Style::Terminal => "Consolas",
        Style::Win98 => "Tahoma",
        _ => "Segoe UI",
    }
}

/// One brush for the colour in use. Menus keep the handle, so it is replaced only when the colour changes:
/// the old one is not deleted (a handful per style switch), another window may still paint with it.
fn brush() -> HBRUSH {
    let colour = pal().bg;
    let (made_for, brush) = BG.get();
    if brush != 0 && made_for == colour {
        return brush as HBRUSH;
    }
    let brush = unsafe { CreateSolidBrush(colour) };
    BG.set((colour, brush as isize));
    brush
}

/// The darker band behind notepad's tabs; the title bar takes it too.
/// Whether a tab this wide has its closing cross: a narrow one would be little else, so there only the current one has it.
pub fn tab_cross(width: i32, active: bool) -> bool {
    active || width >= px(70)
}

pub fn strip() -> u32 {
    let p = pal();
    crate::anim::mix(p.bg, 0, if style::style().light() { 0.06 } else { 0.3 })
}

/// Popup menus opened by hand get the window colour behind their items.
pub fn menu_bg(m: HMENU) {
    let mut mi: MENUINFO = unsafe { std::mem::zeroed() };
    mi.cbSize = size_of::<MENUINFO>() as u32;
    mi.fMask = MIM_BACKGROUND | MIM_APPLYTOSUBMENUS;
    mi.hbrBack = brush();
    unsafe { SetMenuInfo(m, &mi) };
}

pub(super) fn fill(dc: HDC, r: &RECT, colour: u32) {
    unsafe {
        let b = CreateSolidBrush(colour);
        FillRect(dc, r, b);
        DeleteObject(b);
    }
}

pub(super) fn label(dc: HDC, s: &str, r: RECT, colour: u32, format: u32) {
    unsafe {
        SetBkMode(dc, TRANSPARENT as i32);
        winrust_common::dwrite::draw_text(dc, s, r, colour, format | DT_SINGLELINE | DT_VCENTER);
    }
}

/// Call once the controls exist.
pub fn attach(main: HWND) {
    hook(main);
    apply(main);
}

/// Before a menu is set: Windows measures its items right away.
pub fn hook(main: HWND) {
    unsafe { SetWindowSubclass(main, Some(window_proc), 1, 0) };
}

pub fn add_menu_label(s: &str) -> usize {
    MENU.with_borrow_mut(|m| {
        m.push((s.to_string(), false));
        m.len() - 1
    })
}

pub fn mark_checkable_menu(menu: HMENU) {
    if menu.is_null() {
        return;
    }
    let count = unsafe { GetMenuItemCount(menu) }.max(0) as u32;
    for i in 0..count {
        let mut info: MENUITEMINFOW = unsafe { std::mem::zeroed() };
        info.cbSize = size_of::<MENUITEMINFOW>() as u32;
        info.fMask = MIIM_DATA;
        if unsafe { GetMenuItemInfoW(menu, i, 1, &mut info) } != 0 {
            MENU.with_borrow_mut(|m| {
                if let Some(entry) = m.get_mut(info.dwItemData) {
                    entry.1 = true;
                }
            });
        }
    }
}

/// RichEdit takes its colours through messages of its own.
pub fn colour(edit: HWND) {
    send(edit, crate::richedit::EM_SETBKGNDCOLOR, 0, pal().bg as isize);
    text_colour(edit, pal().text);
}

/// Recolours the text of a RichEdit; that alone does not make it "modified".
pub fn text_colour(edit: HWND, colour: u32) {
    use crate::richedit::*;
    let mut f: CHARFORMATW = unsafe { std::mem::zeroed() };
    f.cbSize = size_of::<CHARFORMATW>() as u32;
    f.dwMask = CFM_COLOR;
    f.crTextColor = colour;
    let dirty = send(edit, EM_GETMODIFY, 0, 0);
    for scope in [SCF_DEFAULT, SCF_ALL] {
        send(edit, EM_SETCHARFORMAT, scope as usize, &f as *const _ as isize);
    }
    send(edit, EM_SETMODIFY, dirty as usize, 0);
}

unsafe extern "system" fn style_child(h: HWND, _: LPARAM) -> i32 {
    let p = pal();
    let mut name = [0u16; 64];
    unsafe { GetClassNameW(h, name.as_mut_ptr(), 64) };
    let class = from_w(&name).to_ascii_lowercase();
    let theme = match (class.as_str(), style::style().light()) {
        ("edit" | "combobox", false) => "DarkMode_CFD",
        (_, false) => "DarkMode_Explorer",
        _ => "Explorer",
    };
    // a box of several lines has a scroll bar, which stays white in DarkMode_CFD
    let many = class == "edit" && unsafe { GetWindowLongW(h, GWL_STYLE) } & ES_MULTILINE != 0;
    let theme = if many && theme == "DarkMode_CFD" { "DarkMode_Explorer" } else { theme };
    unsafe { SetWindowTheme(h, w(theme).as_ptr(), null()) };
    if many || class == "listbox" {
        unsafe { SetWindowSubclass(h, Some(edge_proc), 2, 0) };
    }
    match class.as_str() {
        "richedit50w" => colour(h),
        "syslistview32" => {
            send(h, LVM_SETBKCOLOR, 0, p.bg as isize);
            send(h, LVM_SETTEXTBKCOLOR, 0, p.bg as isize);
            send(h, LVM_SETTEXTCOLOR, 0, p.text as isize);
            unsafe { SetWindowSubclass(h, Some(header_proc), 2, 0) };
        }
        "systreeview32" => {
            send(h, TVM_SETBKCOLOR, 0, p.bg as isize);
            send(h, TVM_SETTEXTCOLOR, 0, p.text as isize);
        }
        _ => {}
    }
    1
}

struct Fonts {
    old: isize,
    new: isize,
}

unsafe extern "system" fn swap_font(h: HWND, lp: LPARAM) -> i32 {
    let f = unsafe { &*(lp as *const Fonts) };
    if send(h, WM_GETFONT, 0, 0) == f.old {
        send(h, WM_SETFONT, f.new as usize, 1);
    }
    1
}

/// (Re)colours the window, its title bar, menu and controls.
fn apply(main: HWND) {
    let p = pal();
    let dark = !style::style().light() as i32;
    unsafe {
        // 20 dark title bar, 35 caption colour, 36 caption text (the last two are Windows 11 only, ignored elsewhere)
        let caption = if GetPropW(main, w("wr-strip").as_ptr()).is_null() { p.bg } else { strip() };
        for (attr, value) in [(20, dark as u32), (35, caption), (36, p.text)] {
            DwmSetWindowAttribute(main, attr, (&value as *const u32).cast(), 4);
        }
        EnumChildWindows(main, Some(style_child), 0);
        let bar = GetMenu(main);
        if !bar.is_null() {
            let mut mi: MENUINFO = std::mem::zeroed();
            mi.cbSize = size_of::<MENUINFO>() as u32;
            mi.fMask = MIM_BACKGROUND | MIM_APPLYTOSUBMENUS;
            mi.hbrBack = brush();
            SetMenuInfo(bar, &mi);
            DrawMenuBar(main);
        }
        RedrawWindow(main, null(), null_mut(), RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN | RDW_FRAME);
    }
}

/// Takes the look saved for the tools. Notifications belong to the bar and keep its look.
pub fn load() {
    let tool = crate::TOOLS.get(ICON.load(std::sync::atomic::Ordering::Relaxed).wrapping_sub(1));
    if tool != Some(&"notify") {
        style::set_own_style(style::tools_style());
    }
}

fn restyle(main: HWND) {
    load();
    style::reload();
    let old = FONT.get();
    if old != 0 {
        FONT.set(0);
        let f = Fonts { old, new: ui_font() as isize };
        unsafe {
            EnumChildWindows(main, Some(swap_font), &f as *const Fonts as isize);
            DeleteObject(old as HFONT);
        }
    }
    apply(main);
    crate::gui::apply_icon(main);
}

unsafe extern "system" fn post_restyle(h: HWND, _: LPARAM) -> i32 {
    unsafe { PostMessageW(h, style::msg(), 0, 0) };
    1
}

mod paint;
use paint::{draw_button, draw_menu, edge_proc, header_proc, measure_menu};

unsafe extern "system" fn window_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM, _: usize, _: usize) -> LRESULT {
    if msg == style::msg() {
        restyle(h);
        return 0;
    }
    // Windows' light or dark mode changed: only the first window asked sees it, so that one tells the rest, itself too
    if (msg == WM_THEMECHANGED || (msg == WM_SETTINGCHANGE && wp == 0)) && style::refresh_windows_look() {
        unsafe { EnumThreadWindows(GetCurrentThreadId(), Some(post_restyle), 0) };
    }
    unsafe {
        match msg {
            WM_ERASEBKGND => {
                let mut r: RECT = std::mem::zeroed();
                GetClientRect(h, &mut r);
                FillRect(wp as HDC, &r, brush());
                return 1;
            }
            WM_CTLCOLOREDIT | WM_CTLCOLORSTATIC | WM_CTLCOLORLISTBOX | WM_CTLCOLORBTN => {
                SetTextColor(wp as HDC, pal().text);
                SetBkColor(wp as HDC, pal().bg);
                return brush() as LRESULT;
            }
            WM_MEASUREITEM if (*(lp as *const MEASUREITEMSTRUCT)).CtlType == ODT_MENU => {
                measure_menu(h, &mut *(lp as *mut MEASUREITEMSTRUCT));
                return 1;
            }
            WM_DRAWITEM if (*(lp as *const DRAWITEMSTRUCT)).CtlType == ODT_MENU => {
                draw_menu(&*(lp as *const DRAWITEMSTRUCT));
                return 1;
            }
            WM_NOTIFY if (*(lp as *const NMHDR)).code == NM_CUSTOMDRAW => {
                if let Some(r) = draw_button(&*(lp as *const NMCUSTOMDRAW)) {
                    return r;
                }
            }
            _ => {}
        }
        DefSubclassProc(h, msg, wp, lp)
    }
}
