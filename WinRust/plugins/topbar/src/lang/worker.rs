use super::*;
use super::layouts::{LANG_TRY, input_thread, update_own_switch};
use super::menu::follow_in_picker;
use std::sync::mpsc;
use windows_sys::Win32::{System::{SystemServices::LANG_CHINESE, Threading::GetCurrentThreadId}, UI::Input::Ime::{IME_CMODE_NATIVE, ImmGetDefaultIMEWnd}};
pub(super) unsafe fn focused_window(tid: u32, fallback: HWND) -> HWND {
    let mut gi: GUITHREADINFO = zeroed();
    gi.cbSize = size_of::<GUITHREADINFO>() as u32;
    if GetGUIThreadInfo(tid, &mut gi) != 0 && !gi.hwndFocus.is_null() { gi.hwndFocus } else { fallback }
}

pub(crate) unsafe fn lang_target() -> HWND {
    let app = app_window();
    let mut pid = 0;
    let thread = GetWindowThreadProcessId(GetForegroundWindow(), &mut pid);
    // The native Run dialog has its own thread; menus on the bar thread keep the app's input state.
    let tid = if pid != std::process::id() || thread != GetCurrentThreadId() || fly::has_text_input() { 0 } else { GetWindowThreadProcessId(app, null_mut()) };
    focused_window(tid, app)
}

/// Consecutive queries without a label for the same window and layout before the indicator
/// expires: one miss keeps the old value, a persistently unreadable IME must not show it forever.
pub(super) const LANG_MISS_LIMIT: u32 = 4;

pub(super) fn update_language_label(result: &(isize, isize, Option<String>)) -> bool {
    let source = (result.0, result.1);
    match &result.2 {
        Some(label) => {
            LANG_MISSES.set(0);
            LANG_SOURCE.set(Some(source));
            if LANG_LABEL.with_borrow(|shown| shown == label) {
                return false;
            }
            LANG_LABEL.set(label.clone());
            true
        }
        None if LANG_SOURCE.get() == Some(source) && LANG_MISSES.get() + 1 < LANG_MISS_LIMIT => {
            LANG_MISSES.set(LANG_MISSES.get() + 1);
            false
        }
        None => {
            // a different source, or the same one missed too often: back to neutral
            LANG_MISSES.set(0);
            LANG_SOURCE.set(None);
            if LANG_LABEL.with_borrow(|shown| shown == "—") {
                return false;
            }
            LANG_LABEL.set("—".into());
            true
        }
    }
}

/// What timer 7 does after a layout switch was requested: `Done` when the layout changed, `Cancel` when
/// the user moved to another window meanwhile (a retry would reach the wrong editor, #1337), else `Retry`.
#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum LangRetry {
    Done,
    Cancel,
    Retry,
}

pub(crate) fn lang_retry(before: usize, now: usize, asked: isize, current: isize) -> LangRetry {
    if now != before {
        LangRetry::Done
    } else if asked != current {
        LangRetry::Cancel
    } else {
        LangRetry::Retry
    }
}

/// Asks the app in front to switch to layout `next` (the bar's own thread cannot change another app's language).
pub(crate) unsafe fn set_lang(bar: HWND, next: HKL) {
    let w = app_window();
    let tid = input_thread(w);
    let cur = GetKeyboardLayout(tid);
    let target = focused_window(tid, w);
    PostMessageW(target, WM_INPUTLANGCHANGEREQUEST, 0, next as isize);
    LANG_TRY.set((tid, cur as usize, next as usize, target as isize));
    SetTimer(bar, 7, 250, None);
}

pub(super) const IMC_GETCONVERSIONMODE: WPARAM = 1;
pub(super) const IMC_GETOPENSTATUS: WPARAM = 5;

pub(super) fn chinese_mode(query: impl Fn(WPARAM) -> Option<usize>) -> Option<&'static str> {
    if query(IMC_GETOPENSTATUS)? == 0 {
        return Some("英");
    }
    let conversion = query(IMC_GETCONVERSIONMODE)?;
    Some(if conversion & IME_CMODE_NATIVE as usize != 0 { "中" } else { "英" })
}

pub(crate) fn is_chinese(layout: HKL) -> bool {
    layout as usize & 0x3ff == LANG_CHINESE as usize // PRIMARYLANGID
}

/// LANG_TIMER's period. Shift switches a Chinese IME between 中 and 英 without changing the layout or the focus, and an
/// active drag hover on an elevated bar follows the held mouse: only those need the 80 ms tick; idle rests at 500 ms.
pub(crate) const LANG_FAST_MS: u32 = 80;
pub(crate) const LANG_IDLE_MS: u32 = 500;
pub(crate) fn poll_ms(chinese: bool, drag_active: bool) -> u32 {
    if chinese || drag_active { LANG_FAST_MS } else { LANG_IDLE_MS }
}

