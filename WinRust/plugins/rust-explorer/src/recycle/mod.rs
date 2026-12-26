//! rust-explorer --bin: the Recycle Bin window. It reads the bin itself ($Recycle.Bin\<user SID>\$I* on every local drive)
//! and restores / deletes by moving or removing the $R files, so it works without Explorer. It looks like the file
//! manager: a painted header (bin icon, title, summary, search box, pill buttons) over a list whose rows are drawn by hand.
#![allow(unsafe_op_in_unsafe_fn)] // Win32 calls throughout, as in main.rs

mod follow;
mod paint;
mod ui;
mod window;

pub use ui::run;
use super::w;
use winrust_common::t;
use std::{cell::{Cell, RefCell}, collections::HashMap, fs, io, path::{Path, PathBuf}, ptr, sync::atomic::{AtomicU8, AtomicUsize, Ordering::Relaxed}};
use windows_sys::Win32::{Foundation::*, UI::WindowsAndMessaging::WM_APP};

#[derive(Clone)]
pub struct Item { pub info: PathBuf, pub data: PathBuf, pub orig: PathBuf, pub size: u64, pub deleted: u64, pub dir: bool, pub(super) icon: i32 }

pub(super) const RESTORE: usize = 101;
pub(super) const DELETE: usize = 102;
pub(super) const RESTORE_ALL: usize = 103;
pub(super) const EMPTY: usize = 104;
pub(super) const BTNS: [usize; 4] = [RESTORE, DELETE, RESTORE_ALL, EMPTY];
pub(super) const HEAD_H: i32 = 136;
pub(super) const EDIT_ID: usize = 200;
pub(super) const WM_MOUSELEAVE: u32 = 0x02A3;
pub(super) const WM_BIN_LOADED: u32 = WM_APP + 50; // loader worker -> UI: wp = generation, lp = Box<Vec<Item>>
pub(super) const TIMER_LOAD: usize = 1;

// how far the background scan of `list()` is: the header shows it while the window is still responsive
pub(super) static PHASE: AtomicU8 = AtomicU8::new(0); // 0 idle, 1 looking at the bin folders, 2 reading the $I files
pub(super) static READ: AtomicUsize = AtomicUsize::new(0); // $I files taken up so far
pub(super) static TOTAL: AtomicUsize = AtomicUsize::new(0); // $I files to read

thread_local! {
    pub(super) static ALL: RefCell<Vec<Item>> = const { RefCell::new(Vec::new()) }; // the whole bin, in the current order
    pub(super) static ITEMS: RefCell<Vec<Item>> = const { RefCell::new(Vec::new()) }; // what the search leaves: the list's rows
    pub(super) static GEN: Cell<u64> = const { Cell::new(0) }; // reload counter: a scan older than the last reload is dropped
    pub(super) static LOADING: Cell<bool> = const { Cell::new(false) }; // a scan is under way: show progress, grey the buttons
    pub(super) static MISSED: Cell<bool> = const { Cell::new(false) }; // the bin changed during that scan
    pub(super) static QUERY: RefCell<String> = const { RefCell::new(String::new()) };
    pub(super) static EDIT: Cell<HWND> = const { Cell::new(ptr::null_mut()) };
    pub(super) static EDIT_BRUSH: Cell<isize> = const { Cell::new(0) };
    pub(super) static LIST: Cell<HWND> = const { Cell::new(ptr::null_mut()) };
    pub(super) static HOT: Cell<usize> = const { Cell::new(0) }; // header button under the pointer, 0: none
    pub(super) static FONTS: Cell<[isize; 4]> = const { Cell::new([0; 4]) }; // title, body, small, glyphs
    pub(super) static BIG_ICON: Cell<isize> = const { Cell::new(0) };
}

