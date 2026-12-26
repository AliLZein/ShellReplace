//! topbar: the look files in %ProgramData%\WinRust. The bar runs elevated, so the ones it creates are read-only to the
//! user's other programs; Settings (rust-settings) changes the look too, so users may write them (write only: not delete).

/// A worker nobody waits for. False when Windows refuses the thread (memory runs short): `thread::spawn` panics then,
/// and a panic ends the bar.
pub(crate) fn spawn(f: impl FnOnce() + Send + 'static) -> bool {
    std::thread::Builder::new().spawn(f).is_ok()
}

/// The same for work that must not overlap: nothing starts while `busy` is set, and it is cleared when `f` ends.
pub(crate) fn spawn_one(busy: &'static std::sync::atomic::AtomicBool, f: impl FnOnce() + Send + 'static) {
    if busy.swap(true, std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let started = spawn(move || {
        f();
        busy.store(false, std::sync::atomic::Ordering::Relaxed);
    });
    if !started {
        busy.store(false, std::sync::atomic::Ordering::Relaxed);
    }
}

#[test]
fn work_that_must_not_overlap_runs_again_after_it_ended() {
    use std::sync::{atomic::{AtomicBool, Ordering::Relaxed}, mpsc::channel};
    static BUSY: AtomicBool = AtomicBool::new(false);
    let (go, wait) = channel::<()>();
    spawn_one(&BUSY, move || _ = wait.recv());
    spawn_one(&BUSY, || panic!("overlapped"));
    go.send(()).unwrap();
    while BUSY.load(Relaxed) { std::thread::yield_now(); }
    let (done, ran) = channel();
    spawn_one(&BUSY, move || done.send(()).unwrap());
    ran.recv().unwrap();
}

pub(crate) fn let_users_write() {
    use std::os::windows::{fs::OpenOptionsExt, io::AsRawHandle, process::CommandExt};
    use windows_sys::Win32::Storage::FileSystem::{BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ, GetFileInformationByHandle};
    let Some(dir) = winrust_common::style::data_dir() else { return };
    let icacls = std::path::PathBuf::from(std::env::var_os("SystemRoot").unwrap_or_default()).join(r"System32\icacls.exe");
    spawn(move || {
        for name in winrust_common::style::SHARED_FILES {
            let f = dir.join(name);
            // a plain file with one name only: never through a symlink or a hard link. The handle stays open (no delete
            // sharing) while icacls runs, so the name cannot be swapped for a link in between.
            let Ok(held) = std::fs::OpenOptions::new().read(true).share_mode(FILE_SHARE_READ).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(&f) else { continue };
            let mut info: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
            let read = unsafe { GetFileInformationByHandle(held.as_raw_handle() as _, &mut info) } != 0;
            if read && info.nNumberOfLinks == 1 && info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT == 0 && held.metadata().is_ok_and(|m| m.is_file()) {
                let _ = std::process::Command::new(&icacls).arg(&f).args(["/grant", "*S-1-5-32-545:(W)"]).creation_flags(0x0800_0000 /* CREATE_NO_WINDOW */).output();
            }
        }
    });
}
