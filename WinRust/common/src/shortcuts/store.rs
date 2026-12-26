//! Shortcut file storage, 1-second cached reads, cross-process broadcast, and editor helpers.
use super::{
    ALL, Action, MOD_ALT, MOD_CONTROL, MOD_SHIFT, MOD_WIN, Shortcut, Table, Tool, defaults,
    format_table, parse_table, template_text,
};
use std::{
    path::PathBuf,
    sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed},
};
use windows_sys::Win32::{
    Foundation::{CloseHandle, WAIT_ABANDONED, WAIT_OBJECT_0},
    System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject},
    UI::{
        Input::KeyboardAndMouse::{GetKeyState, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT},
        WindowsAndMessaging::{ChangeWindowMessageFilterEx, HWND_BROADCAST, MSGFLT_ALLOW, PostMessageW, RegisterWindowMessageW},
    },
};

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

pub fn file() -> Option<PathBuf> {
    if let Some(p) = std::env::var_os("WINRUST_SHORTCUTS") {
        return Some(p.into());
    }
    let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(crate::launch::program_data_dir()));
    Some(base.join("WinRust").join("shortcuts.txt"))
}

fn legacy_launcher_file() -> Option<PathBuf> {
    if std::env::var_os("WINRUST_SHORTCUTS").is_some() {
        return None;
    }
    std::env::var_os("APPDATA").map(|p| PathBuf::from(p).join("launcher-hotkey.txt"))
}

/// Migrates `%APPDATA%\launcher-hotkey.txt` (including `off`) into `shortcuts.txt` once, then removes the old file.
pub(super) fn migrate_legacy_launcher_hotkey(shortcuts_path: &std::path::Path, legacy_path: &std::path::Path) {
    if !legacy_path.is_file() {
        return;
    }
    let Ok(raw) = std::fs::read_to_string(legacy_path) else { return };
    let val = raw.trim().trim_start_matches('\u{FEFF}').trim();
    let Ok(existing) = crate::style::read_or_missing(shortcuts_path) else { return };
    let has_explicit = existing.lines().any(|l| {
        let l = l.trim().trim_start_matches('\u{FEFF}');
        !l.starts_with('#')
            && l.split_once('=')
                .is_some_and(|(id, v)| id.trim() == Action::SearchOpen.id() && Shortcut::parse(v, Action::SearchOpen.global()).is_some())
    });
    if has_explicit {
        let _ = std::fs::remove_file(legacy_path);
        return;
    }
    if let Some(sc) = Shortcut::parse(val, Action::SearchOpen.global()) {
        let mut t = parse_table(&existing);
        t[Action::SearchOpen as usize] = sc;
        let out = format_table(&t);
        if !out.is_empty() && write_atomic(shortcuts_path, &out).is_err() {
            return;
        }
    }
    let _ = std::fs::remove_file(legacy_path);
}

static TABLE: [AtomicU32; ALL.len()] = [const { AtomicU32::new(u32::MAX) }; ALL.len()];
static READ_AT: AtomicU64 = AtomicU64::new(0);

fn store(t: &Table) {
    for (a, s) in TABLE.iter().zip(t) {
        a.store(s.pack(), Relaxed);
    }
    READ_AT.store(now_ms(), Relaxed);
}

/// Reads the file again now.
pub fn reload() {
    if let (Some(f), Some(leg)) = (file(), legacy_launcher_file()) {
        migrate_legacy_launcher_hotkey(&f, &leg);
    }
    match file().map(std::fs::read_to_string) {
        Some(Err(e)) if e.kind() != std::io::ErrorKind::NotFound => {} // unreadable: keep the table, not the defaults
        r => store(&parse_table(&r.and_then(Result::ok).unwrap_or_default())),
    }
}

/// No file access: for hook callbacks. The defaults until the first `reload`/`get`.
pub fn cached(a: Action) -> Shortcut {
    match TABLE[a as usize].load(Relaxed) {
        u32::MAX => a.default(),
        v => Shortcut::unpack(v),
    }
}

/// Snapshot of cached shortcuts without touching the filesystem (safe inside a low-level keyboard hook).
pub fn cached_table() -> Table {
    ALL.map(cached)
}

/// The current shortcut; the file is read again at most once a second, so a program that missed the broadcast follows too.
pub fn get(a: Action) -> Shortcut {
    if TABLE[0].load(Relaxed) == u32::MAX || now_ms().saturating_sub(READ_AT.load(Relaxed)) > 1000 {
        reload();
    }
    cached(a)
}

pub fn snapshot() -> Table {
    get(ALL[0]);
    ALL.map(cached)
}

/// The "shortcuts changed" broadcast message.
pub fn msg() -> u32 {
    static M: AtomicU32 = AtomicU32::new(0);
    match M.load(Relaxed) {
        0 => {
            let n: Vec<u16> = "WinRustShortcutsChanged\0".encode_utf16().collect();
            let m = unsafe { RegisterWindowMessageW(n.as_ptr()) };
            M.store(m, Relaxed);
            m
        }
        m => m,
    }
}

/// Lets an elevated window receive the broadcast of an unelevated settings program (UIPI would drop it).
pub fn allow_broadcast(hwnd: *mut core::ffi::c_void) {
    if !hwnd.is_null() {
        unsafe { ChangeWindowMessageFilterEx(hwnd, msg(), MSGFLT_ALLOW, std::ptr::null_mut()) };
    }
}

