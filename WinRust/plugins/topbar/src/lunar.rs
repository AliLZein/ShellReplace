//! Chinese lunisolar dates for the calendar flyout.
//!
//! Pure: no Windows calls, so the conversion is tested on any host. The table
//! covers lunar years 1901..=2100 (solar 1901-02-19 ..= 2101-01-28), the same
//! range as .NET's ChineseLunisolarCalendar.

/// A Chinese lunar date: year, month (1..=12) and day (1..=30).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct LunarDate {
    pub year: i32,
    /// Ordinary month number; a leap month shares the number of the month it follows.
    pub month: u8,
    pub day: u8,
    /// True for a leap month (闰月).
    pub leap: bool,
}

/// One entry per lunar year 1901..=2100:
/// bits 0..=3: the leap month follows ordinary month n (0 = no leap month);
/// bit 4: the leap month has 30 days (else 29);
/// bits 5..=16: months 1..=12 have 30 days (else 29).
const LUNAR: [u32; 200] = [
    0x0ea40, 0x1d4a0, 0x16545, 0x0c960, 0x15360, 0x154d4, 0x0ad40, 0x16b20,
    0x17542, 0x0ea40, 0x1b4a6, 0x164a0, 0x14960, 0x14975, 0x055a0, 0x0ad60,
    0x0b6a2, 0x1b520, 0x1d257, 0x1d240, 0x1a4a0, 0x1a5a5, 0x14ac0, 0x056c0,
    0x15ab4, 0x0da80, 0x1d520, 0x1e942, 0x1d240, 0x0d4c6, 0x0a560, 0x14ae0,
    0x12ad5, 0x16b40, 0x0da80, 0x0ec33, 0x0e920, 0x16277, 0x15260, 0x0a560,
    0x0a376, 0x155a0, 0x0ad40, 0x1b4b4, 0x17480, 0x16920, 0x1a962, 0x152a0,
    0x155a7, 0x0a6c0, 0x155a0, 0x15955, 0x0b640, 0x1b4a0, 0x1d453, 0x1a940,
    0x0b2a8, 0x152e0, 0x0aac0, 0x0aea6, 0x15aa0, 0x0da40, 0x0eaa4, 0x1d4a0,
    0x0c940, 0x0c9e3, 0x15360, 0x15b47, 0x0ad40, 0x16d20, 0x17645, 0x16a40,
    0x164a0, 0x16564, 0x14960, 0x15568, 0x055a0, 0x0ada0, 0x0b536, 0x1b520,
    0x1b240, 0x1d2a4, 0x1a4a0, 0x1c9aa, 0x14ac0, 0x056c0, 0x05ea6, 0x0daa0,
    0x1d520, 0x1ea45, 0x1d240, 0x1a4c0, 0x0a5c3, 0x14ae0, 0x15ac8, 0x06b40,
    0x0daa0, 0x16d25, 0x0e920, 0x0d260, 0x15364, 0x0a560, 0x14b60, 0x155c2,
    0x0ad40, 0x1baa7, 0x17480, 0x16920, 0x1aa65, 0x152a0, 0x0a5a0, 0x0aba4,
    0x156a0, 0x17549, 0x0ba40, 0x1b4a0, 0x1d156, 0x1a940, 0x192a0, 0x153c4,
    0x0aac0, 0x156a0, 0x15b42, 0x0da40, 0x0eca6, 0x0e4a0, 0x0c960, 0x0cae5,
    0x19560, 0x0ab40, 0x0adc3, 0x16d20, 0x1ea4b, 0x16a40, 0x164a0, 0x1a176,
    0x14960, 0x09560, 0x05765, 0x0b5a0, 0x16d40, 0x1b542, 0x1b240, 0x1d4a7,
    0x1a4a0, 0x14aa0, 0x149b5, 0x096c0, 0x0b6a0, 0x0da53, 0x1d920, 0x1f248,
    0x1d240, 0x1a4c0, 0x0a2d6, 0x14ae0, 0x09ac0, 0x06cb4, 0x0eaa0, 0x0e920,
    0x0e963, 0x0d260, 0x15567, 0x0a560, 0x14b60, 0x15745, 0x0ad40, 0x16ca0,
    0x17544, 0x16940, 0x1b2a8, 0x152a0, 0x0a5a0, 0x0ada6, 0x156a0, 0x0b540,
    0x0baa4, 0x1b4a0, 0x1a940, 0x1c9a3, 0x192c0, 0x199c7, 0x0aac0, 0x156a0,
    0x15a55, 0x0da40, 0x1d4a0, 0x0e544, 0x0d160, 0x0d2e8, 0x09560, 0x0ab60,
    0x0aad6, 0x16d40, 0x0ea40, 0x172a4, 0x168a0, 0x15160, 0x149e2, 0x09560,
];

