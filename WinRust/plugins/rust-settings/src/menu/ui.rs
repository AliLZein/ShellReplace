//! Click rules for the rows of the Right-click menu page: a handler's switch and its details, and the file row.

use super::{Detail, Entry};
use crate::{
    draw::col,
    types::{Act, Cmd},
};

/// A click on a handler row: the switch at the right end blocks or unblocks the CLSID, anywhere else toggles its details.
pub(crate) fn click(e: &Entry, x: i32, cw: i32, dpi: i32) -> Option<Act> {
    let p = |v: i32| (v as f64 * (dpi as f64 / 96.0)) as i32;
    let inner_right = col(cw, dpi).1 - p(18);
    if x >= inner_right - p(48) {
        Some(Act::Menu(e.clsid.clone(), !e.on))
    } else {
        Some(Act::MenuToggle(e.clsid.clone()))
    }
}

/// A click on an expanded detail line: the file row shows its file in Explorer.
pub(crate) fn click_detail(d: &Detail) -> Option<Act> {
    match d {
        Detail::File { path, .. } => Some(Act::Cmd(Cmd::Reveal(path.clone()))),
        Detail::Info(..) => None,
    }
}
