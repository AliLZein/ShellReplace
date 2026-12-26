//! Read-only path and directory inspection helpers for the cleaner.
use crate::*;
use std::time::Duration;

pub(super) fn size_of(p: &Path) -> u64 { if p.is_dir() { dir_size(p) } else { p.metadata().map_or(0, |m| m.len()) } }

/// True when `p` or a folder above it is a symlink or junction. A user can put one in place of %TEMP%, a cache or the
/// quarantine, and this elevated process would then delete or move what it points at.
// shortcut: checked right before use, not held open: a swap during the operation itself still wins; open by handle if that matters.
pub(super) fn linked(p: &Path) -> bool { p.ancestors().any(|a| a.symlink_metadata().is_ok_and(|m| m.file_type().is_symlink())) }

/// True when `p` resides on `drive` (handles `D:\...` and `\\?\D:\...`, case-insensitively).
pub(super) fn on_drive(p: &Path, drive: char) -> bool {
    matches!(p.components().next(), Some(std::path::Component::Prefix(pre))
        if matches!(pre.kind(), std::path::Prefix::Disk(d) | std::path::Prefix::VerbatimDisk(d) if (d as char).eq_ignore_ascii_case(&drive)))
}

/// True when nothing touched the file (written, read, created) for `days`.
pub(super) fn quiet_for(m: &fs::Metadata, days: u64) -> bool {
    [m.modified(), m.accessed(), m.created()].into_iter().flatten().max()
        .is_some_and(|t| t.elapsed().is_ok_and(|e| e > Duration::from_secs(days.saturating_mul(86400))))
}

/// A dir is idle when it and everything inside it (without following symlinks/junctions) are quiet for `days`.
pub(super) fn idle(p: &Path, days: u64) -> bool {
    let Ok(m) = p.symlink_metadata() else { return false };
    !m.file_type().is_symlink() && m.is_dir() && idle_dir(p, &m, days, 64)
}

fn idle_dir(p: &Path, m: &fs::Metadata, days: u64, depth: usize) -> bool {
    if !quiet_for(m, days) || depth == 0 { return false; }
    let Ok(rd) = fs::read_dir(p) else { return false };
    for e in rd {
        let Ok(e) = e else { return false };
        let q = e.path();
        let Ok(em) = q.symlink_metadata() else { return false };
        if em.file_type().is_symlink() { continue; }
        if em.is_dir() {
            if !idle_dir(&q, &em, days, depth - 1) { return false; }
        } else if !quiet_for(&em, days) {
            return false;
        }
    }
    true
}

pub(super) fn subdirs(base: &Path, pred: impl Fn(&str) -> bool) -> Vec<PathBuf> {
    fs::read_dir(base).into_iter().flatten().flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()) && pred(&e.file_name().to_string_lossy())).map(|e| e.path()).collect()
}

