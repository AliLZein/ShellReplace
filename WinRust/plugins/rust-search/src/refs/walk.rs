//! Parallel directory-walk indexer for ReFS volumes: populates `Index` without an MFT,
//! skips reparse-point traversal to prevent cycles, and supports `\\?\` extended paths.
use crate::*;
use std::sync::{Condvar, atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering}};

pub(crate) const ROOT: u32 = 0;
const WALK_BUF: usize = 64 << 10;
const WALK_ID_BLOCK: u32 = 512;
const EXT_PATH_MAX: usize = 32_768; // 32767 UTF-16 units + terminating NUL

struct Handle(HANDLE);
impl Drop for Handle {
    fn drop(&mut self) { unsafe { CloseHandle(self.0) }; }
}

struct WalkEnt { id: u32, parent: u32, off: u32, len: u16 }

struct Jobs {
    queue: Mutex<Vec<(u32, Vec<u16>)>>,
    ready: Condvar,
    active: AtomicUsize,
    next_id: AtomicU32,
    error: Mutex<Option<String>>,
    stop: AtomicBool,
}

enum ReadError { Os(u32), TooMany, Stopped }

fn drive_seeks(drive: char) -> Option<bool> {
    let path: Vec<u16> = format!("\\\\.\\{drive}:").encode_utf16().chain([0]).collect();
    let h = unsafe { CreateFileW(path.as_ptr(), 0, FILE_SHARE_READ | FILE_SHARE_WRITE, ptr::null(), OPEN_EXISTING, 0, ptr::null_mut()) };
    if h == INVALID_HANDLE_VALUE { return None; }
    let h = Handle(h);
    let query = STORAGE_PROPERTY_QUERY { PropertyId: StorageDeviceSeekPenaltyProperty, QueryType: PropertyStandardQuery, AdditionalParameters: [0] };
    let mut out: DEVICE_SEEK_PENALTY_DESCRIPTOR = unsafe { std::mem::zeroed() };
    let mut n = 0u32;
    let ok = unsafe {
        DeviceIoControl(h.0, IOCTL_STORAGE_QUERY_PROPERTY, &query as *const _ as _, size_of::<STORAGE_PROPERTY_QUERY>() as u32, &mut out as *mut _ as _, size_of::<DEVICE_SEEK_PENALTY_DESCRIPTOR>() as u32, &mut n, ptr::null_mut())
    };
    (ok != 0 && (n as usize) >= size_of::<DEVICE_SEEK_PENALTY_DESCRIPTOR>()).then_some(out.IncursSeekPenalty)
}

pub(crate) fn walk_threads(available: usize, seeks: Option<bool>) -> usize {
    match seeks {
        Some(true) => 1,
        Some(false) => available.clamp(1, 8),
        None => available.clamp(1, 2),
    }
}

fn next_walk_id(next: &mut u32, end: &mut u32, counter: &AtomicU32) -> Option<u32> {
    if *next == *end {
        let start = loop {
            let c = counter.load(Ordering::Relaxed);
            let n = c.checked_add(WALK_ID_BLOCK)?;
            if (n as usize) >= MAX_REC { return None; }
            if counter.compare_exchange_weak(c, n, Ordering::Relaxed, Ordering::Relaxed).is_ok() { break c; }
        };
        *next = start;
        *end = start + WALK_ID_BLOCK;
    }
    let id = *next;
    *next += 1;
    Some(id)
}

fn stop_with(jobs: &Jobs, msg: String) {
    {
        let mut e = jobs.error.lock().unwrap_or_else(|e| e.into_inner());
        if e.is_none() { *e = Some(msg); }
    }
    jobs.stop.store(true, Ordering::Relaxed);
    jobs.ready.notify_all();
}

