#![allow(unsafe_op_in_unsafe_fn)]
//! The scrollbar of the left pane, for a pen or a mouse without a wheel (#3169). It stands between the rows, which end
//! earlier while there is one, and the splitter at the pane's edge.
use super::*;
use winrust_common::scrollbar::{Bar, Press};

const STRIP_W: i32 = 12; // DIP

thread_local! {
    static GRAB: Cell<Option<i32>> = const { Cell::new(None) }; // the thumb is held: px below its top
    static HOT: Cell<bool> = const { Cell::new(false) };
}

fn bar_of(content: i32, view: i32) -> Bar {
    Bar { top: sc(6), len: view - sc(12), page: view, max: (content - view).max(0), min_thumb: sc(32) }
}

unsafe fn client(h: HWND) -> RECT {
    let mut cr: RECT = std::mem::zeroed();
    GetClientRect(h, &mut cr);
    cr
}

/// How much earlier the rows end (px): 0 when they all fit.
pub(crate) fn room(cr: &RECT) -> i32 {
    if bar_of(nav_content(), cr.bottom).thumb(0).is_some() { sc(NAV_GRIP + STRIP_W) - sc(8) } else { 0 }
}

/// `x` (client) is on the bar's strip.
pub(crate) unsafe fn hit(h: HWND, x: i32) -> bool {
    let cr = client(h);
    let end = cr.right - sc(NAV_GRIP);
    x < end && x >= end - sc(STRIP_W) && room(&cr) > 0
}

/// The thumb: thin at rest, wider while it is pointed at or held.
pub(crate) unsafe fn paint(dc: HDC, cr: &RECT) {
    let Some((top, bottom)) = bar_of(nav_content(), cr.bottom).thumb(NAVSCROLL.get()) else { return };
    let held = GRAB.get().is_some();
    let lit = hv(4998, held || HOT.get());
    let w = sc(4) + (sc(4) as f32 * lit).round() as i32;
    let right = cr.right - sc(NAV_GRIP + 1);
    fill(dc, rc(right - w, top, right, bottom), mix(pal().bg, pal().text, if held { 0.55 } else { 0.28 + 0.14 * lit }), w);
}

/// The pointer is on the strip or left it; gives `on` back.
pub(crate) unsafe fn point(h: HWND, on: bool) -> bool {
    if HOT.replace(on) != on { InvalidateRect(h, ptr::null(), 0); }
    on
}

pub(crate) unsafe fn press(h: HWND, y: i32) {
    let at = NAVSCROLL.get();
    match bar_of(nav_content(), client(h).bottom).press(at, y) {
        Some(Press::Grab(grab)) => {
            GRAB.set(Some(grab));
            SetCapture(h);
            InvalidateRect(h, ptr::null(), 0);
        }
        Some(Press::Page(to)) => nav_scroll(h, to - at),
        None => {}
    }
}

/// The pointer moved to height `y`: true while it holds the thumb.
pub(crate) unsafe fn drag(h: HWND, y: i32) -> bool {
    let Some(grab) = GRAB.get() else { return false };
    nav_scroll(h, bar_of(nav_content(), client(h).bottom).drag(grab, y) - NAVSCROLL.get());
    true
}

/// The button came up: true when it held the thumb.
pub(crate) unsafe fn release(h: HWND) -> bool {
    let held = GRAB.take().is_some();
    if held {
        ReleaseCapture();
        InvalidateRect(h, ptr::null(), 0);
    }
    held
}

/// The capture went elsewhere.
pub(crate) fn forget() { GRAB.set(None); }

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_thumb_takes_the_pane_from_its_first_row_to_its_last() {
        assert!(bar_of(400, 500).thumb(0).is_none(), "everything fits: no bar");
        let b = bar_of(1500, 500);
        assert_eq!(b.drag(0, 10_000), nav_clamp(0, 10_000, 1500, 500));
        assert_eq!(b.drag(0, -10_000), 0);
        assert_eq!(b.thumb(b.max).unwrap().1, b.top + b.len);
    }
}