/// Is this file inside the user's profile? Both in lower case, `profile` with its closing backslash.
pub(super) fn in_profile(path: &str, profile: &str) -> bool {
    profile.len() >= 3 && path.starts_with(profile)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::SystemTime;

    #[test]
    fn big_files_are_looked_for_inside_the_profile_only() {
        let me = r"c:\users\me\";
        assert!(in_profile(r"c:\users\me\videos\a.mkv", me));
        for other in [r"c:\users\other\a.mkv", r"c:\users\me2\a.mkv", r"c:\a.mkv", r"c:\", r"d:\users\me\videos\a.mkv"] { assert!(!in_profile(other, me), "{other}"); }
    }

    #[test]
    fn on_drive_matches_normal_and_extended_prefixes() {
        for p in [r"D:\foo\bar", r"d:\foo\bar", "D:/foo/bar", r"\\?\D:\foo\bar", r"\\?\d:\foo\bar"] {
            assert!(on_drive(Path::new(p), 'D') && on_drive(Path::new(p), 'd'), "{p}");
            assert!(!on_drive(Path::new(p), 'C'), "{p}");
        }
        for p in [r"\\server\share\foo", r"\\?\UNC\server\share\foo", r"relative\path", r"\rooted\path", ""] {
            assert!(!on_drive(Path::new(p), 'D') && !on_drive(Path::new(p), 'C'), "{p}");
        }
    }

    #[test]
    fn junctions_and_everything_under_them_are_linked() {
        let d = env::temp_dir().join(format!("rs-du-test-linked-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(d.join("real/sub")).unwrap();
        let link = d.join("link");
        assert!(std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(&link).arg(d.join("real")).output().unwrap().status.success());
        assert!(!linked(&d.join("real/sub")) && !linked(&d.join("missing")));
        assert!(linked(&link) && linked(&link.join("sub")));
        fs::remove_dir(&link).unwrap(); // the junction itself, never its target
        assert!(d.join("real/sub").is_dir());
        let _ = fs::remove_dir_all(&d);
    }

    fn set_times(p: &Path, t: SystemTime) {
        use std::os::windows::fs::{FileTimesExt, OpenOptionsExt};
        let mut o = fs::OpenOptions::new();
        o.write(true);
        if p.is_dir() { o.custom_flags(0x0200_0000); } // FILE_FLAG_BACKUP_SEMANTICS
        o.open(p).unwrap().set_times(fs::FileTimes::new().set_created(t).set_modified(t).set_accessed(t)).unwrap();
    }

    #[test]
    fn idle_fails_closed_on_missing_and_unreadable_dirs() {
        struct Guard(PathBuf, PathBuf);
        impl Drop for Guard {
            fn drop(&mut self) {
                let _ = std::process::Command::new(winrust_common::launch::system_program("icacls"))
                    .arg(&self.1).args(["/remove:d", "*S-1-1-0", "/Q"]).output();
                let _ = fs::remove_dir_all(&self.0);
            }
        }
        let d = env::temp_dir().join(format!("rs-du-test-idle-unreadable-{}", std::process::id()));
        let locked = d.join("locked");
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(&locked).unwrap();
        let _guard = Guard(d.clone(), locked.clone());
        set_times(&locked, SystemTime::now() - Duration::from_secs(60 * 86400));
        assert!(!idle(&d.join("missing"), 30));
        assert!(idle(&locked, 30));
        assert!(std::process::Command::new(winrust_common::launch::system_program("icacls"))
            .arg(&locked).args(["/deny", "*S-1-1-0:(RD)", "/Q"]).output().unwrap().status.success());
        assert!(locked.symlink_metadata().is_ok() && fs::read_dir(&locked).is_err());
        assert!(!idle(&locked, 30));
    }

    #[test]
    fn idle_checks_nested_files_and_skips_junctions() {
        let d = env::temp_dir().join(format!("rs-du-test-idle-nested-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        let target = d.join("target");
        let deps = target.join("debug").join("deps");
        fs::create_dir_all(&deps).unwrap();
        let old_file = deps.join("old.rlib");
        fs::write(&old_file, b"old").unwrap();
        let old = SystemTime::now() - Duration::from_secs(60 * 86400);
        for p in [&old_file, &deps, &target.join("debug"), &target] { set_times(p, old); }
        assert!(idle(&target, 30));

        // Active build writes a nested file under target/debug/deps/ even if target/ itself stays old.
        let fresh = deps.join("fresh.rlib");
        fs::write(&fresh, b"new").unwrap();
        for p in [&deps, &target.join("debug"), &target] { set_times(p, old); }
        assert!(!idle(&target, 30));
        fs::remove_file(&fresh).unwrap();

        // A junction pointing at a fresh directory outside target/ must not be followed.
        let outside = d.join("outside");
        fs::create_dir_all(&outside).unwrap();
        fs::write(outside.join("active.txt"), b"now").unwrap();
        let link = target.join("link");
        assert!(std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(&link).arg(&outside).output().unwrap().status.success());
        for p in [&deps, &target.join("debug"), &target] { set_times(p, old); }
        assert!(idle(&target, 30));
        assert!(!idle(&link, 30));
        fs::remove_dir(&link).unwrap();
        let _ = fs::remove_dir_all(&d);
    }
}