/// A `$I` file: u64 version (1 up to Windows 8, 2 since Windows 10), u64 size, u64 FILETIME of the deletion, then the
/// original path: version 1 a fixed 260 chars, version 2 a u32 length (chars with the nul) and the chars.
pub fn parse_info(b: &[u8]) -> Option<(u64, u64, String)> {
    let u = |o: usize| b.get(o..o + 8).map(|s| u64::from_le_bytes(s.try_into().unwrap()));
    let (ver, size, time) = (u(0)?, u(8)?, u(16)?);
    let (start, n): (usize, usize) = match ver {
        1 => (24, 260),
        2 => (28, u32::from_le_bytes(b.get(24..28)?.try_into().ok()?) as usize),
        _ => return None,
    };
    let raw = b.get(start..start.checked_add(n.checked_mul(2)?)?)?;
    let chars: Vec<u16> = raw.as_chunks::<2>().0.iter().map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|&c| c != 0).collect();
    (!chars.is_empty()).then(|| (size, time, String::from_utf16_lossy(&chars)))
}

/// The SID of the user this runs as: each user's bin is a folder named after it (an elevated window must not show others').
pub(super) fn user_sid() -> Option<String> {
    use windows_sys::Win32::{Security::{Authorization::ConvertSidToStringSidW, GetTokenInformation, TokenUser, TOKEN_QUERY, TOKEN_USER}, System::Threading::{GetCurrentProcess, OpenProcessToken}};
    unsafe {
        let mut tok = ptr::null_mut();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut tok) == 0 { return None; }
        let mut buf = [0u64; 64];
        let mut need = 0;
        let ok = GetTokenInformation(tok, TokenUser, buf.as_mut_ptr() as _, size_of_val(&buf) as u32, &mut need) != 0;
        CloseHandle(tok);
        if !ok { return None; }
        let mut s = ptr::null_mut();
        if ConvertSidToStringSidW((*(buf.as_ptr() as *const TOKEN_USER)).User.Sid, &mut s) == 0 { return None; }
        let out = super::wstr(s);
        LocalFree(s as _);
        Some(out)
    }
}

/// Fixed and removable drives: those have a bin (network and optical drives have none).
pub(super) fn drives() -> Vec<String> {
    use windows_sys::Win32::Storage::FileSystem::{GetDriveTypeW, GetLogicalDrives};
    let mask = unsafe { GetLogicalDrives() };
    (0..26u8).filter(|i| mask & (1 << i) != 0).map(|i| format!("{}:\\", (b'A' + i) as char)).filter(|d| matches!(unsafe { GetDriveTypeW(w(d).as_ptr()) }, 2 | 3)).collect()
}

/// One item found by a directory listing, before its `$I` file is read.
struct Found { info: PathBuf, data: PathBuf, dir: bool }

fn item_from_info(info: &Path, data: &Path, only: Option<&[PathBuf]>) -> Option<Item> {
    let m = fs::symlink_metadata(data).ok()?; // a $I left without its file
    item_from_found(&Found { info: info.to_path_buf(), data: data.to_path_buf(), dir: m.is_dir() }, only, false)
}

/// Reads a `$I` file with one open and one read into a stack buffer. `fs::read` asks for the size and grows a buffer,
/// which on 27k tiny files is a second call and an allocation each; longer ones (very long original paths) fall back.
fn read_info(p: &Path) -> Option<Vec<u8>> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{CreateFileW, ReadFile, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING};
    let wide: Vec<u16> = p.as_os_str().encode_wide().chain([0]).collect();
    let h = unsafe { CreateFileW(wide.as_ptr(), GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, ptr::null(), OPEN_EXISTING, 0, ptr::null_mut()) };
    if h == INVALID_HANDLE_VALUE { return None; }
    let mut buf = [0u8; 2048];
    let mut got = 0u32;
    let ok = unsafe { ReadFile(h, buf.as_mut_ptr().cast(), buf.len() as u32, &mut got, ptr::null_mut()) };
    unsafe { CloseHandle(h) };
    if ok == 0 { return None; }
    let n = got as usize;
    if n < buf.len() { return Some(buf[..n].to_vec()); }
    fs::read(p).ok()
}

fn item_from_found(f: &Found, only: Option<&[PathBuf]>, progress: bool) -> Option<Item> {
    if progress { READ.fetch_add(1, Relaxed); }
    let (size, deleted, orig) = parse_info(&read_info(&f.info)?)?;
    if let Some(only) = only {
        if !only.iter().any(|p| crate::pins::same_path(p, Path::new(&orig))) { return None; }
    }
    Some(Item { info: f.info.clone(), data: f.data.clone(), orig: orig.into(), size, deleted, dir: f.dir, icon: -1 })
}

