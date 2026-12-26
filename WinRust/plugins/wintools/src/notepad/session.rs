use super::codec::{MAX, decode, mostly_lf};
use super::session_store::{Payload, SaveTab, base_file, clear_session_in, enabled_in, load_session_in, save_session_in, set_enabled_in, tab_file};
use super::state::*;
use super::tabs::{new_tab, switch};
use crate::gui::*;
use std::fs;
use std::path::PathBuf;
use windows_sys::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, WAIT_ABANDONED, WAIT_OBJECT_0};
use windows_sys::Win32::System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject};

pub(super) struct SessionLock(HANDLE);

impl Drop for SessionLock {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

struct SessionIoLock(HANDLE);

impl Drop for SessionIoLock {
    fn drop(&mut self) {
        unsafe {
            ReleaseMutex(self.0);
            CloseHandle(self.0);
        }
    }
}

fn dir_hash(dir: &std::path::Path) -> u64 {
    super::tabs::norm_key(&dir.to_string_lossy())
        .bytes()
        .fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

fn lock_session_io(dir: &std::path::Path) -> Option<SessionIoLock> {
    let name = format!("Local\\WinRustNotepadSessionIo-{:016x}", dir_hash(dir));
    let h = unsafe { CreateMutexW(std::ptr::null(), 0, w(&name).as_ptr()) };
    if h.is_null() {
        return None;
    }
    let wait = unsafe { WaitForSingleObject(h, 5000) };
    if wait == WAIT_OBJECT_0 || wait == WAIT_ABANDONED {
        Some(SessionIoLock(h))
    } else {
        unsafe { CloseHandle(h) };
        None
    }
}

pub(super) fn claim_session_owner() -> Option<SessionLock> {
    let dir = session_dir()?;
    let name = format!("Local\\WinRustNotepadSession-{:016x}", dir_hash(&dir));
    let h = unsafe { CreateMutexW(std::ptr::null(), 0, w(&name).as_ptr()) };
    if h.is_null() {
        return None;
    }
    if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
        unsafe { CloseHandle(h) };
        return None;
    }
    Some(SessionLock(h))
}

#[cfg(test)]
use super::close_tests::session_dir;

#[cfg(not(test))]
fn session_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("WinRust").join("notepad-session"))
}

pub(super) fn enabled() -> bool {
    session_dir().is_some_and(|d| enabled_in(&d))
}

pub(super) fn clear_session() {
    let Some(dir) = session_dir() else { return };
    let Some(_io) = lock_session_io(&dir) else { return };
    clear_session_in(&dir);
}

pub(super) fn persist_session() -> bool {
    if RESTORING.get() || !OWNS_SESSION.get() {
        return false;
    }
    let Some(dir) = session_dir() else { return false };
    let Some(_io) = lock_session_io(&dir) else { return false };
    if !enabled_in(&dir) {
        return false;
    }
    let docs = DOCS.with_borrow(Clone::clone);
    if docs.is_empty() {
        clear_session_in(&dir);
        return true;
    }
    let mut next_ids = Vec::with_capacity(docs.len());
    let tabs: Vec<SaveTab> = docs.iter().map(|d| {
        let e = d.edit as HWND;
        let is_mod = modified(e);
        let (text, text_id) = if !(is_mod || d.path.is_none()) {
            (Payload::Absent, 0)
        } else if d.text_id != 0 && tab_file(&dir, d.text_id).is_file() {
            (Payload::Reuse(d.text_id), d.text_id)
        } else {
            let id = alloc_payload_id();
            (Payload::Write(id, text(e).replace("\r\n", "\n").replace('\r', "\n")), id)
        };
        let (disk, base_id) = match (is_mod && d.path.is_some(), d.disk.as_deref()) {
            (true, Some(_)) if d.base_id != 0 && base_file(&dir, d.base_id).is_file() => (Payload::Reuse(d.base_id), d.base_id),
            (true, Some(bytes)) => {
                let id = alloc_payload_id();
                (Payload::Write(id, bytes.to_vec()), id)
            }
            _ => (Payload::Absent, 0),
        };
        next_ids.push((d.edit, text_id, base_id));
        SaveTab { path: d.path.clone(), enc: d.enc, lf: d.lf, modified: is_mod, text, disk }
    }).collect();
    if save_session_in(&dir, CUR.get().min(tabs.len() - 1), &tabs).is_err() {
        return false;
    }
    DOCS.with_borrow_mut(|all| {
        for (edit_h, text_id, base_id) in next_ids {
            if let Some(d) = all.iter_mut().find(|d| d.edit == edit_h) {
                (d.text_id, d.base_id) = (text_id, base_id);
            }
        }
    });
    true
}

