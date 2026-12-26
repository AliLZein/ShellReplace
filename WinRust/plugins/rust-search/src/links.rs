//! Files with several names (hard links). The first scan gets one name per file from the USN enumeration; the others are read
//! from the file table itself, and later from the file whenever the journal says that its links changed.
use crate::*;
use windows_sys::Win32::System::IO::IO_STATUS_BLOCK;
use winrust_common::mft_read::{Table, linked_names};

/// Adds every further name on the drive to an index made by the USN enumeration. When that cannot be done the index is
/// usable, but says that it is not complete.
pub(crate) fn learn_links(drive: char, h: HANDLE, idx: &mut Index) {
    let r = flush(drive).and_then(|_| Table::open(h, drive)).and_then(|t| {
        t.each(h, |rec, b| match linked_names(b, rec) {
            Some((frn, Some(names))) => names.iter().for_each(|(parent, name)| idx.add_link(frn, *parent, name)),
            Some((frn, None)) => idx.doubt.push(frn),
            None => {}
        })
    });
    // shortcut: a table in so many pieces that its first record cannot list them is read in part; follow its attribute list if that is ever met
    idx.lost |= r != Ok(0);
    if let Err(e) = r { eprintln!("{e}"); }
    idx.sort_links();
    idx.shrink();
}

/// The table is read past the cache: what was changed a moment ago has to be on the disk first.
fn flush(drive: char) -> Result<(), String> {
    let path: Vec<u16> = format!("\\\\.\\{drive}:").encode_utf16().chain([0]).collect();
    unsafe {
        let h = CreateFileW(path.as_ptr(), GENERIC_READ | GENERIC_WRITE, FILE_SHARE_READ | FILE_SHARE_WRITE, ptr::null(), OPEN_EXISTING, 0, ptr::null_mut());
        let ok = h != INVALID_HANDLE_VALUE && FlushFileBuffers(h) != 0;
        let e = GetLastError();
        if h != INVALID_HANDLE_VALUE { CloseHandle(h); }
        if ok { Ok(()) } else { Err(format!("FlushFileBuffers {drive}: ({e})")) }
    }
}

/// One change from the journal. It says that a link was added or removed, but not which of the two, and of a renamed link it
/// says nothing about the others: such a file goes to `resolve`.
pub(crate) fn apply(idx: &mut Index, frn: u64, parent: u64, reason: u32, name: &str) {
    if reason & USN_REASON_FILE_DELETE != 0 {
        return idx.remove(frn); // its last name is gone
    }
    let linked = reason & USN_REASON_HARD_LINK_CHANGE != 0 || idx.has_links(frn);
    if linked { idx.doubt.push(frn); }
    if !linked || idx.get((frn & REC_MASK) as u32).is_none() { idx.insert(frn, parent, name); }
}

/// Reads the names of the files in doubt, without holding up the searches. Only the thread that follows the journal calls this.
/// Names newer than the journal position do no harm: the changes up to them come again and lead to the same names.
pub(crate) fn resolve(h: HANDLE, sh: &Mutex<Shared>) {
    let mut ask = lock(sh).idx.doubt.clone(); // they stay in the index until answered: a snapshot may be taken meanwhile
    if ask.is_empty() { return; }
    ask.sort_unstable();
    ask.dedup();
    let mut known = Vec::with_capacity(ask.len());
    ask.retain(|&frn| match names_of(h, frn) {
        Ok(names) => { known.push((frn, names)); false }
        // no such file: its deletion is in the journal too. Any other error: asked again
        Err(e) => e != ERROR_INVALID_PARAMETER && e != ERROR_FILE_NOT_FOUND,
    });
    let mut g = lock(sh);
    g.idx.set_names(known);
    g.idx.doubt = ask;
}

#[link(name = "ntdll")]
unsafe extern "system" {
    fn NtQueryInformationFile(file: HANDLE, status: *mut IO_STATUS_BLOCK, info: *mut u64, len: u32, class: i32) -> i32;
    fn RtlNtStatusToDosError(status: i32) -> u32;
}

