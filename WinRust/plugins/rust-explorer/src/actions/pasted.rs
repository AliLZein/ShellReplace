//! What a paste brought is selected, as in Explorer.

use super::*;

thread_local! {
    static BEFORE: RefCell<Vec<PathBuf>> = const { RefCell::new(Vec::new()) }; // selected when the last paste was asked for
    static ARRIVED: RefCell<Vec<PathBuf>> = const { RefCell::new(Vec::new()) };
}

/// Ctrl+V and the menus: pastes into `dir`, then lists the folder again.
pub(crate) fn paste_here(h: HWND, dir: &PathBuf) {
    BEFORE.set(selected().2);
    paste(h, dir);
    if ARRIVED.with_borrow(Vec::is_empty) && jobs::busy() { return; } // on its way: WM_JOB shows it
    show_pasted(h);
}

/// `action` is over: remembers where its files came to.
pub(crate) fn arrived(action: &UndoAction) {
    if let UndoAction::Copy(pairs) | UndoAction::Move(pairs) = action { ARRIVED.set(pairs.iter().map(|(_, to)| to.clone()).collect()); }
}

/// Lists the folder again and selects what has arrived in it, unless something else was selected while it was on its way.
pub(crate) fn show_pasted(h: HWND) {
    let new = ARRIVED.take();
    let same = BEFORE.with_borrow(|b| *b == selected().2);
    if desk() || ui::searching() || !same || !in_folder(&new, &cur_dir()) { return after_job(h); }
    reload_then(h, move || unsafe { select_paths(&new) });
}

fn in_folder(new: &[PathBuf], dir: &Path) -> bool {
    !new.is_empty() && new.iter().all(|p| p.parent() == Some(dir))
}

#[test]
fn only_what_came_to_the_folder_on_screen_is_selected() {
    let at = |dir: &str| [Path::new(dir).join("a"), Path::new(dir).join("b")];
    assert!(in_folder(&at(r"C:\to"), Path::new(r"C:\to")));
    assert!(!in_folder(&at(r"C:\to"), Path::new(r"C:\other")));
    assert!(!in_folder(&[], Path::new(r"C:\to")));
}
