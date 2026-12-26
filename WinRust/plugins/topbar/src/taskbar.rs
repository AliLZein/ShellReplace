//! topbar: hiding the stock Windows taskbar and bringing it back.
//! (split out of main.rs; shares its items through `super::*`).

use super::*;

thread_local! {
    // the state last asked of each Explorer taskbar window (ABM_SETSTATE): a taskbar that did not take it is not asked
    // again on every tick (#1778)
    static ASKED: RefCell<HashMap<isize, usize>> = RefCell::new(HashMap::new());
}

pub(super) unsafe fn set_state(hwnd: HWND, state: usize) {
    let mut ab: APPBARDATA = zeroed();
    ab.cbSize = size_of::<APPBARDATA>() as u32;
    ab.hWnd = hwnd;
    ab.lParam = state as isize;
    SHAppBarMessage(ABM_SETSTATE, &mut ab);
}

/// The mode bits of a taskbar state: always on top and auto-hide. Explorer may answer with other bits set as well.
pub(crate) fn mode_bits(state: usize) -> usize {
    state & (ABS_ALWAYSONTOP as usize | ABS_AUTOHIDE as usize)
}

/// The state to send a taskbar to give it `want`: `None` when it reports that mode already, or when the very same state
/// was asked of it before and did not take. Every ABM_SETSTATE makes Explorer lay all its taskbars out again and show the
/// secondary ones (which it holds in "always visible" mode) back over our bars; asking once a second was the blink of
/// #1778 on a Windows 10 desktop with the Windows taskbar on all displays.
pub(crate) fn state_to_set(current: usize, want: usize, asked: Option<usize>) -> Option<usize> {
    (mode_bits(current) != mode_bits(want) && asked != Some(want)).then_some(want)
}

/// The mode bits Explorer reports for a taskbar (`ABM_GETSTATE`), 0 when it does not answer.
unsafe fn taskbar_state(hwnd: HWND) -> usize {
    let mut ab: APPBARDATA = zeroed();
    ab.cbSize = size_of::<APPBARDATA>() as u32;
    ab.hWnd = hwnd;
    SHAppBarMessage(ABM_GETSTATE, &mut ab) as usize
}

/// Puts taskbar `hwnd` into the mode `want` (auto-hide while the bar replaces it, the user's own when given back),
/// asking Explorer once for a state it does not take.
unsafe fn ask_state(hwnd: HWND, want: usize) {
    let cur = taskbar_state(hwnd);
    let asked = ASKED.with_borrow(|m| m.get(&(hwnd as isize)).copied());
    if let Some(s) = state_to_set(cur, want, asked) {
        ASKED.with_borrow_mut(|m| { m.insert(hwnd as isize, s); });
        set_state(hwnd, s);
    } else if mode_bits(cur) == mode_bits(want) {
        ASKED.with_borrow_mut(|m| { m.remove(&(hwnd as isize)); }); // it took it: a later change may be asked again
    }
}

/// Hides Explorer's taskbars the bar replaces, and puts each of them in auto-hide first: the primary alone was, so on
/// Windows 10 with the Windows taskbar on all displays the secondary ones stayed "always visible" and Explorer showed
/// them back over our bars, fighting over the work area (#1778).
pub(super) unsafe fn hide_taskbar() {
    for t in ours_to_hide() {
        ask_state(t, ABS_AUTOHIDE as usize);
        if IsWindowVisible(t) != 0 {
            ShowWindow(t, SW_HIDE);
        }
    }
}

/// Gives one taskbar window the user's mode back and shows it: on the way out, and on a monitor that no longer gets our
/// bar (that monitor's Explorer taskbar was in auto-hide while we covered it).
pub(super) unsafe fn give_back(hwnd: HWND, state: usize) {
    ask_state(hwnd, state);
    ShowWindow(hwnd, SW_SHOWNA);
}

/// Explorer's taskbars the bar replaces: the other monitors' ones while it has bars there (a display without a taskbar
/// counts as one), and on a display without a taskbar always.
pub(super) unsafe fn ours_to_hide() -> Vec<HWND> {
    let all = second::enabled();
    tray().into_iter().enumerate().filter(|&(i, t)| !t.is_null() && (i == 0 || all || second::hidden_at(t) || second::on_bar_monitor(t))).map(|(_, t)| t).collect()
}

pub(super) fn taskbar_state_file() -> PathBuf {
    appdata_file("topbar-taskbar-state.txt")
}

/// The taskbar mode (always on top / auto-hide bits) the user had before the bar hid it. It lives in a file so that
/// `--restore` (reshell's watchdog after a crash) puts back the user's own mode, not the Windows default.
pub(super) fn saved_taskbar_state() -> Option<usize> {
    std::fs::read_to_string(taskbar_state_file()).ok()?.trim().parse().ok()
}

