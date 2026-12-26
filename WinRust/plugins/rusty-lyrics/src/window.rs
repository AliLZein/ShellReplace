//! The settings window: `rusty-lyrics.exe --settings`, a program of its own beside the one with the lyrics. The two share nothing
//! but the file: what is picked here goes there, and what changes there shows here.
use crate::bar::{self, Area};
use crate::popup::{self, Row};
use crate::saved;
use crate::settings::{self, Settings};
use page::{Item, WIDE, What, layout};
use std::cell::RefCell;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows_sys::Win32::Graphics::Dwm::{DWMWA_CAPTION_COLOR, DWMWA_TEXT_COLOR, DWMWA_USE_IMMERSIVE_DARK_MODE, DwmSetWindowAttribute};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::HiDpi::{AdjustWindowRectExForDpi, GetDpiForWindow};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::w;
use winrust_common::{fg, launch, msg, place, style};

mod page; // what is in the window, and how it looks

const CLASS: *const u16 = w!("rusty-lyrics-settings");
const STYLE: u32 = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX;
const LOOK: usize = 1; // timer: has the file changed?
const WM_MOUSELEAVE: u32 = 0x02A3;

struct Win {
    hwnd: HWND,
    dpi: i32,
    set: Settings,
    items: Vec<Item>,
    hot: Option<usize>,
    down: Option<usize>,
    focus: Option<usize>, // shown once a key was used
}

thread_local!(static WIN: RefCell<Option<Win>> = const { RefCell::new(None) });

fn win<R: Default>(f: impl FnOnce(&mut Win) -> R) -> R {
    WIN.with(|w| w.try_borrow_mut().ok().and_then(|mut w| w.as_mut().map(f)).unwrap_or_default())
}

impl Win {
    fn px(&self, v: i32) -> i32 {
        v * self.dpi / 96
    }

    fn area(&self, a: Area) -> Area {
        let (x, y) = (self.px(a.x), self.px(a.y));
        Area { x, y, w: self.px(a.x + a.w) - x, h: self.px(a.y + a.h) - y }
    }

    fn redraw(&self) {
        unsafe { InvalidateRect(self.hwnd, null(), 0) };
    }

    /// What the file says now.
    fn look(&mut self) {
        if let Some(set) = Settings::read().filter(|s| *s != self.set) {
            (self.set, self.items) = (set, layout(&set).0);
            self.redraw();
        }
    }

    fn at(&self, lp: LPARAM) -> Option<usize> {
        let (x, y) = (lp as i16 as i32 * 96 / self.dpi, (lp >> 16) as i16 as i32 * 96 / self.dpi);
        self.items.iter().position(|i| i.is_control() && i.at.has(x, y))
    }

    fn paint(&self, to: HDC) {
        let mut r = RECT::default();
        unsafe { GetClientRect(self.hwnd, &mut r) };
        if let Some(c) = self.picture(r.right, r.bottom) { c.copy(to); }
    }

    fn step(&mut self, down: bool) {
        self.focus = popup::step(self.items.len(), self.focus, down, |i| self.items[i].is_control());
        self.redraw();
    }

    /// The part of the window to act on, if this message says so.
    fn message(&mut self, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<usize> {
        match msg {
            WM_TIMER => self.look(),
            WM_MOUSEMOVE => {
                let hot = self.at(lp);
                if hot != self.hot {
                    self.hot = hot;
                    self.redraw();
                    unsafe { TrackMouseEvent(&mut TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: self.hwnd, dwHoverTime: 0 }) };
                }
            }
            WM_MOUSELEAVE => {
                self.hot = None;
                self.redraw();
            }
            WM_LBUTTONDOWN => {
                self.down = self.at(lp);
                if self.focus.take().is_some() { self.redraw(); }
            }
            WM_LBUTTONUP => return self.down.take().filter(|&i| self.at(lp) == Some(i)),
            WM_KEYDOWN => match wp as u16 {
                VK_ESCAPE => unsafe { _ = PostMessageW(self.hwnd, WM_CLOSE, 0, 0) },
                VK_TAB => self.step(unsafe { GetKeyState(VK_SHIFT as i32) } >= 0),
                VK_DOWN | VK_UP => self.step(wp as u16 == VK_DOWN),
                VK_SPACE | VK_RETURN => return self.focus,
                _ => {}
            },
            _ => {}
        }
        None
    }

    /// What a click on this part does. It may wait for the user, so nothing of the window is held meanwhile.
    fn act(&self, i: usize) -> Act {
        match &self.items[i].what {
            What::Set(o) if o.picks.is_empty() => Act::Set(o.key, o.other().into()),
            What::Set(o) => {
                let a = self.area(self.items[i].control());
                let mut at = POINT { x: a.x, y: a.y };
                unsafe { ClientToScreen(self.hwnd, &mut at) };
                let rows = o.picks.iter().enumerate().map(|(n, p)| Row { text: p.name.clone(), id: n + 1, on: p.on, ..Default::default() }).collect();
                Act::Choose(o.key, o.picks.iter().map(|p| p.word.clone()).collect(), rows, Area { x: at.x, y: at.y, ..a }, self.dpi)
            }
            What::File => Act::File,
            What::Restore => Act::Restore,
            _ => Act::None,
        }
    }
}

