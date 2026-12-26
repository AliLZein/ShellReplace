use super::*;

/// The rectangle to place the menu against for the folder item `k` of a sheet:
/// - list view: the 16 px list icon rectangle (the menu goes directly to the right of that icon);
/// - icons view: a 1x1 point at the centre of the icon graphic. The menu puts one of its four corners there,
///   choosing the corner that fits on the monitor and faces away from the pointer so sweeping keeps working.
pub(crate) fn anchor_for_item(k: usize, w: i32, sheet: &Sheet) -> RECT {
    if sheet.view == View::Icons {
        let (x, y, cw, _) = icon_slot(k, w, sheet.scale);
        let px = sc(sheet.px());
        let (cx, cy) = (x + (cw - px) / 2 + px / 2, y + sc(4) + px / 2);
        return RECT { left: cx, top: cy, right: cx + 1, bottom: cy + 1 };
    }
    let (y, h) = list_slot(k);
    let px = sc(16);
    let (x, iy) = (PAD + sc(3), y + (h - px) / 2);
    RECT { left: x, top: iy, right: x + px, bottom: iy + px }
}

fn fits(x: i32, y: i32, w: i32, h: i32, work: RECT) -> bool {
    x >= work.left && y >= work.top && x + w <= work.right && y + h <= work.bottom
}

/// Picks the menu's screen top-left.
/// - List: directly to the right of the folder's list icon, top-aligned with it (clamped only if the screen is narrow).
/// - Icons: the menu's corner is exactly at `anchor`'s centre (the folder icon's centre point). Prefer the
///   corner on the opposite side of the pointer so it does not cover the cursor or block a folder sweep; then
///   flip to another corner so the whole window fits the monitor work area.
pub(crate) fn place_menu(view: View, anchor: RECT, pointer: POINT, size: (i32, i32), work: RECT) -> (i32, i32) {
    let (w, h) = size;
    if view == View::List {
        let gap = sc(4);
        let x = (anchor.right + gap).min(work.right - w).max(work.left);
        let y = anchor.top.clamp(work.top, (work.bottom - h).max(work.top));
        return (x, y);
    }
    let (cx, cy) = ((anchor.left + anchor.right) / 2, (anchor.top + anchor.bottom) / 2);
    let pref = (if pointer.x < cx { cx } else { cx - w }, if pointer.y < cy { cy } else { cy - h });
    let candidates = [pref, (cx, cy), (cx - w, cy), (cx, cy - h), (cx - w, cy - h)];
    if let Some(&p) = candidates.iter().find(|&&(x, y)| fits(x, y, w, h, work)) { return p; }
    let mut best = candidates[0];
    let mut area = -1i64;
    for (x, y) in candidates {
        let iw = (x + w).min(work.right) - x.max(work.left);
        let ih = (y + h).min(work.bottom) - y.max(work.top);
        let a = i64::from(iw.max(0)) * i64::from(ih.max(0));
        if a > area { area = a; best = (x, y); }
    }
    best
}
