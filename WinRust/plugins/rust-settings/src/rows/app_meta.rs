//! Version, size and install date of an installed program, formatted for the Apps list (#357, #2080).

/// `EstimatedSize` is stored in KB. The biggest apps read better in GB, the smallest in KB.
pub(super) fn size_text(kb: u32) -> String {
    const MB: u32 = 1024;
    const GB: u32 = MB * 1024;
    if kb == 0 { String::new() } else if kb < MB { format!("{kb} KB") } else if kb < GB { format!("{:.1} MB", kb as f64 / MB as f64) } else { format!("{:.2} GB", kb as f64 / GB as f64) }
}

/// The registered date as `YYYY-MM-DD`, for the row and for sorting. Windows asks for `YYYYMMDD`, some installers write the
/// dashes themselves. Empty when the program did not say or wrote no possible date ("20262031").
pub(super) fn date_text(raw: &str) -> String {
    let b = raw.trim().as_bytes();
    let digits = match b {
        [y @ .., b'-', m1, m2, b'-', d1, d2] if y.len() == 4 => [y, &[*m1, *m2, *d1, *d2]].concat(),
        _ => b.to_vec(),
    };
    if digits.len() != 8 || !digits.iter().all(u8::is_ascii_digit) { return String::new(); }
    let d = String::from_utf8_lossy(&digits);
    let possible = ("01"..="12").contains(&&d[4..6]) && ("01"..="31").contains(&&d[6..]);
    if possible { format!("{}-{}-{}", &d[..4], &d[4..6], &d[6..]) } else { String::new() }
}

/// The parts of one program's row value that it registered; unknown parts stay out.
pub(super) fn info_text(version: &str, kb: u32, date: &str) -> String {
    [version.to_string(), size_text(kb), date_text(date)].into_iter().filter(|s| !s.is_empty()).collect::<Vec<_>>().join(" · ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_read_in_kb_mb_and_gb() {
        assert_eq!(size_text(0), ""); // the program did not register EstimatedSize
        assert_eq!(size_text(1), "1 KB");
        assert_eq!(size_text(1023), "1023 KB");
        assert_eq!(size_text(1024), "1.0 MB");
        assert_eq!(size_text(5734), "5.6 MB");
        assert_eq!(size_text(1_048_576), "1.00 GB");
        assert_eq!(size_text(3_000_000), "2.86 GB");
    }

    #[test]
    fn info_shows_only_the_fields_the_program_registered() {
        assert_eq!(info_text("1.2.3", 5734, "20261013"), "1.2.3 · 5.6 MB · 2026-10-13");
        assert_eq!(info_text("", 5734, "20261013"), "5.6 MB · 2026-10-13");
        assert_eq!(info_text("1.2.3", 0, "20261013"), "1.2.3 · 2026-10-13");
        assert_eq!(info_text("1.2.3", 5734, ""), "1.2.3 · 5.6 MB");
        assert_eq!(info_text("1.2.3", 0, ""), "1.2.3");
        assert_eq!(info_text("", 0, "20261013"), "2026-10-13");
        assert_eq!(info_text("", 0, ""), "");
    }

    #[test]
    fn only_a_possible_install_date_is_shown() {
        assert_eq!(date_text("20240131"), "2024-01-31");
        assert_eq!(date_text("2026-12-20"), "2026-12-20"); // Roblox
        assert_eq!(date_text("20262031"), ""); // Discord: no month 20
        assert_eq!((date_text("20260010"), date_text("20260100"), date_text("20260132")), Default::default());
        assert_eq!((date_text("2024/01/31"), date_text("-2024-1-31"), date_text("дата"), date_text("")), Default::default());
        assert_eq!(date_text("202401"), "");
        assert_eq!(date_text("2024013x"), "");
    }
}
