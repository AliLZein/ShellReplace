//! Sizes of installed programs whose uninstall entry has no EstimatedSize: each install folder is measured once per
//! process, in a background thread when the Apps page opens (#2080). The UI path only reads the finished map.

use super::App;
use std::{
    collections::{HashMap, HashSet},
    os::windows::fs::MetadataExt,
    path::Path,
    sync::{LazyLock, Mutex},
};

const REPARSE_POINT: u32 = 0x400;
const MAX_DEPTH: u8 = 12;
const MAX_ENTRIES: u32 = 200_000;

#[derive(Default)]
struct State {
    measured: HashMap<String, u32>,
    seen: HashSet<String>,
    running: bool,
}

static STATE: LazyLock<Mutex<State>> = LazyLock::new(|| Mutex::new(State::default()));

/// The measured size in KB of a program whose registry entry had none (keyed by its normalized install folder).
pub fn kb_of(location: &str) -> Option<u32> {
    kb_of_in(&STATE, location)
}

fn kb_of_in(state: &Mutex<State>, location: &str) -> Option<u32> {
    let s = location.trim().trim_matches('"').trim();
    if s.is_empty() {
        return None;
    }
    let st = state.lock().ok()?;
    if st.measured.is_empty() {
        return None;
    }
    let p = super::apps::expand(s);
    let p = p.trim().trim_matches('"').trim();
    st.measured.get(&norm_path(p)).copied()
}

/// Bytes to the KB that EstimatedSize is stored in; nothing found stays 0 ("unknown").
fn kb_from_bytes(bytes: u64) -> u32 {
    if bytes == 0 { 0 } else { bytes.div_ceil(1024).min(u32::MAX as u64) as u32 }
}

