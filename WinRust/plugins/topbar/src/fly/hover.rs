//! topbar flyouts: Start repaints only the rows whose highlight changes. A hover used to redraw every icon and label of
//! the panel on each frame of the fade (#2094).

use super::*;

const NONE: RECT = RECT { left: 0, top: 0, right: 0, bottom: 0 };

thread_local! {
    static MOVING: Cell<RECT> = const { Cell::new(NONE) }; // around the rows whose highlight still fades, for the next frame
    static WHOLE: Cell<bool> = const { Cell::new(false) }; // something else moves too: the next frame is the whole panel
}

/// Whether going from `old` to `new` under the pointer changes nothing but the highlight of rows of the list or pinned
/// tiles (a power button also changes the hint beside it).
fn rows_only(old: Option<Act>, new: Option<Act>) -> bool {
    [old, new].iter().all(|a| matches!(a, None | Some(Act::App(_) | Act::PinItem(_) | Act::LetterHeader(_) | Act::JumpLetter(_))))
}

/// The pointer went from `old` to `new`: repaints what that changes.
pub(super) unsafe fn hover_changed(hw: HWND, k: Kind, old: Option<Act>, new: Option<Act>) {
    // glass is presented as a whole, and Win7's Start draws itself
    if k != Kind::Start || style().glass() || crate::start_win7() || WHOLE.get() || !rows_only(old, new) {
        InvalidateRect(hw, null(), 0);
        return;
    }
    for (rc, a) in rects(k) {
        if Some(a) == old || Some(a) == new {
            InvalidateRect(hw, &rc, 0);
        }
    }
}

/// `glow` for a row of Start: while it fades, the next frame needs this row alone, not the whole panel.
pub(super) unsafe fn row_glow(dc: HDC, key: i32, on: bool, rc: RECT, from: u32, to: u32, rad: i32) {
    let busy = BUSY.replace(false);
    glow(dc, key, on, rc, from, to, rad);
    if BUSY.replace(busy) {
        let mut all = NONE;
        UnionRect(&mut all, &MOVING.get(), &rc); // an empty one adds nothing
        MOVING.set(all);
    }
}

/// After a frame: whether another one is needed. What an earlier frame asked for and did not get yet stays asked for.
pub(super) fn wants_frame() -> bool {
    if BUSY.get() {
        WHOLE.set(true);
    }
    WHOLE.get() || MOVING.get().right > 0
}

/// The next animation frame is due.
pub(super) unsafe fn next_frame(hw: HWND) {
    let rows = MOVING.replace(NONE);
    let whole = WHOLE.replace(false) || rows.right <= 0;
    InvalidateRect(hw, if whole { null() } else { &rows }, 0);
}

/// The panel closed: nothing of it moves any more.
pub(super) fn forget_moving() {
    MOVING.set(NONE);
    WHOLE.set(false);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_rows_and_tiles_repaint_alone() {
        assert!(rows_only(Some(Act::App(1)), Some(Act::App(2))));
        assert!(rows_only(None, Some(Act::PinItem(0))));
        assert!(rows_only(Some(Act::PinItem(3)), Some(Act::App(0))));
        assert!(rows_only(Some(Act::LetterHeader(2)), Some(Act::App(1))));
        assert!(rows_only(Some(Act::JumpLetter(0)), Some(Act::JumpLetter(5))));
        assert!(!rows_only(Some(Act::App(1)), Some(Act::Power(3)))); // the hint beside the buttons changes too
        assert!(!rows_only(Some(Act::Store), None));
        assert!(!rows_only(Some(Act::App(1)), Some(Act::PinGroupBackdrop)));
    }

    #[test]
    fn a_whole_frame_asked_for_is_not_lost_to_a_row() {
        forget_moving();
        BUSY.set(true);
        assert!(wants_frame());
        BUSY.set(false); // a row was painted before that frame came
        assert!(wants_frame() && WHOLE.get());
        forget_moving();
        assert!(!wants_frame());
    }
}
