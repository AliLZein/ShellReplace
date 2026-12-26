//! rust-explorer: what is remembered about each folder: its sort order, view and how often it is opened.
//! %APPDATA%\rust-explorer\folders.txt, one folder per line: `column ascending` (or `-`), view (`-`, `d`, `l` or `t<size>`),
//! score, day of the last visit and path, tab-separated. The old 4-column format (without the view) is still read.
//! A cache in memory avoids re-reading the whole file on every navigation; only a changed file stamp reloads it.

use std::{collections::HashMap, hash::{DefaultHasher, Hash, Hasher}, sync::{Mutex, MutexGuard, OnceLock, atomic::{AtomicBool, Ordering::{AcqRel, Release}}}, time::{Duration, SystemTime, UNIX_EPOCH}};

use super::*;

const LIMIT: usize = 400; // folders without a sort order or view of their own; the least used ones are forgotten
const VIEW_LIMIT: usize = 5000; // folders with a saved view: much larger, still bounded
const HALF_LIFE: f32 = 30.0; // days after which a visit counts half
const FLUSH_MS: u64 = 300; // visit-only changes are written after a short pause
const EVERYWHERE: &str = "*"; // no folder has this name: the entry with the order and view of the folders without one of their own

#[derive(Clone, Debug, PartialEq)]
struct Folder { sort: Option<(usize, bool)>, view: Option<(bool, i32)>, score: f32, day: u32, path: String }

impl Folder {
    fn score_on(&self, today: u32) -> f32 { self.score * 0.5f32.powf(today.saturating_sub(self.day) as f32 / HALF_LIFE) }
}

fn parse_view(s: &str) -> Option<(bool, i32)> {
    if s == "d" { return Some((false, 0)); }
    if s == "l" { return Some((true, viewmode::LIST_SIZE)); }
    let size: i32 = s.strip_prefix('t')?.parse().ok()?;
    THUMB_SIZES.contains(&size).then_some((true, size))
}

fn format_view(v: Option<(bool, i32)>) -> String {
    match v {
        None => "-".to_string(),
        Some((false, _)) => "d".to_string(),
        Some((true, size)) if size == viewmode::LIST_SIZE => "l".to_string(),
        Some((true, size)) => format!("t{size}"),
    }
}

fn parse_line(l: &str) -> Option<Folder> {
    let mut f = l.splitn(5, '\t');
    let sort = parse_sort(f.next()?);
    let b = f.next()?;
    // The second column is the view in the 5-column format, or the score in the old 4-column one.
    let (view, score) = if b == "-" || b == "d" || b == "l" || b.starts_with('t') {
        (parse_view(b), f.next()?)
    } else {
        (None, b)
    };
    let score: f32 = score.parse().ok().filter(|s: &f32| s.is_finite() && *s >= 0.0)?;
    let day = f.next()?.parse().ok()?;
    let path = f.next()?.to_string();
    Some(Folder { sort, view, score, day, path })
}

fn parse(text: &str) -> Vec<Folder> { text.lines().filter_map(parse_line).collect() }

fn format(v: &[Folder]) -> String {
    v.iter().map(|f| {
        let sort = f.sort.map_or_else(|| "-".to_string(), |(c, a)| format!("{c} {}", a as u8));
        format!("{sort}\t{}\t{:.3}\t{}\t{}\n", format_view(f.view), f.score, f.day, f.path)
    }).collect()
}

fn norm(path: &str) -> String {
    path.trim_end_matches(['\\', '/']).to_lowercase()
}

#[cfg(test)]
fn find<'a>(v: &'a [Folder], path: &str) -> Option<&'a Folder> { v.iter().find(|f| same_path(&f.path, path)) }

#[cfg(test)]
fn entry<'a>(v: &'a mut Vec<Folder>, path: &str, today: u32) -> &'a mut Folder {
    let i = v.iter().position(|f| same_path(&f.path, path)).unwrap_or_else(|| {
        v.push(Folder { sort: None, view: None, score: 0.0, day: today, path: path.to_string() });
        v.len() - 1
    });
    &mut v[i]
}

