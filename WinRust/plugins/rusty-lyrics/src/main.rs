//! Rusty lyrics: two lines of synced Spotify lyrics on the WinRust bar, and more of them while the mouse is there.
//! Its windows are its own, over the bar: neither the bar nor View Bar Spotify beside the text has to do anything for it.
//!   rusty-lyrics.exe                 runs if the settings say so (they say no until someone switches it on)
//!   rusty-lyrics.exe --show on|off   switches it on or off
//!   rusty-lyrics.exe --settings      opens the settings window, a process of its own
#![windows_subsystem = "windows"]
#[macro_use]
extern crate winrust_common;

mod anim;
mod app;
mod bar;
mod card;
mod draw;
mod lyrics;
mod menu;
mod options;
mod player;
mod popup;
mod settings;
mod strip;
mod tray;
mod view;
mod window;

use app::{App, FRAME, TICK, TICK_MS, WATCH, WATCH_MS};
use menu::Picked;
use settings::Click;
use std::cell::RefCell;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError, HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
use windows_sys::Win32::System::Diagnostics::Debug::MessageBeep;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::CreateMutexW;
use windows_sys::Win32::UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetProcessDpiAwarenessContext};
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::w;
use winrust_common::style;

thread_local!(static APP: RefCell<Option<App>> = const { RefCell::new(None) });

/// The default if Windows calls in the middle of something else.
fn app<R: Default>(f: impl FnOnce(&mut App) -> R) -> R {
    APP.with(|a| a.try_borrow_mut().ok().and_then(|mut a| a.as_mut().map(f)).unwrap_or_default())
}

/// All of it runs in here, not in the message loop: while a menu is open, Windows has a loop of its own.
unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER if wp == TICK => app(App::tick),
        WM_TIMER if wp == FRAME => app(App::frame),
        WM_TIMER if wp == WATCH => app(App::watch),
        // only the text gets the mouse: the card and what is not drawn let it through
        WM_LBUTTONDOWN | WM_RBUTTONDOWN if popup::is_here() => {} // this click closes the menu and does nothing else
        WM_LBUTTONDOWN | WM_RBUTTONDOWN => app(|a| a.press(msg)),
        WM_RBUTTONUP => if app(|a| a.release(msg)).is_some() { menu(hwnd) },
        WM_LBUTTONUP => match app(|a| a.release(msg)) {
            Some(Click::Spotify) => _ = winrust_common::launch::program("spotify:"),
            Some(Click::Pause) => player::toggle(),
            _ => {}
        },
        _ if msg != 0 && msg == style::msg() => style::reload(), // the bar tells everyone when it looks different
        _ => return unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
    0
}

fn menu(hwnd: HWND) {
    let Some((set, place, dpi)) = app(|a| a.open_menu(hwnd)) else { return };
    match menu::ask(&set, place, dpi) {
        Some(Picked::Set(key, word)) => saved(settings::set(set.show, key, &word)),
        Some(Picked::Author) => _ = winrust_common::launch::url("https://github.com/Mindus1"),
        Some(Picked::Customize) => if let Ok(exe) = std::env::current_exe() {
            unsafe { AllowSetForegroundWindow(ASFW_ANY) }; // its window comes to the front
            winrust_common::launch::executable_args(&exe, &["--settings"]);
        },
        None => {}
    }
    app(App::menu_closed);
}

/// The file cannot be read or written now: it stays as it is, and the user hears it.
pub fn saved(done: std::io::Result<()>) {
    if done.is_err() { unsafe { MessageBeep(MB_ICONWARNING) }; }
}

fn main() {
    winrust_common::crash::log_panics("rusty-lyrics");
    let args: Vec<String> = winrust_common::launch::args().skip(1).collect();
    let show = (args.first().map(String::as_str) == Some("--show")).then(|| args.get(1).map(String::as_str) != Some("off"));
    let _ = settings::prepare(show);
    if args.first().map(String::as_str) == Some("--settings") {
        unsafe { SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        return window::run();
    }
    let Some(set) = settings::Settings::read().filter(|s| s.show) else { return }; // one that is running sees the file, too
    unsafe {
        // the search starts its mods again whenever it restarts itself: one of us is enough
        CreateMutexW(null(), 0, w!("rusty-lyrics"));
        if GetLastError() == ERROR_ALREADY_EXISTS { return; }
        SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        CoInitializeEx(null(), COINIT_MULTITHREADED as u32);
        std::thread::spawn(player::watch);
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hInstance: GetModuleHandleW(null()), hCursor: LoadCursorW(null_mut(), IDC_ARROW), lpszClassName: view::CLASS, ..std::mem::zeroed() });
        let first = App::new(set);
        SetTimer(first.hwnd(), TICK, TICK_MS, None);
        SetTimer(first.hwnd(), WATCH, WATCH_MS, None);
        APP.set(Some(first));
        let mut m = MSG::default();
        while winrust_common::msg::next(&mut m) { DispatchMessageW(&m); }
    }
}