fn read_dir(
    jobs: &Jobs, h: HANDLE, buf: &mut [u64], dir: u32, path: &[u16],
    ents: &mut Vec<WalkEnt>, names: &mut Vec<u8>, scratch: &mut String,
    children: &mut Vec<(u32, Vec<u16>)>, next: &mut u32, end: &mut u32,
) -> Result<(), ReadError> {
    let field = std::mem::offset_of!(FILE_FULL_DIR_INFO, FileName);
    let buf_len = buf.len() * 8;
    let buf_ptr = buf.as_mut_ptr() as *mut u8;
    loop {
        if jobs.stop.load(Ordering::Relaxed) { return Err(ReadError::Stopped); }
        if unsafe { GetFileInformationByHandleEx(h, FileFullDirectoryInfo, buf_ptr as _, buf_len as u32) } == 0 {
            let err = unsafe { GetLastError() };
            if err == ERROR_NO_MORE_FILES { return Ok(()); }
            return if dir == ROOT { Err(ReadError::Os(err)) } else { Ok(()) };
        }
        let base = buf.as_ptr() as *const u8;
        let mut off = 0usize;
        while let Some(entry_end) = off.checked_add(field) {
            if entry_end > buf_len || entry_end % 2 != 0 { return Ok(()); }
            let p = unsafe { base.add(off) };
            let next_off = unsafe { ptr::read_unaligned(p.add(std::mem::offset_of!(FILE_FULL_DIR_INFO, NextEntryOffset)) as *const u32) } as usize;
            let attrs = unsafe { ptr::read_unaligned(p.add(std::mem::offset_of!(FILE_FULL_DIR_INFO, FileAttributes)) as *const u32) };
            let name_bytes = unsafe { ptr::read_unaligned(p.add(std::mem::offset_of!(FILE_FULL_DIR_INFO, FileNameLength)) as *const u32) };
            if name_bytes == 0 || name_bytes % 2 != 0 { return Ok(()); }
            let name_len = name_bytes as usize / 2;
            let Some(name_end) = entry_end.checked_add(name_len * 2) else { return Ok(()) };
            if name_end > buf_len { return Ok(()); }
            let units = unsafe { std::slice::from_raw_parts(base.add(entry_end) as *const u16, name_len) };
            if next_off != 0 && (next_off > buf_len - off || next_off < field + name_bytes as usize) { return Ok(()); }
            if units != [b'.' as u16] && units != [b'.' as u16, b'.' as u16] {
                scratch.clear();
                for ch in char::decode_utf16(units.iter().copied()) {
                    scratch.push(ch.unwrap_or(char::REPLACEMENT_CHARACTER));
                }
                if !scratch.is_empty() && scratch.len() <= u16::MAX as usize {
                    if names.len().checked_add(scratch.len()).is_none_or(|e| e > u32::MAX as usize) {
                        return Err(ReadError::TooMany);
                    }
                    let Some(id) = next_walk_id(next, end, &jobs.next_id) else { return Err(ReadError::TooMany) };
                    let name_off = names.len() as u32;
                    names.extend_from_slice(scratch.as_bytes());
                    ents.push(WalkEnt { id, parent: dir, off: name_off, len: scratch.len() as u16 });
                    let is_dir = attrs & FILE_ATTRIBUTE_DIRECTORY != 0;
                    let reparse = attrs & FILE_ATTRIBUTE_REPARSE_POINT != 0;
                    // Never descend into directory symlinks, junctions, or mount points.
                    if is_dir && !reparse {
                        let mut child = Vec::with_capacity(path.len() + 1 + name_len + 1);
                        child.extend_from_slice(&path[..path.len() - 1]);
                        if child.last() != Some(&(b'\\' as u16)) { child.push(b'\\' as u16); }
                        child.extend_from_slice(units);
                        child.push(0);
                        if child.len() <= EXT_PATH_MAX { children.push((id, child)); }
                    }
                }
            }
            if next_off == 0 { break; }
            off += next_off;
        }
    }
}

fn worker(jobs: &Jobs, label: &str) -> (Vec<WalkEnt>, Vec<u8>) {
    let mut buf = vec![0u64; WALK_BUF / 8];
    let (mut ents, mut names, mut children) = (Vec::new(), Vec::new(), Vec::new());
    let mut scratch = String::with_capacity(256);
    let (mut next, mut end) = (0u32, 0u32);
    loop {
        let task = {
            let mut q = jobs.queue.lock().unwrap_or_else(|e| e.into_inner());
            loop {
                if jobs.stop.load(Ordering::Relaxed) { break None; }
                if let Some(t) = q.pop() {
                    jobs.active.fetch_add(1, Ordering::Relaxed);
                    break Some(t);
                }
                if jobs.active.load(Ordering::Relaxed) == 0 { break None; }
                q = jobs.ready.wait(q).unwrap_or_else(|e| e.into_inner());
            }
        };
        let Some((dir, path)) = task else { break };
        children.clear();
        let h = unsafe {
            CreateFileW(path.as_ptr(), FILE_LIST_DIRECTORY, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, ptr::null(), OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT, ptr::null_mut())
        };
        if h == INVALID_HANDLE_VALUE {
            if dir == ROOT { stop_with(jobs, format!("cannot open {label} (error {})", unsafe { GetLastError() })); }
        } else {
            let h = Handle(h);
            match read_dir(jobs, h.0, &mut buf, dir, &path, &mut ents, &mut names, &mut scratch, &mut children, &mut next, &mut end) {
                Ok(()) | Err(ReadError::Stopped) => {}
                Err(ReadError::Os(err)) => stop_with(jobs, format!("cannot list {label} (error {err})")),
                Err(ReadError::TooMany) => stop_with(jobs, format!("too many entries on {label}")),
            }
        }
        let stop = jobs.stop.load(Ordering::Relaxed);
        let wake = {
            let mut q = jobs.queue.lock().unwrap_or_else(|e| e.into_inner());
            if stop { children.clear(); }
            let pushed = !children.is_empty();
            if pushed { q.extend(children.drain(..)); }
            jobs.active.fetch_sub(1, Ordering::Relaxed);
            pushed || stop || (q.is_empty() && jobs.active.load(Ordering::Relaxed) == 0)
        };
        if wake { jobs.ready.notify_all(); }
    }
    (ents, names)
}

