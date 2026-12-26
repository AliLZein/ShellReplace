//! Bar settings: the scrollbar of the rows, for a pen or a mouse without a wheel (#3169).

use super::*;
use winrust_common::scrollbar::{Bar, Press};

const STRIP_W: i32 = 18; // what takes the press, logical px: inside the free margin at the right of the rows

thread_local!(static GRAB: Cell<Option<i32>> = const { Cell::new(None) }); // the thumb is held: px below its top

/// The bar of rows `total` logical px tall in a client area `ch` device px high.
fn bar(total: i32, ch: i32) -> Bar {
    let view = (ch as f32 / SCALE.get()) as i32;
    let top = sc(TOP - 4);
    Bar { top, len: ch - top - sc(6), page: view - TOP, max: max_scroll(total, view), min_thumb: sc(36) }
}

/// The bar as the last paint laid the rows out.
unsafe fn current(h: HWND) -> Bar {
    let mut rc: RECT = zeroed();
    GetClientRect(h, &mut rc);
    bar(TOPS.with_borrow(|v| v.last().copied().unwrap_or(0)), rc.bottom)
}

fn strip(b: &Bar, cw: i32) -> RECT {
    RECT { left: cw - sc(STRIP_W), top: b.top, right: cw, bottom: b.top + b.len }
}

pub(super) fn push_hit(hits: &mut Vec<(RECT, Hit)>, total: i32, cw: i32, ch: i32) {
    let b = bar(total, ch);
    if b.thumb(0).is_some() {
        hits.push((strip(&b, cw), Hit::Scroll));
    }
}

/// The thumb: thin at rest, wider while it is pointed at or held.
pub(super) unsafe fn paint(dc: HDC, cw: i32, ch: i32, total: i32) {
    let Some((top, bottom)) = bar(total, ch).thumb(SCROLL.get()) else { return };
    let (held, lit) = (GRAB.get().is_some(), HOVER.get() == Some(Hit::Scroll));
    let p = pal();
    let w = sc(if held || lit { 8 } else { 4 });
    let right = cw - sc(4);
    fill(dc, RECT { left: right - w, top, right, bottom }, mix(p.bg, p.text, if held { 0.55 } else if lit { 0.42 } else { 0.28 }), w);
}

unsafe fn go(h: HWND, to: i32) {
    if SCROLL.replace(to) != to {
        InvalidateRect(h, null(), 0);
    }
}

pub(super) unsafe fn press(h: HWND, y: i32) {
    stop_glide(h);
    match current(h).press(SCROLL.get(), y) {
        Some(Press::Grab(at)) => {
            GRAB.set(Some(at));
            SetCapture(h);
            InvalidateRect(h, null(), 0);
        }
        Some(Press::Page(to)) => go(h, to),
        None => {}
    }
}

/// The pointer moved to height `y`: true while it holds the thumb.
pub(super) unsafe fn drag(h: HWND, y: i32) -> bool {
    let Some(at) = GRAB.get() else { return false };
    go(h, current(h).drag(at, y));
    true
}

/// The button came up: true when it held the thumb.
pub(super) unsafe fn release(h: HWND) -> bool {
    let held = GRAB.take().is_some();
    if held {
        ReleaseCapture();
        InvalidateRect(h, null(), 0);
    }
    held
}

/// The capture went elsewhere or the window closed.
pub(super) fn forget() {
    GRAB.set(None);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_strip_stays_clear_of_the_rows_and_a_short_page_has_none() {
        SCALE.set(1.0); // a test thread has none
        let (cw, ch) = (sc(840), sc(560));
        let mut hits = Vec::new();
        push_hit(&mut hits, 3 * ROW, cw, ch);
        assert!(hits.is_empty(), "a page that fits has no bar");
        push_hit(&mut hits, 40 * ROW, cw, ch);
        let (r, hit) = hits[0];
        assert!(hit == Hit::Scroll && r.left >= cw - sc(28) && r.bottom <= ch, "the rows end 28 px before the edge");
    }

    #[test]
    fn the_thumb_reaches_the_last_row() {
        SCALE.set(1.0);
        let b = bar(40 * ROW, sc(560));
        assert_eq!(b.drag(0, i32::MAX / 4), b.max);
        assert_eq!(b.thumb(b.max).unwrap().1, b.top + b.len);
    }
}
