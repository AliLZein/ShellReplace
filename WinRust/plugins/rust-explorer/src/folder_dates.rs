//! Opt-in timestamp updates for direct subdirectories of the current view.
use super::*;
use std::{os::windows::fs::OpenOptionsExt, sync::Mutex, time::{Duration, Instant}};

fn setting(name: &str, default: u32) -> u32 {
    winrust_common::reg::get_dword(r"HKCU\Software\WinRust\Enhancements", name).unwrap_or(default)
}

fn indexed_children(dir: &Path, limit: u32) -> Option<Vec<PathBuf>> {
    let r = everything::query(&format!("parent:\"{}\" folder:", dir.to_str()?), limit, false, 1)?;
    checked_children(dir, limit, r)
}

fn checked_children(dir: &Path, limit: u32, r: everything::Results) -> Option<Vec<PathBuf>> {
    if r.total >= limit || r.total as usize != r.items.len() { return None; }
    r.items.into_iter().map(|(p, _)| (p.parent() == Some(dir)).then_some(p)).collect()
}

fn indexed_file(folder: &Path) -> Option<PathBuf> {
    let r = everything::query(&format!("\"{}\\\" file:", folder.to_str()?), 1, false, 14)?;
    let (file, _) = r.items.into_iter().next()?;
    Some(file)
}

// A partial walk cannot establish a newest timestamp. Share a budget across this entire pass.
struct Walk {
    left: usize,
    until: Instant,
}

impl Walk {
    fn take(&mut self) -> Option<()> {
        self.left = self.left.checked_sub(1)?;
        (Instant::now() < self.until).then_some(())
    }

    fn children(&mut self, dir: &Path, limit: u32) -> Option<Vec<PathBuf>> {
        let mut paths = Vec::new();
        for entry in fs::read_dir(dir).ok()? {
            self.take()?;
            let entry = entry.ok()?;
            let meta = entry.metadata().ok()?;
            if !meta.is_dir() || meta.file_attributes() & 0x400 != 0 { continue; }
            paths.push(entry.path());
            if paths.len() >= limit as usize { return None; }
        }
        Some(paths)
    }

    fn newest(&mut self, folder: &Path) -> Option<PathBuf> {
        let mut stack = vec![folder.to_owned()];
        let mut best = None;
        while let Some(dir) = stack.pop() {
            self.take()?;
            if fs::symlink_metadata(&dir).ok()?.file_attributes() & 0x400 != 0 { return None; }
            for entry in fs::read_dir(dir).ok()? {
                self.take()?;
                let entry = entry.ok()?;
                let meta = entry.metadata().ok()?;
                if meta.file_attributes() & 0x400 != 0 { continue; }
                if meta.is_dir() {
                    stack.push(entry.path());
                } else if meta.is_file() {
                    let date = meta.modified().ok()?;
                    if best.as_ref().is_none_or(|(t, _)| date > *t) {
                        best = Some((date, entry.path()));
                    }
                }
            }
        }
        best.map(|(_, path)| path)
    }
}

fn candidate(folder: &Path, find: impl FnOnce(&Path) -> Option<PathBuf>) -> Option<(u64, fs::Metadata)> {
    let meta = fs::symlink_metadata(folder).ok()?;
    if !meta.is_dir() || meta.file_attributes() & 0x400 != 0 { return None; }
    let file = find(folder)?;
    // Reject stale paths and nested junctions before writing.
    let relative = file.strip_prefix(folder).ok()?;
    let mut at = folder.to_owned();
    for component in relative.components() {
        let std::path::Component::Normal(name) = component else { return None };
        at.push(name);
        if fs::symlink_metadata(&at).ok()?.file_attributes() & 0x400 != 0 { return None; }
    }
    let newest = fs::symlink_metadata(file).ok()?;
    if !newest.is_file() { return None; }
    Some((meta.last_write_time(), newest))
}

