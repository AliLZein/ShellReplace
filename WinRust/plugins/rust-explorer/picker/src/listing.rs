//! Enumeration runs off the dialog thread. The list asks only for rows it paints.
use std::{fs, io, os::windows::fs::MetadataExt, path::{Path, PathBuf}, sync::{Arc, atomic::{AtomicUsize, Ordering::Relaxed}, mpsc}};
use windows_sys::Win32::{Storage::FileSystem::{FILE_ATTRIBUTE_HIDDEN, FILE_ATTRIBUTE_SYSTEM}, UI::WindowsAndMessaging::PostMessageW};

pub struct Row {
    pub name: String,
    pub dir: bool,
    pub size: u64,
}

pub fn filters(input: &str) -> Vec<(&str, &str)> {
    let mut parts = input.split(['|', '\0']);
    let mut out = Vec::new();
    while let (Some(name), Some(spec)) = (parts.next(), parts.next()) {
        if name.is_empty() || spec.is_empty() { break; }
        out.push((name, spec));
    }
    out
}

pub fn matches(name: &str, spec: &str) -> bool {
    spec.split(';').any(|mask| {
        let mask = mask.trim();
        matches!(mask, "*" | "*.*") || mask.strip_prefix("*.").is_some_and(|ext| {
            name.len().checked_sub(ext.len()+1).and_then(|i| name.get(i..)).is_some_and(|s| s.starts_with('.') && s[1..].eq_ignore_ascii_case(ext))
        }) || name.eq_ignore_ascii_case(mask)
    })
}

fn sort_rows(rows: &mut [Row]) {
    rows.sort_by_cached_key(|r| (!r.dir, winrust_common::files::name_key(&r.name)));
}

fn scan(path: &Path, stale: impl Fn() -> bool) -> io::Result<Vec<Row>> {
    let mut rows = Vec::new();
    for entry in fs::read_dir(path)? {
        if stale() { return Err(io::ErrorKind::Interrupted.into()); }
        let entry = entry?;
        let Ok(m) = entry.metadata() else { continue };
        if m.file_attributes() & (FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM) != 0 { continue; }
        let Ok(name) = entry.file_name().into_string() else { continue };
        rows.push(Row { name, dir: m.file_attributes() & 16 != 0, size: m.len() });
    }
    sort_rows(&mut rows);
    Ok(rows)
}

pub enum Result {
    Folder(PathBuf, Vec<Row>),
    File(PathBuf),
    Failed,
}

pub struct Reader {
    generation: Arc<AtomicUsize>,
    send: mpsc::Sender<(usize, PathBuf, bool)>,
    receive: mpsc::Receiver<(usize, Result)>,
}

impl Reader {
    pub fn new(window: isize) -> io::Result<Self> {
        let (send, rx) = mpsc::channel::<(usize, PathBuf, bool)>();
        let (tx, receive) = mpsc::channel();
        let generation = Arc::new(AtomicUsize::new(0));
        let current = generation.clone();
        std::thread::Builder::new().spawn(move || {
            while let Ok((id, path, accept)) = rx.recv() {
                let stale = || current.load(Relaxed) != id;
                if stale() { continue; }
                let result = if accept && path.is_file() {
                    Result::File(path)
                } else {
                    match scan(&path, stale) {
                        Ok(rows) => Result::Folder(path, rows),
                        Err(_) => Result::Failed,
                    }
                };
                if !stale() {
                    if tx.send((id, result)).is_err() { break; }
                    unsafe { PostMessageW(window as _, super::READY, 0, 0); }
                }
            }
        })?;
        Ok(Self { generation, send, receive })
    }

    pub fn request(&self, path: PathBuf, accept: bool) -> bool {
        let id = self.generation.fetch_add(1, Relaxed)+1;
        self.send.send((id, path, accept)).is_ok()
    }

    pub fn next(&self) -> Option<Result> {
        self.receive.try_iter().find_map(|(id, r)| (id == self.generation.load(Relaxed)).then_some(r))
    }
}

impl Drop for Reader {
    fn drop(&mut self) { self.generation.fetch_add(1, Relaxed); }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn masks_and_filter_pairs() {
        assert_eq!(filters("Images|*.jpg;*.png|All|*.*|"), filters("Images\0*.jpg;*.png\0All\0*.*\0\0"));
        assert!(matches("家.JPG", "*.jpeg; *.jpg"));
        assert!(!matches("invoice.pdf.exe", "*.pdf"));
        assert!(!matches("é", "*.txt"));
        assert!(matches("README", "*.*"));
        assert!(filters("invalid|").is_empty());
    }