pub(super) fn schedule_save() {
    if RESTORING.get() || !OWNS_SESSION.get() || !enabled() {
        return;
    }
    unsafe { SetTimer(main_h(), SAVE_TIMER, 1500, None) };
}

pub(super) fn toggle_restore_session() {
    let Some(dir) = session_dir() else { return };
    let next = {
        let Some(_io) = lock_session_io(&dir) else { return };
        let next = !enabled_in(&dir);
        if set_enabled_in(&dir, next).is_err() {
            return;
        }
        next
    };
    if OWNS_SESSION.get() {
        if next {
            let _ = persist_session();
        } else {
            unsafe { KillTimer(main_h(), SAVE_TIMER) };
        }
        return;
    }
    let class = w("wintools-notepad");
    let me = main_h();
    let mut prev: HWND = std::ptr::null_mut();
    loop {
        prev = unsafe { FindWindowExW(std::ptr::null_mut(), prev, class.as_ptr(), std::ptr::null()) };
        if prev.is_null() {
            break;
        }
        if prev != me {
            unsafe { PostMessageW(prev, WM_SESSION_SYNC, usize::from(next), 0) };
        }
    }
}

pub(super) fn on_session_sync(on: bool) {
    if !OWNS_SESSION.get() || RESTORING.get() {
        return;
    }
    if on && enabled() {
        let _ = persist_session();
    } else if !on && !enabled() {
        unsafe { KillTimer(main_h(), SAVE_TIMER) };
    }
}

fn push_restored_tab(text: &str, is_mod: bool, path: Option<PathBuf>, enc: super::codec::Enc, lf: bool, disk: Option<Vec<u8>>, text_id: u64, base_id: u64) {
    new_tab();
    let e = edit();
    set_text(e, text);
    invalidate_place();
    send(e, EM_EMPTYUNDOBUFFER, 0, 0);
    send(e, EM_SETMODIFY, is_mod as usize, 0);
    DOCS.with_borrow_mut(|all| {
        let d = &mut all[CUR.get()];
        (d.path, d.enc, d.lf, d.disk, d.text_id, d.base_id) = (path, enc, lf, disk.map(Into::into), text_id, base_id);
    });
}

pub(super) fn restore_session() -> bool {
    let Some(dir) = session_dir() else { return false };
    if !OWNS_SESSION.get() {
        return false;
    }
    let Some(saved) = (|| {
        let _io = lock_session_io(&dir)?;
        if !enabled_in(&dir) {
            return None;
        }
        load_session_in(&dir)
    })() else {
        return false;
    };
    if saved.busy {
        OWNS_SESSION.set(false); // this window leaves the files as they are; closing it asks about unsaved text
    }
    struct RestoreGuard;
    impl Drop for RestoreGuard {
        fn drop(&mut self) {
            RESTORING.set(false);
        }
    }
    RESTORING.set(true);
    let _guard = RestoreGuard;
    let max_id = saved.tabs.iter().flat_map(|t| [t.text_id, t.base_id]).filter(|&id| id < u64::MAX - 1_000_000).max().unwrap_or(0);
    NEXT_DOC_ID.set(NEXT_DOC_ID.get().max(max_id.saturating_add(1)));
    let mut restored_active = 0usize;
    for (idx, t) in saved.tabs.into_iter().enumerate() {
        if !t.modified {
            let Some(p) = t.path else {
                push_restored_tab(t.text.as_deref().unwrap_or_default(), false, None, t.enc, t.lf, None, t.text_id, 0);
                if idx == saved.active { restored_active = DOCS.with_borrow(Vec::len) - 1; }
                continue;
            };
            let Ok(meta) = fs::metadata(&p) else { continue };
            if meta.len() > MAX { continue; }
            let Ok(bytes) = fs::read(&p) else { continue };
            let Some((s, enc)) = decode(&bytes) else { continue };
            let lf = mostly_lf(&s);
            push_restored_tab(&s, false, Some(p), enc, lf, Some(bytes), 0, 0);
        } else {
            push_restored_tab(t.text.as_deref().unwrap_or_default(), true, t.path, t.enc, t.lf, t.disk, t.text_id, t.base_id);
        }
        if idx == saved.active { restored_active = DOCS.with_borrow(Vec::len) - 1; }
    }
    let count = DOCS.with_borrow(Vec::len);
    if count == 0 {
        return false;
    }
    switch(restored_active.min(count - 1));
    true
}
