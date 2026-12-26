//! Search inside files without an index: `text:<phrase> [*.ext ...] [C:\folder]`. The rust-search service names the
//! candidate files from its MFT index; this process reads them itself, with the user's own rights (the service runs as
//! SYSTEM and must never read a file on a user's behalf).
mod cache;
mod stamp;

use crate::{
    extract,
    search::{self, Exclude, parse_excludes},
};
use cache::{Cache, bloom};
use stamp::Stamp;
use std::sync::{
    LazyLock, Mutex,
    atomic::{AtomicUsize, Ordering::Relaxed},
};

pub const PREFIX: &str = "text:";
/// First byte of a "list the files" request to the service, and of its reply's first line.
pub const LIST: char = '\u{2}';
const LIMIT: usize = 100;
// shortcut: bigger files are skipped (logs, dumps); stream them if that ever matters.
const MAX_SIZE: u64 = 16 << 20;
// OFFLINE | RECALL_ON_OPEN | RECALL_ON_DATA_ACCESS: reading a cloud placeholder would download it
const IN_CLOUD: u32 = 0x1000 | 0x40000 | 0x400000;
const EXTS: &str = "txt,md,log,csv,tsv,json,xml,yaml,yml,toml,ini,cfg,conf,env,html,htm,css,scss,js,mjs,ts,jsx,tsx,vue,svelte,rs,c,h,cpp,hpp,cc,cs,java,kt,py,go,rb,php,swift,lua,sql,sh,ps1,psm1,bat,cmd,reg,rhai,tex,srt,gradle,properties,pdf,doc,docx,xls,xlsx,ppt,pptx";

#[derive(Debug, PartialEq)]
pub struct Query {
    pub phrase: String, // lowercase
    pub exts: String,   // lowercase, comma separated
    pub folder: Option<String>,
}

/// None: not a content search, or no phrase yet. A folder (`C:\...`) takes the rest of the line, so it may hold spaces.
pub fn parse(q: &str) -> Option<Query> {
    let mut rest = q.trim().strip_prefix(PREFIX)?.trim();
    let mut folder = None;
    if let Some(i) = rest.match_indices(":\\").map(|(i, _)| i).find_map(|i| {
        let start = i.checked_sub(1)?;
        (rest.as_bytes()[start].is_ascii_alphabetic() && (start == 0 || rest.as_bytes()[start - 1] == b' ')).then_some(start)
    }) {
        folder = Some(rest[i..].trim_end_matches('\\').to_string());
        rest = rest[..i].trim_end();
    }
    let mut exts = vec![];
    while let Some(e) = rest.rsplit(' ').next().and_then(|w| w.strip_prefix("*.")) {
        exts.push(e.to_lowercase());
        rest = rest[..rest.len() - e.len() - 2].trim_end();
    }
    (!rest.is_empty()).then(|| Query { phrase: rest.to_lowercase(), exts: if exts.is_empty() { EXTS.into() } else { exts.join(",") }, folder })
}

/// One copy for the process: loaded by the first search, written by one thread at a time, dropped by `release`.
static CACHE: LazyLock<Mutex<Cache>> = LazyLock::new(Default::default);

/// Saves what was learned and frees the memory (the search card closed). In a thread: the file is large.
pub fn release() {
    std::thread::spawn(|| {
        let mut c = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        c.save();
        *c = Cache::default();
    });
}