fn prune(v: &mut Vec<Folder>, keep: &str, today: u32) {
    while v.iter().filter(|f| f.sort.is_none() && f.view.is_none()).count() > LIMIT {
        let least = v.iter().enumerate().filter(|(_, f)| f.sort.is_none() && f.view.is_none() && !same_path(&f.path, keep))
            .min_by(|a, b| a.1.score_on(today).total_cmp(&b.1.score_on(today))).map(|(i, _)| i);
        let Some(i) = least else { break };
        v.remove(i);
    }
    while v.iter().filter(|f| f.view.is_some()).count() > VIEW_LIMIT {
        let least = v.iter().enumerate().filter(|(_, f)| f.view.is_some() && f.path != EVERYWHERE && !same_path(&f.path, keep))
            .min_by(|a, b| a.1.score_on(today).total_cmp(&b.1.score_on(today))).map(|(i, _)| i);
        let Some(i) = least else { break };
        v.remove(i);
    }
}

/// One point per visit, halved every month: the least used folders are forgotten first.
#[cfg(test)]
fn visit(v: &mut Vec<Folder>, path: &str, today: u32) {
    let f = entry(v, path, today);
    (f.score, f.day) = (f.score_on(today) + 1.0, today);
    prune(v, path, today);
}

fn file() -> PathBuf { place_file().with_file_name("folders.txt") }

fn today() -> u32 { SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| (d.as_secs() / 86_400) as u32) }

struct Cache {
    v: Vec<Folder>,
    index: HashMap<String, usize>, // normalized path -> position in v
    stamp: Option<(u64, u64)>,     // (len, mtime) of folders.txt at the last read/write
    dirty: bool,                   // visits not yet written back
}

static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();
static FLUSHING: AtomicBool = AtomicBool::new(false);

fn cache() -> &'static Mutex<Cache> {
    CACHE.get_or_init(|| Mutex::new(Cache { v: Vec::new(), index: HashMap::new(), stamp: None, dirty: false }))
}

fn reindex(c: &mut Cache) { c.index = c.v.iter().enumerate().map(|(i, f)| (norm(&f.path), i)).collect(); }

fn stamp(f: &Path) -> Option<(u64, u64)> {
    let m = fs::metadata(f).ok()?;
    Some((m.len(), m.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_nanos() as u64))
}

/// None = the file is there but cannot be read now: it must not be replaced by an empty one.
fn read() -> Option<Vec<Folder>> {
    match fs::read(file()) {
        Ok(b) => Some(parse(&String::from_utf8_lossy(&b))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Some(Vec::new()),
        Err(_) => None,
    }
}

fn write(v: &[Folder]) -> std::io::Result<()> {
    let f = file();
    let tmp = f.with_file_name(format!("folders.{}.tmp", std::process::id()));
    fs::create_dir_all(f.parent().unwrap_or(&f))?;
    fs::write(&tmp, format(v)).and_then(|_| fs::rename(&tmp, &f))
        .inspect_err(|_| { let _ = fs::remove_file(&tmp); })
}

/// Locks the cache and reloads it from disk only when the file's stamp changed.
fn synced() -> MutexGuard<'static, Cache> {
    let mut c = cache().lock().unwrap_or_else(|e| e.into_inner());
    let s = stamp(&file());
    if c.stamp != s {
        if let Some(v) = read() {
            c.v = v;
            reindex(&mut c);
            c.stamp = s;
            c.dirty = false;
        }
    }
    c
}

fn flush_dirty() {
    let mut c = synced();
    if !c.dirty { return; }
    prune(&mut c.v, &cur_dir().to_string_lossy(), today());
    reindex(&mut c);
    if write(&c.v).is_ok() {
        c.stamp = stamp(&file());
        c.dirty = false;
    }
}

fn schedule_flush() {
    if FLUSHING.swap(true, AcqRel) { return; }
    std::thread::spawn(|| {
        std::thread::sleep(Duration::from_millis(FLUSH_MS));
        FLUSHING.store(false, Release);
        flush_dirty();
    });
}