/// Rebuilds a bin item from its `$R...` data path (and the adjacent `$I...` metadata file).
pub fn item_for_data(data: &Path) -> Option<Item> {
    let name = data.file_name()?.to_str()?;
    let rest = name.strip_prefix("$R")?;
    let info = data.with_file_name(format!("$I{rest}"));
    item_from_info(&info, data, None)
}

/// One bin folder from a single listing: every `$I` with the `$R` next to it. Whether the `$R` exists and is a folder
/// comes from that same listing (the entry's cached attributes), so no per-item open is needed.
fn collect_root(root: &str, sid: &str) -> Vec<Found> {
    let dir = PathBuf::from(format!(r"{root}$Recycle.Bin\{sid}"));
    let Ok(rd) = fs::read_dir(&dir) else { return vec![] };
    let (mut infos, mut datas) = (vec![], HashMap::new());
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        if let Some(rest) = name.strip_prefix("$R") {
            let is_dir = e.metadata().is_ok_and(|m| m.is_dir());
            datas.insert(rest.to_lowercase(), (e.path(), is_dir));
        } else if let Some(rest) = name.strip_prefix("$I") {
            infos.push((rest.to_lowercase(), e.path()));
        }
    }
    infos.into_iter().filter_map(|(k, info)| datas.remove(&k).map(|(data, dir)| Found { info, data, dir })).collect()
}

/// Reads and parses the `$I` files on a thread pool: each one is a file open, and a full bin has tens of thousands.
fn read_items(found: Vec<Found>, only: Option<&[PathBuf]>, progress: bool) -> Vec<Item> {
    if found.is_empty() { return vec![]; }
    let workers = std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(2, 8);
    let chunk = found.len().div_ceil(workers);
    let parts: Vec<Vec<Item>> = std::thread::scope(|s| {
        let hs: Vec<_> = found.chunks(chunk).map(|part| s.spawn(move || part.iter().filter_map(|f| item_from_found(f, only, progress)).collect::<Vec<Item>>())).collect();
        hs.into_iter().map(|h| h.join().unwrap_or_default()).collect()
    });
    parts.into_iter().flatten().collect()
}

/// Everything in the user's bin. The drives are looked at at once and the `$I` files are read in parallel; `PHASE`,
/// `READ` and `TOTAL` let the window paint how far it is.
pub fn list() -> Vec<Item> {
    let Some(sid) = user_sid() else { return vec![] };
    PHASE.store(1, Relaxed);
    READ.store(0, Relaxed);
    TOTAL.store(0, Relaxed);
    let roots = drives();
    let found: Vec<Found> = std::thread::scope(|s| {
        let sid: &str = &sid;
        let hs: Vec<_> = roots.iter().map(|root| s.spawn(move || collect_root(root, sid))).collect();
        hs.into_iter().flat_map(|h| h.join().unwrap_or_default()).collect()
    });
    TOTAL.store(found.len(), Relaxed);
    PHASE.store(2, Relaxed);
    let v = read_items(found, None, true);
    PHASE.store(0, Relaxed);
    v
}

fn drive_root(p: &Path) -> Option<String> {
    use std::path::{Component, Prefix};
    match p.components().next()? {
        Component::Prefix(pre) => match pre.kind() {
            Prefix::Disk(b) | Prefix::VerbatimDisk(b) => Some(format!("{}:\\", b as char)),
            _ => None,
        },
        _ => None,
    }
}

/// Bin items whose original paths are in `paths`, scanning only the volumes those paths live on.
pub fn list_for(paths: &[PathBuf]) -> Vec<Item> {
    let Some(sid) = user_sid() else { return vec![] };
    let mut roots: Vec<String> = vec![];
    for root in paths.iter().filter_map(|p| drive_root(p)) {
        if !roots.iter().any(|r| crate::pins::same_path(Path::new(r), Path::new(&root))) { roots.push(root); }
    }
    let found: Vec<Found> = roots.iter().flat_map(|root| collect_root(root, &sid)).collect();
    read_items(found, Some(paths), false)
}