/// Up to 100 files holding the phrase, recently changed files first (the list only grows while it runs). None: there is no service to list files (or it is too old).
/// `alive` turning false (the user typed on) stops the reading; `found` gets the hits so far after each new one.
pub fn search(query: &Query, alive: impl Fn() -> bool + Sync, found: impl Fn(&[String]) + Sync) -> Option<Vec<String>> {
    let folder = query.folder.clone().or_else(|| std::env::var("USERPROFILE").ok())?;
    let drive = folder.chars().next()?.to_ascii_uppercase();
    let mut rules = search::excludes();
    // the profile's AppData is caches; a folder the user names is searched as asked
    rules.extend(parse_excludes(if query.folder.is_some() { ".git\nnode_modules" } else { ".git\nnode_modules\nAppData" }));
    let mine: Vec<&Exclude> = rules.iter().filter(|r| r.drive.is_none_or(|d| d == drive)).collect();
    if mine.iter().any(|r| r.hides_drive(drive)) {
        return Some(vec![]);
    }
    let head = format!("{LIST}{folder}{LIST}{}", query.exts);
    let reply = search::ask(drive, &search::request(&head, &mine))?.ok()?;
    let mut lines = reply.lines();
    if lines.next() != Some("\u{2}ok") {
        return None;
    }
    let files: Vec<&str> = lines.filter(|p| !search::hidden(&rules, p)).collect();
    let files = newest_first(&files, &alive);
    if !alive() {
        return Some(vec![]); // typed past: do not load the cache for nothing
    }
    {
        let mut c = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if !c.loaded {
            *c = Cache::load();
        }
    }
    let hits = grep(&files, &query.phrase, &CACHE, &alive, found);
    if alive() {
        CACHE.lock().unwrap_or_else(|e| e.into_inner()).save(); // a search that was typed past leaves it to the next one, or to `release`
    }
    Some(hits)
}

struct File<'a> {
    path: &'a str,
    last_write: u64,
    stamp: Option<Stamp>,
}

/// The files worth reading (there, not huge, not only in the cloud), most recently changed first.
fn newest_first<'a>(paths: &[&'a str], alive: &(impl Fn() -> bool + Sync)) -> Vec<File<'a>> {
    let (next, out) = (AtomicUsize::new(0), Mutex::new(Vec::with_capacity(paths.len())));
    each_thread(|| {
        let mut local = Vec::new();
        while alive() {
            let Some(&path) = paths.get(next.fetch_add(1, Relaxed)) else { break };
            let office = [".pdf", ".docx", ".xlsx", ".pptx"].iter().any(|e| path.len() > e.len() && path.as_bytes()[path.len() - e.len()..].eq_ignore_ascii_case(e.as_bytes()));
            let max_size = MAX_SIZE * if office { 4 } else { 1 };
            let Some(probed) = stamp::probe(path, max_size, IN_CLOUD) else { continue };
            local.push(File { path, last_write: probed.last_write, stamp: probed.stamp });
        }
        if !local.is_empty() {
            out.lock().unwrap_or_else(|e| e.into_inner()).extend(local);
        }
    });
    let mut out = out.into_inner().unwrap_or_else(|e| e.into_inner());
    out.sort_unstable_by(|a, b| b.last_write.cmp(&a.last_write).then(a.path.cmp(b.path)));
    out
}

fn each_thread(f: impl Fn() + Sync) {
    // more threads than cores: they mostly wait for the disk
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get() * 2).min(32);
    std::thread::scope(|s| {
        for _ in 0..threads {
            s.spawn(&f);
        }
    });
}

/// A file the cache rules out is not even opened.
fn grep(files: &[File], phrase: &str, cache: &Mutex<Cache>, alive: impl Fn() -> bool + Sync, found: impl Fn(&[String]) + Sync) -> Vec<String> {
    let (next, hit_count) = (AtomicUsize::new(0), AtomicUsize::new(0));
    let ordered = Mutex::new((0, vec![None; files.len()], Vec::new()));
    each_thread(|| {
        while alive() && hit_count.load(Relaxed) < LIMIT {
            let i = next.fetch_add(1, Relaxed);
            let Some(f) = files.get(i) else { break };
            let matched = file_matches(f, phrase, cache);
            // Indices are assigned in order. After LIMIT matches, no unassigned file
            // can rank ahead of all of them, but earlier reads must still finish.
            if matched {
                hit_count.fetch_add(1, Relaxed);
            }
            let mut state = ordered.lock().unwrap_or_else(|e| e.into_inner());
            let (cursor, completed, hits) = &mut *state;
            completed[i] = Some(matched);
            // Publish only the contiguous completed prefix, regardless of read order.
            while hits.len() < LIMIT {
                let Some(Some(matched)) = completed.get(*cursor) else { break };
                if *matched {
                    hits.push(files[*cursor].path.to_string());
                    found(hits);
                }
                *cursor += 1;
            }
        }
    });
    ordered.into_inner().unwrap_or_else(|e| e.into_inner()).2
}

