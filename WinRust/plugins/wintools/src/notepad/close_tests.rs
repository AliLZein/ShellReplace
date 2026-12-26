//! Real Notepad controls and files. Only the modal dialog responses are scripted.
use super::{actions, session_store::load_session_in, state::*, tabs::*};
use crate::gui::*;
use std::{cell::Cell, fs, path::{Path, PathBuf}};
use windows_sys::Win32::{Graphics::Gdi::MapWindowPoints, System::LibraryLoader::LoadLibraryW};

thread_local! {
    static ANSWER: Cell<i32> = const { Cell::new(IDCANCEL) };
    static PROMPTS: Cell<usize> = const { Cell::new(0) };
    static SAVE_AS: Cell<bool> = const { Cell::new(false) };
    static ERROR: Cell<bool> = const { Cell::new(false) };
}

pub(super) fn msg_box(_: HWND, _: &str, _: u32) -> i32 {
    PROMPTS.set(PROMPTS.get() + 1);
    ANSWER.replace(IDCANCEL)
}

pub(super) fn save_file(_: HWND, _: &str, _: &str) -> Option<PathBuf> {
    SAVE_AS.set(true);
    None
}

pub(super) fn info(_: HWND, _: &str) {
    ERROR.set(true);
}

pub(super) fn session_dir() -> Option<PathBuf> {
    Some(std::env::temp_dir().join(format!("wr-close-{}-{:?}", std::process::id(), std::thread::current().id())))
}

fn with_window(test: impl FnOnce(&Path)) {
    let dir = session_dir().unwrap();
    fs::create_dir(&dir).unwrap();
    unsafe { LoadLibraryW(w("Msftedit.dll").as_ptr()) };
    let h = window("wr-close-test", "", 860, 600, actions::proc, MAIN, 0);
    OWNS_SESSION.set(true);
    new_tab();
    assert!(!edit().is_null());
    test(&dir);
    unsafe {
        if IsWindow(h) != 0 {
            DestroyWindow(h);
        }
        DestroyMenu(BAR.get() as HMENU);
    }
    fs::remove_dir_all(dir).unwrap();
}

fn file(dir: &Path, name: &str) -> HWND {
    let path = dir.join(name);
    fs::write(&path, name).unwrap();
    open(path);
    doc().tab as HWND
}

fn change(s: &str) {
    set_text(edit(), s);
    send(edit(), EM_SETMODIFY, 1, 0);
}

// WM_PARENTNOTIFY reports parent coordinates. Dispatch only the deferred close.
fn middle(control: HWND, x: i32) {
    let h = main_h();
    let mut at = POINT { x, y: px(12) };
    unsafe {
        MapWindowPoints(control, h, &mut at, 1);
        send(h, WM_PARENTNOTIFY, WM_MBUTTONDOWN as usize, (at.y << 16 | at.x) as isize);
        let mut msg = std::mem::zeroed();
        if PeekMessageW(&mut msg, h, actions::WM_CLOSE_TAB, actions::WM_CLOSE_TAB, PM_REMOVE) != 0 {
            DispatchMessageW(&msg);
        }
    }
}

#[test]
fn only_tabs_close_and_the_selected_document_survives_restore() {
    with_window(|dir| {
        let left = file(dir, "left");
        let next = file(dir, "next");
        let active = file(dir, "active");
        let right = file(dir, "right");
        switch(2);
        middle(edit(), px(12));
        middle(main_h(), client(main_h()).0 - px(10));
        middle(unsafe { GetDlgItem(main_h(), 90) }, px(12));
        assert_eq!(DOCS.with_borrow(Vec::len), 4);
        middle(left, 0);
        assert_eq!(CUR.get(), 1);
        assert_eq!(doc().tab, active as isize);
        let saved = load_session_in(dir).unwrap();
        assert_eq!(saved.tabs.len(), 3);
        assert_eq!(saved.active, 1);
        assert_eq!(saved.tabs[saved.active].path, doc().path);
        middle(right, px(30));
        assert_eq!(doc().tab, active as isize);
        middle(active, client(active).0 - 1);
        assert_eq!(doc().tab, next as isize);
        middle(next, px(30));
        assert_eq!(PROMPTS.get(), 0);
        assert_eq!(unsafe { IsWindow(main_h()) }, 0);
        assert!(load_session_in(dir).is_none());
    });
}

#[test]
fn save_and_discard_affect_only_the_clicked_document() {
    with_window(|dir| {
        let target = file(dir, "target");
        change("edited");
        let other = file(dir, "other");
        change("keep");
        ANSWER.set(IDYES);
        middle(target, px(50));
        assert_eq!(fs::read(dir.join("target")).unwrap(), b"edited");
        assert_eq!(doc().tab, other as isize);
        assert_eq!(text(edit()), "keep");
        assert!(modified(edit()));
        ANSWER.set(IDNO);
        middle(other, px(50));
        assert_eq!(fs::read(dir.join("other")).unwrap(), b"other");
        assert_eq!(PROMPTS.get(), 2);
        assert_eq!(unsafe { IsWindow(main_h()) }, 0);
    });
}

#[test]
fn cancel_and_write_failure_leave_the_clicked_edits_visible() {
    use std::os::windows::fs::OpenOptionsExt;
    with_window(|dir| {
        let target = file(dir, "target");
        change("unsaved");
        file(dir, "other");
        middle(target, px(30)); // Cancel
        assert_eq!(doc().tab, target as isize);
        assert_eq!(text(edit()), "unsaved");
        assert!(modified(edit()));
        let path = dir.join("target");
        let _lock = fs::File::options().read(true).share_mode(1).open(&path).unwrap();
        ANSWER.set(IDYES);
        middle(target, px(30));
        assert!(ERROR.get());
        assert_eq!(fs::read(path).unwrap(), b"target");
        assert_eq!(DOCS.with_borrow(Vec::len), 2);
        assert_eq!(doc().tab, target as isize);
        assert_eq!(text(edit()), "unsaved");
        assert!(modified(edit()));
    });
}

#[test]
fn cancelling_save_as_keeps_the_last_tab_open() {
    with_window(|_| {
        change("draft");
        ANSWER.set(IDYES);
        middle(doc().tab as HWND, px(15));
        assert!(SAVE_AS.get());
        assert!(doc().path.is_none());
        assert_eq!(text(edit()), "draft");
        assert!(modified(edit()));
        send(main_h(), WM_COMMAND, 10, 0); // Ctrl+W, cancel the confirmation
        assert_eq!(PROMPTS.get(), 2);
        assert_eq!(text(edit()), "draft");
        ANSWER.set(IDNO);
        send(main_h(), WM_COMMAND, 10, 0);
        assert_eq!(unsafe { IsWindow(main_h()) }, 0);
    });
}

#[test]
fn queued_actions_cannot_switch_or_close_tabs_under_a_modal_prompt() {
    with_window(|dir| {
        let target = file(dir, "target");
        let current = file(dir, "current");
        unsafe { EnableWindow(main_h(), 0) };
        send(main_h(), WM_COMMAND, 18, 0); // Ctrl+Tab
        assert_eq!(doc().tab, current as isize);
        send(main_h(), WM_COMMAND, 90, unsafe { GetDlgItem(main_h(), 90) } as isize);
        assert_eq!(DOCS.with_borrow(Vec::len), 2);
        send(main_h(), actions::WM_CLOSE_TAB, target as usize, 0);
        send(main_h(), WM_CLOSE, 0, 0);
        assert_eq!(DOCS.with_borrow(Vec::len), 2);
        assert_eq!(doc().tab, current as isize);
    });
}
