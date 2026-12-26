//! Numbers as people type them into a calculator.
use std::sync::OnceLock;

/// Windows writes a comma before the fraction in this user's format.
pub fn decimal_comma() -> bool {
    static COMMA: OnceLock<bool> = OnceLock::new();
    *COMMA.get_or_init(|| {
        use windows_sys::Win32::Globalization::{GetLocaleInfoW, LOCALE_SDECIMAL};
        let mut b = [0u16; 8];
        unsafe { GetLocaleInfoW(0x0400, LOCALE_SDECIMAL, b.as_mut_ptr(), b.len() as i32) > 1 && b[0] == b',' as u16 }
    })
}

/// The commas of `s`: those between thousands go, one before a fraction becomes a point. "1,000" alone can be either, there
/// `decimal_comma` says which.
pub fn points(s: &str, decimal_comma: bool) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while !rest.is_empty() {
        let in_number = |c: char| c.is_ascii_digit() || c == ',' || c == '.';
        let end = rest.find(|c| !in_number(c)).unwrap_or(rest.len());
        let (number, tail) = rest.split_at(end);
        let (whole, fraction) = number.split_once('.').map_or((number, None), |(w, f)| (w, Some(f)));
        let groups: Vec<&str> = whole.split(',').collect();
        let thousands = groups.len() > 1
            && (1..=3).contains(&groups[0].len()) && !groups[0].starts_with('0') && groups[1..].iter().all(|g| g.len() == 3)
            && fraction.is_none_or(|f| !f.contains(','))
            && (groups.len() > 2 || fraction.is_some() || !decimal_comma);
        out += &number.replace(',', if thousands { "" } else { "." });
        let skip = tail.find(in_number).unwrap_or(tail.len());
        out += &tail[..skip];
        rest = &tail[skip..];
    }
    out
}

/// The `p` of a "p%" at the start of `t` that ends a term, and its length: in 200+10% the ten percent are of the 200.
pub fn percent_term(t: &[char]) -> Option<(f64, usize)> {
    let n = t.iter().take_while(|c| c.is_ascii_digit() || **c == '.').count();
    let ends = matches!(t.get(n + 1), None | Some('+' | '-' | ')'));
    (t.get(n) == Some(&'%') && ends).then(|| t[..n].iter().collect::<String>().parse().ok()).flatten().map(|p: f64| (p, n + 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commas_between_thousands_and_before_a_fraction() {
        for (s, point, comma) in [("1,000+1", "1000+1", "1.000+1"), ("1,5*2", "1.5*2", "1.5*2"), ("1,234,567", "1234567", "1234567"), ("1,000.5-0,500", "1000.5-0.500", "1000.5-0.500"),
            ("12,34", "12.34", "12.34"), ("sin(1,000)", "sin(1000)", "sin(1.000)"), ("", "", ""), (",5", ".5", ".5")] {
            assert_eq!((points(s, false).as_str(), points(s, true).as_str()), (point, comma), "{s}");
        }
    }

    #[test]
    fn a_percent_ends_its_term() {
        let p = |s: &str| percent_term(&s.chars().collect::<Vec<_>>());
        assert_eq!((p("10%"), p("2.5%+1"), p("10%)")), (Some((10.0, 3)), Some((2.5, 4)), Some((10.0, 3))));
        assert_eq!((p("10%3"), p("10"), p("%"), p("10%*2")), (None, None, None, None));
    }
}
