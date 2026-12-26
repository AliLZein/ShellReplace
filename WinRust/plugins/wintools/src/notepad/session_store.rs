use super::codec::{Enc, MAX, write_atomic};
use std::collections::HashSet;
use std::fmt::Write as _;
use std::fs;
use std::io::{Error, ErrorKind};
use std::path::{Path, PathBuf};

const DISABLED_FILE: &str = "disabled.txt";
const MANIFEST_FILE: &str = "session.tsv";
const HEADER: &str = "v1";

pub(super) enum Payload<T> {
    Absent,
    Reuse(u64),
    Write(u64, T),
}

pub(super) struct SaveTab {
    pub(super) path: Option<PathBuf>,
    pub(super) enc: Enc,
    pub(super) lf: bool,
    pub(super) modified: bool,
    pub(super) text: Payload<String>,
    pub(super) disk: Payload<Vec<u8>>,
}

pub(super) struct LoadedTab {
    pub(super) text_id: u64,
    pub(super) base_id: u64,
    pub(super) path: Option<PathBuf>,
    pub(super) enc: Enc,
    pub(super) lf: bool,
    pub(super) modified: bool,
    pub(super) text: Option<String>,
    pub(super) disk: Option<Vec<u8>>,
}

pub(super) struct SavedSession {
    pub(super) active: usize,
    pub(super) tabs: Vec<LoadedTab>,
    /// Something saved could not be read just now: the session on disk must not be written over (#2649).
    pub(super) busy: bool,
}

fn enc_code(enc: Enc) -> &'static str {
    match enc {
        Enc::Utf8 => "utf8",
        Enc::Utf8Bom => "utf8bom",
        Enc::Utf16Le => "utf16le",
        Enc::Utf16Be => "utf16be",
        Enc::Ansi => "ansi",
    }
}

fn parse_enc(s: &str) -> Option<Enc> {
    match s {
        "utf8" => Some(Enc::Utf8),
        "utf8bom" => Some(Enc::Utf8Bom),
        "utf16le" => Some(Enc::Utf16Le),
        "utf16be" => Some(Enc::Utf16Be),
        "ansi" => Some(Enc::Ansi),
        _ => None,
    }
}

fn escape_field(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            '\n' => out.push_str("\\n"),
            _ => out.push(ch),
        }
    }
    out
}

fn unescape_field(s: &str) -> Option<String> {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next()? {
            '\\' => out.push('\\'),
            't' => out.push('\t'),
            'r' => out.push('\r'),
            'n' => out.push('\n'),
            _ => return None,
        }
    }
    Some(out)
}

pub(super) fn tab_file(dir: &Path, id: u64) -> PathBuf {
    dir.join(format!("tab-{id}.txt"))
}

pub(super) fn base_file(dir: &Path, id: u64) -> PathBuf {
    dir.join(format!("base-{id}.bin"))
}

fn parse_prefixed_id(name: &str, prefix: &str, suffix: &str) -> Option<u64> {
    let mid = name.strip_prefix(prefix)?.strip_suffix(suffix)?;
    if mid.is_empty() || mid.starts_with('0') || !mid.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    mid.parse::<u64>().ok()
}

/// Matches leftover temp files created by `write_atomic` for session files only (excludes `disabled.txt`).
fn is_stale_tmp(name: &str) -> bool {
    let Some(stem) = name.strip_suffix(".tmp") else { return false };
    let Some((base, pid)) = stem.rsplit_once('.') else { return false };
    if pid.is_empty() || !pid.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    base == MANIFEST_FILE
        || parse_prefixed_id(base, "tab-", ".txt").is_some()
        || parse_prefixed_id(base, "base-", ".bin").is_some()
}

pub(super) fn enabled_in(dir: &Path) -> bool {
    !dir.join(DISABLED_FILE).exists()
}

pub(super) fn set_enabled_in(dir: &Path, on: bool) -> std::io::Result<()> {
    fs::create_dir_all(dir)?;
    let marker = dir.join(DISABLED_FILE);
    if on {
        match fs::remove_file(marker) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e),
        }
    } else {
        write_atomic(&marker, b"0")?;
        clear_session_in(dir);
        Ok(())
    }
}

