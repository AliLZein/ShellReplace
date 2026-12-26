//! Pure dirty-rect geometry and partial card invalidation for Alt+Tab and hover preview popups.

use super::*;

/// Padding around each card rect to include rounded-corner anti-aliasing and GDI RoundRect's +1 edge.
pub(crate) const CARD_PAD_PX: i32 = 2;

pub(crate) fn card_paint_pad() -> i32 {
    sc(CARD_PAD_PX).max(2)
}

pub(crate) fn inflate_rect(r: RECT, pad: i32) -> RECT {
    RECT {
        left: r.left.saturating_sub(pad),
        top: r.top.saturating_sub(pad),
        right: r.right.saturating_add(pad),
        bottom: r.bottom.saturating_add(pad),
    }
}

pub(crate) fn rects_intersect(a: RECT, b: RECT) -> bool {
    a.left < a.right
        && a.top < a.bottom
        && b.left < b.right
        && b.top < b.bottom
        && a.left < b.right
        && b.left < a.right
        && a.top < b.bottom
        && b.top < a.bottom
}

pub(crate) fn clamp_paint_rect(paint: RECT, bounds: RECT) -> Option<RECT> {
    let r = RECT {
        left: paint.left.max(bounds.left),
        top: paint.top.max(bounds.top),
        right: paint.right.min(bounds.right),
        bottom: paint.bottom.min(bounds.bottom),
    };
    (r.left < r.right && r.top < r.bottom).then_some(r)
}

/// Bounding dirty rect for the given card indices, padded by `pad` and clamped to `bounds`.
pub(crate) fn dirty_cards_rect(rects: &[RECT], indices: &[Option<usize>], pad: i32, bounds: RECT) -> Option<RECT> {
    let mut out: Option<RECT> = None;
    for k in indices.iter().flatten().copied() {
        let Some(c) = rects.get(k) else { continue };
        let Some(clamped) = clamp_paint_rect(inflate_rect(*c, pad), bounds) else { continue };
        out = Some(match out {
            None => clamped,
            Some(acc) => RECT {
                left: acc.left.min(clamped.left),
                top: acc.top.min(clamped.top),
                right: acc.right.max(clamped.right),
                bottom: acc.bottom.max(clamped.bottom),
            },
        });
    }
    out
}

/// Invalidates only the padded card rects of `indices` (clamped to the client area) instead of the whole window.
pub(crate) unsafe fn invalidate_cards(hwnd: HWND, rects: &[RECT], indices: &[Option<usize>]) {
    let mut bounds: RECT = zeroed();
    if GetClientRect(hwnd, &mut bounds) == 0 {
        return;
    }
    let pad = card_paint_pad();
    let mut seen = [usize::MAX; 4];
    let mut n_seen = 0usize;
    for k in indices.iter().flatten().copied() {
        if seen[..n_seen].contains(&k) {
            continue;
        }
        if n_seen < seen.len() {
            seen[n_seen] = k;
            n_seen += 1;
        }
        if let Some(rc) = dirty_cards_rect(rects, &[Some(k)], pad, bounds) {
            InvalidateRect(hwnd, &rc, 0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rc(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT { left, top, right, bottom }
    }

    fn eq(a: RECT, b: RECT) -> bool {
        (a.left, a.top, a.right, a.bottom) == (b.left, b.top, b.right, b.bottom)
    }

    #[test]
    fn rects_intersect_uses_half_open_bounds() {
        let a = rc(10, 20, 50, 60);
        assert!(rects_intersect(a, rc(49, 59, 80, 90)));
        assert!(!rects_intersect(a, rc(50, 20, 80, 60))); // touching right edge
        assert!(!rects_intersect(a, rc(10, 60, 50, 90))); // touching bottom edge
        assert!(!rects_intersect(a, rc(20, 30, 20, 40))); // zero-width rect
        assert!(!rects_intersect(rc(30, 30, 20, 40), a)); // inverted rect
    }

    #[test]
    fn clamp_paint_rect_clips_and_rejects_empty() {
        let bounds = rc(0, 0, 400, 300);
        assert!(eq(clamp_paint_rect(rc(-10, 5, 500, 250), bounds).unwrap(), rc(0, 5, 400, 250)));
        assert!(clamp_paint_rect(rc(400, 0, 450, 100), bounds).is_none());
        assert!(clamp_paint_rect(rc(10, 10, 10, 20), bounds).is_none());
    }

    #[test]
    fn dirty_cards_rect_pads_unions_and_clamps_subset() {
        let cards = [
            rc(1, 1, 100, 80),
            rc(110, 1, 210, 80),
            rc(1, 90, 100, 170),
        ];
        let bounds = rc(0, 0, 212, 172);
        // Single card clamped at top-left edge.
        let one = dirty_cards_rect(&cards, &[Some(0)], 3, bounds).unwrap();
        assert!(eq(one, rc(0, 0, 103, 83)));
        // Two adjacent cards union cleanly without including the second row.
        let two = dirty_cards_rect(&cards, &[Some(0), Some(1)], 2, bounds).unwrap();
        assert!(eq(two, rc(0, 0, 212, 82)));
        assert!(!rects_intersect(inflate_rect(cards[2], 2), two));
        // Duplicate, None, and out-of-bounds indices are ignored safely.
        let same = dirty_cards_rect(&cards, &[None, Some(1), Some(1), Some(99)], 2, bounds).unwrap();
        assert!(eq(same, rc(108, 0, 212, 82)));
        assert!(dirty_cards_rect(&cards, &[None, Some(99)], 2, bounds).is_none());
    }
}