/// Normalizes a Windows path for equality checks: `/` as `\`, no duplicate or trailing `\`, trailing spaces/dots on
/// components stripped (matching Win32 path normalization), Unicode lowercase.
fn norm_path(s: &str) -> String {
    let s = s.trim();
    let s = s.strip_prefix(r"\\?\").unwrap_or(s);
    let mut parts: Vec<String> = Vec::new();
    for seg in s.split(['\\', '/']) {
        if seg.is_empty() {
            continue;
        }
        let cleaned = if parts.is_empty() && seg.len() == 2 && seg.as_bytes()[1] == b':' {
            seg
        } else {
            seg.trim_end_matches([' ', '.'])
        };
        if !cleaned.is_empty() {
            parts.push(cleaned.to_lowercase());
        }
    }
    parts.join("\\")
}

/// One of the folders that hold other programs or the system: never measured as one program's size.
fn shared(dir: &str) -> bool {
    let d = norm_path(dir);
    if d.len() <= 2 {
        return true; // a drive root like C:
    }
    let env_roots = [
        "ProgramFiles", "ProgramFiles(x86)", "CommonProgramFiles", "CommonProgramFiles(x86)",
        "ProgramData", "SystemRoot", "windir", "USERPROFILE", "LOCALAPPDATA", "APPDATA", "PUBLIC",
    ];
    if env_roots.iter().filter_map(|k| std::env::var(k).ok()).any(|v| norm_path(&v) == d) {
        return true;
    }
    if let Ok(sr) = std::env::var("SystemRoot").or_else(|_| std::env::var("windir")) {
        let base = norm_path(&sr);
        if d == format!(r"{base}\system32") || d == format!(r"{base}\syswow64") {
            return true;
        }
    }
    if let Ok(up) = std::env::var("USERPROFILE") {
        if let Some(users) = Path::new(&up).parent().and_then(Path::to_str) {
            if norm_path(users) == d {
                return true;
            }
        }
    }
    false
}

/// InstallLocation as `(normalized_key, raw_local_folder)` to measure: quotes and %VARS% resolved; nothing for a
/// network, relative, ADS, traversal, drive-root, or shared system folder.
fn folder(loc: &str) -> Option<(String, String)> {
    let s = loc.trim().trim_matches('"').trim();
    if s.is_empty() {
        return None;
    }
    let p = super::apps::expand(s);
    let p = p.trim().trim_matches('"').trim();
    let b = p.as_bytes();
    if b.len() < 3 || !b[0].is_ascii_alphabetic() || b[1] != b':' || !matches!(b[2], b'\\' | b'/') {
        return None;
    }
    if p[2..].contains(':') {
        return None; // Alternate Data Stream or malformed drive colon
    }
    if Path::new(p).components().any(|c| matches!(c, std::path::Component::ParentDir | std::path::Component::CurDir)) {
        return None;
    }
    let p = p.trim_end_matches(['\\', '/']);
    let key = norm_path(p);
    if shared(&key) { None } else { Some((key, p.to_string())) }
}

/// True if `dir` or any non-root ancestor is a reparse point (symlink/junction) or cannot be inspected.
fn has_reparse_ancestor(dir: &Path) -> bool {
    for anc in dir.ancestors() {
        if anc.parent().is_none() {
            break; // drive root (e.g. C:\)
        }
        let Ok(m) = std::fs::symlink_metadata(anc) else { return true };
        if m.file_attributes() & REPARSE_POINT != 0 {
            return true;
        }
    }
    false
}

/// Bytes of the files under `dir`; links and junctions are left out, and the walk stops at `MAX_DEPTH` / `left` entries.
fn dir_bytes(dir: &Path, depth: u8, left: &mut u32) -> u64 {
    if depth > MAX_DEPTH || *left == 0 {
        return 0;
    }
    if depth == 0 {
        if has_reparse_ancestor(dir) {
            return 0;
        }
        let Ok(m) = std::fs::symlink_metadata(dir) else { return 0 };
        if !m.is_dir() {
            return 0;
        }
        // Resolve 8.3 short names and trailing dots/spaces before walking to catch shared-root aliases.
        let Ok(canon) = std::fs::canonicalize(dir) else { return 0 };
        if shared(&canon.to_string_lossy()) {
            return 0;
        }
    }
    let Ok(rd) = std::fs::read_dir(dir) else { return 0 };
    let mut total = 0u64;
    for e in rd.flatten() {
        if *left == 0 {
            break;
        }
        *left -= 1;
        let path = e.path();
        let Ok(m) = std::fs::symlink_metadata(&path) else { continue };
        if m.file_attributes() & REPARSE_POINT != 0 {
            continue;
        }
        if m.is_dir() {
            total = total.saturating_add(dir_bytes(&path, depth + 1, left));
        } else {
            total = total.saturating_add(m.len());
        }
    }
    total
}

/// Measures the install folders of programs the registry gave no size, once per folder per run; `done` runs when
/// something was found (a `PostMessage`, so the page is read again).
pub fn measure(apps: &[App], done: impl FnOnce() + Send + 'static) {
    measure_in(&STATE, apps, done);
}

fn measure_in(state: &'static Mutex<State>, apps: &[App], done: impl FnOnce() + Send + 'static) {
    let todo: Vec<(String, String)> = {
        let Ok(mut st) = state.lock() else { return };
        if st.running {
            return;
        }
        let mut batch = Vec::new();
        for a in apps.iter().filter(|a| a.kb == 0) {
            if let Some((key, raw)) = folder(&a.location) {
                if st.seen.insert(key.clone()) {
                    batch.push((key, raw));
                }
            }
        }
        if batch.is_empty() {
            return;
        }
        st.running = true;
        batch
    };
    let spawned = std::thread::Builder::new().spawn(move || {
        struct Reset(&'static Mutex<State>);
        impl Drop for Reset {
            fn drop(&mut self) {
                if let Ok(mut st) = self.0.lock() {
                    st.running = false;
                }
            }
        }
        let _reset = Reset(state);
        let mut results = Vec::new();
        for (key, raw) in todo {
            let mut left = MAX_ENTRIES;
            let kb = kb_from_bytes(dir_bytes(Path::new(&raw), 0, &mut left));
            if kb > 0 {
                results.push((key, kb));
            }
        }
        let found = !results.is_empty();
        if found {
            if let Ok(mut st) = state.lock() {
                for (key, kb) in results {
                    st.measured.insert(key, kb);
                }
            }
            done();
        }
    });
    if spawned.is_err() {
        if let Ok(mut st) = state.lock() {
            st.running = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

    struct TempDir(std::path::PathBuf);
    impl TempDir {
        fn new(tag: &str) -> Self {
            let p = std::env::temp_dir().join(format!("rs-app-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&p);
            std::fs::create_dir_all(&p).unwrap();
            Self(p)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn app_at(name: &str, loc: String) -> App {
        App {
            name: name.into(), search_name: name.to_lowercase(), version: String::new(),
            uninstall: String::new(), date: String::new(), kb: 0, location: loc, icon: None,
        }
    }

    #[test]
    fn bytes_become_whole_kb_and_nothing_stays_unknown() {
        assert_eq!(kb_from_bytes(0), 0);
        assert_eq!(kb_from_bytes(1), 1);
        assert_eq!(kb_from_bytes(1024), 1);
        assert_eq!(kb_from_bytes(1025), 2);
        assert_eq!(kb_from_bytes(3 << 30), 3 << 20);
    }

    #[test]
    fn missing_sizes_are_measured_with_normalized_keys_and_new_apps_still_measure() {
        static TEST_STATE: LazyLock<Mutex<State>> = LazyLock::new(|| Mutex::new(State::default()));
        let d1 = TempDir::new("measure1");
        std::fs::write(d1.0.join("a.bin"), [0u8; 4096]).unwrap();
        let loc1 = d1.0.to_string_lossy().into_owned();
        let alt1 = loc1.replace('\\', "/").to_uppercase() + "/";

        let flag = std::sync::Arc::new(AtomicBool::new(false));
        let seen = flag.clone();
        measure_in(&TEST_STATE, &[app_at("a", loc1.clone()), app_at("a-dup", alt1.clone())], move || seen.store(true, Relaxed));
        for _ in 0..100 {
            if kb_of_in(&TEST_STATE, &alt1) == Some(4) && flag.load(Relaxed) && !TEST_STATE.lock().unwrap().running {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(kb_of_in(&TEST_STATE, &loc1), Some(4));
        assert_eq!(kb_of_in(&TEST_STATE, &alt1), Some(4));

        // A newly installed app discovered on a later page visit is still measured.
        let d2 = TempDir::new("measure2");
        std::fs::write(d2.0.join("b.bin"), [0u8; 2048]).unwrap();
        let loc2 = d2.0.to_string_lossy().into_owned();
        let flag2 = std::sync::Arc::new(AtomicBool::new(false));
        let seen2 = flag2.clone();
        measure_in(&TEST_STATE, &[app_at("a", loc1), app_at("b", loc2.clone())], move || seen2.store(true, Relaxed));
        for _ in 0..100 {
            if kb_of_in(&TEST_STATE, &loc2) == Some(2) && flag2.load(Relaxed) {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        panic!("newly added app size did not appear");
    }

    #[test]
    fn only_local_program_folders_are_measured() {
        assert_eq!(folder(""), None);
        assert_eq!(folder(r#"\\server\share\app"#), None);
        assert_eq!(folder("//server/share/app"), None);
        assert_eq!(folder("C:foo"), None);
        assert_eq!(folder("C:\\"), None);
        assert_eq!(folder(r"C:\Apps\foo:stream"), None);
        assert_eq!(folder(r"C:\Program Files"), None);
        assert_eq!(folder("C:/Program Files"), None);
        assert_eq!(folder(r"C:\Program Files ."), None);
        assert_eq!(folder(r"C:\Program Files (x86)"), None);
        assert_eq!(folder(r"C:\Windows\System32"), None);

        let dir = TempDir::new("size");
        std::fs::create_dir_all(dir.0.join("sub")).unwrap();
        std::fs::write(dir.0.join("a.bin"), [0u8; 1000]).unwrap();
        std::fs::write(dir.0.join("sub/b.bin"), [0u8; 24]).unwrap();
        let quoted = format!("\"{}\"", dir.0.display());
        let expected_raw = dir.0.to_string_lossy().into_owned();
        assert_eq!(folder(&quoted), Some((norm_path(&expected_raw), expected_raw)));

        // A file path returns 0 instead of walking anything.
        let mut f_left = MAX_ENTRIES;
        assert_eq!(dir_bytes(&dir.0.join("a.bin"), 0, &mut f_left), 0);

        let mut left = MAX_ENTRIES;
        assert_eq!(dir_bytes(&dir.0, 0, &mut left), 1024);
        let mut again = MAX_ENTRIES;
        assert_eq!(kb_from_bytes(dir_bytes(&dir.0, 0, &mut again)), 1);
        // a spent budget stops the walk
        let mut small = 1;
        assert!(dir_bytes(&dir.0, 0, &mut small) < 1024);
    }
}