pub(super) fn clear_session_in(dir: &Path) {
    let _ = fs::remove_file(dir.join(MANIFEST_FILE));
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if parse_prefixed_id(&name, "tab-", ".txt").is_some() || parse_prefixed_id(&name, "base-", ".bin").is_some() {
            let _ = fs::remove_file(entry.path());
        }
    }
}

fn store_payload(path_of: fn(&Path, u64) -> PathBuf, dir: &Path, payload: &Payload<impl AsRef<[u8]>>, live: &mut HashSet<u64>) -> std::io::Result<u64> {
    match payload {
        Payload::Absent => Ok(0),
        Payload::Reuse(id) => {
            let p = path_of(dir, *id);
            if *id == 0 || !p.is_file() {
                return Err(Error::new(ErrorKind::NotFound, format!("missing cached payload {}", p.display())));
            }
            live.insert(*id);
            Ok(*id)
        }
        Payload::Write(id, data) => {
            if *id == 0 {
                return Err(Error::new(ErrorKind::InvalidInput, "zero payload id"));
            }
            write_atomic(&path_of(dir, *id), data.as_ref())?;
            live.insert(*id);
            Ok(*id)
        }
    }
}

pub(super) fn save_session_in(dir: &Path, active: usize, tabs: &[SaveTab]) -> std::io::Result<()> {
    fs::create_dir_all(dir)?;
    let mut live_tab_ids = HashSet::with_capacity(tabs.len());
    let mut live_base_ids = HashSet::with_capacity(tabs.len());
    let mut manifest = format!("{HEADER}\t{active}\n");
    for t in tabs {
        let text_id = store_payload(tab_file, dir, &t.text, &mut live_tab_ids)?;
        let base_id = store_payload(base_file, dir, &t.disk, &mut live_base_ids)?;
        let escaped = t.path.as_ref().map(|p| escape_field(&p.to_string_lossy())).unwrap_or_default();
        let _ = writeln!(manifest, "{text_id}\t{base_id}\t{}\t{}\t{}\t{escaped}", enc_code(t.enc), u8::from(t.lf), u8::from(t.modified));
    }
    // Swap the manifest before removing old payloads so a failed write keeps the previous session intact.
    write_atomic(&dir.join(MANIFEST_FILE), manifest.as_bytes())?;
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            let stale_tab = parse_prefixed_id(&name, "tab-", ".txt").is_some_and(|id| !live_tab_ids.contains(&id));
            let stale_base = parse_prefixed_id(&name, "base-", ".bin").is_some_and(|id| !live_base_ids.contains(&id));
            if stale_tab || stale_base || is_stale_tmp(&name) {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
    Ok(())
}

fn parse_manifest_id(s: &str) -> Option<u64> {
    if s == "0" {
        return Some(0);
    }
    if s.is_empty() || s.starts_with('0') || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse::<u64>().ok()
}

fn busy_error(e: &Error) -> bool { e.kind() != ErrorKind::NotFound }

fn read_bounded(path: &Path) -> Option<Vec<u8>> {
    if fs::metadata(path).ok()?.len() > MAX {
        return None;
    }
    fs::read(path).ok()
}

pub(super) fn load_session_in(dir: &Path) -> Option<SavedSession> {
    let raw = match fs::read_to_string(dir.join(MANIFEST_FILE)) {
        Ok(raw) => raw,
        Err(e) => return busy_error(&e).then(|| SavedSession { active: 0, tabs: Vec::new(), busy: true }),
    };
    let mut busy = false;
    let mut lines = raw.lines();
    let header = lines.next()?;
    let (ver, active_s) = header.split_once('\t')?;
    if ver != HEADER {
        return None;
    }
    let want_active = active_s.parse::<usize>().ok()?;
    let mut tabs = Vec::new();
    let mut seen_text_ids = HashSet::new();
    let mut seen_base_ids = HashSet::new();
    let mut active = 0usize;
    for (raw_idx, line) in lines.enumerate() {
        let cols: Vec<&str> = line.split('\t').collect();
        if cols.len() != 6 {
            continue;
        }
        let (Some(raw_text_id), Some(raw_base_id), Some(enc)) = (parse_manifest_id(cols[0]), parse_manifest_id(cols[1]), parse_enc(cols[2])) else { continue };
        let lf = match cols[3] { "0" => false, "1" => true, _ => continue };
        let modified = match cols[4] { "0" => false, "1" => true, _ => continue };
        let path = if cols[5].is_empty() {
            None
        } else {
            let Some(p) = unescape_field(cols[5]) else { continue };
            Some(PathBuf::from(p))
        };
        let keep_text = modified || path.is_none();
        let text_id = if keep_text { raw_text_id } else { 0 };
        let mut base_id = if modified && path.is_some() { raw_base_id } else { 0 };
        if (keep_text && text_id == 0)
            || (text_id != 0 && seen_text_ids.contains(&text_id))
            || (base_id != 0 && seen_base_ids.contains(&base_id))
        {
            continue;
        }
        let text = if keep_text {
            // no size limit: this is unsaved text, and a file that opened under the limit can be larger as UTF-8
            let bytes = match fs::read(tab_file(dir, text_id)) {
                Ok(bytes) => bytes,
                Err(e) => { busy |= busy_error(&e); continue }
            };
            let Ok(s) = String::from_utf8(bytes) else { continue };
            Some(s)
        } else {
            None
        };
        let disk = (base_id != 0).then(|| read_bounded(&base_file(dir, base_id))).flatten();
        if disk.is_none() {
            busy |= base_id != 0 && fs::File::open(base_file(dir, base_id)).is_err_and(|e| busy_error(&e));
            base_id = 0;
        }
        if text_id != 0 {
            seen_text_ids.insert(text_id);
        }
        if base_id != 0 {
            seen_base_ids.insert(base_id);
        }
        if raw_idx == want_active {
            active = tabs.len();
        }
        tabs.push(LoadedTab { text_id, base_id, path, enc, lf, modified, text, disk });
    }
    if tabs.is_empty() && !busy {
        return None;
    }
    Some(SavedSession { active, tabs, busy })
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TempDir(PathBuf);
    impl TempDir {
        fn new(label: &str) -> Self {
            let p = std::env::temp_dir().join(format!("wr-notepad-session-{label}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&p);
            fs::create_dir_all(&p).unwrap();
            Self(p)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn round_trips_untitled_modified_and_clean_tabs_and_sweeps_orphans() {
        let dir = TempDir::new("roundtrip");
        write_atomic(&dir.0.join("tab-99.txt"), b"stale").unwrap();
        write_atomic(&dir.0.join("base-99.bin"), b"stale").unwrap();
        let weird_path = PathBuf::from("C:\\Notes\\tab\there\\line\nbreak\\cr\rhere\\a.txt");
        let tabs = vec![
            SaveTab { path: None, enc: Enc::Utf8, lf: true, modified: true, text: Payload::Write(1, "scratch\nnote".into()), disk: Payload::Absent },
            SaveTab { path: Some(weird_path.clone()), enc: Enc::Utf16Le, lf: false, modified: true, text: Payload::Write(2, "edited".into()), disk: Payload::Write(3, b"orig".to_vec()) },
            SaveTab { path: Some(PathBuf::from(r"C:\Notes\clean.txt")), enc: Enc::Utf8Bom, lf: false, modified: false, text: Payload::Absent, disk: Payload::Absent },
        ];
        save_session_in(&dir.0, 2, &tabs).unwrap();
        assert!(!dir.0.join("tab-99.txt").exists());
        assert!(!dir.0.join("base-99.bin").exists());

        let got = load_session_in(&dir.0).unwrap();
        assert_eq!(got.active, 2);
        assert_eq!(got.tabs.len(), 3);
        assert_eq!((got.tabs[0].text_id, got.tabs[0].base_id), (1, 0));
        assert_eq!(got.tabs[0].text.as_deref(), Some("scratch\nnote"));
        assert!(got.tabs[0].path.is_none() && got.tabs[0].lf && got.tabs[0].modified);
        assert_eq!((got.tabs[1].text_id, got.tabs[1].base_id), (2, 3));
        assert_eq!(got.tabs[1].path.as_ref(), Some(&weird_path));
        assert_eq!(got.tabs[1].enc, Enc::Utf16Le);
        assert_eq!(got.tabs[1].text.as_deref(), Some("edited"));
        assert_eq!(got.tabs[1].disk.as_deref(), Some(b"orig".as_slice()));
        assert_eq!((got.tabs[2].text_id, got.tabs[2].base_id), (0, 0));
        assert!(!got.tabs[2].modified && got.tabs[2].text.is_none() && got.tabs[2].disk.is_none());
    }

    #[test]
    fn a_busy_draft_is_reported_not_dropped_quietly() {
        use std::os::windows::fs::OpenOptionsExt;
        let dir = TempDir::new("busy");
        let tab = |id| SaveTab { path: None, enc: Enc::Utf8, lf: false, modified: true, text: Payload::Write(id, "draft".into()), disk: Payload::Absent };
        save_session_in(&dir.0, 0, &[tab(1), tab(2)]).unwrap();
        assert!(!load_session_in(&dir.0).unwrap().busy);
        let held = fs::OpenOptions::new().read(true).share_mode(0).open(tab_file(&dir.0, 2)).unwrap();
        let got = load_session_in(&dir.0).unwrap();
        assert!(got.busy && got.tabs.len() == 1);
        drop(held);
        let _manifest = fs::OpenOptions::new().read(true).share_mode(0).open(dir.0.join(MANIFEST_FILE)).unwrap();
        assert!(load_session_in(&dir.0).unwrap().busy);
    }

    #[test]
    fn unsaved_text_over_the_open_limit_comes_back() {
        let dir = TempDir::new("large");
        let tabs = vec![SaveTab { path: None, enc: Enc::Utf8, lf: false, modified: true, text: Payload::Write(1, "a".repeat(MAX as usize + 1)), disk: Payload::Absent }];
        save_session_in(&dir.0, 0, &tabs).unwrap();
        assert_eq!(load_session_in(&dir.0).unwrap().tabs[0].text.as_ref().map(String::len), Some(MAX as usize + 1));
    }

    #[test]
    fn disabling_clears_saved_files_and_keeps_marker_and_tmps() {
        let dir = TempDir::new("disable");
        assert!(enabled_in(&dir.0));
        let tabs = vec![SaveTab { path: None, enc: Enc::Utf8, lf: false, modified: true, text: Payload::Write(5, "secret".into()), disk: Payload::Absent }];
        save_session_in(&dir.0, 0, &tabs).unwrap();
        write_atomic(&dir.0.join("tab-6.txt.1234.tmp"), b"inflight").unwrap();
        set_enabled_in(&dir.0, false).unwrap();
        assert!(!enabled_in(&dir.0));
        assert!(dir.0.join(DISABLED_FILE).exists());
        assert!(!dir.0.join(MANIFEST_FILE).exists());
        assert!(!tab_file(&dir.0, 5).exists());
        assert!(dir.0.join("tab-6.txt.1234.tmp").exists());
        set_enabled_in(&dir.0, true).unwrap();
        assert!(enabled_in(&dir.0));
    }

    #[test]
    fn load_skips_corrupt_entries_and_missing_tab_files() {
        let dir = TempDir::new("corrupt");
        write_atomic(&dir.0.join(MANIFEST_FILE), b"v2\t0\n").unwrap();
        assert!(load_session_in(&dir.0).is_none());
        write_atomic(&tab_file(&dir.0, 7), b"ok").unwrap();
        let bad = "v1\t99\nbad-line\n1\t0\tutf8\t0\t1\t\n2\t0\tbogus\t0\t1\t\n0\t0\tutf8\t0\t1\t\n7\t0\tutf8\t0\t0\t\n";
        write_atomic(&dir.0.join(MANIFEST_FILE), bad.as_bytes()).unwrap();
        let got = load_session_in(&dir.0).unwrap();
        assert_eq!((got.active, got.tabs.len(), got.tabs[0].text_id), (0, 1, 7));
        assert_eq!(got.tabs[0].text.as_deref(), Some("ok"));

        write_atomic(&tab_file(&dir.0, 8), b"eight").unwrap();
        write_atomic(&tab_file(&dir.0, 9), b"nine").unwrap();
        let shifted = "v1\t1\n1\t0\tutf8\t0\t1\t\n8\t0\tutf8\t0\t0\t\n8\t0\tutf8\t0\t0\t\n9\t0\tutf8\t0\t0\t\n";
        write_atomic(&dir.0.join(MANIFEST_FILE), shifted.as_bytes()).unwrap();
        let got = load_session_in(&dir.0).unwrap();
        assert_eq!(got.tabs.iter().map(|t| t.text_id).collect::<Vec<_>>(), [8, 9]);
        assert_eq!(got.active, 0);
    }

    #[test]
    fn copy_on_write_failure_preserves_previous_session_and_reuse_keeps_files() {
        let dir = TempDir::new("cow");
        let a = PathBuf::from(r"C:\Notes\a.txt");
        let b = PathBuf::from(r"C:\Notes\b.txt");
        let v1 = vec![SaveTab { path: Some(a.clone()), enc: Enc::Utf8, lf: false, modified: true, text: Payload::Write(1, "a-text".into()), disk: Payload::Write(2, b"a-base".to_vec()) }];
        save_session_in(&dir.0, 0, &v1).unwrap();

        let reuse = vec![SaveTab { path: Some(a.clone()), enc: Enc::Utf8, lf: false, modified: true, text: Payload::Reuse(1), disk: Payload::Reuse(2) }];
        save_session_in(&dir.0, 0, &reuse).unwrap();

        let partial_fail = vec![
            SaveTab { path: Some(b), enc: Enc::Utf8, lf: false, modified: true, text: Payload::Write(3, "b-text".into()), disk: Payload::Write(4, b"b-base".to_vec()) },
            SaveTab { path: None, enc: Enc::Utf8, lf: false, modified: true, text: Payload::Reuse(99), disk: Payload::Absent },
        ];
        assert_eq!(save_session_in(&dir.0, 0, &partial_fail).unwrap_err().kind(), ErrorKind::NotFound);
        let intact = load_session_in(&dir.0).unwrap();
        assert_eq!(intact.tabs.len(), 1);
        assert_eq!(intact.tabs[0].path.as_ref(), Some(&a));
        assert_eq!(intact.tabs[0].text.as_deref(), Some("a-text"));
        assert_eq!(intact.tabs[0].disk.as_deref(), Some(b"a-base".as_slice()));
    }

    #[test]
    fn sweeps_stale_session_tmp_files_only() {
        let dir = TempDir::new("tmp-sweep");
        for f in ["session.tsv.1234.tmp", "tab-99.txt.1234.tmp", "base-99.bin.1234.tmp", "disabled.txt.1234.tmp", "keep.txt.1234.tmp"] {
            write_atomic(&dir.0.join(f), b"tmp").unwrap();
        }
        let tabs = vec![SaveTab { path: None, enc: Enc::Utf8, lf: false, modified: true, text: Payload::Write(1, "ok".into()), disk: Payload::Absent }];
        save_session_in(&dir.0, 0, &tabs).unwrap();
        for gone in ["session.tsv.1234.tmp", "tab-99.txt.1234.tmp", "base-99.bin.1234.tmp"] {
            assert!(!dir.0.join(gone).exists(), "{gone}");
        }
        for kept in ["disabled.txt.1234.tmp", "keep.txt.1234.tmp"] {
            assert!(dir.0.join(kept).exists(), "{kept}");
        }
    }

    #[test]
    fn skipped_and_noncanonical_rows_do_not_burn_valid_ids() {
        let dir = TempDir::new("id-burn");
        write_atomic(&tab_file(&dir.0, 1), b"valid").unwrap();
        write_atomic(&base_file(&dir.0, 2), b"base").unwrap();
        let manifest = concat!(
            "v1\t0\n",
            "1\t2\tutf8\t0\t0\tC:\\\\clean.txt\n",
            "3\t2\tutf8\t0\t1\tC:\\\\missing.txt\n",
            "01\t0\tutf8\t0\t1\t\n",
            "+1\t0\tutf8\t0\t1\t\n",
            "1\t2\tutf8\t0\t1\tC:\\\\real.txt\n",
        );
        write_atomic(&dir.0.join(MANIFEST_FILE), manifest.as_bytes()).unwrap();
        let got = load_session_in(&dir.0).unwrap();
        assert_eq!(got.tabs.len(), 2);
        assert_eq!((got.tabs[0].text_id, got.tabs[0].base_id), (0, 0));
        assert_eq!((got.tabs[1].text_id, got.tabs[1].base_id), (1, 2));
        assert_eq!(got.tabs[1].text.as_deref(), Some("valid"));
        assert_eq!(got.tabs[1].disk.as_deref(), Some(b"base".as_slice()));
    }
}
