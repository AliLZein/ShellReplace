//! The time a reminder starts with, in the ways people write it.

pub(super) fn clock(first: &str) -> Option<(i32, i32)> {
    time_like(first, h_language())?
}

/// French and Portuguese write 15h30 and 15h. Elsewhere `2h` is how long something takes.
fn h_language() -> bool {
    use winrust_common::Lang;
    matches!(lang!(), Lang::Fr | Lang::Pt)
}

/// `15:30`, `3pm`, `3:30pm`, with `h` also `15h30` and `15h`. Some(None): written like a time, but no clock shows it.
fn time_like(first: &str, h: bool) -> Option<Option<(i32, i32)>> {
    let s = first.to_ascii_lowercase();
    let (s, pm) = match (s.strip_suffix("am"), s.strip_suffix("pm")) {
        (Some(s), _) => (s, Some(false)),
        (_, Some(s)) => (s, Some(true)),
        _ => (&s[..], None),
    };
    let (hour, minute) = match s.split_once(if h && pm.is_none() && !s.contains(':') { 'h' } else { ':' }) {
        Some((hour, "")) if !s.ends_with(':') => (hour, "0"),
        Some(both) => both,
        None => (s, pm.map(|_| "0")?),
    };
    let number = |s: &str| ((1..=2).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit())).then(|| s.parse::<i32>().ok()).flatten();
    let (hour, minute) = (number(hour)?, number(minute)?);
    let hour = match pm {
        Some(pm) if (1..=12).contains(&hour) => hour % 12 + if pm { 12 } else { 0 },
        Some(_) => 24, // 0am and 13pm
        None => hour,
    };
    Some((hour < 24 && minute < 60).then_some((hour, minute)))
}

/// Starts like a time that no clock shows, `25:00`: a slip, not a text for nine o'clock.
pub(crate) fn bad_time(input: &str) -> bool {
    time_like(input.split_whitespace().next().unwrap_or_default(), h_language()) == Some(None)
}

/// Only replace a prefix the reminder parser would read as a time.
pub(crate) fn without_time(draft: &str) -> &str {
    let s = draft.trim_start();
    let (first, rest) = s.split_once(' ').unwrap_or((s, ""));
    if clock(first).is_some() { rest.trim_start() } else { draft }
}

#[test]
fn times_are_read_the_way_people_write_them() {
    let to = |s| time_like(s, false);
    assert_eq!(["15:30", "9:05", "3pm", "3:30PM", "12am", "12:15pm", "11am"].map(to), [(15, 30), (9, 5), (15, 0), (15, 30), (0, 0), (12, 15), (11, 0)].map(|t| Some(Some(t))));
    assert_eq!(["25:00", "9:75", "13pm", "0am", "3:60pm"].map(to), [Some(None); 5]); // a slip
    assert_eq!(["2h", "2h30", "pm", "spam", "15:", ":30", "3:p", "123pm", "15", "http://x", "+9:05"].map(to), [None; 11]); // a text
    assert_eq!(["15h30", "15h", "9H05", "15:30", "3pm"].map(|s| time_like(s, true)), [(15, 30), (15, 0), (9, 5), (15, 30), (15, 0)].map(|t| Some(Some(t))));
    assert_eq!(["25h", "h", "hi", "http://x", "8hours"].map(|s| time_like(s, true)), [Some(None), None, None, None, None]);
}
