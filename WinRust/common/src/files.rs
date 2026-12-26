//! Only the file-system subset of Explorer's commands belongs to the replacement.
use std::{fs, path::Path, ptr, time::{Duration, SystemTime}};

#[derive(Debug, PartialEq, Eq)]
pub enum Target {
    Default,
    Directory(String),
    Select(String),
}

impl Target {
    pub fn directory(path: &str) -> Option<Self> {
        let path = path.trim().trim_matches('"');
        let path = std::path::absolute(path).ok()?;
        path.is_dir().then(|| Self::Directory(path.to_string_lossy().into_owned()))
    }

    pub fn explorer_args(args: &str) -> Option<Self> {
        let args = args.trim();
        if args.is_empty() {
            return Some(Self::Default);
        }
        if let Some((verb, target)) = args.split_once(',') {
            if verb.eq_ignore_ascii_case("/select") {
                let path = std::path::absolute(target.trim().trim_matches('"')).ok()?;
                return path.is_file().then(|| Self::Select(path.to_string_lossy().into_owned()));
            }
            if verb.eq_ignore_ascii_case("/e") || verb.eq_ignore_ascii_case("/n") {
                return Self::directory(target);
            }
        }
        Self::directory(args)
    }

    pub fn launch(&self, executable: &Path, new_window: bool) -> bool {
        let mut args = match self {
            Self::Default => vec![],
            Self::Directory(path) => vec![path.as_str()],
            Self::Select(path) => vec!["--select", path.as_str()],
        };
        if new_window {
            args.push("--new-window");
        }
        crate::launch::executable_args(executable, &args)
    }
}

pub fn windows_explorer(exe: &str) -> bool {
    exe.eq_ignore_ascii_case("explorer")
        || exe.eq_ignore_ascii_case("explorer.exe")
        || std::env::var("windir").is_ok_and(|dir| exe.eq_ignore_ascii_case(&format!(r"{dir}\explorer.exe")))
}

/// Windows' sort key of a name: comparing two keys gives Explorer's own name order, where numbers count by value, so "2"
/// comes before "10" and "1-9" before "1-10". Not `StrCmpLogicalW`: it answers in a circle for digits like `²`
/// ("11" < "²" < "9" < "11"), and a sort that notices panics, which ends the process.
pub fn name_key(s: &str) -> Vec<u8> {
    use windows_sys::Win32::Globalization::{LCMAP_SORTKEY, LCMapStringEx, NORM_IGNORECASE, SORT_DIGITSASNUMBERS};
    let u: Vec<u16> = s.encode_utf16().collect();
    // SAFETY: the source is `u.len()` characters long; for a sort key the size of `to` is in bytes, and nothing is written past it.
    let map = |to: *mut u8, n: usize| unsafe {
        LCMapStringEx(ptr::null(), LCMAP_SORTKEY | NORM_IGNORECASE | SORT_DIGITSASNUMBERS, u.as_ptr(), u.len() as i32, to.cast(), n as i32, ptr::null(), ptr::null(), 0).max(0) as usize
    };
    let mut b = [0u8; 1024];
    let n = map(b.as_mut_ptr(), b.len());
    if n > 0 || u.is_empty() { return b[..n].to_vec(); }
    let mut v = vec![0; map(ptr::null_mut(), 0)]; // a very long one: ask for its size first
    if !v.is_empty() { map(v.as_mut_ptr(), v.len()); }
    v
}

/// Both dates count: a file unpacked a minute ago keeps the date of the change it has in its archive.
fn old_enough(m: &fs::Metadata, min_age: Duration) -> bool {
    [m.modified(), m.created()].into_iter().all(|t| t.ok().and_then(|t| SystemTime::now().duration_since(t).ok()).is_some_and(|a| a >= min_age))
}

fn reparse(m: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    m.file_attributes() & 0x400 != 0
}

/// Younger files in a Temp folder may belong to an installer that is running or waits for a reboot.
pub const TEMP_AGE: Duration = Duration::from_secs(24 * 3600);

