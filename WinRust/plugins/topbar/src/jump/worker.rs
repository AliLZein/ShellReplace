//! The jump lists are read on a thread of their own. Browsers started with a temporary profile leave one file each, so the
//! folder can hold thousands, and an icon may be on a drive that does not
//! answer. The bar waits `WAIT` for a list and no longer: a late one is there the next time the menu opens.
use super::{Group, parse};
use std::{cell::RefCell, collections::HashMap, ffi::OsString, path::{Path, PathBuf}, sync::{OnceLock, mpsc::{Receiver, Sender, SyncSender, channel, sync_channel}}, time::{Duration, Instant, SystemTime}};

const WAIT: Duration = Duration::from_millis(200);

struct Ask {
    exe: String,
    reply: SyncSender<Vec<Group>>,
}

/// The jump list of `exe` (lower case, a full path): the present one if it is found within `WAIT`, else the last one shown.
pub(super) fn ask(exe: &str) -> Vec<Group> {
    static WORKER: OnceLock<Sender<Ask>> = OnceLock::new();
    thread_local! { static SHOWN: RefCell<HashMap<String, Vec<Group>>> = RefCell::new(HashMap::new()); }
    let worker = WORKER.get_or_init(|| {
        let (tx, rx) = channel();
        crate::shared::spawn(move || serve(&rx));
        tx
    });
    let (reply, answer) = sync_channel(1);
    let _ = worker.send(Ask { exe: exe.to_string(), reply });
    match answer.recv_timeout(WAIT) {
        Ok(groups) => {
            SHOWN.with_borrow_mut(|m| {
                if m.len() >= 128 { m.clear(); }
                m.insert(exe.to_string(), groups.clone());
            });
            groups
        }
        Err(_) => SHOWN.with_borrow(|m| m.get(exe).cloned()).unwrap_or_default(),
    }
}

fn serve(rx: &Receiver<Ask>) {
    unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_APARTMENTTHREADED); }
    let Some(dir) = super::dir() else { return };
    let mut index = Index::new(dir);
    let mut next = rx.recv().ok();
    while let Some(mut ask) = next.take() {
        // only the newest menu is still open
        while let Ok(newer) = rx.try_recv() { ask = newer; }
        index.refresh();
        let found = index.find(&ask.exe, || { next = rx.try_recv().ok(); next.is_some() });
        if let Some(groups) = found { let _ = ask.reply.try_send(groups); }
        // the rest of the folder, while no menu asks
        while next.is_none() && index.read_one() { next = rx.try_recv().ok(); }
        if next.is_none() { next = rx.recv().ok(); }
    }
}

struct File {
    name: OsString,
    changed: SystemTime,
    programs: Option<Box<[String]>>, // None: not read yet
}

/// What the folder holds: for each file, newest first, the names of the programs it mentions.
struct Index {
    dir: PathBuf,
    listed: Option<(SystemTime, Instant)>, // the folder's own time, and when it was listed
    files: Vec<File>,
    unread: usize, // no file before this one is unread
    last: HashMap<String, (OsString, SystemTime, Vec<Group>)>, // the list each program had, and its file
}

impl Index {
    fn new(dir: PathBuf) -> Self {
        Self { dir, listed: None, files: vec![], unread: 0, last: HashMap::new() }
    }

    /// Lists the folder again if a file came, went or was replaced. What is known of unchanged files is kept.
    fn refresh(&mut self) {
        let now = std::fs::metadata(&self.dir).and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH);
        // a file written in place leaves the folder's time alone
        if self.listed.is_some_and(|(t, at)| t == now && at.elapsed() < Duration::from_secs(10)) { return; }
        let Ok(rd) = std::fs::read_dir(&self.dir) else {
            self.files.clear();
            self.listed = None;
            self.last.clear();
            return;
        };
        let mut known: HashMap<OsString, File> = self.files.drain(..).map(|f| (f.name.clone(), f)).collect();
        self.files.extend(rd.flatten().filter(|e| Path::new(&e.file_name()).extension().is_some_and(|x| x.eq_ignore_ascii_case("customDestinations-ms"))).map(|e| {
            let changed = e.metadata().and_then(|m| m.modified()).unwrap_or(SystemTime::UNIX_EPOCH);
            let name = e.file_name();
            known.remove(&name).filter(|f| f.changed == changed).unwrap_or(File { name, changed, programs: None })
        }));
        self.files.sort_by_key(|f| std::cmp::Reverse(f.changed));
        self.unread = 0;
        self.listed = Some((now, Instant::now()));
    }

    fn read(&mut self, i: usize) {
        let data = std::fs::read(self.dir.join(&self.files[i].name)).unwrap_or_default();
        self.files[i].programs = Some(programs(&data));
    }

    /// Reads the newest unread file. false: there is none.
    fn read_one(&mut self) -> bool {
        while self.files.get(self.unread).is_some_and(|f| f.programs.is_some()) { self.unread += 1; }
        if self.unread >= self.files.len() { return false; }
        self.read(self.unread);
        true
    }

    /// The groups of the newest file whose links start `exe`. None: given up, because `stop` said so.
    fn find(&mut self, exe: &str, mut stop: impl FnMut() -> bool) -> Option<Vec<Group>> {
        let stem = Path::new(exe).file_stem().unwrap_or_default().to_string_lossy().to_string();
        for i in 0..self.files.len() {
            let fresh = self.files[i].programs.is_none();
            if fresh { self.read(i); }
            let f = &self.files[i];
            if f.programs.as_ref().is_some_and(|p| p.contains(&stem)) {
                if let Some((name, changed, groups)) = self.last.get(exe) && (name, changed) == (&f.name, &f.changed) {
                    return Some(groups.clone());
                }
                let groups = std::fs::read(self.dir.join(&f.name)).ok().and_then(|d| parse(&d)).unwrap_or_default();
                if groups.iter().flat_map(|g| &g.items).any(|it| it.target.to_lowercase() == exe) {
                    let groups: Vec<Group> = groups.into_iter().filter(|g| !g.items.is_empty()).collect();
                    if self.last.len() >= 128 { self.last.clear(); }
                    self.last.insert(exe.to_string(), (f.name.clone(), f.changed, groups.clone()));
                    return Some(groups);
                }
            } else if !fresh {
                continue; // nothing was read from the disk: no need to look for a newer menu
            }
            if stop() { return None; }
        }
        Some(vec![])
    }
}