/// Walks `root_path` (NUL-terminated UTF-16 `\\?\...` path) and builds an `Index` matching the NTFS layout.
pub(crate) fn walk_root(root_path: Vec<u16>, label: &str, threads: usize) -> Result<Index, String> {
    let jobs = Jobs {
        queue: Mutex::new(vec![(ROOT, root_path)]),
        ready: Condvar::new(),
        active: AtomicUsize::new(0),
        next_id: AtomicU32::new(1),
        error: Mutex::new(None),
        stop: AtomicBool::new(false),
    };
    let threads = threads.max(1);
    let mut batches = Vec::with_capacity(threads);
    let mut worker_failed = false;
    thread::scope(|s| {
        let mut handles = Vec::with_capacity(threads);
        for _ in 0..threads {
            if let Ok(h) = thread::Builder::new().name("rs-refs-walk".into()).spawn_scoped(s, || worker(&jobs, label)) {
                handles.push(h);
            } else {
                break;
            }
        }
        if handles.is_empty() {
            batches.push(worker(&jobs, label));
        } else {
            for h in handles {
                match h.join() {
                    Ok(batch) => batches.push(batch),
                    Err(_) => worker_failed = true,
                }
            }
        }
    });
    if let Some(e) = jobs.error.lock().unwrap_or_else(|e| e.into_inner()).take() { return Err(e); }
    if worker_failed { return Err(format!("scan worker stopped unexpectedly on {label}")); }
    let mut idx = Index::new();
    for (ents, names) in batches {
        for e in ents {
            // SAFETY: `names` only receives UTF-8 bytes from `scratch: String`.
            let name = unsafe { std::str::from_utf8_unchecked(&names[e.off as usize..e.off as usize + e.len as usize]) };
            idx.insert(u64::from(e.id), u64::from(e.parent), name);
        }
    }
    idx.shrink();
    Ok(idx)
}