fn leap_after(info: u32) -> u8 { (info & 0xf) as u8 }

fn leap_days(info: u32) -> u32 { if info & 0x10 != 0 { 30 } else { 29 } }

fn month_days(info: u32, m: u8) -> u32 {
    if info & (1 << (4 + m as u32)) != 0 { 30 } else { 29 }
}

fn year_days(info: u32) -> u32 {
    let mut n = if leap_after(info) != 0 { leap_days(info) } else { 0 };
    for m in 1..=12 { n += month_days(info, m); }
    n
}

/// Days since 1970-01-01 in the proleptic Gregorian calendar.
pub(crate) fn days_from_civil(y: i32, m: u32, d: u32) -> i32 {
    let y = y - if m <= 2 { 1 } else { 0 };
    let era = (if y >= 0 { y } else { y - 399 }) / 400;
    let yoe = (y - era * 400) as u32;
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe as i32 - 719_468
}

/// Lunar date of a solar date, or None outside 1901-02-19 ..= 2101-01-28.
pub(crate) fn from_solar(y: i32, m: u32, d: u32) -> Option<LunarDate> {
    let mut days = days_from_civil(y, m, d) - days_from_civil(1901, 2, 19);
    if days < 0 { return None; }
    for (i, &info) in LUNAR.iter().enumerate() {
        let yd = year_days(info) as i32;
        if days >= yd { days -= yd; continue; }
        let year = 1901 + i as i32;
        let leap = leap_after(info);
        for m in 1..=12u8 {
            let len = month_days(info, m) as i32;
            if days < len {
                return Some(LunarDate { year, month: m, day: days as u8 + 1, leap: false });
            }
            days -= len;
            if leap == m {
                let len = leap_days(info) as i32;
                if days < len {
                    return Some(LunarDate { year, month: m, day: days as u8 + 1, leap: true });
                }
                days -= len;
            }
        }
        return None; // unreachable: year_days counts exactly these months
    }
    None
}

const MONTH_NAMES: [&str; 12] = ["正", "二", "三", "四", "五", "六", "七", "八", "九", "十", "冬", "腊"];
const MONTH_NAMES_TW: [&str; 12] = ["正", "二", "三", "四", "五", "六", "七", "八", "九", "十", "冬", "臘"];
const DAY_NAMES: [&str; 30] = [
    "初一", "初二", "初三", "初四", "初五", "初六", "初七", "初八", "初九", "初十",
    "十一", "十二", "十三", "十四", "十五", "十六", "十七", "十八", "十九", "二十",
    "廿一", "廿二", "廿三", "廿四", "廿五", "廿六", "廿七", "廿八", "廿九", "三十",
];

/// "正月", "冬月", "闰六月" — Chinese or Traditional Chinese characters.
fn month_label(l: &LunarDate, traditional: bool) -> String {
    let names = if traditional { &MONTH_NAMES_TW } else { &MONTH_NAMES };
    let leap = if l.leap { if traditional { "閏" } else { "闰" } } else { "" };
    format!("{}{}月", leap, names[l.month as usize - 1])
}

/// What a calendar cell shows under its solar day: the month name on the
/// first day of a lunar month, otherwise the lunar day ("初二", "廿三").
pub(crate) fn cell_label(l: &LunarDate, traditional: bool) -> String {
    if l.day == 1 { month_label(l, traditional) } else { DAY_NAMES[l.day as usize - 1].to_string() }
}