/// Re-reads the file before each change: other windows write it too.
fn edit_entry(from: HWND, dir: &Path, today: u32, edit: impl FnOnce(&mut [Folder], usize)) {
    let mut c = synced();
    let key = norm(&dir.to_string_lossy());
    let i = match c.index.get(&key) {
        Some(&i) => i,
        None => {
            c.v.push(Folder { sort: None, view: None, score: 0.0, day: today, path: dir.to_string_lossy().into_owned() });
            let i = c.v.len() - 1;
            c.index.insert(key.clone(), i);
            i
        }
    };
    edit(&mut c.v, i);
    (c.v[i].score, c.v[i].day) = (c.v[i].score_on(today) + 1.0, today);
    prune(&mut c.v, &dir.to_string_lossy(), today);
    reindex(&mut c);
    if write(&c.v).is_ok() {
        c.stamp = stamp(&file());
        c.dirty = false;
    } else {
        c.dirty = true;
    }
    drop(c);
    broadcast(from, id(&key));
}

pub(super) fn changed_msg() -> u32 {
    static MSG: OnceLock<u32> = OnceLock::new();
    *MSG.get_or_init(|| unsafe { RegisterWindowMessageW(crate::w("WinRustFoldersChanged").as_ptr()) })
}

/// A folder in a message to the other windows: each of them is a process of its own, so a path in memory does not reach it.
fn id(key: &str) -> isize {
    let mut h = DefaultHasher::new();
    key.hash(&mut h);
    h.finish() as isize
}

fn broadcast(from: HWND, folder: isize) {
    let m = changed_msg();
    if m != 0 { unsafe { PostMessageW(HWND_BROADCAST, m, from as usize, folder); } }
}

/// Whether the `lp` of a `changed_msg` is about `dir` or a folder above it, whose view `dir` may be shown in.
pub(super) fn changed_is(lp: isize, dir: &Path) -> bool { (!this_pc(dir) && lp == id(EVERYWHERE)) || dir.ancestors().any(|d| lp == id(&norm(&d.to_string_lossy()))) }

/// The view for folders with no entry of their own: the global value before the per-folder migration.
pub(super) fn default_view() -> (bool, i32) {
    static DEFAULT: OnceLock<(bool, i32)> = OnceLock::new();
    *DEFAULT.get_or_init(|| (thumbs_marker().exists(), saved_thumb_size()))
}

/// Details saves size 0 (switched-to icons use `usual`); List keeps `(true, LIST_SIZE)`.
fn sized((thumbs, size): (bool, i32), usual: i32) -> (bool, i32) { (thumbs, if !thumbs && size == 0 { usual } else { size }) }

/// The order and view `dir` is shown in, in one cache lookup.
/// Sort defaults to the one picked for all folders, else Downloads newest first and the rest by name; view defaults to that of
/// the nearest folder above with one, else the one picked for all folders, else `default_view()`, This PC's to details.
pub(super) fn for_dir(dir: &Path) -> ((usize, bool), (bool, i32)) { let c = synced(); resolve(&c.v, &c.index, dir, default_view()) }

fn resolve(v: &[Folder], idx: &HashMap<String, usize>, dir: &Path, usual: (bool, i32)) -> ((usize, bool), (bool, i32)) {
    let pc = this_pc(dir);
    let everywhere = idx.get(EVERYWHERE).filter(|_| !pc).map(|&i| &v[i]);
    let default_sort = everywhere.and_then(|f| f.sort).unwrap_or(if is_downloads(dir) { (1, false) } else { (0, true) });
    let own = idx.get(&norm(&dir.to_string_lossy())).map(|&i| &v[i]);
    let default_v = if pc { (false, usual.1) } else { everywhere.and_then(|f| f.view).map_or(usual, |v| sized(v, usual.1)) };
    let view = own.and_then(|f| f.view).or_else(|| if pc { None } else { view_above(dir, |key| idx.get(key).and_then(|&i| v[i].view)) });
    (own.and_then(|f| f.sort).unwrap_or(default_sort), view.map_or(default_v, |v| sized(v, default_v.1)))
}