/// Every name of a file (without the 8.3 ones) and the folder it is in. `volume`: any handle on its drive. Opened by its number
/// the file does not keep its folder from being renamed, as it would by its path.
pub(crate) fn names_of(volume: HANDLE, frn: u64) -> Result<Vec<(u64, String)>, u32> {
    const FILE_HARD_LINK_INFORMATION: i32 = 46;
    const STATUS_BUFFER_OVERFLOW: i32 = 0x8000_0005u32 as i32;
    let id = FILE_ID_DESCRIPTOR { dwSize: size_of::<FILE_ID_DESCRIPTOR>() as u32, Type: FileIdType, Anonymous: FILE_ID_DESCRIPTOR_0 { FileId: frn as i64 } };
    let f = unsafe { OpenFileById(volume, &id, FILE_READ_ATTRIBUTES, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, ptr::null(), FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT) };
    if f == INVALID_HANDLE_VALUE { return Err(unsafe { GetLastError() }); }
    let mut buf = vec![0u64; 512]; // u64: the entries are aligned to 8
    let r = loop {
        let mut io: IO_STATUS_BLOCK = unsafe { std::mem::zeroed() };
        let len = buf.len() * 8;
        match unsafe { NtQueryInformationFile(f, &mut io, buf.as_mut_ptr(), len as u32, FILE_HARD_LINK_INFORMATION) } {
            STATUS_BUFFER_OVERFLOW if len < 1 << 24 => buf = vec![0; buf.len() * 8], // a file has at most 1024 links
            0 => break Ok(parse_links(&buf)),
            e => break Err(unsafe { RtlNtStatusToDosError(e) }),
        }
    };
    unsafe { CloseHandle(f) };
    r.and_then(|names| if names.is_empty() { Err(ERROR_INVALID_DATA) } else { Ok(names) })
}