/// Deletes the files under `dir` that are at least `min_age` old, and folders of that age once they are empty; files in use,
/// links and junctions are left alone. Returns (bytes freed, files deleted).
pub fn clean_dir(dir: &Path, min_age: Duration) -> (u64, u32) {
    let (mut bytes, mut files) = (0u64, 0u32);
    let Ok(rd) = fs::read_dir(dir) else { return (0, 0) };
    for e in rd.flatten() {
        let Ok(m) = fs::symlink_metadata(e.path()) else { continue };
        if reparse(&m) {
            continue;
        }
        if m.is_dir() {
            let (b, f) = clean_dir(&e.path(), min_age);
            (bytes, files) = (bytes + b, files + f);
            if old_enough(&m, min_age) {
                let _ = fs::remove_dir(e.path()); // only succeeds when empty
            }
        } else if old_enough(&m, min_age) && fs::remove_file(e.path()).is_ok() {
            (bytes, files) = (bytes + m.len(), files + 1);
        }
    }
    (bytes, files)
}

/// Bytes of the files under `dir` that `clean_dir` could delete.
pub fn dir_bytes(dir: &Path, min_age: Duration) -> u64 {
    let Ok(rd) = fs::read_dir(dir) else { return 0 };
    rd.flatten()
        .filter_map(|e| Some((e.path(), fs::symlink_metadata(e.path()).ok()?)))
        .filter(|(_, m)| !reparse(m))
        .map(|(p, m)| if m.is_dir() { dir_bytes(&p, min_age) } else if old_enough(&m, min_age) { m.len() } else { 0 })
        .sum()
}

/// `NUL`, `CON`, `COM1`...: in any folder Windows takes the name for a device, not a file.
pub fn is_device_name(name: &str) -> bool {
    let n = name.to_ascii_uppercase();
    matches!(n.as_str(), "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$")
        || n.strip_prefix("COM").or_else(|| n.strip_prefix("LPT")).is_some_and(|d| matches!(d, "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "¹" | "²" | "³"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_real_file_and_directory_are_supported_but_namespaces_stay_in_windows() {
        let dir = std::env::current_dir().unwrap();
        let file = dir.join("Cargo.toml");
        assert_eq!(Target::explorer_args(&format!("/select,\"{}\"", file.display())), Some(Target::Select(file.to_string_lossy().into())));
        assert_eq!(Target::explorer_args(&format!("/e,\"{}\"", dir.display())), Some(Target::Directory(dir.to_string_lossy().into())));
        for address in ["shell:MyComputerFolder", "shell:ControlPanelFolder", "ms-settings:", "/factory,{1234} -Embedding"] {
            assert_eq!(Target::explorer_args(address), None);
        }
    }

    #[test]
    fn cleaning_removes_old_files_and_empty_folders_and_counts_them() {
        let d = std::env::temp_dir().join(format!("rs-clean-test-{}", std::process::id()));
        std::fs::create_dir_all(d.join("sub/deeper")).unwrap();
        std::fs::write(d.join("a.tmp"), [0u8; 10]).unwrap();
        std::fs::write(d.join("sub/deeper/b.tmp"), [0u8; 5]).unwrap();
        assert_eq!(dir_bytes(&d, Duration::from_secs(3600)), 0); // too new for a real clean
        assert_eq!(clean_dir(&d, Duration::from_secs(3600)), (0, 0));
        std::fs::create_dir(d.join("fresh")).unwrap();
        clean_dir(&d, Duration::from_secs(3600));
        assert!(d.join("fresh").is_dir(), "a folder a program has just made is about to be used");
        assert_eq!(dir_bytes(&d, Duration::ZERO), 15);
        assert_eq!(clean_dir(&d, Duration::ZERO), (15, 2));
        assert_eq!(std::fs::read_dir(&d).unwrap().count(), 0);
        std::fs::remove_dir(&d).unwrap();
    }

    #[test]
    fn a_file_just_unpacked_with_an_old_date_stays() {
        use std::os::windows::fs::FileTimesExt;
        let d = std::env::temp_dir().join(format!("rs-clean-unpacked-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let old = SystemTime::now() - Duration::from_secs(48 * 3600);
        let f = std::fs::File::create(d.join("setup.dll")).unwrap();
        f.set_times(std::fs::FileTimes::new().set_modified(old)).unwrap();
        assert_eq!((dir_bytes(&d, TEMP_AGE), clean_dir(&d, TEMP_AGE)), (0, (0, 0)));
        f.set_times(std::fs::FileTimes::new().set_modified(old).set_created(old)).unwrap();
        drop(f);
        assert_eq!(clean_dir(&d, TEMP_AGE), (0, 1));
        std::fs::remove_dir(&d).unwrap();
    }
}