/// The view picked for the nearest folder above `dir` that has one. A drive's or share's own root keeps its view to itself:
/// large icons for `D:\` are not meant for everything on it.
fn view_above(dir: &Path, view_of: impl Fn(&str) -> Option<(bool, i32)>) -> Option<(bool, i32)> {
    dir.ancestors().skip(1).filter(|d| d.parent().is_some()).find_map(|d| view_of(&norm(&d.to_string_lossy())))
}

/// The user picked the order shown now for `dir`.
pub(super) fn remember_sort(from: HWND, dir: &Path) {
    if ui::recent() { return; } // the order of the recent files, not of the folder behind them
    let sort = (SORT_COL.load(Relaxed), SORT_ASC.load(Relaxed));
    edit_entry(from, dir, today(), |v, i| v[i].sort = Some(sort));
}

/// The user wants the order shown now in every folder: those picked for single folders go.
pub(super) fn sort_everywhere(from: HWND) {
    let sort = (SORT_COL.load(Relaxed), SORT_ASC.load(Relaxed));
    edit_entry(from, Path::new(EVERYWHERE), today(), |v, i| only_sort(v, i, sort));
}

fn only_sort(v: &mut [Folder], i: usize, sort: (usize, bool)) { v.iter_mut().for_each(|f| f.sort = None); v[i].sort = Some(sort); }

/// The user picked the view `(thumbs, logical size)` shown now for `dir`.
pub(super) fn remember_view(from: HWND, dir: &Path, view: (bool, i32)) { edit_entry(from, dir, today(), |v, i| v[i].view = Some(view)); }

/// The user wants the view shown now in every folder: those picked for single folders go.
pub(super) fn view_everywhere(from: HWND, view: (bool, i32)) { edit_entry(from, Path::new(EVERYWHERE), today(), |v, i| only_view(v, i, view)); }
fn only_view(v: &mut [Folder], i: usize, view: (bool, i32)) { v.iter_mut().for_each(|f| f.view = None); v[i].view = Some(view); }

