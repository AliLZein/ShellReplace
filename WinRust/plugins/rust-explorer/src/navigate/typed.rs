//! What was typed into the address bar, as a full path: names below the folder on screen, `..`, and Windows' `shell:` names.

use super::*;

/// The path `raw` stands for while `dir` is on screen. What is no path (a command, a web address) comes back as it is.
pub(crate) fn typed_path(raw: &str, dir: &Path) -> PathBuf {
    if raw.get(..6).is_some_and(|s| s.eq_ignore_ascii_case("shell:")) || raw.starts_with("::{") {
        return shell_folder(raw).unwrap_or_else(|| raw.into());
    }
    below(raw, dir, |p| p.is_dir() || zipx::split_zip(p).is_some()).unwrap_or_else(|| address_path(raw))
}

/// `raw` seen from `dir`. A single word is only taken for a folder that is there (`is_folder`), never for a file: it goes on
/// as a command then.
fn below(raw: &str, dir: &Path, is_folder: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    let network = raw.starts_with(r"\\") || raw.starts_with("//");
    if raw.is_empty() || network || raw.contains(':') || raw.starts_with('%') || !dir.is_absolute() { return None; }
    let path = std::path::absolute(dir.join(raw)).ok()?;
    let first = raw.split(char::is_whitespace).next().unwrap_or("");
    (matches!(raw, "." | "..") || first.contains(['\\', '/']) || is_folder(&path)).then_some(path)
}

/// A name that is no command either: a missing folder of the one on screen, never one of the folder this process was started in.
pub(super) fn missing(p: PathBuf, dir: &Path) -> PathBuf {
    if split_address_cmd(&p.to_string_lossy()).is_some() && dir.is_absolute() { dir.join(p) } else { p }
}

/// The folder on the disk behind `shell:startup`, `shell:sendto`, `::{...}`. None: it has no path (the Control Panel).
fn shell_folder(name: &str) -> Option<PathBuf> {
    use windows::{Win32::{System::Com::CoTaskMemFree, UI::Shell::{Common::ITEMIDLIST, GPFIDL_DEFAULT, SHGetPathFromIDListEx, SHParseDisplayName}}, core::PCWSTR};
    let (name, mut item, mut path) = (w(name), ptr::null_mut::<ITEMIDLIST>(), [0u16; 1024]);
    unsafe {
        SHParseDisplayName(PCWSTR(name.as_ptr()), None, &mut item, 0, None).ok()?;
        let found = SHGetPathFromIDListEx(item, &mut path, GPFIDL_DEFAULT).as_bool();
        CoTaskMemFree(Some(item.cast()));
        found.then(|| wstr(path.as_ptr()).into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(raw: &str) -> Option<PathBuf> { below(raw, Path::new(r"C:\Demo\Notes"), |p| p == Path::new(r"C:\Demo\Notes\Old notes")) }

    #[test]
    fn relative_paths_start_at_the_folder_on_screen() {
        for (raw, full) in [
            ("..", r"C:\Demo"), (".", r"C:\Demo\Notes"), (r"..\Scans", r"C:\Demo\Scans"), ("../Scans", r"C:\Demo\Scans"),
            (r"..\..\..", r"C:\"), (r"\Windows", r"C:\Windows"), (r"New\2026", r"C:\Demo\Notes\New\2026"), ("Old notes", r"C:\Demo\Notes\Old notes"),
        ] { assert_eq!(at(raw), Some(PathBuf::from(full)), "{raw}"); }
    }

    #[test]
    fn commands_full_paths_and_addresses_are_left_alone() {
        for raw in ["", "cmd", "cmd /k dir", "code .", "notepad.exe", "Missing", r"D:\Games", "D:", r"\\server\share", "//server/share", "%TEMP%", "https://example.com"] {
            assert_eq!(at(raw), None, "{raw}");
        }
        assert_eq!(below("..", Path::new(THIS_PC), |_| true), None);
    }

    #[test]
    fn an_unknown_name_is_looked_for_in_the_folder_on_screen() {
        assert_eq!(missing("System32".into(), Path::new(r"C:\Demo")), PathBuf::from(r"C:\Demo\System32"));
        assert_eq!(missing("shell:nothing".into(), Path::new(r"C:\Demo")), PathBuf::from("shell:nothing"));
    }

    #[test]
    fn shell_names_give_their_folder() {
        let windows = env::var("windir").unwrap(); // the shell and the variable may spell its case differently
        assert!(typed_path("shell:Windows", Path::new(r"C:\")).to_string_lossy().eq_ignore_ascii_case(&windows));
        assert_eq!(typed_path("shell:ControlPanelFolder", Path::new(r"C:\")), PathBuf::from("shell:ControlPanelFolder"));
    }
}
