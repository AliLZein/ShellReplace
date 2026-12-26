//! One reminder as a line of the file, and back.

use super::{Every, Rem, month_days};

pub(super) fn line(l: &str) -> Option<Rem> {
    let (when, text) = l.split_once('|')?;
    let (date, time) = when.split_once(' ')?;
    let mut d = date.split('-').map(|x| x.parse::<i32>());
    let mut t = time.split(':');
    let at = (d.next()?.ok()?, d.next()?.ok()?, d.next()?.ok()?, t.next()?.parse().ok()?, t.next()?.parse().ok()?);
    // only a date that exists can be counted on from
    let real = (1..=9999).contains(&at.0) && (1..=12).contains(&at.1) && (1..=month_days(at.0, at.1)).contains(&at.2);
    let every = match t.next().filter(|_| real) {
        Some("daily") => Every::Day,
        Some("weekly") => Every::Week,
        Some(m) => m.strip_prefix("monthly").and_then(|d| d.parse().ok()).filter(|d| (1..=31).contains(d)).map_or(Every::Once, Every::Month),
        None => Every::Once,
    };
    Some(Rem { at, text: text.to_string(), every })
}

pub(super) fn to_line(r: &Rem) -> String {
    let every = match r.every {
        Every::Once => String::new(),
        Every::Day => ":daily".into(),
        Every::Week => ":weekly".into(),
        Every::Month(d) => format!(":monthly{d}"),
    };
    format!("{:04}-{:02}-{:02} {:02}:{:02}{every}|{}\n", r.at.0, r.at.1, r.at.2, r.at.3, r.at.4, r.text)
}
