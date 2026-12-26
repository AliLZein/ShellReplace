//! How reminders repeat: the days they fall on, their next time, and what happens to a missed one.

use super::{Day, Rem, When, is_due, missed};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Every {
    #[default]
    Once,
    Day,
    Week,
    Month(i32), // the day of the month it was set for: `at` has an earlier one in a shorter month
}

pub(super) fn month_days(y: i32, m: i32) -> i32 {
    let first = |y: i32, m: i32| crate::lunar::days_from_civil(y, m as u32, 1);
    if m == 12 { 31 } else { first(y, m + 1) - first(y, m) }
}

pub(super) fn next_day((y, m, d): Day) -> Day {
    if d < month_days(y, m) { (y, m, d + 1) } else if m < 12 { (y, m + 1, 1) } else { (y + 1, 1, 1) }
}

/// Those of `rows` on day `d` by their hour: the list itself goes by each one's next time, a repeating one's may be today.
pub(super) fn day_rows(rows: &[Rem], d: Day) -> Vec<Rem> {
    let mut v: Vec<Rem> = rows.iter().filter(|r| occurs(r, d)).cloned().collect();
    v.sort_by_key(|r| (r.at.3, r.at.4));
    v
}

/// Is `r` set for this day? One that repeats: from its next time on.
pub(super) fn occurs(r: &Rem, day: Day) -> bool {
    let start = (r.at.0, r.at.1, r.at.2);
    let days = |d: Day| crate::lunar::days_from_civil(d.0, d.1 as u32, d.2 as u32);
    match r.every {
        Every::Once => day == start,
        Every::Day => day >= start,
        Every::Week => day >= start && (days(day) - days(start)) % 7 == 0,
        Every::Month(d) => day >= start && day.2 == d.min(month_days(day.0, day.1)), // the 31st: the last day of a shorter month
    }
}

/// The first time of `r` after `n`; the ones in between are skipped. By the clock on the wall, so daylight saving does not
/// move it; a time in the hour the clock skips is due when it jumps, one in the hour it repeats is due once.
pub(super) fn next_after(r: &Rem, n: When) -> When {
    if r.every == Every::Once {
        return r.at;
    }
    let mut day = (r.at.0, r.at.1, r.at.2).max((n.0, n.1, n.2));
    loop {
        let at = (day.0, day.1, day.2, r.at.3, r.at.4);
        if at > n && occurs(r, day) {
            return at;
        }
        day = next_day(day);
    }
}

/// `r` made to repeat, on the weekday or the day of the month it is for. A first time already gone is skipped.
pub fn repeating(mut r: Rem, every: Every, now: When) -> Rem {
    r.every = if let Every::Month(_) = every { Every::Month(r.at.2) } else { every };
    r.at = next_after(&r, now);
    r
}

/// Moves the missed ones that repeat on: to the time that is due now, or to the next one if they were told about (`told`).
/// Not the ones still to be answered (`open`).
pub(super) fn move_on(rows: &mut [Rem], told: When, n: When, open: impl Fn(&Rem) -> bool) -> bool {
    let mut moved = false;
    for r in rows.iter_mut().filter(|r| r.every != Every::Once && missed(r.at, n) && !open(r)) {
        let mut at = r.at;
        while missed(at, n) {
            at = next_after(r, at);
        }
        if r.at <= told || is_due(at, n) {
            (r.at, moved) = (at, true);
        }
    }
    moved
}
