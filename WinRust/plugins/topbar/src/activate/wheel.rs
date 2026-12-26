//! topbar: the wheel over an app's button minimizes, restores and maximizes its window (#1927, `Opt::WheelWindow`).

use super::*;
use super::focus::last_active_in;

/// How long the wheel stays with the window of its last notch.
const SAME_TURN_MS: u64 = 2000;

thread_local! {
    static LAST: Cell<(HWND, u64)> = const { Cell::new((null_mut(), 0)) }; // the window of the last notch, and when
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Shown { Minimized, Normal, Maximized }

/// Where the notches of one message (up is positive) take a window, a step each. A minimized one only comes back: `bring`
/// restores it on another thread, and maximizing it before that is done could be undone by it.
fn after(from: Shown, steps: i32, can_maximize: bool) -> Shown {
    match (from, steps) {
        (Shown::Minimized, 1..) | (Shown::Maximized, -1) => Shown::Normal,
        (Shown::Normal, 1..) if can_maximize => Shown::Maximized,
        (Shown::Normal, ..=-1) | (Shown::Maximized, ..=-2) => Shown::Minimized,
        _ => from,
    }
}

/// The window of a button the wheel works: the one it worked a moment ago, else the active or most recently used one.
/// Minimizing a window can activate the next one of its group: without `last` one turn of the wheel would go through them
/// all, and turning it back would not bring back the window it just minimized.
fn pick<T: Copy + PartialEq>(wins: &[T], last: Option<T>, recent: impl FnOnce() -> Option<T>) -> Option<T> {
    match wins {
        [] => None,
        [w] => Some(*w),
        _ => last.filter(|w| wins.contains(w)).or_else(recent).or(wins.first().copied()),
    }
}

/// `steps` notches of the wheel over the button of `wins`. Nothing here waits for the window's program: a busy one must not
/// hold the bar.
pub(crate) unsafe fn wheel_window(wins: &[HWND], steps: i32) {
    if steps == 0 {
        return;
    }
    let now = now_ms();
    let (last, at) = LAST.get();
    let last = (now.saturating_sub(at) < SAME_TURN_MS).then_some(last);
    let fg = GetForegroundWindow();
    let Some(w) = pick(wins, last, || last_active_in(wins, (!fg.is_null()).then_some(fg))) else { return };
    LAST.set((w, now));
    let from = if IsIconic(w) != 0 { Shown::Minimized } else if IsZoomed(w) != 0 { Shown::Maximized } else { Shown::Normal };
    let to = after(from, steps, GetWindowLongW(w, GWL_STYLE) as u32 & WS_MAXIMIZEBOX != 0);
    if to == from {
        return;
    }
    if to == Shown::Minimized {
        minimize(w);
        return;
    }
    if from != Shown::Minimized {
        ShowWindowAsync(w, if to == Shown::Maximized { SW_MAXIMIZE } else { SW_RESTORE });
    }
    if from == Shown::Minimized || w != fg {
        bring(w); // like a click: a minimized one comes back as it was, one behind other windows comes to the front
    }
}

#[cfg(test)]
mod tests {
    use super::{after, pick, Shown::*};

    #[test]
    fn each_notch_is_one_step_and_the_ends_hold() {
        assert_eq!([Minimized, Normal, Maximized].map(|s| after(s, 1, true)), [Normal, Maximized, Maximized]);
        assert_eq!([Minimized, Normal, Maximized].map(|s| after(s, -1, true)), [Minimized, Minimized, Normal]);
        assert_eq!([Minimized, Normal, Maximized].map(|s| after(s, 0, true)), [Minimized, Normal, Maximized]);
        assert_eq!(after(Maximized, -2, true), Minimized); // two notches in one message
        assert_eq!(after(Minimized, 2, true), Normal); // it comes back first
    }

    #[test]
    fn a_window_without_a_maximize_box_is_not_maximized() {
        assert_eq!(after(Normal, 1, false), Normal);
        assert_eq!(after(Minimized, 1, false), Normal);
        assert_eq!(after(Normal, -1, false), Minimized);
    }

    #[test]
    fn the_wheel_stays_with_its_window_then_takes_the_recent_one() {
        assert_eq!(pick(&[1, 2, 3], Some(3), || Some(2)), Some(3));
        assert_eq!(pick(&[1, 2, 3], None, || Some(2)), Some(2));
        assert_eq!(pick(&[1, 2, 3], Some(9), || Some(2)), Some(2)); // the last notch was on another button
        assert_eq!(pick(&[1, 2, 3], None, || None), Some(1));
        assert_eq!(pick(&[1], Some(9), || None), Some(1));
        assert_eq!(pick::<i32>(&[], Some(9), || Some(9)), None);
    }
}