fn update_date(folder: &Path, find: impl FnOnce(&Path) -> Option<PathBuf>, active: impl Fn() -> bool) -> Option<bool> {
    let (original, newest) = candidate(folder, find)?;
    if original == newest.last_write_time() { return Some(false); }
    let date = newest.modified().ok()?;
    // Open the directory itself, never follow a replaced junction.
    let handle = fs::OpenOptions::new().access_mode(0x180).custom_flags(0x02200000).open(folder).ok()?;
    let current = handle.metadata().ok()?;
    if !current.is_dir() || current.file_attributes() & 0x400 != 0 { return None; }
    // A concurrent edit wins over the background refresh.
    if !active() || current.last_write_time() != original { return None; }
    handle.set_modified(date).ok()?;
    Some(true)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode { Off, Display, Write }

fn mode(n: u32) -> Mode {
    match n { 1 => Mode::Display, 2 => Mode::Write, _ => Mode::Off }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Options { mode: Mode, indexed: bool, limit: u32 }

static OPTS_CACHE: Mutex<Option<(Instant, Options, u64)>> = Mutex::new(None);

fn live_options() -> Options {
    Options {
        mode: mode(setting("FolderDateMode", 0)),
        indexed: setting("IndexDates", 0) == 1,
        limit: setting("FolderLimit", 100).clamp(1, 200),
    }
}

fn cached_options() -> (Options, u64) {
    const TTL: Duration = Duration::from_secs(5);
    if let Ok(cache) = OPTS_CACHE.lock() && let Some((at, opts, cooldown)) = *cache && at.elapsed() < TTL {
        return (opts, cooldown);
    }
    let opts = live_options();
    let cooldown = setting("FolderCooldown", 30).clamp(3, 120) as u64;
    if let Ok(mut cache) = OPTS_CACHE.lock() { *cache = Some((Instant::now(), opts, cooldown)); }
    (opts, cooldown)
}

type Dates = std::collections::HashMap<String, (u64, u64)>;
struct View { dir: PathBuf, opts: Options, checked: Instant, dates: Dates }
static VIEW: Mutex<Option<View>> = Mutex::new(None);
static BUSY: AtomicBool = AtomicBool::new(false);
static CHANGED: AtomicBool = AtomicBool::new(false);

fn overlay(rows: &mut [Row], dates: &Dates) {
    for row in rows.iter_mut().filter(|r| r.dir && !r.hdr) {
        row.display_date = dates.get(&row.name).and_then(|&(original, shown)| (row.time == original).then_some(shown));
    }
}

pub(super) fn apply(dir: &Path, rows: &mut [Row]) {
    if let Ok(view) = VIEW.lock() && let Some(v) = view.as_ref() && v.dir == dir {
        overlay(rows, &v.dates);
    }
}

fn scan(dir: &Path, opts: Options, era: u32) -> Option<Dates> {
    let root: PathBuf = dir.components().take(2).collect();
    if unsafe { windows_sys::Win32::Storage::FileSystem::GetDriveTypeW(w(&root.to_string_lossy()).as_ptr()) } != 3
        || fs::symlink_metadata(dir).ok()?.file_attributes() & 0x400 != 0 { return None; }
    let active = || wm::LISTING.is_live(era) && !jobs::busy() && live_options() == opts;
    let mut walk = Walk { left: 50_000, until: Instant::now() + Duration::from_secs(2) };
    let paths = if opts.indexed { indexed_children(dir, opts.limit)? } else { walk.children(dir, opts.limit)? };
    let mut dates = Dates::new();
    for p in paths {
        if !active() { return None; }
        let find = |path: &Path| if opts.indexed { indexed_file(path) } else { walk.newest(path) };
        match opts.mode {
            Mode::Off => break,
            Mode::Display => if let Some(pair) = candidate(&p, find) {
                dates.insert(exact::show_name(p.file_name()?), (pair.0, pair.1.last_write_time()));
            },
            Mode::Write => if update_date(&p, find, active) == Some(true) { CHANGED.store(true, Relaxed); },
        }
    }
    Some(dates)
}

// Poll alongside normal folder refresh. Scans never hold the view lock or block the directory reader.
pub(super) fn tick(dir: &Path) -> bool {
    let mut changed = CHANGED.swap(false, Relaxed);
    let (opts, cooldown) = cached_options();
    let Ok(mut view) = VIEW.lock() else { return changed };
    if let Some(v) = view.as_ref() {
        if v.dir != dir || v.opts != opts {
            changed |= !v.dates.is_empty();
            *view = None;
        } else if v.checked.elapsed() < Duration::from_secs(cooldown) {
            return changed;
        }
    }
    if opts.mode == Mode::Off || !dir.is_absolute() || BUSY.swap(true, Relaxed) { return changed; }
    let dir = dir.to_owned();
    let era = wm::LISTING.current();
    drop(view);
    if std::thread::Builder::new().spawn(move || {
        let dates = scan(&dir, opts, era).unwrap_or_default();
        if wm::LISTING.is_live(era) && live_options() == opts && let Ok(mut view) = VIEW.lock() {
            if view.as_ref().map_or(!dates.is_empty(), |v| v.dates != dates) { CHANGED.store(true, Relaxed); }
            *view = Some(View { dir, opts, dates, checked: Instant::now() });
        }
        BUSY.store(false, Relaxed);
    }).is_err() { BUSY.store(false, Relaxed); }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn port_modes_keep_disk_writes_explicit() {
        assert_eq!(mode(0), Mode::Off);
        assert_eq!(mode(1), Mode::Display);
        assert_eq!(mode(2), Mode::Write);
        assert_eq!(mode(3), Mode::Off);
    }
    #[test]
    fn port_folder_limit_is_exclusive_and_requires_a_complete_index() {
        let dir = Path::new(r"C:\parent");
        let check = |limit, total, found: &str| checked_children(dir, limit, everything::Results {
            total, items: vec![(found.into(), None)],
        });
        assert!(check(2, 1, r"C:\parent\one").is_some());
        assert!(check(1, 1, r"C:\parent\one").is_none());
        assert!(check(3, 2, r"C:\parent\one").is_none());
        assert!(check(2, 1, r"C:\parent\one\two").is_none());
        assert!(check(2, 1, r"C:\outside\one").is_none());
    }
    #[test]
    fn port_direct_dates_skip_partial_walks_empty_folders_and_cancelled_writes() {
        let root = env::temp_dir().join(format!("wr-direct-{}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let folder = root.join("папка");
        let nested = folder.join("nested");
        fs::create_dir_all(&nested).unwrap();
        let mut walk = Walk { left: 200, until: Instant::now() + Duration::from_secs(10) };
        assert_eq!(walk.children(&root, 1), None);
        assert_eq!(walk.children(&root, 2), Some(vec![folder.clone()]));
        assert_eq!(walk.newest(&folder), None);
        let file = nested.join("new.txt");
        let date = std::time::SystemTime::now() - Duration::from_secs(3600);
        fs::File::create(&file).unwrap().set_modified(date).unwrap();
        fs::File::create(folder.join("old.txt")).unwrap().set_modified(date - Duration::from_secs(20)).unwrap();
        assert_eq!(walk.newest(&folder), Some(file.clone()));
        let before = fs::metadata(&folder).unwrap().modified().unwrap();
        let (original, newest) = candidate(&folder, |p| walk.newest(p)).unwrap();
        let mut rows = [row("папка".into(), fs::metadata(&folder).ok().as_ref())];
        overlay(&mut rows, &Dates::from([("папка".into(), (original, newest.last_write_time()))]));
        assert_eq!(rows[0].shown_time(), fs::metadata(&file).unwrap().last_write_time());
        assert_eq!(rows[0].time, original);
        assert_eq!(fs::metadata(&folder).unwrap().modified().unwrap(), before);
        assert_eq!(update_date(&folder, |p| walk.newest(p), || false), None);
        assert_eq!(fs::metadata(&folder).unwrap().modified().unwrap(), before);
        assert_eq!(update_date(&folder, |p| walk.newest(p), || true), Some(true));
        assert_eq!(fs::metadata(&folder).unwrap().modified().unwrap(), fs::metadata(file).unwrap().modified().unwrap());
        walk.left = 2;
        assert_eq!(walk.newest(&folder), None);
        walk.left = 100;
        walk.until = Instant::now();
        assert_eq!(walk.newest(&folder), None);
        fs::remove_dir_all(root).unwrap();
    }
    #[test]
    #[ignore = "requires live Everything index"]
    fn port_live_index() {
        let root = env::temp_dir().join(format!("wr-index-тест {}", std::process::id()));
        let folder = root.join("child");
        let nested = folder.join("nested");
        fs::create_dir(&root).unwrap();
        fs::create_dir_all(&nested).unwrap();
        let file = nested.join("new.txt");
        fs::write(&file, b"newest").unwrap();
        let old = folder.join("old.txt");
        fs::write(&old, b"old").unwrap();
        let time = std::time::SystemTime::now() - Duration::from_secs(3600);
        fs::File::options().write(true).open(&old).unwrap().set_modified(time - Duration::from_secs(100)).unwrap();
        fs::File::options().write(true).open(&file).unwrap().set_modified(time).unwrap();
        let mut ok = false;
        for _ in 0..30 {
            std::thread::sleep(Duration::from_millis(300));
            if indexed_children(&root, 100) == Some(vec![folder.clone()]) && update_date(&folder, indexed_file, || true).is_some()
                && fs::metadata(&folder).unwrap().modified().unwrap() == fs::metadata(&file).unwrap().modified().unwrap() {
                ok = true;
                break;
            }
        }
        assert_eq!(update_date(&folder, indexed_file, || true), Some(false));
        fs::remove_dir_all(root).unwrap();
        assert!(ok);
    }
}
