//! Back and Forward return to where the folder was scrolled.
use super::*;
use super::tabs::{active_list, restore_tab_scroll, tab_scroll};

thread_local! { static SCROLLS: RefCell<std::collections::HashMap<PathBuf, TabScroll>> = RefCell::new(std::collections::HashMap::new()); }

/// Where the folder about to be left is scrolled to.
pub(crate) fn remember_scroll() {
    if let Some(s) = tab_scroll() { SCROLLS.with_borrow_mut(|m| { m.insert(cur_dir(), s); }); }
}

pub(crate) fn restore(dir: &Path) {
    let Some(scroll) = SCROLLS.with_borrow(|m| m.get(dir).copied()).filter(|_| cur_dir() == dir) else { return };
    if let Some(list) = active_list() { restore_tab_scroll(list, scroll); }
}
