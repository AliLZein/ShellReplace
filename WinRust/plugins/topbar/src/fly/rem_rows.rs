//! The picked day's reminders in the calendar: a few fit under the month, the wheel goes through the others.
use super::*;
use crate::rem::Rem;

thread_local! {
    static FIRST: Cell<usize> = const { Cell::new(0) }; // the topmost one in view
    static WHEEL: Cell<i32> = const { Cell::new(0) }; // what is left of a notch: a touchpad sends many small parts of one
    static LAST: RefCell<((i32, i32, i32), Vec<Rem>)> = RefCell::default(); // the day and its reminders the last time
}

/// Where the view starts: as before on the same day, with one that was just added in view; another day starts at the top.
fn start(first: usize, before: Option<&[Rem]>, now: &[Rem]) -> usize {
    let Some(before) = before else { return 0 };
    let added = (now.len() > before.len()).then(|| now.iter().position(|r| !before.contains(r))).flatten();
    let first = added.map_or(first, |i| first.clamp((i + 1).saturating_sub(REM_ROWS), i));
    first.min(now.len().saturating_sub(REM_ROWS))
}

/// The calendar opens: from the top again.
pub(super) fn reset() {
    WHEEL.set(0);
    LAST.take();
}

/// The reminders of `day` in view, how many come before them, and how many the day has.
pub(super) fn in_view(day: (i32, i32, i32)) -> (Vec<Rem>, usize, usize) {
    let all = crate::rem::on_day(day);
    let first = LAST.with_borrow(|(d, last)| start(FIRST.get(), (*d == day).then_some(last.as_slice()), &all));
    FIRST.set(first);
    let (rows, total) = (all.iter().skip(first).take(REM_ROWS).cloned().collect(), all.len());
    LAST.set((day, all));
    (rows, first, total)
}

/// The wheel at a point of the screen. true = it was over the reminders.
pub(super) unsafe fn wheel(hw: HWND, mut pt: POINT, delta: i16) -> bool {
    let cm = cal_metrics();
    if !cm.show_rem || ScreenToClient(hw, &mut pt) == 0 || pt.x < 0 || pt.x >= sc(CAL_W)
        || pt.y < sc(cm.rem_y) || pt.y >= sc(cm.rem_y + REM_H - 2) {
        return false;
    }
    let mut acc = WHEEL.get();
    let steps = wheel_detents(&mut acc, delta);
    WHEEL.set(acc);
    if steps == 0 {
        return true;
    }
    FIRST.set(FIRST.get().saturating_add_signed(-steps as isize)); // cut to the list by `in_view`
    if refresh_calendar() {
        hover_calendar(hw);
        InvalidateRect(hw, null(), 0);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::{REM_ROWS, Rem, start};

    fn day(n: usize) -> Vec<Rem> {
        (0..n).map(|i| Rem { at: (2026, 12, 25, 8 + i as i32, 0), text: i.to_string(), every: crate::rem::Every::Once }).collect()
    }

    #[test]
    fn the_view_stays_full_and_starts_over_on_another_day() {
        let all = day(REM_ROWS + 2);
        assert_eq!(start(1, Some(&all), &all), 1);
        assert_eq!(start(9, Some(&all), &all), 2);
        assert_eq!(start(2, None, &all), 0);
        assert_eq!(start(2, Some(&all), &all[..REM_ROWS + 1]), 1); // one was deleted
        assert_eq!(start(2, Some(&all), &all[..1]), 0);
    }

    #[test]
    fn an_added_reminder_comes_into_view() {
        let all = day(REM_ROWS + 2);
        assert_eq!(start(0, Some(&all[..REM_ROWS + 1]), &all), 2); // the last one of the day
        assert_eq!(start(2, Some(&all[1..]), &all), 0); // the first one
        assert_eq!(start(0, Some(&all[..REM_ROWS - 1]), &all[..REM_ROWS]), 0); // it fits
    }
}