pub(super) fn write_atomic(path: &std::path::Path, text: &str) -> Result<(), String> {
    crate::style::write_atomic_bytes(path, text.as_bytes()).map_err(|e| format!("{}: {e}", path.display()))
}

fn save_full(f: &std::path::Path, t: &Table) -> Result<(), String> {
    let text = format_table(t);
    if text.is_empty() {
        // a file another program holds open cannot go: saying "reset" then would bring the old keys back (#2613)
        if let Err(e) = std::fs::remove_file(f) {
            if e.kind() != std::io::ErrorKind::NotFound {
                return Err(format!("{}: {e}", f.display()));
            }
        }
    } else {
        write_atomic(f, &text)?;
    }
    Ok(())
}

/// Cross-process lock for the read-modify-write in `save`: a named mutex, so two programs (or two threads of one)
/// cannot read the same file, edit different bindings, and have the second replace clobber the first. The handle is
/// released when the guard drops; a process that dies while holding it releases it too.
struct SaveLock(*mut core::ffi::c_void);

impl Drop for SaveLock {
    fn drop(&mut self) {
        unsafe {
            ReleaseMutex(self.0);
            CloseHandle(self.0);
        }
    }
}

fn lock_save() -> Result<SaveLock, String> {
    let name: Vec<u16> = "Local\\WinRust-ShortcutsSave\0".encode_utf16().collect();
    let h = unsafe { CreateMutexW(std::ptr::null(), 0, name.as_ptr()) };
    if h.is_null() {
        return Err("shortcuts save lock: CreateMutexW failed".into());
    }
    // WAIT_OBJECT_0 or WAIT_ABANDONED means this call owns the mutex (WAIT_ABANDONED happens when a previous owner
    // exited without releasing it, which is still safe to recover from for a read-modify-write).
    let rc = unsafe { WaitForSingleObject(h, 10_000) };
    if rc != WAIT_OBJECT_0 && rc != WAIT_ABANDONED {
        unsafe { CloseHandle(h) };
        return Err("shortcuts save lock: timed out".into());
    }
    Ok(SaveLock(h))
}

/// Saves `edit` applied to the *current* file contents, not the up-to-a-second-old cache: a change another writer
/// (a separate editor, another process) has just written to `shortcuts.txt` is kept. The whole read-modify-write
/// runs under a cross-process lock, so a writer that saves between our read and our replace cannot be lost.
/// The 1-second cached read path for keyboard hooks is unchanged.
fn save(edit: impl FnOnce(&mut Table)) -> Result<(), String> {
    let f = file().ok_or("no APPDATA")?;
    let _lock = lock_save()?;
    let on_disk = match std::fs::read_to_string(&f) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("{}: {e}", f.display())),
    };
    let mut t = parse_table(&on_disk);
    edit(&mut t);
    save_full(&f, &t)?;
    store(&t);
    unsafe { PostMessageW(HWND_BROADCAST, msg(), 0, 0) };
    Ok(())
}

pub fn set(a: Action, s: Shortcut) -> Result<(), String> {
    save(|t| t[a as usize] = s)
}

pub fn reset_tool(tool: Tool) -> Result<(), String> {
    save(|t| ALL.into_iter().filter(|a| a.tool() == tool).for_each(|a| t[a as usize] = a.default()))
}

pub fn reset_all() -> Result<(), String> {
    save(|t| *t = defaults())
}

/// Win / Ctrl / Alt / Shift held now, as seen by the thread's message queue (for a window's key messages).
pub fn current_mods() -> u32 {
    let down = |vk: u16| unsafe { GetKeyState(vk as i32) } < 0;
    (if down(VK_MENU) { MOD_ALT } else { 0 })
        | (if down(VK_CONTROL) { MOD_CONTROL } else { 0 })
        | (if down(VK_SHIFT) { MOD_SHIFT } else { 0 })
        | (if down(VK_LWIN) || down(VK_RWIN) { MOD_WIN } else { 0 })
}

/// rust-shortcuts.exe: where the installer puts it, else next to this program (a development build).
pub fn tool_exe() -> Option<PathBuf> {
    let installed = PathBuf::from(crate::launch::program_files_dir()).join(r"rust-shortcuts\rust-shortcuts.exe");
    let beside = std::env::current_exe().ok().map(|e| e.with_file_name("rust-shortcuts.exe"));
    [Some(installed), beside].into_iter().flatten().find(|p| p.is_file())
}

/// Opens the shortcut settings, on the page of `tool` (a tool id) when given. With the user's normal rights.
pub fn open_tool(tool: Option<&str>) -> bool {
    let Some(exe) = tool_exe() else { return false };
    match tool {
        None => crate::launch::program(&exe.to_string_lossy()),
        Some(t) => crate::launch::executable_args(&exe, &[t]),
    }
}

/// Missing or empty. A file that cannot be read is the user's: Notepad opens it as it is.
pub(super) fn needs_seed(path: &std::path::Path) -> bool {
    crate::style::read_or_missing(path).is_ok_and(|s| s.trim().is_empty())
}

/// Opens `shortcuts.txt` in Notepad with normal user rights, seeding a commented reference if missing or empty.
pub fn open_file_in_notepad() -> bool {
    let Some(f) = file() else { return false };
    if needs_seed(&f) && write_atomic(&f, &template_text(&snapshot())).is_err() {
        return false;
    }
    let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".into());
    let notepad = PathBuf::from(root).join(r"System32\notepad.exe");
    let arg = f.to_string_lossy();
    crate::launch::executable_args(&notepad, &[&arg])
}

