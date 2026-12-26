//! Ctrl+Shift+T: the folder tabs closed in this window come back, the last one closed first. In memory only.
use super::tabs::{restore_tab_view, save_tab_view};
use super::*;

/// How many closed tabs a window remembers.
const KEEP: usize = 10;

/// A closed tab and the place it had on the tab bar.
pub(crate) struct Closed { pub(crate) at: usize, pub(crate) tab: Tab }

thread_local! { static CLOSED: RefCell<Vec<Closed>> = const { RefCell::new(Vec::new()) }; }

/// Shows the tab in front after the one on screen went; a folder that is gone gives its nearest parent, at worst This PC.
pub(super) fn show_active(h: HWND) {
    let dir = ST.with_borrow(|st| st.tabs[st.active].dir.clone());
    listing::front(h, dir.clone(), Box::new(move || if cur_dir() == dir { restore_tab_view(ST.with_borrow(|st| st.active)); }));
}

/// Opens `dir` in a new tab and shows it, then runs `then`.
pub(crate) fn tab_open_front(h: HWND, dir: PathBuf, then: impl FnOnce() + 'static) {
    tab_open(dir);
    listing::go_tab(h, ST.with_borrow(|st| st.tabs.len() - 1), then);
}

pub(super) fn remember(at: usize, tab: Tab) {
    CLOSED.with_borrow_mut(|v| {
        if v.len() == KEEP { v.remove(0); }
        v.push(Closed { at, tab });
    });
}

/// Brings the last closed tab back. Its folder is read first: the tab appears with its rows, and one whose folder is gone
/// makes way for the tab closed before it.
pub(crate) fn tab_reopen(h: HWND) {
    if let Some(closed) = CLOSED.with_borrow_mut(Vec::pop) { listing::reopen(h, closed); }
}

/// Puts `closed` back in its place, in front; `show` lists its folder.
pub(crate) fn tab_put_back(closed: Closed, show: impl FnOnce()) {
    save_tab_view();
    let at = ST.with_borrow_mut(|st| {
        let at = closed.at.min(st.tabs.len());
        st.tabs.insert(at, closed.tab);
        st.active = at;
        at
    });
    show();
    restore_tab_view(at);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pop() -> Option<Closed> { CLOSED.with_borrow_mut(Vec::pop) }
    fn dirs() -> Vec<PathBuf> { ST.with_borrow(|st| st.tabs.iter().map(|t| t.dir.clone()).collect()) }

    #[test]
    fn the_last_closed_tabs_come_back_newest_first() {
        for i in 0..KEEP + 2 { remember(i, Tab::new(PathBuf::from(format!(r"C:\{i}")))); }
        let got: Vec<usize> = std::iter::from_fn(pop).map(|c| c.at).collect();
        assert_eq!(got, (2..KEEP + 2).rev().collect::<Vec<_>>());
    }

    #[test]
    fn a_closed_tab_returns_to_its_place_and_a_moved_one_is_not_remembered() {
        let [a, b, c, d] = [r"C:\a", r"C:\b", r"C:\c", r"C:\d"].map(PathBuf::from);
        ST.with_borrow_mut(|st| { st.dir = PathBuf::new(); st.tabs = [&a, &b, &c, &d].map(|p| Tab::new(p.clone())).into(); st.active = 3; });
        tab_give(ptr::null_mut(), 0); // dropped on another window
        assert!(pop().is_none());
        tab_close_at(ptr::null_mut(), 0);
        tab_close_at(ptr::null_mut(), 0);
        assert_eq!(dirs(), vec![d.clone()]);
        tab_close_at(ptr::null_mut(), 0); // the last tab stays
        tab_put_back(pop().unwrap(), || ());
        assert_eq!((dirs(), ST.with_borrow(|st| st.active)), (vec![c.clone(), d.clone()], 0));
        tab_put_back(pop().unwrap(), || ());
        assert_eq!((dirs(), ST.with_borrow(|st| st.active)), (vec![b, c, d.clone()], 0));
        assert!(pop().is_none());
        tab_put_back(Closed { at: 9, tab: Tab::new(a.clone()) }, || ()); // fewer tabs than when it was closed
        assert_eq!((dirs().pop(), ST.with_borrow(|st| st.active)), (Some(a), 3));
        ST.with_borrow_mut(|st| { st.tabs.clear(); st.active = 0; });
    }
}