/// Where a restored item goes: its old place, or "name (2).ext", "name (3).ext"... when something is there now.
pub fn free_name(p: &Path, taken: impl Fn(&Path) -> bool) -> PathBuf {
    if !taken(p) { return p.to_path_buf(); }
    let stem = p.file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let ext = p.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    (2..).map(|n| p.with_file_name(format!("{stem} ({n}){ext}"))).find(|c| !taken(c)).unwrap()
}

/// Same-volume move without MOVEFILE_REPLACE_EXISTING: a file that appeared at the destination must never be overwritten.
pub(crate) fn move_no_replace(from: &Path, to: &Path) -> io::Result<()> {
    use crate::jobs::long_path;
    use windows_sys::Win32::Storage::FileSystem::MoveFileExW;
    let ok = unsafe { MoveFileExW(long_path(from).as_ptr(), long_path(to).as_ptr(), 0) };
    if ok != 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
}

/// Puts an item back where it was deleted from (the $R file is on the same drive: a rename).
pub fn restore(it: &Item) -> io::Result<PathBuf> {
    let mut to = free_name(&it.orig, |p| fs::symlink_metadata(p).is_ok());
    for _ in 0..100 {
        if let Some(d) = to.parent() { fs::create_dir_all(d)?; }
        match move_no_replace(&it.data, &to) {
            Ok(()) => {
                let _ = fs::remove_file(&it.info);
                return Ok(to);
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                to = free_name(&it.orig, |p| fs::symlink_metadata(p).is_ok());
            }
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(io::ErrorKind::AlreadyExists, "no free restore name"))
}

/// A `$R...` file dragged out of the bin: its `$I` neighbour and the name it had.
pub fn bin_item(data: &Path) -> Option<(PathBuf, std::ffi::OsString)> {
    let rest = data.file_name()?.to_str()?.strip_prefix("$R")?;
    let info = data.with_file_name(format!("$I{rest}"));
    let (.., orig) = parse_info(&fs::read(&info).ok()?)?;
    Some((info, Path::new(&orig).file_name()?.to_os_string()))
}

/// Restores a dropped item into `dir` under its old name (#282).
// shortcut: a rename, so the same drive only; copy then delete if people need other drives
pub fn restore_into(data: &Path, dir: &Path) -> io::Result<()> {
    let Some((info, name)) = bin_item(data) else { return Err(io::ErrorKind::InvalidInput.into()) };
    let orig = dir.join(name);
    let mut to = free_name(&orig, |p| fs::symlink_metadata(p).is_ok());
    for _ in 0..100 {
        match move_no_replace(data, &to) {
            Ok(()) => {
                let _ = fs::remove_file(info);
                return Ok(());
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                to = free_name(&orig, |p| fs::symlink_metadata(p).is_ok());
            }
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(io::ErrorKind::AlreadyExists, "no free restore name"))
}

/// Deletes an item for good.
pub fn purge(it: &Item) -> io::Result<()> {
    remove_all(&it.data)?;
    let _ = fs::remove_file(&it.info);
    Ok(())
}

/// Removes a file or a folder tree, read-only files too. Links and junctions are removed, never followed.
fn remove_all(p: &Path) -> io::Result<()> {
    let m = fs::symlink_metadata(p)?;
    if m.permissions().readonly() {
        let mut pm = m.permissions();
        #[allow(clippy::permissions_set_readonly_false)] // Windows only: no Unix mode bits to widen
        pm.set_readonly(false);
        let _ = fs::set_permissions(p, pm);
    }
    if m.is_dir() && !m.file_type().is_symlink() {
        for e in fs::read_dir(p)? { remove_all(&e?.path())?; }
        fs::remove_dir(p)
    } else if std::os::windows::fs::FileTypeExt::is_symlink_dir(&m.file_type()) {
        fs::remove_dir(p) // a junction or folder link: only the link goes (is_dir() is false for it)
    } else {
        fs::remove_file(p)
    }
}

