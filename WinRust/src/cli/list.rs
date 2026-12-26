//! Formatting for `plugin-launcher list`: aligns the status column dynamically past the longest plugin name.

const MIN_GAP: usize = 2;

/// Formats `(name, status)` rows so every status starts at the same column with at least `MIN_GAP` spaces after the longest name.
pub(crate) fn format_rows<'a>(rows: &[(&'a str, &'a str)]) -> Vec<String> {
    let width = rows.iter().map(|(name, _)| name.chars().count()).max().unwrap_or(0) + MIN_GAP;
    rows.iter().map(|(name, status)| format!("{name:<width$}{status}")).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plugin_names() -> Vec<&'static str> {
        let table = include_str!("../main.rs").split_once("const PLUGINS").unwrap().1;
        let names: Vec<&str> = table
            .lines()
            .filter_map(|l| l.trim().strip_prefix("name: "))
            .map(|n| match n.split(',').next().unwrap() {
                "RUST_EXPLORER" => "rust-explorer",
                quoted => quoted.trim_matches('"'),
            })
            .collect();
        assert!(names.contains(&"rust-explorer-app") && names.len() >= 12, "PLUGINS table not read: {names:?}");
        names
    }

    #[test]
    fn every_plugin_name_has_at_least_two_spaces_and_aligned_statuses() {
        let names = plugin_names();
        let rows: Vec<(&str, &str)> = names.iter().map(|&n| (n, "não instalado")).collect();
        let formatted = format_rows(&rows);
        assert_eq!(formatted.len(), rows.len());

        let expected_col = names.iter().map(|n| n.chars().count()).max().unwrap() + MIN_GAP;
        for ((name, status), line) in rows.iter().zip(&formatted) {
            let after_name = line.strip_prefix(name).expect("line starts with plugin name");
            let spaces = after_name.strip_suffix(status).expect("line ends with status");
            assert!(spaces.chars().all(|c| c == ' '), "unexpected separator in {line:?}");
            assert!(spaces.len() >= MIN_GAP, "too few spaces in {line:?}");
            assert_eq!(name.chars().count() + spaces.len(), expected_col, "misaligned column in {line:?}");
        }
        assert!(formatted.iter().any(|l| l == "rust-explorer-app  não instalado"), "{formatted:?}");
    }

    #[test]
    fn handles_empty_and_longer_names() {
        assert!(format_rows(&[]).is_empty());
        let rows = [("short", "installed"), ("very-long-future-plugin-id", "not installed")];
        assert_eq!(
            format_rows(&rows),
            vec!["short                       installed", "very-long-future-plugin-id  not installed"]
        );
    }
}