pub(super) fn forget_taskbar_state() {
    let _ = std::fs::remove_file(taskbar_state_file());
}

/// At start: the mode to give back later. A file left by a crashed run wins (explorer's current mode is then our own
/// auto-hide); otherwise the current mode is the user's and is written down. Without explorer's taskbar: the default.
pub(super) unsafe fn remember_taskbar_state() -> usize {
    if let Some(s) = saved_taskbar_state() {
        return s;
    }
    let tb = tray()[0];
    if tb.is_null() {
        return ABS_ALWAYSONTOP as usize;
    }
    let mut ab: APPBARDATA = zeroed();
    ab.cbSize = size_of::<APPBARDATA>() as u32;
    ab.hWnd = tb;
    let s = SHAppBarMessage(ABM_GETSTATE, &mut ab);
    let _ = std::fs::write(taskbar_state_file(), s.to_string());
    s
}

pub(super) unsafe fn show_taskbar(state: usize) {
    let tb = tray()[0];
    if tb.is_null() {
        // No explorer taskbar (rs-shell): start explorer to bring back the native taskbar (#302).
        let _ = winrust_common::proc::start_shell_explorer();
        return;
    }
    for t in tray().into_iter().filter(|t| !t.is_null()) {
        give_back(t, state);
    }
}

/// `--restore`: what a killed bar left behind. Its strips go first, as when the bar closes: Explorer reserves the room of
/// its own taskbars when they leave auto-hide, and the whole screen set after that let maximized windows cover them
/// (#2244). A bar that closed by itself left no file and has given the room back already.
pub(super) unsafe fn restore_taskbar() {
    let saved = saved_taskbar_state();
    if saved.is_some() || tray()[0].is_null() {
        let [l, t, r, b] = barmon::rect();
        set_work_area(RECT { left: l, top: t, right: r, bottom: b });
        second::restore_work_areas();
    }
    show_taskbar(saved.unwrap_or(ABS_ALWAYSONTOP as usize));
    forget_taskbar_state();
}

// explorer re-shows its taskbar on hover / restart; hide it again
pub(super) unsafe fn hide_taskbar_if_shown() {
    if CLOSING.load(Relaxed) {
        return;
    }
    if ours_to_hide().into_iter().any(|t| IsWindowVisible(t) != 0) {
        hide_taskbar();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AUTOHIDE: usize = ABS_AUTOHIDE as usize;
    const ALWAYS: usize = ABS_ALWAYSONTOP as usize;

    #[test]
    fn only_the_mode_bits_of_a_taskbar_state_count() {
        assert_eq!(mode_bits(0), 0);
        assert_eq!(mode_bits(AUTOHIDE), AUTOHIDE);
        assert_eq!(mode_bits(ALWAYS), ALWAYS);
        assert_eq!(mode_bits(ALWAYS | AUTOHIDE), ALWAYS | AUTOHIDE);
        assert_eq!(mode_bits(AUTOHIDE | 0x100), AUTOHIDE); // other bits Explorer may keep are not the mode
    }

    #[test]
    fn a_taskbar_already_in_auto_hide_is_not_asked_again() {
        assert_eq!(state_to_set(AUTOHIDE, AUTOHIDE, None), None);
        assert_eq!(state_to_set(AUTOHIDE | 0x100, AUTOHIDE, None), None);
        // the Windows default (always on top, no auto-hide) is not auto-hide: ask, once
        assert_eq!(state_to_set(ALWAYS, AUTOHIDE, None), Some(AUTOHIDE));
        assert_eq!(state_to_set(ALWAYS | AUTOHIDE, AUTOHIDE, None), Some(AUTOHIDE));
        assert_eq!(state_to_set(0, AUTOHIDE, None), Some(AUTOHIDE)); // no answer at all
    }

    #[test]
    fn a_taskbar_that_did_not_take_the_state_is_not_asked_every_tick() {
        // a secondary taskbar that still reports "always on top" after ABM_SETSTATE: asking again each second made
        // Explorer lay all its taskbars out again and show them over the bars (#1778)
        assert_eq!(state_to_set(ALWAYS, AUTOHIDE, Some(AUTOHIDE)), None);
        assert_eq!(state_to_set(0, AUTOHIDE, Some(AUTOHIDE)), None);
        // but giving the user's own mode back is another state: that one is sent
        assert_eq!(state_to_set(AUTOHIDE, ALWAYS, Some(AUTOHIDE)), Some(ALWAYS));
        assert_eq!(state_to_set(ALWAYS, ALWAYS, Some(AUTOHIDE)), None);
    }
}