#[derive(Default)]
enum Act {
    #[default]
    None,
    Set(&'static str, String),
    Choose(&'static str, Vec<String>, Vec<Row>, Area, i32),
    File,
    Restore,
}

fn open_file() {
    if let Some(file) = settings::file() { launch::executable_args("notepad.exe".as_ref(), &[&file.to_string_lossy()]); }
}

fn act(what: Act) {
    let show = win(|w| w.set.show);
    match what {
        Act::None => return,
        Act::Set(key, word) => {
            saved(settings::set(show, key, &word));
            // off ended the program with the lyrics. One that still runs lets this one go again.
            if (key, word.as_str()) == ("show", "on") && let Ok(exe) = std::env::current_exe() { launch::executable_args(&exe, &[]); }
        }
        Act::Choose(key, words, rows, of, dpi) => if let Some(n) = popup::ask(rows, of, dpi, true) { saved(settings::set(show, key, &words[n - 1])); },
        Act::File => open_file(),
        Act::Restore => saved(settings::restore(show)),
    }
    win(Win::look);
}

/// The title bar in the colours of the rest.
unsafe fn frame(hwnd: HWND) {
    let set = |what: i32, v: u32| unsafe { DwmSetWindowAttribute(hwnd, what as u32, (&raw const v).cast(), 4) };
    set(DWMWA_USE_IMMERSIVE_DARK_MODE, u32::from(!style::style().light()));
    set(DWMWA_CAPTION_COLOR, style::pal().bg);
    set(DWMWA_TEXT_COLOR, style::pal().text);
}

/// The scale and the size of the window on its monitor. Where it would be too high at the monitor's own scale, it is smaller.
unsafe fn size(hwnd: HWND, high: i32) -> (i32, i32, i32) {
    unsafe {
        let real = GetDpiForWindow(hwnd) as i32;
        let mut border = RECT::default();
        AdjustWindowRectExForDpi(&mut border, STYLE, 0, 0, real as u32);
        let work = bar::monitor(MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST)).1;
        let room = work.h * 9 / 10 - (border.bottom - border.top);
        let dpi = real.min(room * 96 / high).max(48);
        (dpi, WIDE * dpi / 96 + border.right - border.left, high * dpi / 96 + border.bottom - border.top)
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        match msg {
            WM_PAINT => {
                let mut ps = PAINTSTRUCT::default();
                let dc = BeginPaint(hwnd, &mut ps);
                win(|w| w.paint(dc));
                EndPaint(hwnd, &ps);
            }
            WM_ERASEBKGND => return 1,
            WM_DESTROY => PostQuitMessage(0),
            WM_DPICHANGED => {
                let to = *(lp as *const RECT);
                let high = win(|w| layout(&w.set).1);
                let (dpi, w, h) = size(hwnd, high);
                win(|w| w.dpi = dpi);
                SetWindowPos(hwnd, null_mut(), to.left, to.top, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
                InvalidateRect(hwnd, null(), 0);
            }
            // the click that closes an open list does nothing else
            WM_LBUTTONDOWN if popup::is_here() => {}
            WM_TIMER | WM_MOUSEMOVE | WM_MOUSELEAVE | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_KEYDOWN => {
                if let Some(i) = win(|w| w.message(msg, wp, lp)) { act(win(|w| w.act(i))); }
            }
            _ if msg != 0 && msg == style::msg() => {
                style::reload();
                frame(hwnd);
                win(|w| (w.items, _) = layout(&w.set)); // the language may be another one, too
                InvalidateRect(hwnd, null(), 0);
            }
            _ => return DefWindowProcW(hwnd, msg, wp, lp),
        }
    }
    0
}

/// Opens the window, or brings the one that is open to the front, and returns when it is closed.
pub fn run() {
    unsafe {
        let open = FindWindowW(CLASS, null());
        if !open.is_null() {
            if IsIconic(open) != 0 { ShowWindow(open, SW_RESTORE); }
            SetForegroundWindow(open);
            return;
        }
        let Some(set) = Settings::read() else { return open_file() }; // saved in another encoding, for example: there the user can mend it
        let instance = GetModuleHandleW(null());
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hInstance: instance, hIcon: LoadIconW(instance, 1 as _), hCursor: LoadCursorW(null_mut(), IDC_ARROW), lpszClassName: CLASS, ..std::mem::zeroed() });
        let (items, high) = layout(&set);
        let title: Vec<u16> = format!("Rusty lyrics {}\0", env!("CARGO_PKG_VERSION")).encode_utf16().collect();
        let first = place::centered(WIDE, high);
        let hwnd = CreateWindowExW(0, CLASS, title.as_ptr(), STYLE, first.x, first.y, first.w, first.h, null_mut(), null_mut(), instance, null());
        if hwnd.is_null() { return; }
        let (dpi, w, h) = size(hwnd, high);
        WIN.set(Some(Win { hwnd, dpi, set, items, hot: None, down: None, focus: None }));
        let at = place::centered(w, h);
        SetWindowPos(hwnd, null_mut(), at.x, at.y, w, h, SWP_NOZORDER | SWP_NOACTIVATE);
        frame(hwnd);
        SetTimer(hwnd, LOOK, 400, None);
        ShowWindow(hwnd, SW_SHOW);
        fg::force(hwnd);
        let mut m = MSG::default();
        while msg::next(&mut m) { DispatchMessageW(&m); }
    }
}
