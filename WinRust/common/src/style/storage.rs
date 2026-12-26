//! Shared %ProgramData%\WinRust file paths and atomic ACL-preserving reads/writes.
use std::{
    io,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering::Relaxed},
};

/// Every shared file under %ProgramData%\WinRust that non-elevated settings apps may update.
pub const SHARED_FILES: &[&str] = &[
    "style.txt", "colors.txt", "side.txt", "autohide.txt", "bar-size.txt", "icon-size.txt",
    "bar-opacity.txt", "align-left.txt", "start-left.txt", "floating.txt", "themes.txt",
    "lang.txt", "glass.txt", "dock-apps.txt", "oxid-welcome.txt", "icons.txt",
    "windows-looks.txt", "tray-all.txt", "alttab-monitor.txt", "ui-font.txt", "corners.txt",
];

/// %ProgramData%\WinRust, where shared look and bar settings live.
pub fn data_dir() -> Option<PathBuf> {
    Some(PathBuf::from(crate::launch::program_data_dir()).join("WinRust"))
}

/// %ProgramData%\WinRust\`name`.
pub fn data_file(name: &str) -> Option<PathBuf> {
    data_dir().map(|d| d.join(name))
}

pub(super) fn read_file_in(dir: Option<&Path>, name: &str) -> Option<String> {
    std::fs::read_to_string(dir?.join(name)).ok()
}

pub(crate) fn read_file(name: &str) -> Option<String> {
    read_file_in(data_dir().as_deref(), name)
}

/// The file's text, "" when there is no file. Any other error is returned: a caller that writes the file back must not
/// take a file it could not read (saved as UTF-16, locked) for an empty one.
pub fn read_or_missing(path: &Path) -> io::Result<String> {
    match std::fs::read_to_string(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        r => r,
    }
}

#[cfg(windows)]
fn replace_preserving_acl(target: &Path, tmp: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{REPLACEFILE_IGNORE_MERGE_ERRORS, ReplaceFileW};
    let to_wide = |p: &Path| -> Vec<u16> {
        p.as_os_str().encode_wide().chain(std::iter::once(0)).collect()
    };
    let t = to_wide(target);
    let r = to_wide(tmp);
    let ok = unsafe {
        ReplaceFileW(
            t.as_ptr(),
            r.as_ptr(),
            std::ptr::null(),
            REPLACEFILE_IGNORE_MERGE_ERRORS,
            std::ptr::null(),
            std::ptr::null(),
        )
    };
    if ok != 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

#[cfg(windows)]
pub(super) fn keep_tmp_on_replace_error(err: &io::Error) -> bool {
    use windows_sys::Win32::Foundation::{ERROR_UNABLE_TO_MOVE_REPLACEMENT, ERROR_UNABLE_TO_MOVE_REPLACEMENT_2};
    // With lpBackupFileName = null, 1176 leaves tmp as the only copy and 1177 leaves the original under a temp name.
    matches!(err.raw_os_error().map(|c| c as u32), Some(ERROR_UNABLE_TO_MOVE_REPLACEMENT | ERROR_UNABLE_TO_MOVE_REPLACEMENT_2))
}

pub(super) fn split_atomic_target(path: &Path) -> io::Result<(&Path, &std::ffi::OsStr)> {
    let raw = path.as_os_str().as_encoded_bytes();
    let bad_tail = raw.last().is_some_and(|&b| std::path::is_separator(b as char))
        || raw == b"."
        || raw.ends_with(b"/.")
        || (cfg!(windows) && raw.ends_with(b"\\."));
    let Some(name) = (!bad_tail).then(|| path.file_name()).flatten() else {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "path has no file name"));
    };
    let dir = match path.parent() {
        Some(p) if !p.as_os_str().is_empty() => p,
        _ => Path::new("."),
    };
    Ok((dir, name))
}

pub(super) fn write_tmp(dir: &Path, name: &std::ffi::OsStr, bytes: &[u8]) -> io::Result<PathBuf> {
    use std::io::Write;
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let mut tmp_name = std::ffi::OsString::from(".");
    tmp_name.push(name);
    tmp_name.push(format!(".{}.{}.tmp", std::process::id(), SEQ.fetch_add(1, Relaxed)));
    let tmp = dir.join(tmp_name);
    let mut f = std::fs::OpenOptions::new().write(true).create_new(true).open(&tmp)?;
    if let Err(e) = f.write_all(bytes) {
        drop(f);
        let _ = std::fs::remove_file(&tmp);
        return Err(e);
    }
    Ok(tmp)
}

pub(super) fn rename_or_cleanup(tmp: &Path, target: &Path) -> io::Result<()> {
    let res = std::fs::rename(tmp, target);
    if res.is_err() {
        let _ = std::fs::remove_file(tmp);
    }
    res
}

/// Writes `bytes` to `path` via a unique sibling temp file and replaces it atomically with `rename`.
pub fn write_atomic_bytes(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let (dir, name) = split_atomic_target(path)?;
    if path.parent().is_some_and(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = write_tmp(dir, name, bytes)?;
    rename_or_cleanup(&tmp, path)
}

/// Writes `text` to `dir/name` via a unique sibling temp file and replaces it atomically with `rename`.
pub(crate) fn write_atomic(dir: &Path, name: &str, text: &str) -> io::Result<()> {
    std::fs::create_dir_all(dir)?;
    let tmp = write_tmp(dir, std::ffi::OsStr::new(name), text.as_bytes())?;
    rename_or_cleanup(&tmp, &dir.join(name))
}

pub(super) fn write_file_in(dir: Option<&Path>, name: &str, text: &str) -> io::Result<()> {
    let dir = dir.ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "ProgramData"))?;
    std::fs::create_dir_all(dir)?;
    let target = dir.join(name);
    let res = write_tmp(dir, std::ffi::OsStr::new(name), text.as_bytes()).and_then(|tmp| {
        #[cfg(windows)]
        {
            // Preserve the target file's existing per-file ACL when replacing a shared file.
            match replace_preserving_acl(&target, &tmp) {
                Ok(()) => Ok(()),
                Err(e) if e.kind() == io::ErrorKind::NotFound => rename_or_cleanup(&tmp, &target),
                Err(e) => {
                    if !keep_tmp_on_replace_error(&e) {
                        let _ = std::fs::remove_file(&tmp);
                    }
                    Err(e)
                }
            }
        }
        #[cfg(not(windows))]
        rename_or_cleanup(&tmp, &target)
    });
    match res {
        Ok(()) => Ok(()),
        // Non-elevated settings apps may have ACL write access to an existing shared file without directory-create permission.
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => std::fs::write(&target, text),
        Err(e) => Err(e),
    }
}

pub(crate) fn write_file(name: &str, text: &str) -> io::Result<()> {
    write_file_in(data_dir().as_deref(), name, text)
}

pub(super) fn is_writable_in(dir: Option<&Path>, name: &str) -> bool {
    let Some(path) = dir.map(|d| d.join(name)) else { return false };
    !path.exists() || std::fs::OpenOptions::new().append(true).open(&path).is_ok()
}

/// True when `name` under %ProgramData%\WinRust does not exist yet or can be opened for writing.
pub fn is_writable(name: &str) -> bool {
    is_writable_in(data_dir().as_deref(), name)
}