/// `dir` was opened: score it in memory and write back after a pause.
pub(super) fn visited(dir: &Path) {
    if this_pc(dir) { return; }
    let mut c = synced();
    let key = norm(&dir.to_string_lossy());
    let i = match c.index.get(&key) {
        Some(&i) => i,
        None => {
            c.v.push(Folder { sort: None, view: None, score: 0.0, day: today(), path: dir.to_string_lossy().into_owned() });
            let i = c.v.len() - 1;
            c.index.insert(key, i);
            i
        }
    };
    let day = today();
    (c.v[i].score, c.v[i].day) = (c.v[i].score_on(day) + 1.0, day);
    c.dirty = true;
    drop(c);
    schedule_flush();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_keeps_sort_view_and_visits() {
        let mut v = Vec::new();
        visit(&mut v, r"C:\Users\me\Downloads", 100);
        entry(&mut v, r"c:\users\me\downloads\", 100).sort = Some((1, false));
        entry(&mut v, r"c:\users\me\downloads\", 100).view = Some((true, 96));
        visit(&mut v, r"D:\a b", 100);
        assert_eq!(v.len(), 2, "one entry whatever the case and the last backslash");
        assert_eq!(format(&v), "1 0\tt96\t1.000\t100\tC:\\Users\\me\\Downloads\n-\t-\t1.000\t100\tD:\\a b\n");
        assert_eq!(parse(&format(&v)), v);
        assert_eq!(parse("junk\n9 1\tx\tx\t1\tC:\\\n-\t-\tNaN\t1\tC:\\\n-\t-\t1\t2\n"), []);
    }

    #[test]
    fn old_four_column_rows_are_read_without_a_view() {
        let v = parse("1 0\t1.000\t100\tC:\\Users\\me\\Downloads\n");
        assert_eq!(v.len(), 1);
        assert_eq!(v[0].sort, Some((1, false)));
        assert_eq!(v[0].view, None);
        assert_eq!(v[0].score, 1.0);
        assert_eq!(v[0].path, r"C:\Users\me\Downloads");
    }

    #[test]
    fn view_field_accepts_details_and_known_sizes_only() {
        assert_eq!(parse_view("d"), Some((false, 0)));
        assert_eq!(parse_view("l"), Some((true, viewmode::LIST_SIZE)));
        assert_eq!(parse_view("t256"), Some((true, 256)));
        assert_eq!(parse_view("t16"), Some((true, viewmode::SMALL)));
        assert_eq!(parse_view("t999"), None);
        assert_eq!(sized(parse_view("d").unwrap(), 96), (false, 96));
        assert_eq!(sized(parse_view("l").unwrap(), 96), (true, viewmode::LIST_SIZE));
        assert_eq!(sized((true, 256), 96), (true, 256));
        assert_eq!(parse_view("-"), None);
        assert_eq!(format_view(Some((false, 96))), "d");
        assert_eq!(format_view(Some((true, viewmode::LIST_SIZE))), "l");
        assert_eq!(format_view(Some((true, 96))), "t96");
    }

    #[test]
    fn a_change_names_its_folder_to_the_other_windows() {
        let lp = id(&norm(r"C:\Users\Me\Pictures"));
        assert!(changed_is(lp, Path::new(r"c:\users\me\pictures\")));
        assert!(!changed_is(lp, Path::new(r"C:\Users\Me\Music")));
        assert!(changed_is(id(&norm(EVERYWHERE)), Path::new(r"C:\Users\Me\Music")), "an order for all folders is about each of them");
        assert!(!changed_is(id(&norm(EVERYWHERE)), Path::new(THIS_PC)), "This PC ignores global changes");
    }

    #[test]
    fn a_folder_without_a_view_takes_the_one_of_the_nearest_folder_above() {
        let views = HashMap::from([(r"c:\users\me\pictures", (true, 96)), (r"c:\users\me\pictures\scans", (false, 0)), ("d:", (true, 256)), (r"\\nas\media", (true, 48))]);
        let above = |p: &str| view_above(Path::new(p), |key| views.get(key).copied());
        assert_eq!(above(r"C:\Users\Me\Pictures\2026\May"), Some((true, 96)));
        assert_eq!(above(r"C:\Users\Me\Pictures\Scans\Bills"), Some((false, 0)), "details picked on the way stop it");
        assert_eq!(above(r"C:\Users\Me\Pictures"), None, "its own view is not one from above");
        assert_eq!(above(r"C:\Users\Me\Pictures2\May"), None);
        assert_eq!((above(r"D:\Games"), above(r"\\nas\media\films")), (None, None), "the root of a drive or a share is not passed on");
    }

    #[test]
    fn a_change_is_also_about_the_folders_below() {
        let lp = id(&norm(r"C:\Users\Me\Pictures"));
        assert!(changed_is(lp, Path::new(r"C:\Users\Me\Pictures\2026\May")));
        assert!(!changed_is(lp, Path::new(r"C:\Users\Me")));
    }

    #[test]
    fn an_order_for_all_folders_replaces_the_picked_ones_and_keeps_the_views() {
        let mut v = Vec::new();
        entry(&mut v, r"C:\a", 1).sort = Some((3, true));
        entry(&mut v, r"C:\a", 1).view = Some((true, 96));
        entry(&mut v, EVERYWHERE, 1);
        only_sort(&mut v, 1, (1, false));
        assert_eq!((v[0].sort, v[0].view, v[1].sort), (None, Some((true, 96)), Some((1, false))));
        assert_eq!(parse(&format(&v)), v);
    }

    #[test]
    fn a_view_for_all_folders_replaces_the_picked_ones_and_keeps_the_sorts() {
        let mut v = Vec::new();
        entry(&mut v, r"C:\a", 1).sort = Some((3, true));
        entry(&mut v, r"C:\a", 1).view = Some((true, 48));
        entry(&mut v, EVERYWHERE, 1).sort = Some((1, false));
        only_view(&mut v, 1, (true, 256));
        assert_eq!((v[0].sort, v[0].view, v[1].sort, v[1].view), (Some((3, true)), None, Some((1, false)), Some((true, 256))));
        assert_eq!(parse(&format(&v)), v);
        let idx: HashMap<String, usize> = v.iter().enumerate().map(|(i, f)| (norm(&f.path), i)).collect();
        assert_eq!(resolve(&v, &idx, Path::new(r"C:\unseen"), (false, 96)).1, (true, 256));
        assert_eq!(resolve(&v, &idx, Path::new(r"C:\a"), (false, 96)).1, (true, 256));
        assert_eq!(resolve(&v, &idx, Path::new(THIS_PC), (false, 96)).1, (false, 96), "This PC keeps details");
        entry(&mut v, r"C:\custom", 1).view = Some((false, 0));
        let idx: HashMap<String, usize> = v.iter().enumerate().map(|(i, f)| (norm(&f.path), i)).collect();
        assert_eq!(resolve(&v, &idx, Path::new(r"C:\custom"), (false, 96)).1, (false, 256), "per-folder view overrides global");
        only_view(&mut v, 1, (false, 0));
        assert_eq!(resolve(&v, &idx, Path::new(r"C:\unseen"), (true, 96)).1, (false, 96), "global details keeps usual icon size");
        only_view(&mut v, 1, (true, viewmode::LIST_SIZE));
        assert_eq!(resolve(&v, &idx, Path::new(r"C:\unseen"), (false, 96)).1, (true, viewmode::LIST_SIZE), "global list view applies everywhere");
        assert_eq!(resolve(&v, &idx, Path::new(THIS_PC), (false, 96)).1, (false, 96), "This PC stays details even with global list view");
        assert_eq!(parse(&format(&v)), v);
    }

    #[test]
    fn prune_keeps_the_everywhere_view_entry() {
        let mut v = vec![Folder { sort: None, view: Some((true, 256)), score: 1.0, day: 0, path: EVERYWHERE.to_string() }];
        for i in 0..=VIEW_LIMIT {
            v.push(Folder { sort: None, view: Some((true, 48)), score: 10.0, day: 100, path: format!(r"C:\dir_{i}") });
        }
        prune(&mut v, r"C:\dir_0", 100);
        assert_eq!(find(&v, EVERYWHERE).and_then(|f| f.view), Some((true, 256)));
        assert_eq!(v.iter().filter(|f| f.view.is_some()).count(), VIEW_LIMIT);
    }

    #[test]
    fn normalized_keys_match_same_path() {
        assert_eq!(norm(r"C:\Users\Me\Downloads\"), norm(r"c:\users\me\downloads"));
        assert_eq!(norm(r"\\Server\Share\Dir"), norm(r"\\server\share\dir\"));
        assert_eq!(norm(r"C:\Фото"), norm(r"c:\фото"));
        assert!(same_path(r"C:\Фото", r"c:\фото\"));
    }

    #[test]
    fn old_visits_count_less() {
        let mut v = Vec::new();
        for _ in 0..4 { visit(&mut v, "old", 0); }
        for _ in 0..3 { visit(&mut v, "new", 60); }
        assert_eq!(find(&v, "old").unwrap().score_on(60), 1.0);
        assert_eq!(find(&v, "new").unwrap().score_on(60), 3.0);
    }

    #[test]
    fn rarely_used_folders_are_forgotten_but_not_a_picked_sort_or_view() {
        let mut v = Vec::new();
        visit(&mut v, "sorted", 0);
        entry(&mut v, "sorted", 0).sort = Some((3, false));
        visit(&mut v, "viewed", 0);
        entry(&mut v, "viewed", 0).view = Some((true, 96));
        for _ in 0..2 { visit(&mut v, "often", 0); }
        for i in 0..LIMIT + 5 { visit(&mut v, &i.to_string(), 0); }
        assert_eq!(v.len(), LIMIT + 2);
        assert!(find(&v, "sorted").is_some() && find(&v, "viewed").is_some() && find(&v, "often").is_some() && find(&v, "0").is_none());
        assert!(find(&v, &(LIMIT + 4).to_string()).is_some(), "the folder just opened stays");
    }
}
