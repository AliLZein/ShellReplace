//! How often each app was started: `%APPDATA%\topbar-usage.txt`, one "name<TAB>count" line per app, by lower-case name
//! (a shortcut's file name, an Apps folder entry's display name). Start (topbar) and the search card (rs-launcher) both
//! rank apps by it and both count launches into it, so each process rereads the file when the other one changed it,
//! counts on top of what is on disk, and replaces the file in one step.
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, Instant, SystemTime},
};

const FILE: &str = "topbar-usage.txt";
/// How long a read is trusted before the file's time is checked again: sorting asks for hundreds of counts in a row.
const RECHECK: Duration = Duration::from_secs(1);

pub fn file() -> PathBuf {
    PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join(FILE)
}

/// The counts in the file's text; lines that do not parse are skipped.
pub fn parse(text: &str) -> HashMap<String, u32> {
    text.lines().filter_map(|l| l.rsplit_once('\t')).filter_map(|(k, n)| Some((k.to_string(), n.trim().parse().ok()?))).collect()
}

/// The file's text for `counts`, sorted by name so it does not change order on every write.
pub fn format(counts: &HashMap<String, u32>) -> String {
    let mut v: Vec<_> = counts.iter().collect();
    v.sort();
    v.into_iter().map(|(k, n)| format!("{k}\t{n}\n")).collect()
}

#[derive(Default)]
struct Cache {
    counts: HashMap<String, u32>,
    modified: Option<SystemTime>, // of the file when it was read
    checked: Option<Instant>,
}

impl Cache {
    fn modified(path: &Path) -> Option<SystemTime> {
        std::fs::metadata(path).and_then(|m| m.modified()).ok()
    }

    /// False when the file is there but cannot be read: the counts stay as they were.
    fn reload(&mut self, path: &Path) -> bool {
        let modified = Self::modified(path);
        let Ok(text) = crate::style::read_or_missing(path) else { return false };
        self.modified = modified;
        self.counts = parse(&text);
        self.checked = Some(Instant::now());
        true
    }

    fn fresh(&mut self) -> &HashMap<String, u32> {
        if self.checked.is_none_or(|t| t.elapsed() >= RECHECK) {
            let path = file();
            if self.checked.is_none() || Self::modified(&path) != self.modified {
                self.reload(&path);
            }
            self.checked = Some(Instant::now());
        }
        &self.counts
    }
}

static CACHE: Mutex<Option<Cache>> = Mutex::new(None);

/// Runs `f` on the counts (read again if the file changed since).
pub fn with<R>(f: impl FnOnce(&HashMap<String, u32>) -> R) -> R {
    f(CACHE.lock().unwrap().get_or_insert_with(Cache::default).fresh())
}

/// Launches of the app called `name` (lower case).
pub fn count(name: &str) -> u32 {
    with(|m| m.get(name).copied().unwrap_or(0))
}

fn write_at(path: &Path, counts: &HashMap<String, u32>) -> bool {
    crate::style::write_atomic_bytes(path, format(counts).as_bytes()).is_ok()
}

/// Counts one launch of the app called `name`: on top of the file as it is now (the other program may have counted
/// since), written to a per-process side file and moved over the old one, so a reader never sees half a file.
pub fn bump(name: &str) {
    let mut g = CACHE.lock().unwrap();
    bump_at(g.get_or_insert_with(Cache::default), &file(), name);
}

fn bump_at(c: &mut Cache, path: &Path, name: &str) {
    if !c.reload(path) {
        return; // writing now would replace every count in the file
    }
    let entry = c.counts.entry(name.to_lowercase()).or_insert(0);
    *entry = entry.saturating_add(1);
    if write_at(path, &c.counts) {
        c.modified = Cache::modified(path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_and_format_round_trip() {
        let m = parse("visual studio code\t12\nbroken line\noutlook\t3\nbad\tx\n");
        assert_eq!(m.len(), 2);
        assert_eq!(m["visual studio code"], 12);
        assert_eq!(format(&m), "outlook\t3\nvisual studio code\t12\n");
        assert_eq!(parse(&format(&m)), m);
    }

    #[test]
    fn a_name_may_contain_tabs_the_count_is_after_the_last() {
        assert_eq!(parse("odd\tname\t4\n")["odd\tname"], 4);
    }

    #[test]
    fn a_launch_does_not_overwrite_an_unreadable_file() {
        let path = std::env::temp_dir().join(format!("winrust-usage-unreadable-{}.txt", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let mut c = Cache::default();
        bump_at(&mut c, &path, "App");
        bump_at(&mut c, &path, "App");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "app\t2\n", "a missing file is created");

        let other = b"\xff\xfea\0p\0p\0\t\x009\0"; // UTF-16
        std::fs::write(&path, other).unwrap();
        bump_at(&mut c, &path, "App");
        let left = std::fs::read(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        assert_eq!(left, other);
        assert_eq!(c.counts["app"], 2, "the counts read before stay in use");
    }

    #[test]
    fn write_at_replaces_file_without_leaving_temp_file() {
        let dir = std::env::temp_dir().join(format!("winrust-usage-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("topbar-usage.txt");
        let counts = HashMap::from([("app".to_string(), 3)]);
        assert!(write_at(&path, &counts));
        assert_eq!(parse(&std::fs::read_to_string(&path).unwrap()), counts);

        // When target path is a directory, replacement fails and the temp file must be removed.
        let bad_dir = dir.join("target-is-dir");
        std::fs::create_dir_all(&bad_dir).unwrap();
        assert!(!write_at(&bad_dir, &counts));

        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().ends_with(".tmp"))
            .collect();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(leftovers.is_empty(), "leftover tmp files: {leftovers:?}");
    }
}
