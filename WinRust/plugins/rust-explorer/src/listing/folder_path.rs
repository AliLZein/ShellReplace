use std::{ffi::OsString, os::windows::ffi::{OsStrExt, OsStringExt}, path::PathBuf};

/// `read_dir` accepts forward slashes, but the shell needs backslashes in paths built from this folder (#1657).
pub(super) fn normalize(dir: PathBuf) -> PathBuf {
    if !dir.as_os_str().as_encoded_bytes().contains(&b'/') { return dir; }
    let wide: Vec<u16> = dir.as_os_str().encode_wide().map(|c| if c == b'/' as u16 { b'\\' as u16 } else { c }).collect();
    OsString::from_wide(&wide).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    // Path equality on Windows can treat both separators alike. Check the spelling the shell receives.
    fn check(input: &str, expected: &str) {
        assert_eq!(normalize(input.into()).as_os_str(), expected);
    }

    #[test]
    fn drive_path() { check("C:/Users/x", r"C:\Users\x"); }

    #[test]
    fn unc_path_keeps_both_leading_separators() { check("//server/share/x", r"\\server\share\x"); }

    #[test]
    fn mixed_separators() { check(r"C:\a/b", r"C:\a\b"); }

    #[test]
    fn backslashes_are_unchanged() { check(r"C:\Users\x\", r"C:\Users\x\"); }

    #[test]
    fn verbatim_prefix_is_preserved() {
        check(r"\\?\C:\Users\x", r"\\?\C:\Users\x");
        check(r"\\?\UNC\server\share/x", r"\\?\UNC\server\share\x");
    }
}