/// Adjusts `LANG_TIMER` between fast (80 ms) and idle (500 ms) cadences without re-arming when unchanged.
pub(crate) unsafe fn sync_poll_rate(bar: HWND) {
    let target = lang_target();
    let layout = GetKeyboardLayout(input_thread(target));
    let ms = poll_ms(is_chinese(layout), drop_target::drag_active());
    if LANG_POLL.replace(ms) != ms {
        SetTimer(bar, LANG_TIMER, ms, None);
    }
}

unsafe fn lang_name(target: HWND, layout: HKL) -> Option<String> {
    if is_chinese(layout) {
        let ime = ImmGetDefaultIMEWnd(target);
        if !ime.is_null() && let Some(label) = chinese_mode(|command| {
            let mut reply = 0;
            (SendMessageTimeoutW(ime, WM_IME_CONTROL, command, 0, SMTO_ABORTIFHUNG | SMTO_ERRORONEXIT, 50, &mut reply) != 0).then_some(reply)
        }) {
            return Some(label.into());
        }
        return None;
    }
    Some(layout_names(layout).1)
}

static LANG_WORK: Mutex<Option<mpsc::Sender<isize>>> = Mutex::new(None);
static LANG_RESULT: Mutex<Option<(isize, isize, Option<String>)>> = Mutex::new(None);
static LANG_BUSY: AtomicBool = AtomicBool::new(false);

pub(crate) unsafe fn init(bar: HWND) {
    let (tx, rx) = mpsc::channel();
    LANG_WORK.lock().unwrap_or_else(|e| e.into_inner()).replace(tx);
    let bar = bar as isize;
    thread::spawn(move || {
        while let Ok(target) = rx.recv() {
            let target = target as HWND;
            let layout = GetKeyboardLayout(input_thread(target));
            let label = lang_name(target, layout);
            LANG_RESULT.lock().unwrap_or_else(|e| e.into_inner()).replace((target as isize, layout as isize, label));
            if PostMessageW(bar as HWND, LANG_READY, 0, 0) == 0 {
                LANG_BUSY.store(false, Relaxed);
            }
        }
    });
}

pub(crate) unsafe fn stop() {
    LANG_WORK.lock().unwrap_or_else(|e| e.into_inner()).take();
}

pub(crate) unsafe fn refresh_lang() {
    follow_in_picker(); // before the skip below: Win+Space in the open menu leaves the app's own layout as it was
    let target = lang_target();
    let layout = GetKeyboardLayout(input_thread(target));
    // Non-IME layouts cannot change their indicator without target or HKL changing; skip idle worker wakeups.
    if layout as usize & 0x3ff != LANG_CHINESE as usize && LANG_SOURCE.get() == Some((target as isize, layout as isize)) {
        return;
    }
    if LANG_BUSY.swap(true, Relaxed) {
        return;
    }
    if LANG_WORK.lock().unwrap_or_else(|e| e.into_inner()).as_ref().is_none_or(|tx| tx.send(target as isize).is_err()) {
        LANG_BUSY.store(false, Relaxed);
    }
}

pub(crate) unsafe fn lang_ready(bar: HWND) {
    LANG_BUSY.store(false, Relaxed);
    let Some(result) = LANG_RESULT.lock().unwrap_or_else(|e| e.into_inner()).take() else {
        refresh_lang();
        return;
    };
    let target = lang_target();
    let layout = GetKeyboardLayout(input_thread(target));
    let ms = poll_ms(is_chinese(layout), drop_target::drag_active());
    if LANG_POLL.replace(ms) != ms {
        SetTimer(bar, LANG_TIMER, ms, None);
    }
    let source = (result.0, result.1);
    if source != (target as isize, layout as isize) {
        refresh_lang();
        return;
    }
    update_own_switch(source);
    let changed = profile::update(layout);
    if changed { LANG_SOURCE.set(None); }
    if update_language_label(&result) || changed {
        InvalidateRect(bar, null(), 0);
    }
}

thread_local! {
    pub(crate) static LANG_LABEL: RefCell<String> = const { RefCell::new(String::new()) };
    pub(super) static LANG_SOURCE: Cell<Option<(isize, isize)>> = const { Cell::new(None) };
    static LANG_POLL: Cell<u32> = const { Cell::new(LANG_IDLE_MS) }; // the period LANG_TIMER runs at
    static LANG_MISSES: Cell<u32> = const { Cell::new(0) }; // consecutive label-less queries for LANG_SOURCE
    pub(crate) static SIG: Cell<(u64, u32)> = const { Cell::new((0, 0)) }; // (hash of the last painted state, ticks since the last repaint)
}