/// The programs a file names ("C:\x\Brave.exe" -> "brave"), in ANSI or UTF-16, lower case, each once.
pub(super) fn programs(d: &[u8]) -> Box<[String]> {
    let mut out: Vec<String> = vec![];
    let ends = |c: u16| c < 0x20 || c < 0x80 && br#"\/:"*?<>|"#.contains(&(c as u8));
    let mut add = |s: String| if !s.is_empty() && !out.contains(&s) { out.push(s) };
    for i in 0..d.len() {
        if d[i] != b'.' { continue; }
        if d.get(i..i + 4).is_some_and(|x| x.eq_ignore_ascii_case(b".exe")) {
            let from = (0..i).rev().take(255).take_while(|&k| !ends(d[k] as u16)).last().unwrap_or(i);
            add(String::from_utf8_lossy(&d[from..i]).to_lowercase());
        } else if d.get(i..i + 8).is_some_and(|x| x.eq_ignore_ascii_case(b".\0e\0x\0e\0")) {
            let mut w: Vec<u16> = d[..i].rchunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take(255).take_while(|&c| !ends(c)).collect();
            w.reverse();
            add(String::from_utf16_lossy(&w).to_lowercase());
        }
    }
    out.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utf16(s: &str) -> Vec<u8> { s.encode_utf16().flat_map(|c| c.to_le_bytes()).collect() }

    #[test]
    fn program_names_are_found() {
        let mut d = b"\x01\0C:\\X\\Brave.EXE\0junk.dll".to_vec();
        d.extend([0, 0]);
        d.extend(utf16("C:\\Gry\\Zażółć gra.exe\0--x=\"C:\\b\\brave.exe\""));
        assert_eq!(*programs(&d), ["brave".to_string(), "zażółć gra".to_string()]);
        d.insert(0, 7); // the same at an odd offset
        assert_eq!(programs(&d).len(), 2);
        assert!(programs(b"").is_empty());
        assert!(programs(b".exe").is_empty());
    }

    fn folder(tag: &str, n: usize) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("winrust-jump-{tag}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for i in 0..n { std::fs::write(dir.join(format!("{i:05}.customDestinations-ms")), utf16(&format!("C:\\p\\app{i}.exe"))).unwrap(); }
        std::fs::write(dir.join("half.TMP"), "x").unwrap();
        dir
    }

    /// A newer menu interrupts the search, and what was read before it is not read again.
    #[test]
    fn a_search_gives_way_and_keeps_what_it_read() {
        let dir = folder("stop", 40);
        let mut x = Index::new(dir.clone());
        x.refresh();
        assert_eq!(x.files.len(), 40, "other files are left out");
        let mut n = 0;
        assert!(x.find(r"c:\none.exe", || { n += 1; n == 5 }).is_none());
        assert_eq!(x.files.iter().filter(|f| f.programs.is_some()).count(), 5);
        assert!(x.read_one());
        assert!(x.find(r"c:\none.exe", || false).is_some_and(|g| g.is_empty()));
        assert!(!x.read_one());
        // one new file: only that one is unread
        std::fs::write(dir.join("new.customDestinations-ms"), "y").unwrap();
        x.listed = None;
        x.refresh();
        assert_eq!((x.files.len(), x.files.iter().filter(|f| f.programs.is_none()).count()), (41, 1));
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// How long the bar waits with this PC's own folder: run with --ignored --nocapture.
    #[test]
    #[ignore]
    fn real_wait() {
        let exe = std::env::var("JUMP_EXE").unwrap_or_else(|_| r"c:\windows\system32\none-such.exe".into());
        for _ in 0..3 {
            let t = Instant::now();
            let n = super::super::for_exe(&exe).len();
            println!("{n} groups in {:?}", t.elapsed());
            assert!(t.elapsed() < WAIT * 3);
            std::thread::sleep(Duration::from_millis(1500));
        }
    }
}