fn file_matches(f: &File, phrase: &str, cache: &Mutex<Cache>) -> bool {
    let known = f.stamp.and_then(|s| cache.lock().unwrap_or_else(|e| e.into_inner()).may_hold(f.path, s, phrase));
    if known == Some(false) {
        return false;
    }
    let Some(text) = extract::text(f.path) else { return false };
    if known.is_none() {
        if let Some(s) = f.stamp {
            let bloom = bloom(&text);
            cache.lock().unwrap_or_else(|e| e.into_inner()).put(f.path, s, bloom);
        }
    }
    text.contains(phrase)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        fs,
        os::windows::fs::MetadataExt,
        path::{Path, PathBuf},
        time::{Duration, SystemTime, UNIX_EPOCH},
    };

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "winrust-{tag}-{}-{}",
            std::process::id(),
            SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn set_mtime(path: &Path, secs: u64) {
        fs::File::options().write(true).open(path).unwrap().set_modified(UNIX_EPOCH + Duration::from_secs(secs)).unwrap();
    }

    /// Re-probes after the non-USN racy window when the volume has no active USN journal.
    fn probe_settled<'a>(paths: &[&'a str]) -> Vec<File<'a>> {
        let files = newest_first(paths, &|| true);
        if files.iter().all(|f| f.stamp.is_some()) {
            return files;
        }
        std::thread::sleep(Duration::from_millis(70));
        newest_first(paths, &|| true)
    }

    #[test]
    fn query_splits_phrase_extensions_and_folder() {
        let q = parse(r"text:Hello World *.RS *.md C:\My Projects\").unwrap();
        assert_eq!(q, Query { phrase: "hello world".into(), exts: "md,rs".into(), folder: Some(r"C:\My Projects".into()) });
        assert_eq!(parse("text: todo").unwrap().exts, EXTS);
        assert_eq!(parse("text:"), None);
        assert_eq!(parse("text: *.rs"), None);
        assert_eq!(parse("notes"), None);
    }

    #[test]
    fn grep_reads_newest_first_and_the_cache_skips_the_rest() {
        let dir = temp_dir("grep");
        let (a, b) = (dir.join("a.txt"), dir.join("b.txt"));
        fs::write(&a, "NEEDLE").unwrap();
        fs::write(&b, "haystack").unwrap();
        let (a, b) = (a.to_str().unwrap(), b.to_str().unwrap());
        let files = probe_settled(&[b, a, "C:\\no such file"]);
        assert_eq!(files.len(), 2);
        let cache = Mutex::new(Cache::default());
        assert_eq!(grep(&files, "needle", &cache, || true, |_| ()), [a]);
        assert!(grep(&files, "needle", &cache, || false, |_| ()).is_empty());
        let c = cache.into_inner().unwrap();
        let stamp = |p: &str| files.iter().find(|f| f.path == p).unwrap().stamp.unwrap();
        let sa = stamp(a);
        let sb = stamp(b);
        assert_eq!(c.may_hold(a, sa, "needle"), Some(true));
        assert_eq!(c.may_hold(b, sb, "needle"), Some(false));
        let mut changed = sb;
        changed.last_write = 0;
        assert_eq!(c.may_hold(b, changed, "needle"), None, "a changed file is read again");
        let back = Cache::from_bytes(&c.to_bytes());
        assert_eq!(back.may_hold(b, sb, "hay"), Some(true));
        assert!(Cache::from_bytes(&c.to_bytes()[..20]).files.is_empty());
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn grep_publishes_ordered_prefixes_at_the_limit() {
        let dir = temp_dir("grep-limit");
        let now = SystemTime::now();
        let paths: Vec<_> = (0..=LIMIT).map(|i| {
            let path = dir.join(format!("{i:03}.txt"));
            let mut f = fs::File::create(&path).unwrap();
            use std::io::Write;
            f.write_all(b"needle").unwrap();
            if i == 0 {
                f.write_all(&vec![b'x'; 8 << 20]).unwrap();
            }
            drop(f);
            fs::File::options().write(true).open(&path).unwrap().set_modified(now - Duration::from_secs(i as u64 * 10)).unwrap();
            path.to_str().unwrap().to_owned()
        }).collect();
        let reversed: Vec<_> = paths.iter().rev().map(String::as_str).collect();
        let files = newest_first(&reversed, &|| true);
        let sorted: Vec<_> = files.iter().map(|f| f.path).collect();
        let cache = Mutex::new(Cache::default());
        let mut runs = Vec::new();
        for count in [LIMIT + 1, LIMIT, 1] {
            for _ in 0..2 {
                let callbacks = Mutex::new(Vec::new());
                let hits = grep(&files[..count], "needle", &cache, || true, |h| callbacks.lock().unwrap().push(h.to_vec()));
                runs.push((count, hits, callbacks.into_inner().unwrap()));
            }
        }
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(sorted, paths.iter().map(String::as_str).collect::<Vec<_>>());
        for (count, hits, callbacks) in runs {
            assert_eq!(hits, paths[..count.min(LIMIT)]);
            assert_eq!(callbacks.len(), hits.len());
            for (i, prefix) in callbacks.iter().enumerate() {
                assert_eq!(prefix, &hits[..=i]);
            }
        }
    }

    #[test]
    fn grep_advances_past_cached_misses_and_files_that_disappear() {
        let dir = temp_dir("grep-misses");
        let paths: Vec<_> = ["cached.txt", "missing.txt", "match.txt"].iter().map(|name| dir.join(name)).collect();
        fs::write(&paths[0], "haystack").unwrap();
        fs::write(&paths[1], "needle").unwrap();
        fs::write(&paths[2], "needle").unwrap();
        let names: Vec<_> = paths.iter().map(|p| p.to_str().unwrap()).collect();
        let mut files = probe_settled(&names);
        files.sort_by_key(|f| names.iter().position(|p| *p == f.path).unwrap());
        let cache = Mutex::new(Cache::default());
        assert_eq!(grep(&files, "needle", &cache, || true, |_| ()), [names[1], names[2]]);
        fs::remove_file(&paths[1]).unwrap();
        let callbacks = Mutex::new(Vec::new());
        let hits = grep(&files, "needle", &cache, || true, |h| callbacks.lock().unwrap().push(h.to_vec()));
        fs::remove_dir_all(&dir).unwrap();
        assert_eq!(hits, [names[2]]);
        assert_eq!(callbacks.into_inner().unwrap(), vec![hits]);
    }

    #[test]
    fn inline_xlsx_cells_are_searchable_without_indexing_formulas() {
        use std::io::{Cursor, Write};
        use zip::{ZipWriter, write::SimpleFileOptions};
        let mut book = ZipWriter::new(Cursor::new(Vec::new()));
        let shared = r#"<sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><si><t>SharedValue</t></si></sst>"#;
        let sheet = r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row>
          <c r="A1" t="inlineStr"><is><t>WinRustQ729</t></is></c>
          <c r="B1" t="inlineStr"><is><r><t>Rich</t></r><r><t>&#x4E2D;&#x6587;&amp;Text</t></r><rPh sb="0" eb="1"><t>phonetic</t></rPh></is></c>
          <c r="C1" t="s"><v>12345</v></c><c r="D1"><f>FORMULAONLY()</f><v>987654</v></c>
          <c r="E1" t="inlineStr"><is><t xml:space="preserve">end </t></is></c>
        </row></sheetData></worksheet>"#;
        let prefixed = r#"<x:worksheet xmlns:x="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><x:sheetData><x:row><x:c r="A1" t="inlineStr"><x:is><x:t>OtherSheet</x:t></x:is></x:c></x:row></x:sheetData></x:worksheet>"#;
        for (name, part) in [("xl/sharedStrings.xml", shared), ("xl/worksheets/sheet1.xml", sheet), ("xl/worksheets/sheet2.xml", prefixed)] {
            book.start_file(name, SimpleFileOptions::default()).unwrap();
            book.write_all(part.as_bytes()).unwrap();
        }
        let dir = std::env::temp_dir().join(format!("winrust-inline-xlsx-{}", std::process::id()));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("inline.xlsx");
        fs::write(&path, book.finish().unwrap().into_inner()).unwrap();
        let name = path.to_str().unwrap();
        let files = newest_first(&[name], &|| true);
        let cache = Mutex::new(Cache::default());
        let mut results = Vec::new();
        for _ in 0..2 {
            for (phrase, expected) in [("winrustq729", true), ("rich\u{4e2d}\u{6587}&text", true), ("sharedvalue", true), ("othersheet", true), ("end ", true), ("winrustq729rich", false), ("12345", false), ("formulaonly", false), ("987654", false), ("phonetic", false)] {
                results.push((phrase, expected, !grep(&files, phrase, &cache, || true, |_| ()).is_empty()));
            }
        }
        fs::remove_dir_all(&dir).unwrap();
        for (phrase, expected, got) in results {
            assert_eq!(got, expected, "{phrase}");
        }
    }

    #[test]
    fn caches_from_before_new_text_extraction_start_over() {
        let mut c = Cache::default();
        let s = Stamp { last_write: 1, size: 2, change_time: 3, volume_serial: 4, file_id: [5; 16], usn: 6 };
        c.put(r"C:\be.txt", s, vec![]);
        let mut saved = c.to_bytes();
        assert_eq!(Cache::from_bytes(&saved).files.len(), 1);
        for old in [b"RSTXT001", b"RSTXT002", b"RSTXT003"] {
            saved[..8].copy_from_slice(old);
            assert!(Cache::from_bytes(&saved).files.is_empty());
        }
    }

    #[test]
    fn the_cache_does_not_hide_a_short_file_with_a_short_phrase() {
        let dir = temp_dir("short");
        let s = dir.join("s.txt");
        fs::write(&s, "ab").unwrap();
        let s = s.to_str().unwrap();
        let files = probe_settled(&[s]);
        let cache = Mutex::new(Cache::default());
        assert_eq!(grep(&files, "ab", &cache, || true, |_| ()), [s]);
        // the cache knows the file now: it must still be read for a phrase it can hold
        assert_eq!(grep(&files, "ab", &cache, || true, |_| ()), [s], "a two-byte file is not ruled out by its cached bloom");
        assert!(grep(&files, "abc", &cache, || true, |_| ()).is_empty(), "it cannot hold a three-byte phrase");
        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn grep_finds_replaced_file_with_same_size_and_mtime() {
        let dir = temp_dir("replace-same-stamp");
        let (report, old, next) = (dir.join("report.txt"), dir.join("old.txt"), dir.join("next.txt"));
        fs::write(&report, "orange").unwrap();
        set_mtime(&report, 1_700_000_000);
        let orig_meta = fs::metadata(&report).unwrap();
        let report_str = report.to_str().unwrap();

        let before = probe_settled(&[report_str]);
        assert_eq!(before.len(), 1);
        let before_stamp = before[0].stamp.unwrap();
        let cache = Mutex::new(Cache::default());
        assert!(grep(&before, "needle", &cache, || true, |_| ()).is_empty());
        assert_eq!(cache.lock().unwrap().may_hold(report_str, before_stamp, "needle"), Some(false));
        let saved = cache.lock().unwrap().to_bytes();

        fs::write(&next, "needle").unwrap();
        set_mtime(&next, 1_700_000_000);
        fs::rename(&report, &old).unwrap();
        fs::rename(&next, &report).unwrap();
        let new_meta = fs::metadata(&report).unwrap();
        assert_eq!(new_meta.len(), orig_meta.len());
        assert_eq!(new_meta.last_write_time(), orig_meta.last_write_time());

        let after = probe_settled(&[report_str]);
        assert_eq!(after.len(), 1);
        let after_stamp = after[0].stamp.unwrap();
        assert_ne!(after_stamp, before_stamp);
        assert_eq!(grep(&after, "needle", &cache, || true, |_| ()), [report_str]);
        assert_eq!(cache.lock().unwrap().may_hold(report_str, after_stamp, "orange"), Some(false));

        let reloaded = Mutex::new(Cache::from_bytes(&saved));
        assert_eq!(grep(&after, "needle", &reloaded, || true, |_| ()), [report_str]);

        let fresh = Mutex::new(Cache::default());
        assert_eq!(grep(&after, "needle", &fresh, || true, |_| ()), [report_str]);

        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn grep_finds_inplace_edit_with_preserved_mtime_and_size() {
        let dir = temp_dir("inplace-same-stamp");
        let report = dir.join("report.txt");
        fs::write(&report, "orange").unwrap();
        set_mtime(&report, 1_700_000_000);
        let orig_meta = fs::metadata(&report).unwrap();
        let report_str = report.to_str().unwrap();

        let before = probe_settled(&[report_str]);
        assert_eq!(before.len(), 1);
        let before_stamp = before[0].stamp.unwrap();
        let cache = Mutex::new(Cache::default());
        assert!(grep(&before, "needle", &cache, || true, |_| ()).is_empty());
        assert_eq!(cache.lock().unwrap().may_hold(report_str, before_stamp, "needle"), Some(false));
        let saved = cache.lock().unwrap().to_bytes();

        {
            use std::io::Write;
            let mut f = fs::File::options().write(true).open(&report).unwrap();
            f.write_all(b"needle").unwrap();
            f.set_modified(UNIX_EPOCH + Duration::from_secs(1_700_000_000)).unwrap();
        }
        let new_meta = fs::metadata(&report).unwrap();
        assert_eq!(new_meta.len(), orig_meta.len());
        assert_eq!(new_meta.last_write_time(), orig_meta.last_write_time());

        let after = newest_first(&[report_str], &|| true);
        assert_eq!(after.len(), 1);
        assert_eq!(grep(&after, "needle", &cache, || true, |_| ()), [report_str]);

        let reloaded = Mutex::new(Cache::from_bytes(&saved));
        assert_eq!(grep(&after, "needle", &reloaded, || true, |_| ()), [report_str]);

        let fresh = Mutex::new(Cache::default());
        assert_eq!(grep(&after, "needle", &fresh, || true, |_| ()), [report_str]);

        let settled = probe_settled(&[report_str]);
        let settled_stamp = settled[0].stamp.unwrap();
        assert_ne!(settled_stamp, before_stamp);
        assert_eq!(grep(&settled, "needle", &cache, || true, |_| ()), [report_str]);
        assert_eq!(cache.lock().unwrap().may_hold(report_str, settled_stamp, "orange"), Some(false));

        fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn grep_rereads_when_stamp_cannot_be_established() {
        let dir = temp_dir("no-stamp");
        let report = dir.join("report.txt");
        fs::write(&report, "needle").unwrap();
        let report_str = report.to_str().unwrap();

        let cached_stamp = Stamp { last_write: 1, size: 6, change_time: 2, volume_serial: 3, file_id: [4; 16], usn: 5 };
        let mut c = Cache::default();
        c.put(report_str, cached_stamp, bloom("orange"));
        assert_eq!(c.may_hold(report_str, cached_stamp, "needle"), Some(false));
        let cache = Mutex::new(c);

        let files = [File { path: report_str, last_write: 1, stamp: None }];
        assert_eq!(grep(&files, "needle", &cache, || true, |_| ()), [report_str]);

        let empty = Mutex::new(Cache::default());
        assert_eq!(grep(&files, "needle", &empty, || true, |_| ()), [report_str]);
        assert!(empty.into_inner().unwrap().files.is_empty());
        fs::remove_dir_all(dir).unwrap();
    }
}
