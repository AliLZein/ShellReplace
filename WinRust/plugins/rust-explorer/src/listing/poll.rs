//! Polling policy for the active folder.

use std::path::{Component, Path, PathBuf, Prefix};
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
use std::time::{Duration, Instant, SystemTime};

const NETWORK_INTERVAL: Duration = Duration::from_secs(6);

pub(super) fn network_due(last: Option<Instant>, now: Instant) -> bool {
    last.is_none_or(|last| now.duration_since(last) >= NETWORK_INTERVAL)
}

// An unlisted drive uses the network worker too, so a disconnected mapping cannot occupy the local worker.
pub(super) fn network_path(dir: &Path, local_drive: impl FnOnce(u8) -> bool) -> Option<bool> {
    match dir.components().next() {
        Some(Component::Prefix(p)) => match p.kind() {
            Prefix::UNC(_, _) | Prefix::VerbatimUNC(_, _) => Some(true),
            Prefix::Disk(letter) | Prefix::VerbatimDisk(letter) => Some(!local_drive(letter)),
            _ => None,
        },
        _ => Some(false),
    }
}

pub(super) struct ScanGuard<'a>(&'a AtomicBool);

impl<'a> ScanGuard<'a> {
    pub(super) fn claim(busy: &'a AtomicBool) -> Option<Self> {
        if busy.swap(true, Relaxed) { None } else { Some(Self(busy)) }
    }
}

impl Drop for ScanGuard<'_> {
    fn drop(&mut self) { self.0.store(false, Relaxed); }
}

pub(crate) struct View { pub(super) era: u32, pub(super) dir: PathBuf, pub(super) sort: (usize, bool) }

impl View {
    pub(super) fn matches(&self, era: u32, dir: &Path, sort: (usize, bool)) -> bool {
        self.era == era && self.dir == dir && self.sort == sort
    }
}

/// The folder's time and what `read` finds; None = nothing to see: a local folder with the time `seen`, unless `look` asks for
/// files changed in place.
pub(super) fn snapshot<T>(
    network: bool, look: bool, seen: Option<SystemTime>, modified: impl FnOnce() -> Option<SystemTime>, read: impl FnOnce() -> Option<T>,
) -> Option<(Option<SystemTime>, T)> {
    // Network folder times can stay unchanged. Always read the rows when a network poll is due.
    if network { return Some((None, read()?)); }
    let now = modified();
    if now == seen && !look { return None; }
    Some((now, read()?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{ffi::OsString, fs, os::windows::fs::OpenOptionsExt, sync::mpsc::channel, thread};

    struct Temp(PathBuf);

    impl Temp {
        fn new() -> Self {
            let stamp = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_nanos();
            let root = std::env::temp_dir().join(format!("winrust-2677-{}-{stamp}", std::process::id()));
            fs::create_dir(&root).unwrap();
            Self(root)
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) { let _ = fs::remove_dir_all(&self.0); }
    }

    fn names(dir: &Path) -> Option<Vec<OsString>> {
        fs::read_dir(dir).ok()?.map(|entry| entry.map(|e| e.file_name())).collect::<Result<Vec<_>, _>>().ok()
    }

    #[test]
    fn unc_and_mapped_paths_use_the_network_worker() {
        let network = |p| network_path(Path::new(p), |letter| letter == b'C');
        assert_eq!(network(r"\\server\share"), Some(true));
        assert_eq!(network(r"\\?\UNC\server\share\folder"), Some(true));
        assert_eq!(network(r"z:\folder"), Some(true));
        assert_eq!(network(r"\\?\Z:\folder"), Some(true));
        assert_eq!(network(r"c:\folder"), Some(false));
        assert_eq!(network(r"\\.\PhysicalDrive0"), None);
    }

    #[test]
    fn network_scans_are_throttled() {
        let now = Instant::now();
        assert!(network_due(None, now));
        assert!(!network_due(Some(now), now + Duration::from_millis(5_999)));
        assert!(network_due(Some(now), now + Duration::from_secs(6)));
    }

    #[test]
    fn a_stalled_network_worker_does_not_queue_or_take_the_local_slot() {
        static NETWORK: AtomicBool = AtomicBool::new(false);
        let local = AtomicBool::new(false);
        let (release, wait) = channel::<()>();
        let network = ScanGuard::claim(&NETWORK).unwrap();
        let worker = thread::spawn(move || { let _guard = network; let _ = wait.recv(); });
        for _ in 0..10 { assert!(ScanGuard::claim(&NETWORK).is_none()); }
        assert!(ScanGuard::claim(&local).is_some());
        release.send(()).unwrap();
        worker.join().unwrap();
        assert!(ScanGuard::claim(&NETWORK).is_some());
    }

    #[test]
    fn a_result_from_before_navigation_or_resorting_is_stale() {
        let dir = PathBuf::from(r"\\server\share");
        let view = View { era: 4, dir: dir.clone(), sort: (0, true) };
        assert!(view.matches(4, &dir, (0, true)));
        assert!(!view.matches(6, &dir, (0, true))); // returned to the same folder while the worker was reading
        assert!(!view.matches(4, Path::new(r"C:\elsewhere"), (0, true)));
        assert!(!view.matches(4, &dir, (1, false)));
    }

    #[test]
    fn local_scans_still_require_a_changed_timestamp() {
        let temp = Temp::new();
        {
            // Open the test directory itself so the original timestamp is safely distinct from the new file's.
            let handle = fs::OpenOptions::new().access_mode(0x100).custom_flags(0x02000000).open(&temp.0).unwrap();
            handle.set_times(fs::FileTimes::new().set_modified(SystemTime::UNIX_EPOCH)).unwrap();
        }
        let modified = || fs::metadata(&temp.0).and_then(|m| m.modified()).ok();
        let seen = modified();
        assert_eq!(snapshot::<()>(false, false, seen, modified, || panic!("unchanged folder was read")), None);
        assert_eq!(snapshot(false, true, seen, modified, || names(&temp.0)), Some((seen, vec![])), "asked to look all the same");
        fs::write(temp.0.join("local.txt"), b"test").unwrap();
        let now = modified();
        assert_ne!(seen, now);
        assert_eq!(snapshot(false, false, seen, modified, || names(&temp.0)), Some((now, vec!["local.txt".into()])));
    }

    #[test]
    fn network_poll_simulation_sees_create_rename_delete_and_recovers_from_a_read_error() {
        let temp = Temp::new();
        let dir = temp.0.join("folder");
        fs::create_dir(&dir).unwrap();
        let seen = Some(SystemTime::UNIX_EPOCH);
        let scan = || snapshot(true, false, seen, || panic!("network folder time was read"), || names(&dir));
        assert_eq!(scan(), Some((None, vec![])));
        fs::write(dir.join("new.txt"), b"test").unwrap();
        assert_eq!(scan(), Some((None, vec!["new.txt".into()])));
        fs::rename(dir.join("new.txt"), dir.join("renamed.txt")).unwrap();
        assert_eq!(scan(), Some((None, vec!["renamed.txt".into()])));
        fs::remove_file(dir.join("renamed.txt")).unwrap();
        assert_eq!(scan(), Some((None, vec![])));
        fs::remove_dir(&dir).unwrap();
        assert_eq!(scan(), None);
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("reconnected.txt"), b"test").unwrap();
        assert_eq!(scan(), Some((None, vec!["reconnected.txt".into()])));
    }
}
