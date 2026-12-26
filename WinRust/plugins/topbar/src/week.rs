//! The number of a week by the user's regional rule: pure, so it can be tested on the host.

use crate::lunar::days_from_civil;

/// How a region counts weeks: the first day of the week (0 = Monday .. 6 = Sunday) and Windows' LOCALE_IFIRSTWEEKOFYEAR
/// (0 = the week with 1 January, 1 = the first full week, 2 = the first week with four days in the year; Monday and 2 are ISO 8601).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Rule {
    pub(crate) first_day: i32,
    pub(crate) first_week: i32,
}

/// The first day of week 1 of year `y`, in days since 1970-01-01.
fn year_start(y: i32, rule: Rule) -> i32 {
    let jan1 = days_from_civil(y, 1, 1);
    let before = (jan1 + 3 - rule.first_day).rem_euclid(7); // days of 1 January's week still in the old year (1970-01-01 was a Thursday)
    let needed = match rule.first_week { 0 => 1, 1 => 7, _ => 4 };
    if 7 - before >= needed { jan1 - before } else { jan1 - before + 7 }
}

/// The week's number. A week has one number for all its seven days, also over New Year.
pub(crate) fn number(y: i32, m: i32, d: i32, rule: Rule) -> i32 {
    let day = days_from_civil(y, m as u32, d as u32);
    let start = [y + 1, y].into_iter().map(|y| year_start(y, rule)).find(|&s| s <= day).unwrap_or_else(|| year_start(y - 1, rule));
    (day - start) / 7 + 1
}

#[cfg(test)]
mod tests {
    use super::*;

    const ISO: Rule = Rule { first_day: 0, first_week: 2 };
    const US: Rule = Rule { first_day: 6, first_week: 0 };

    #[test]
    fn iso_weeks_over_new_year() {
        for (y, m, d, week) in [
            (2018, 12, 30, 52), (2018, 12, 31, 1), (2019, 1, 1, 1),
            (2024, 12, 29, 52), (2024, 12, 30, 1), (2025, 1, 5, 1), (2025, 1, 6, 2),
            (2022, 1, 1, 52), (2022, 1, 2, 52), (2022, 1, 3, 1),
            (2026, 12, 24, 52), (2023, 1, 1, 52), (2023, 1, 2, 1),
        ] {
            assert_eq!(number(y, m, d, ISO), week, "{y}-{m}-{d}");
        }
    }

    #[test]
    fn iso_years_of_53_weeks() {
        for (y, m, d, week) in [
            (2020, 12, 28, 53), (2020, 12, 31, 53), (2021, 1, 3, 53), (2021, 1, 4, 1),
            (2026, 12, 27, 52), (2026, 12, 28, 53), (2026, 12, 31, 53), (2027, 1, 1, 53), (2027, 1, 3, 53), (2027, 1, 4, 1),
        ] {
            assert_eq!(number(y, m, d, ISO), week, "{y}-{m}-{d}");
        }
    }

    #[test]
    fn us_weeks_start_on_sunday_with_january_1() {
        for (y, m, d, week) in [
            (2026, 1, 1, 1), (2026, 1, 3, 1), (2026, 1, 4, 2),
            (2026, 12, 26, 52), (2026, 12, 27, 1), (2026, 12, 31, 1), (2027, 1, 2, 1), (2027, 1, 3, 2),
            (2022, 12, 31, 53), (2023, 1, 1, 1), // 2022 began on a Saturday: a week of one day, so 53 of them
        ] {
            assert_eq!(number(y, m, d, US), week, "{y}-{m}-{d}");
        }
    }

    #[test]
    fn first_full_week() {
        let rule = Rule { first_day: 0, first_week: 1 };
        for (y, m, d, week) in [(2024, 1, 1, 1), (2026, 1, 4, 52), (2026, 1, 5, 1), (2024, 12, 31, 53), (2025, 1, 5, 53), (2025, 1, 6, 1)] {
            assert_eq!(number(y, m, d, rule), week, "{y}-{m}-{d}");
        }
    }

    #[test]
    fn every_week_follows_the_one_before() {
        for first_day in 0..7 {
            for first_week in 0..3 {
                let rule = Rule { first_day, first_week };
                let mut last = 0;
                for y in 1999..2030 {
                    for m in 1..=12 {
                        let days = match m { 2 if y % 4 == 0 => 29, 2 => 28, 4 | 6 | 9 | 11 => 30, _ => 31 };
                        for d in 1..=days {
                            let n = number(y, m, d, rule);
                            let starts = (days_from_civil(y, m as u32, d as u32) + 3).rem_euclid(7) == first_day;
                            if last != 0 {
                                assert!(if starts { n == last + 1 || n == 1 && last >= 52 } else { n == last }, "{y}-{m}-{d} {rule:?}: {n} after {last}");
                            }
                            last = n;
                        }
                    }
                }
            }
        }
    }
}
