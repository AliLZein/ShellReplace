//! Days off, moved working days and day names of the calendar flyout, from the user's own `%APPDATA%\topbar-days.txt`
//! (one `yyyy-mm-dd off|work name` per line, see `docs/calendar-days.md`). No file, no marks: nothing is guessed.
use std::sync::{Mutex, atomic::AtomicBool};

type Date = (i32, i32, i32);

#[derive(Clone, Debug, PartialEq)]
pub struct Day {
    pub date: Date,
    pub off: bool, // a day off, else a working day
    pub label: String,
}

static LIST: Mutex<Vec<Day>> = Mutex::new(Vec::new());

/// Reads the file again on a worker (the profile may be on a server); the flyout paints the last answer.
pub fn refresh() {
    static BUSY: AtomicBool = AtomicBool::new(false);
    crate::shared::spawn_one(&BUSY, || {
        let file = std::path::PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join("topbar-days.txt");
        let days = parse(&std::fs::read_to_string(file).unwrap_or_default());
        *LIST.lock().unwrap() = days;
    });
}

/// The marked days of month (y, m).
pub fn of_month(month: (i32, i32)) -> Vec<Day> {
    LIST.lock().unwrap().iter().filter(|d| (d.date.0, d.date.1) == month).cloned().collect()
}

pub fn on(date: Date) -> Option<Day> {
    find(&LIST.lock().unwrap(), date).cloned()
}

/// The last line about a day counts: corrections can be added at the end of a downloaded list.
pub fn find(days: &[Day], date: Date) -> Option<&Day> {
    days.iter().rfind(|d| d.date == date)
}

fn parse(text: &str) -> Vec<Day> {
    text.trim_start_matches('\u{FEFF}').lines().filter_map(line).collect()
}

/// None for comments, empty lines and anything that is not a day.
fn line(l: &str) -> Option<Day> {
    let mut words = l.split_whitespace();
    let mut n = words.next()?.split('-').map(|x| x.parse::<i32>().ok());
    let date = (n.next()??, n.next()??, n.next()??);
    if n.next().is_some() || !(1..=12).contains(&date.1) || !(1..=31).contains(&date.2) {
        return None;
    }
    let kind = words.next()?;
    let off = kind.eq_ignore_ascii_case("off");
    if !off && !kind.eq_ignore_ascii_case("work") {
        return None;
    }
    Some(Day { date, off, label: words.collect::<Vec<_>>().join(" ") })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(date: Date, off: bool, label: &str) -> Day {
        Day { date, off, label: label.into() }
    }

    #[test]
    fn reads_days_off_working_days_and_names() {
        let text = "\u{FEFF}2026-10-01 off National Day\r\n# moved\r\n\r\n  2026-10-10\tWORK  \r\n2026-1-1 Off 元旦\n";
        assert_eq!(parse(text), [day((2026, 10, 1), true, "National Day"), day((2026, 10, 10), false, ""), day((2026, 1, 1), true, "元旦")]);
    }

    #[test]
    fn damaged_lines_are_skipped_and_the_rest_stays() {
        let bad = "2026-10-01\n2026-10-01 holiday\n2026-13-01 off\n2026-00-01 off\n2026-10-32 off\n2026-10-00 off\n2026-10 off\n2026-10-01-02 off\n01.10.2026 off\noff 2026-10-01\n-\n#2026-10-02 off\n";
        assert_eq!(parse(bad), []);
        assert_eq!(parse(&format!("{bad}2026-10-03 off x")), [day((2026, 10, 3), true, "x")]);
        assert_eq!(parse(""), []);
    }

    #[test]
    fn the_last_line_about_a_day_counts_and_other_years_stay_unmarked() {
        let days = parse("2026-10-10 off\n2026-10-10 work Moved\n");
        assert_eq!(find(&days, (2026, 10, 10)), Some(&day((2026, 10, 10), false, "Moved")));
        assert_eq!(find(&days, (2027, 10, 10)), None);
    }
}