pub(crate) fn scan_drive(drive: char) -> Result<Index, String> {
    let root: Vec<u16> = format!("\\\\?\\{drive}:\\").encode_utf16().chain([0]).collect();
    let avail = thread::available_parallelism().map_or(4, |n| n.get());
    let threads = walk_threads(avail, drive_seeks(drive));
    walk_root(root, &format!("{drive}:\\"), threads)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::ffi::OsStrExt;

    fn wide_root(p: &std::path::Path) -> Vec<u16> {
        let mut r: Vec<u16> = "\\\\?\\".encode_utf16().collect();
        r.extend(p.as_os_str().encode_wide());
        r.extend([b'\\' as u16, 0]);
        r
    }

    fn all_paths(idx: &Index, drive: char) -> Vec<String> {
        let mut v = idx.par_filter_map(|slot, _| Some(full_path(idx, drive, slot)));
        v.sort();
        v
    }

    #[test]
    fn walk_root_indexes_nested_unicode_and_long_paths() {
        let dir = env::temp_dir().join(format!("rs-refs-walk-{}", std::process::id()));
        let vroot = PathBuf::from(format!("\\\\?\\{}", dir.display()));
        let _ = fs::remove_dir_all(&vroot);
        fs::create_dir_all(vroot.join("src").join("core")).unwrap();
        fs::create_dir_all(vroot.join("docs")).unwrap();
        fs::write(vroot.join("src").join("core").join("engine.rs"), "fn main() {}").unwrap();
        fs::write(vroot.join("docs").join("Отчёт-日本語.md"), "hello").unwrap();

        let mut deep = vroot.join("deep");
        for i in 0..35 {
            deep.push(format!("segment_{i:02}"));
        }
        fs::create_dir_all(&deep).unwrap();
        fs::write(deep.join("deep_target.rs"), "ok").unwrap();

        let seq = walk_root(wide_root(&dir), "test", 1).unwrap();
        let par = walk_root(wide_root(&dir), "test", 4).unwrap();
        let _ = fs::remove_dir_all(&vroot);

        assert_eq!(all_paths(&seq, 'E'), all_paths(&par, 'E'));
        assert_eq!(query(&par, 'E', &["engine.rs".into()], &[]).0, vec![r"E:\src\core\engine.rs"]);
        assert_eq!(query(&par, 'E', &["отчёт".into(), "日本語".into()], &[]).0, vec![r"E:\docs\Отчёт-日本語.md"]);

        let (deep_hits, total) = query(&par, 'E', &["deep_target.rs".into()], &[]);
        assert_eq!(total, 1);
        assert!(deep_hits[0].starts_with(r"E:\deep\segment_00\"), "{}", deep_hits[0]);
        assert!(!deep_hits[0].contains("\\\\?\\"), "{}", deep_hits[0]);
        assert!(deep_hits[0].len() > 260, "len={}", deep_hits[0].len());

        assert_eq!(query(&par, 'E', &["engine".into()], &parse_excludes(r"E:\src")).1, 0);
        assert_eq!(list_files(&par, 'E', "E:\\src\u{2}rs", &[]), "\u{2}ok\nE:\\src\\core\\engine.rs");
        assert_eq!(list_named(&par, 'E', "E:\\src", "engine", &[]), "\u{2}named\nE:\\src\\core\\engine.rs");
    }

    #[test]
    fn walk_root_does_not_traverse_junctions_or_cycles() {
        let dir = env::temp_dir().join(format!("rs-refs-junction-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let target = dir.join("target");
        let sub = target.join("sub");
        fs::create_dir_all(&sub).unwrap();
        fs::write(sub.join("inner.txt"), "data").unwrap();
        let link = dir.join("link");
        let loop_back = sub.join("loop_back");
        for (l, t) in [(&link, &target), (&loop_back, &dir)] {
            let ok = std::process::Command::new("cmd")
                .args(["/C", "mklink", "/J"])
                .arg(l)
                .arg(t)
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .status()
                .is_ok_and(|s| s.success());
            assert!(ok, "mklink /J failed");
        }

        let idx = walk_root(wide_root(&dir), "test", 4).unwrap();
        let _ = fs::remove_dir(&loop_back);
        let _ = fs::remove_dir(&link);
        let _ = fs::remove_dir_all(&dir);

        assert_eq!(query(&idx, 'E', &["inner.txt".into()], &[]).0, vec![r"E:\target\sub\inner.txt"]);
        assert_eq!(query(&idx, 'E', &["link".into()], &[]).0, vec![r"E:\link"]);
        assert_eq!(query(&idx, 'E', &["loop_back".into()], &[]).0, vec![r"E:\target\sub\loop_back"]);
    }

    #[test]
    fn walk_root_handles_empty_missing_and_file_roots() {
        let dir = env::temp_dir().join(format!("rs-refs-empty-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let idx = walk_root(wide_root(&dir), "empty", 2).unwrap();
        assert_eq!(idx.len(), 0);
        let _ = fs::remove_dir_all(&dir);

        let missing: Vec<u16> = "\\\\?\\Z:\\definitely-not-a-folder-3072\\".encode_utf16().chain([0]).collect();
        assert!(walk_root(missing, "Z:\\", 1).is_err());

        let f = env::temp_dir().join(format!("rs-refs-file-{}", std::process::id()));
        fs::write(&f, "x").unwrap();
        let mut fw: Vec<u16> = "\\\\?\\".encode_utf16().collect();
        fw.extend(f.as_os_str().encode_wide());
        fw.push(0);
        assert!(walk_root(fw, "file", 1).is_err());
        let _ = fs::remove_file(&f);
    }

    #[test]
    fn walk_threads_respects_seek_penalty() {
        assert_eq!(walk_threads(16, Some(true)), 1);
        assert_eq!(walk_threads(16, Some(false)), 8);
        assert_eq!(walk_threads(4, Some(false)), 4);
        assert_eq!(walk_threads(16, None), 2);
        assert_eq!(walk_threads(1, None), 1);
    }
}
