//! REG_MULTI_SZ data as the text of a multi-line box, one string per line, and back.
use super::value::units;

/// The strings of the data, one per line (CRLF, as the edit control wants). The final terminators, if any, are not lines.
pub fn lines(b: &[u8]) -> String {
    one_break(String::from_utf16_lossy(&units(b)).trim_end_matches('\0')).replace(['\0', '\n'], "\r\n")
}

/// A stored string can hold a line break of its own: the box then shows it as several lines.
pub fn holds_breaks(b: &[u8]) -> bool {
    units(b).iter().any(|&c| c == 10 || c == 13)
}

/// Whether `bytes` leaves an empty line out. The break after the last line is not one.
pub fn has_empty(text: &str) -> bool {
    !text.is_empty() && body(&one_break(text)).split('\n').any(str::is_empty)
}

/// The lines back to data. An empty string would end the value early for every program that reads it, so empty lines are left out.
pub fn bytes(text: &str) -> Vec<u8> {
    let text = one_break(text);
    let mut u: Vec<u16> = text.split('\n').filter(|l| !l.is_empty()).flat_map(|l| l.encode_utf16().chain([0])).collect();
    u.push(0);
    u.into_iter().flat_map(u16::to_le_bytes).collect()
}

/// CRLF, CR and LF all as LF: pasted text can bring any of them.
fn one_break(s: &str) -> String {
    s.replace("\r\n", "\n").replace('\r', "\n")
}

fn body(s: &str) -> &str {
    s.strip_suffix('\n').unwrap_or(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn raw(s: &str) -> Vec<u8> {
        s.encode_utf16().flat_map(u16::to_le_bytes).collect()
    }

    #[test]
    fn strings_round_trip_one_per_line() {
        for (stored, shown) in [("a|b\0c\0\0", "a|b\r\nc"), ("|\0\0", "|"), (" a \0\t\0é😀\0\0", " a \r\n\t\r\né😀"), ("one\0\0", "one"), ("\0", "")] {
            assert_eq!(lines(&raw(stored)), shown);
            assert!(!has_empty(shown), "{shown:?}");
            assert_eq!(bytes(shown), raw(stored), "{shown:?}");
        }
    }

    #[test]
    fn a_very_long_value_is_whole() {
        let stored: String = (0..50_000).map(|i| format!("string {i}\0")).chain(["\0".to_string()]).collect();
        assert_eq!(bytes(&lines(&raw(&stored))), raw(&stored));
    }

    #[test]
    fn odd_values_are_shown_without_their_defects() {
        for stored in ["a\0b", "a\0b\0", "a\0b\0\0", "a\0b\0\0\0\0"] {
            assert_eq!(lines(&raw(stored)), "a\r\nb", "{stored:?}");
        }
        let mut odd = raw("a\0b\0\0");
        odd.push(7);
        assert_eq!(lines(&odd), "a\r\nb");
        for empty in [&[][..], &[0], &[0, 0], &[0; 4]] {
            assert_eq!(lines(empty), "");
        }
        assert_eq!(lines(&raw("a\0\0b\0\0")), "a\r\n\r\nb", "what follows an empty string is not hidden");
    }

    #[test]
    fn empty_lines_are_left_out() {
        for text in ["a\r\n\r\nb", "\r\na\r\nb", "a\r\nb\r\n\r\n"] {
            assert!(has_empty(text), "{text:?}");
            assert_eq!(bytes(text), raw("a\0b\0\0"), "{text:?}");
        }
        assert!(!has_empty("a\r\nb\r\n"), "Enter after the last line");
        assert_eq!(bytes("a\r\nb\r\n"), raw("a\0b\0\0"));
        assert_eq!(bytes("\r\n\r\n"), raw("\0"));
    }

    #[test]
    fn every_kind_of_line_break_counts() {
        assert_eq!(bytes("a\nb\rc\r\nd"), raw("a\0b\0c\0d\0\0"));
        assert!(holds_breaks(&raw("a\nb\0\0")) && holds_breaks(&raw("a\rb\0\0")) && !holds_breaks(&raw("a|b\0c\0\0")));
        assert_eq!(lines(&raw("a\nb\0c\r\nd\0\0")), "a\r\nb\r\nc\r\nd");
    }
}