/// The whole date, for the calendar header: "农历冬月十三" / "農曆冬月十三".
pub(crate) fn full_label(l: &LunarDate, traditional: bool) -> String {
    let prefix = if traditional { "農曆" } else { "农历" };
    format!("{}{}{}", prefix, month_label(l, traditional), DAY_NAMES[l.day as usize - 1])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn day(y: i32, m: u32, d: u32) -> LunarDate { from_solar(y, m, d).unwrap() }

    #[test]
    fn epoch_and_range() {
        assert_eq!(days_from_civil(1970, 1, 1), 0);
        assert_eq!(day(1901, 2, 19), LunarDate { year: 1901, month: 1, day: 1, leap: false });
        assert_eq!(from_solar(1901, 2, 18), None);
        assert_eq!(day(2101, 1, 28), LunarDate { year: 2100, month: 12, day: 29, leap: false });
        assert_eq!(from_solar(2101, 1, 29), None);
        let total: u32 = LUNAR.iter().map(|&i| year_days(i)).sum();
        assert_eq!(total as i32, days_from_civil(2101, 1, 29) - days_from_civil(1901, 2, 19));
    }

    #[test]
    fn known_dates_match_dotnet() {
        assert_eq!(day(2024, 2, 9), LunarDate { year: 2023, month: 12, day: 30, leap: false });
        assert_eq!(day(2024, 2, 10), LunarDate { year: 2024, month: 1, day: 1, leap: false });
        assert_eq!(day(2025, 1, 29), LunarDate { year: 2025, month: 1, day: 1, leap: false });
        assert_eq!(day(2025, 6, 25), LunarDate { year: 2025, month: 6, day: 1, leap: false });
        assert_eq!(day(2025, 7, 24), LunarDate { year: 2025, month: 6, day: 30, leap: false });
        assert_eq!(day(2025, 7, 25), LunarDate { year: 2025, month: 6, day: 1, leap: true });
        assert_eq!(day(2025, 8, 23), LunarDate { year: 2025, month: 7, day: 1, leap: false });
        assert_eq!(day(2026, 2, 16), LunarDate { year: 2025, month: 12, day: 29, leap: false });
        assert_eq!(day(2026, 2, 17), LunarDate { year: 2026, month: 1, day: 1, leap: false });
        assert_eq!(day(2026, 12, 21), LunarDate { year: 2026, month: 11, day: 13, leap: false });
        assert_eq!(day(2023, 3, 22), LunarDate { year: 2023, month: 2, day: 1, leap: true });
        assert_eq!(day(2020, 5, 23), LunarDate { year: 2020, month: 4, day: 1, leap: true });
        assert_eq!(day(2033, 12, 21), LunarDate { year: 2033, month: 11, day: 30, leap: false });
        assert_eq!(day(2033, 12, 22), LunarDate { year: 2033, month: 11, day: 1, leap: true });
    }

    #[test]
    fn labels() {
        let d = day(2026, 12, 21);
        assert_eq!(cell_label(&d, false), "十三");
        assert_eq!(full_label(&d, false), "农历冬月十三");
        assert_eq!(full_label(&d, true), "農曆冬月十三");
        assert_eq!(cell_label(&day(2026, 2, 17), false), "正月");
        assert_eq!(cell_label(&day(2025, 7, 25), false), "闰六月");
        assert_eq!(cell_label(&day(2025, 7, 25), true), "閏六月");
        assert_eq!(cell_label(&day(2024, 2, 9), false), "三十");
        assert_eq!(month_label(&day(2024, 12, 31), true), "臘月");
    }

    #[test]
    fn consecutive_solar_days_move_one_lunar_day() {
        let mut y = 1901;
        let mut m = 2u32;
        let mut d = 19u32;
        let mut prev = day(y, m, d);
        while (y, m, d) != (2101, 1, 28) {
            d += 1;
            let dim = match m { 2 if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 => 29, 2 => 28, 4 | 6 | 9 | 11 => 30, _ => 31 };
            if d > dim { d = 1; m += 1; if m > 12 { m = 1; y += 1; } }
            let cur = day(y, m, d);
            let same = cur.year == prev.year && cur.month == prev.month && cur.leap == prev.leap;
            if same { assert_eq!(cur.day, prev.day + 1, "at {}-{}-{}", y, m, d); }
            else { assert_eq!(cur.day, 1, "at {}-{}-{}", y, m, d); }
            prev = cur;
        }
    }
}