/// FILE_LINKS_INFORMATION: bytes needed, count, then entries of (offset of the next, parent at 8, length at 16, name at 20).
fn parse_links(buf: &[u64]) -> Vec<(u64, String)> {
    let b: Vec<u8> = buf.iter().flat_map(|w| w.to_le_bytes()).collect();
    let int = |o: usize| b.get(o..o + 4).map_or(0, |c| u32::from_le_bytes(c.try_into().unwrap()) as usize);
    let (mut names, mut o) = (Vec::new(), 8);
    for _ in 0..int(4) {
        let Some(name) = b.get(o + 20..o + 20 + 2 * int(o + 16)) else { break };
        let units: Vec<u16> = name.as_chunks::<2>().0.iter().map(|&c| u16::from_le_bytes(c)).collect();
        names.push(((int(o + 8) | int(o + 12) << 32) as u64 & REC_MASK, String::from_utf16_lossy(&units)));
        if int(o) == 0 { break; }
        o += int(o);
    }
    names
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::windows::{ffi::OsStrExt, io::AsRawHandle};

    /// `C:\a\one.txt` (record 10), folders `a` (6) and `b` (7), a plain file (11).
    fn sample() -> Index {
        let mut idx = Index::new();
        for (rec, parent, name) in [(6, 5, "a"), (7, 5, "b"), (10, 6, "one.txt"), (11, 6, "plain.txt")] { idx.insert(rec, parent, name); }
        idx
    }

    fn names(parts: &[(u64, &str)]) -> Vec<(u64, String)> { parts.iter().map(|(p, n)| (*p, n.to_string())).collect() }

    fn found(idx: &Index, text: &str) -> Vec<String> {
        let mut p = query(idx, 'C', &[text.into()], &[]).0;
        p.sort();
        p
    }

    fn reload(idx: &Index) -> Index {
        let mut b = Vec::new();
        idx.write_to(&mut b, 42, 1000).unwrap();
        assert_eq!(b.len(), idx.snapshot_len());
        Index::read_from(&b).unwrap().0
    }

    #[test]
    fn every_name_of_a_file_is_found_listed_and_excluded_by_its_own_path() {
        let mut idx = sample();
        idx.add_link(10, 6, "one.txt"); // the name it has already
        idx.add_link(10, 7, "one.txt");
        idx.add_link(10, 7, "two.txt");
        idx.add_link(99, 7, "nobody.txt"); // not in the index: its creation is still to come from the journal
        idx.sort_links();
        assert_eq!(idx.len(), 6);
        assert_eq!(found(&idx, "one"), [r"C:\a\one.txt", r"C:\b\one.txt"]);
        assert_eq!(found(&idx, "nobody"), [""; 0]);
        assert_eq!(list_files(&idx, 'C', "C:\\b\u{2}txt", &[]), "\u{2}ok\nC:\\b\\one.txt\nC:\\b\\two.txt");
        assert_eq!(query(&idx, 'C', &["txt".into()], &parse_excludes(r"C:\b")).1, 2);
        let ask = |idx: &Index| list_files(idx, 'C', "C:\\b\u{2}\u{2}one", &[]);
        assert_eq!(ask(&idx), "\u{2}named\nC:\\b\\one.txt", "the journal is not followed yet");
        idx.current = true;
        assert_eq!(ask(&idx), "\u{2}named all\nC:\\b\\one.txt");
        idx.doubt.push(11);
        assert_eq!(ask(&idx), "\u{2}named\nC:\\b\\one.txt");
    }

    #[test]
    fn links_added_removed_and_renamed_in_the_journal() {
        let mut idx = sample();
        let arena = |idx: &Index| idx.arena.len() - idx.garbage;
        let before = arena(&idx);
        apply(&mut idx, 10, 7, USN_REASON_HARD_LINK_CHANGE | USN_REASON_CLOSE, "two.txt");
        assert_eq!((&idx.doubt[..], found(&idx, "txt").len()), (&[10][..], 2), "the event does not say what happened to the link");
        idx.set_names(vec![(10, names(&[(6, "one.txt"), (7, "two.txt"), (7, "three.txt")])), (11, names(&[(6, "plain.txt")]))]);
        idx.doubt.clear();
        assert_eq!(found(&idx, "txt"), [r"C:\a\one.txt", r"C:\a\plain.txt", r"C:\b\three.txt", r"C:\b\two.txt"]);
        // one of several names: the others are not told
        apply(&mut idx, 10, 7, USN_REASON_RENAME_NEW_NAME, "2.txt");
        assert_eq!(std::mem::take(&mut idx.doubt), [10]);
        // the first name is removed, another one takes its place
        idx.set_names(vec![(10, names(&[(7, "2.txt"), (7, "three.txt")]))]);
        assert_eq!((idx.get(10), found(&idx, "one").len()), (Some((7, "2.txt")), 0));
        idx.set_names(vec![(10, names(&[(6, "one.txt")]))]);
        assert_eq!((arena(&idx), idx.len()), (before, 4), "nothing of the old names is left or counted twice");
        // a file with one name is renamed without asking
        apply(&mut idx, 11, 7, USN_REASON_RENAME_NEW_NAME, "moved.txt");
        assert_eq!((idx.doubt.len(), idx.get(11)), (0, Some((7, "moved.txt"))));
    }

    #[test]
    fn a_deleted_file_loses_all_names_and_its_record_starts_anew() {
        let mut idx = sample();
        idx.set_names(vec![(10, names(&[(6, "one.txt"), (7, "two.txt")])), (11, names(&[(6, "plain.txt"), (7, "same.txt")]))]);
        apply(&mut idx, 10, 7, USN_REASON_FILE_DELETE | USN_REASON_CLOSE, "two.txt");
        assert_eq!(found(&idx, "txt"), [r"C:\a\plain.txt", r"C:\b\same.txt"]);
        apply(&mut idx, (9 << 48) | 10, 6, USN_REASON_FILE_CREATE, "new.txt");
        assert_eq!((idx.doubt.len(), idx.has_links(10), idx.len()), (0, false, 5));
    }

    #[test]
    fn links_survive_a_snapshot_and_compaction() {
        let mut idx = sample();
        idx.set_names(vec![(10, names(&[(6, "one.txt"), (7, "two.txt"), (7, "ключ.txt")]))]);
        idx.insert(12, 6, "gone");
        idx.remove(12);
        idx.doubt.push((3 << 48) | 11);
        let mut back = reload(&idx);
        assert_eq!((back.len(), back.garbage, &back.doubt), (idx.len(), idx.garbage, &idx.doubt));
        back.shrink();
        assert_eq!(found(&reload(&back), "txt"), found(&idx, "txt"));
        assert_eq!(found(&back, "ключ"), [r"C:\b\ключ.txt"]);
        // and they are followed on from there
        back.set_names(vec![(10, names(&[(7, "two.txt")]))]);
        assert_eq!(found(&back, "txt"), [r"C:\a\plain.txt", r"C:\b\two.txt"]);
    }

    #[test]
    fn a_snapshot_with_bad_links_or_of_the_old_format_is_rejected() {
        let mut idx = sample();
        idx.set_names(vec![(10, names(&[(6, "one.txt"), (7, "two.txt")])), (11, names(&[(6, "plain.txt"), (7, "same.txt")]))]);
        let mut good = Vec::new();
        idx.write_to(&mut good, 1, 2).unwrap();
        let links = 64 + 12 * idx.ents.len();
        let reject = |at: usize, v: u8, why: &str| {
            let mut b = good.clone();
            b[at] = v;
            assert!(Index::read_from(&b).is_none(), "{why}");
        };
        assert!(Index::read_from(&good).is_some());
        reject(7, b'1', "RSIDX001");
        reject(links, 12, "records out of order");
        reject(links + 8, 0xff, "offset outside the arena");
        reject(links + 12, 0, "a link without a name");
        reject(8 + 5 * 8, 3, "count");
        idx.lost = true;
        let sh = Mutex::new(Shared { idx, jid: 1, usn: 2, saved: None });
        save_with(&sh, |_| panic!("an index that lacks names was written")).unwrap();
    }

    fn open(p: &std::path::Path) -> (File, u64) {
        let w: Vec<u16> = p.as_os_str().encode_wide().chain([0]).collect();
        unsafe {
            let h = CreateFileW(w.as_ptr(), 0, 7, ptr::null(), OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, ptr::null_mut());
            let mut i: BY_HANDLE_FILE_INFORMATION = std::mem::zeroed();
            assert!(GetFileInformationByHandle(h, &mut i) != 0);
            (File::from_raw_handle(h as _), u64::from(i.nFileIndexHigh) << 32 | u64::from(i.nFileIndexLow))
        }
    }

    #[test]
    fn names_of_a_real_file_are_read_after_each_change() {
        let d = env::temp_dir().join(format!("rs-links-{}", std::process::id()));
        fs::create_dir_all(d.join("sub")).unwrap();
        fs::write(d.join("a rather long name.txt"), "").unwrap();
        let ((root, dir), (_, sub), (f, frn)) = (open(&d), open(&d.join("sub")), open(&d.join("a rather long name.txt")));
        drop(f);
        let read = || { let mut n = names_of(root.as_raw_handle() as _, frn).unwrap(); n.sort(); n };
        let want = |mut n: Vec<(u64, String)>| { n.sort(); n };
        for i in 0..200 { fs::hard_link(d.join("a rather long name.txt"), d.join(format!("sub/ссылка {i}"))).unwrap(); } // more than the first buffer holds
        let all = (0..200).map(|i| (sub & REC_MASK, format!("ссылка {i}"))).chain([(dir & REC_MASK, "a rather long name.txt".into())]).collect();
        assert_eq!(read(), want(all));
        fs::remove_file(d.join("a rather long name.txt")).unwrap();
        for i in 1..200 { fs::remove_file(d.join(format!("sub/ссылка {i}"))).unwrap(); }
        assert_eq!(read(), [(sub & REC_MASK, "ссылка 0".to_string())]);
        // the same through the index: a doubt is settled, a deleted file is not asked again
        let mut idx = Index::new();
        idx.insert(frn, 5, "stale");
        idx.doubt = vec![frn, frn];
        let sh = Mutex::new(Shared { idx, jid: 0, usn: 0, saved: None });
        resolve(root.as_raw_handle() as _, &sh);
        let g = lock(&sh);
        assert_eq!((g.idx.get((frn & REC_MASK) as u32), g.idx.doubt.len()), (Some(((sub & REC_MASK) as u32, "ссылка 0")), 0));
        drop(g);
        fs::remove_file(d.join("sub/ссылка 0")).unwrap();
        lock(&sh).idx.doubt.push(frn);
        resolve(root.as_raw_handle() as _, &sh);
        assert!(lock(&sh).idx.doubt.is_empty());
        drop(root);
        fs::remove_dir_all(&d).unwrap();
    }

    /// Needs an elevated prompt. Reads the drive of `RS_LINKS_DIR` (C:\Windows without it), follows its journal, and compares
    /// the folder with the index; writes three files to the temp folder of that account.
    /// cargo test --release --bin rs real_drive -- --ignored --nocapture
    #[test]
    #[ignore]
    fn real_drive_has_every_name() {
        let dir = env::var("RS_LINKS_DIR").unwrap_or(r"C:\Windows".into());
        let drive = dir.chars().next().unwrap().to_ascii_uppercase();
        let h = open_volume(drive).unwrap();
        let j = journal(h).unwrap();
        let ask = |i: &Index, when: &str| for text in ["readme", "notepad"] {
            let t = Instant::now();
            let n = query(i, drive, &[text.into()], &[]).1;
            eprintln!("  {when}: query {text}: {n} hits in {:?}", t.elapsed());
        };
        let memory = |i: &Index| i.ents.capacity() * size_of::<Ent>() + i.arena.capacity() + i.links_size();
        for round in 1..=2 {
            let t = Instant::now();
            let mut idx = enumerate(h).unwrap();
            eprintln!("round {round}: before: {} names, {} KB, {:?}", idx.len(), memory(&idx) >> 10, t.elapsed());
            ask(&idx, "before");
            let t = Instant::now();
            learn_links(drive, h, &mut idx);
            eprintln!("round {round}: after: {} names, {} KB, {:?} more; in doubt {}, lost {}", idx.len(), memory(&idx) >> 10, t.elapsed(), idx.doubt.len(), idx.lost);
            ask(&idx, "after");
            if round == 1 { continue; }
            let sh = Arc::new(Mutex::new(Shared { idx, jid: j.UsnJournalID, usn: j.NextUsn, saved: None }));
            let follower = sh.clone();
            thread::spawn(move || tail(drive, &follower));
            let within = |what: &str, ok: &dyn Fn(&Index) -> bool| {
                let t = Instant::now();
                while !ok(&lock(&sh).idx) { assert!(t.elapsed() < Duration::from_secs(20), "{what}"); thread::sleep(Duration::from_millis(20)); }
                eprintln!("{what}: after {:?}", t.elapsed());
            };
            within("complete", &|i| i.complete());

            let tmp = env::temp_dir().join(format!("rs-live-{}", std::process::id()));
            if tmp.to_string_lossy().starts_with(drive) {
                fs::create_dir_all(&tmp).unwrap();
                let n = |i: &Index, name: &str| query(i, drive, &[format!("{name}-{}", std::process::id())], &[]).1;
                let file = |name: &str| tmp.join(format!("{name}-{}", std::process::id()));
                fs::write(file("linkone"), "").unwrap();
                fs::hard_link(file("linkone"), file("linktwo")).unwrap();
                within("link added", &|i| (n(i, "linkone"), n(i, "linktwo")) == (1, 1));
                fs::rename(file("linktwo"), file("linkthree")).unwrap();
                within("link renamed", &|i| (n(i, "linkone"), n(i, "linktwo"), n(i, "linkthree")) == (1, 0, 1));
                fs::remove_file(file("linkone")).unwrap();
                within("first name removed", &|i| (n(i, "linkone"), n(i, "linkthree")) == (0, 1));
                fs::remove_dir_all(&tmp).unwrap();
                within("file deleted", &|i| n(i, "linkthree") == 0);
            }

            let (mut queue, mut seen) = (vec![PathBuf::from(&dir)], vec![]);
            while let Some(d) = queue.pop() {
                for e in fs::read_dir(d).into_iter().flatten().flatten() {
                    if e.file_type().is_ok_and(|t| t.is_dir()) { queue.push(e.path()); }
                    seen.push(e.path());
                }
            }
            thread::sleep(Duration::from_secs(1)); // what was made during the walk arrives
            let g = lock(&sh);
            let known: std::collections::HashSet<String> = g.idx.par_filter_map(|slot, _| Some(full_path(&g.idx, drive, slot).to_lowercase())).into_iter().collect();
            let missing: Vec<_> = seen.iter().filter(|p| !known.contains(&p.to_string_lossy().to_lowercase()) && p.symlink_metadata().is_ok()).collect();
            eprintln!("walk of {dir}: {} names, {} not in the index: {:?}", seen.len(), missing.len(), &missing[..missing.len().min(20)]);
            assert!(missing.is_empty() && !g.idx.lost);
            let mut b = Vec::new();
            g.idx.write_to(&mut b, g.jid, g.usn).unwrap();
            let t = Instant::now();
            assert_eq!(Index::read_from(&b).unwrap().0.len(), g.idx.len());
            eprintln!("snapshot: {} KB, loaded in {:?}", b.len() >> 10, t.elapsed());
        }
    }
}