    #[test]
    fn stale_and_failed_requests_do_not_publish_old_rows() {
        let r = Reader::new(0).unwrap();
        for _ in 0..64 { assert!(r.request(std::env::temp_dir(), false)); }
        assert!(r.request(PathBuf::new(), false));
        let deadline = std::time::Instant::now()+std::time::Duration::from_secs(5);
        loop {
            if let Some(item) = r.next() { assert!(matches!(item, Result::Failed)); return; }
            assert!(std::time::Instant::now()<deadline);
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
    }

    #[test]
    fn sort_handles_superscript_digits_deterministically() {
        let row = |name: &str, dir: bool| Row { name: name.to_owned(), dir, size: 0 };
        let mut entries: Vec<(String, bool)> = ["11", "²", "9", "1", "2", "10", "20", "a", "B", "³", "¹"]
            .into_iter().flat_map(|n| [(n.to_owned(), false), (format!("dir_{n}"), true)]).collect();
        for i in 0..40 {
            for name in [format!("{i}.txt"), format!("{i} m².txt"), format!("²{i}.txt"), format!("{i}²{}.txt", 40 - i)] {
                entries.push((name, false));
            }
        }
        let n = entries.len();
        let sorted = |step: usize| {
            let mut rows: Vec<Row> = (0..n).map(|i| {
                let (name, dir) = &entries[(i * step + step) % n];
                row(name, *dir)
            }).collect();
            sort_rows(&mut rows);
            rows
        };
        let expected = sorted(1);
        let dir_count = entries.iter().filter(|(_, d)| *d).count();
        assert!(expected[..dir_count].iter().all(|r| r.dir));
        assert!(expected[dir_count..].iter().all(|r| !r.dir));
        fn names(rows: &[Row]) -> Vec<(bool, &str)> {
            rows.iter().map(|r| (r.dir, r.name.as_str())).collect()
        }
        for step in [3, 5, 9, 11, 17, 19, 25, n - 1] {
            assert_eq!(names(&sorted(step)), names(&expected));
        }
        let pos = |dir: bool, name: &str| expected.iter().position(|r| r.dir == dir && r.name == name).unwrap();
        assert!(pos(false, "1") < pos(false, "2"));
        assert!(pos(false, "2") < pos(false, "9"));
        assert!(pos(false, "9") < pos(false, "10"));
        assert!(pos(false, "10") < pos(false, "11"));
        assert!(pos(false, "11") < pos(false, "20"));
        assert!(pos(false, "a") < pos(false, "B"));
    }

    #[test]
    fn sort_preserves_natural_order_and_dirs_first() {
        let row = |name: &str, dir: bool| Row { name: name.to_owned(), dir, size: 0 };
        let mut rows = vec![
            row("file10.txt", false),
            row("dir10", true),
            row("file2.txt", false),
            row("Dir2", true),
            row("File1.txt", false),
            row("Beta", true),
            row("b.txt", false),
            row("alpha", true),
            row("A.txt", false),
        ];
        sort_rows(&mut rows);
        let got: Vec<(bool, &str)> = rows.iter().map(|r| (r.dir, r.name.as_str())).collect();
        assert_eq!(got, vec![
            (true, "alpha"),
            (true, "Beta"),
            (true, "Dir2"),
            (true, "dir10"),
            (false, "A.txt"),
            (false, "b.txt"),
            (false, "File1.txt"),
            (false, "file2.txt"),
            (false, "file10.txt"),
        ]);
    }

    #[test]
    fn scan_sorts_folder_with_superscript_names() {
        let dir = std::env::temp_dir().join(format!("winrust-picker-sort-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        for name in ["dir10", "Dir2", "²dir", "11dir", "9dir"] {
            fs::create_dir(dir.join(name)).unwrap();
        }
        for name in ["11", "²", "9", "1", "2", "10", "20", "a", "B", "³", "¹", "file10.txt", "file2.txt", "File1.txt"] {
            fs::write(dir.join(name), b"").unwrap();
        }
        for i in 0..20 {
            fs::write(dir.join(format!("{i}²{}.txt", 20 - i)), b"").unwrap();
        }
        let result = scan(&dir, || false);
        let _ = fs::remove_dir_all(&dir);
        let rows = result.unwrap();
        assert!(rows[..5].iter().all(|r| r.dir));
        assert!(rows[5..].iter().all(|r| !r.dir));
        let pos = |dir: bool, name: &str| rows.iter().position(|r| r.dir == dir && r.name == name).unwrap();
        assert!(pos(true, "Dir2") < pos(true, "dir10"));
        assert!(pos(false, "File1.txt") < pos(false, "file2.txt"));
        assert!(pos(false, "file2.txt") < pos(false, "file10.txt"));
        assert!(pos(false, "9") < pos(false, "11"));
        assert!(pos(false, "a") < pos(false, "B"));
    }
}
