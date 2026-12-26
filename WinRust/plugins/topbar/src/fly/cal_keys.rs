//! The keys of the calendar: the arrows pick another day, PageUp and PageDown another month, Home is today.
//! The field below the month has no caret to move, so they are free while a reminder is typed.

use super::*;
use super::actions_panel::run_panel_act;

type Day = (i32, i32, i32);

fn turn(y: i32, m: i32) -> (i32, i32) {
    if m < 1 { (y - 1, 12) } else if m > 12 { (y + 1, 1) } else { (y, m) }
}

/// The day `vk` goes to from `(y, m, d)`; another month keeps the number, or takes its last day.
fn step((mut y, mut m, mut d): Day, vk: u16) -> Option<Day> {
    let days = match vk {
        VK_LEFT => -1,
        VK_RIGHT => 1,
        VK_UP => -7,
        VK_DOWN => 7,
        VK_PRIOR | VK_NEXT => {
            (y, m) = turn(y, if vk == VK_NEXT { m + 1 } else { m - 1 });
            return Some((y, m, d.min(cal_grid(y, m).1)));
        }
        _ => return None,
    };
    d += days;
    let last = cal_grid(y, m).1;
    if d > last {
        (y, m) = turn(y, m + 1);
        d -= last;
    } else if d < 1 {
        (y, m) = turn(y, m - 1);
        d += cal_grid(y, m).1;
    }
    Some((y, m, d))
}

/// Picks the day a key of the calendar goes to; false for any other key.
pub(super) unsafe fn press(hw: HWND, vk: u16) -> bool {
    if vk == VK_HOME {
        run_panel_act(Act::CalToday, RECT::default(), 0);
    } else {
        // the buttons may have left the picked day's month: go on in the one in view
        let ((y, m), d) = (CAL.get(), pick_day().2);
        let Some(to) = step((y, m, d.min(cal_grid(y, m).1)), vk) else { return false };
        CAL.set((to.0, to.1));
        SELDAY.set(to);
        REM_PAST.set(false);
    }
    quick_time::dismiss();
    refresh_calendar();
    hover_calendar(hw);
    InvalidateRect(hw, null(), 0);
    true
}

#[test]
fn keys_cross_months_and_years() {
    assert_eq!(step((2026, 12, 31), VK_RIGHT), Some((2027, 1, 1)));
    assert_eq!(step((2027, 1, 1), VK_LEFT), Some((2026, 12, 31)));
    assert_eq!(step((2028, 2, 27), VK_DOWN), Some((2028, 3, 5))); // a leap year
    assert_eq!(step((2026, 3, 3), VK_UP), Some((2026, 2, 24)));
    assert_eq!(step((2026, 1, 31), VK_NEXT), Some((2026, 2, 28)));
    assert_eq!(step((2026, 1, 15), VK_PRIOR), Some((2025, 12, 15)));
    assert_eq!(step((2026, 1, 15), VK_RETURN), None);
}
