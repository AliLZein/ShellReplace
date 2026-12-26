//! Installed-program matching for the Right-click menu page: the Uninstall keys' folders, and the longest folder that
//! contains a handler's module gives the program it belongs to.

use super::detail::read;
use super::expand_env;
use crate::sys;
use std::{cell::RefCell, path::Path};
use windows_sys::Win32::System::Registry::*;

#[derive(Clone)]
struct Installed {
    name: String,
    /// Lower-case folders of the program, without a trailing backslash.
    dirs: Vec<String>,
}

thread_local! {
    static INSTALLED: RefCell<Option<Vec<Installed>>> = const { RefCell::new(None) };
}

/// The folder of an uninstall command, icon or source value, when it names a file (or a folder).
fn dir_of_value(v: &str) -> Option<String> {
    let cleaned = strip_icon_index(v.trim());
    let file = super::detail::exe_of_command(&cleaned)?;
    let p = Path::new(&file);
    let dir = if p.is_dir() { p } else { p.parent()? };
    let s = dir.to_string_lossy().into_owned();
    (!s.is_empty()).then_some(s)
}

/// `C:\App\app.exe,0` and `"C:\App\app.exe",-101`: an icon index after the path is not part of it.
fn strip_icon_index(s: &str) -> String {
    let s = s.trim();
    if let Some(rest) = s.strip_prefix('"') {
        return match rest.find('"') { Some(end) => rest[..end].to_string(), None => s.to_string() };
    }
    match s.rsplit_once(',') {
        Some((path, index)) if index.trim().parse::<i32>().is_ok() => path.trim().to_string(),
        _ => s.to_string(),
    }
}

fn push_dir(out: &mut Vec<String>, raw: &str) {
    let s = expand_env(raw.trim().trim_matches('"'));
    let s = s.trim_end_matches(['\\', '/']);
    if s.len() <= 3 || s.is_empty() { return; } // a drive root would match everything
    out.push(s.replace('/', "\\").to_ascii_lowercase());
}

fn read_installed() -> Vec<Installed> {
    let base = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall";
    let wow = r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall";
    let mut out: Vec<Installed> = vec![];
    for (root, path) in [(HKEY_LOCAL_MACHINE, base), (HKEY_LOCAL_MACHINE, wow), (HKEY_CURRENT_USER, base)] {
        for sub in sys::subkeys(root, path) {
            let key = format!(r"{path}\{sub}");
            let Some(name) = read(root, &key, "DisplayName") else { continue };
            let mut dirs: Vec<String> = vec![];
            if let Some(loc) = read(root, &key, "InstallLocation") { push_dir(&mut dirs, &loc); }
            for value in ["UninstallString", "DisplayIcon", "InstallSource"] {
                if let Some(v) = read(root, &key, value) {
                    if let Some(dir) = dir_of_value(&v) { push_dir(&mut dirs, &dir); }
                }
            }
            dirs.sort();
            dirs.dedup();
            if dirs.is_empty() { continue; }
            match out.iter_mut().find(|p| p.name == name) {
                Some(p) => { p.dirs.extend(dirs); p.dirs.sort(); p.dirs.dedup(); }
                None => out.push(Installed { name, dirs }),
            }
        }
    }
    out
}

fn installed() -> Vec<Installed> {
    INSTALLED.with_borrow_mut(|slot| slot.get_or_insert_with(read_installed).clone())
}

/// The name of the installed program owning the longest folder that contains `path`.
fn match_program(programs: &[(String, Vec<String>)], path: &str) -> Option<String> {
    let p = path.replace('/', "\\").to_ascii_lowercase();
    let mut best: Option<(usize, &str)> = None;
    for (name, dirs) in programs {
        for dir in dirs {
            if p == *dir || p.starts_with(&format!("{dir}\\")) {
                if best.is_none_or(|(len, _)| dir.len() > len) { best = Some((dir.len(), name.as_str())); }
            }
        }
    }
    best.map(|(_, name)| name.to_string())
}

pub(super) fn program_of(path: &str) -> Option<String> {
    let list = installed();
    let rows: Vec<(String, Vec<String>)> = list.into_iter().map(|p| (p.name, p.dirs)).collect();
    match_program(&rows, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icon_indexes_are_stripped_from_program_values() {
        assert_eq!(strip_icon_index(r"C:\App\app.exe,0"), r"C:\App\app.exe");
        assert_eq!(strip_icon_index(r#""C:\Program Files\App\app.exe",-101"#), r"C:\Program Files\App\app.exe");
        assert_eq!(strip_icon_index(r"C:\Apps\v1,2\app.exe"), r"C:\Apps\v1,2\app.exe");
        assert_eq!(dir_of_value(r#""C:\Program Files\App\unins000.exe" /SILENT"#).as_deref(), Some(r"C:\Program Files\App"));
        assert_eq!(dir_of_value(r"C:\App\icon.ico,0").as_deref(), Some(r"C:\App"));
    }

    #[test]
    fn the_longest_installed_folder_wins_the_match() {
        let programs = vec![
            ("Suite".to_string(), vec![r"c:\program files\vendor".to_string()]),
            ("Vendor App".to_string(), vec![r"c:\program files\vendor\app".to_string()]),
            ("Other".to_string(), vec![r"c:\program files\vendor-app".to_string()]),
        ];
        assert_eq!(match_program(&programs, r"C:\Program Files\Vendor\App\ext.dll").as_deref(), Some("Vendor App"));
        assert_eq!(match_program(&programs, r"C:\Program Files\Vendor\other\x.dll").as_deref(), Some("Suite"));
        assert_eq!(match_program(&programs, r"C:\Program Files\Vendor-App\x.dll").as_deref(), Some("Other"));
        assert_eq!(match_program(&programs, r"C:\Windows\System32\x.dll"), None);
    }
}
