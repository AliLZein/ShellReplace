//! What the keys and the mouse do to the tiles: trading places, resizing the split, floating one out.
use super::*;
use std::cell::Cell;
use windows_sys::Win32::System::SystemInformation::GetTickCount64;

fn swap(a: HWND, b: HWND) {
    STATE.with_borrow_mut(|s| {
        let at = |w| s.order.iter().position(|o| o.w == w);
        if let (Some(i), Some(j)) = (at(a), at(b)) {
            s.order.swap(i, j);
        }
    });
}

/// The other tile the pointer is over, and its place.
unsafe fn under(w: HWND) -> Option<(HWND, Rect)> {
    let mut p: POINT = zeroed();
    if GetCursorPos(&mut p) == 0 {
        return None;
    }
    let open = open_windows();
    let places = STATE.with_borrow(|s| targets(s, &open));
    places.into_iter().find(|&(o, r)| o != w && p.x >= r[0] && p.x < r[2] && p.y >= r[1] && p.y < r[3])
}

/// The tile the dragged window `w` would take: another tile for a tile; for one that was too big, a tile that holds it.
unsafe fn landing(w: HWND) -> Option<(HWND, Rect)> {
    if !on() {
        return None;
    }
    let too_big = STATE.with_borrow(|s| s.floating.iter().find(|f| f.0 == w).and_then(|f| f.1.as_ref()).map(|o| o.min));
    if !owns(w) && too_big.is_none() {
        return None; // never tiled, or floated on purpose
    }
    under(w).filter(|&(_, tile)| too_big.is_none_or(|min| holds(tile, min)))
}

/// Where the dragged window would land if let go now.
pub(crate) unsafe fn under_pointer(w: HWND) -> Option<RECT> {
    if !on() {
        return None;
    }
    let _aware = Aware::new();
    landing(w).map(|(_, [left, top, right, bottom])| RECT { left, top, right, bottom })
}

/// A window that had not fitted is dropped onto a tile that holds it: they trade, the tile's window floats instead.
pub(crate) unsafe fn adopt(w: HWND) -> bool {
    let _aware = Aware::new();
    let Some((other, _)) = landing(w) else { return false };
    let out = STATE.with_borrow_mut(|s| {
        let i = s.order.iter().position(|o| o.w == other)?;
        let at = s.floating.iter().position(|f| f.0 == w && f.1.is_some())?;
        let win = s.floating.swap_remove(at).1?;
        let out = std::mem::replace(&mut s.order[i], Win { sent: None, ..win });
        let back = (out.w, out.pid, out.before);
        s.floating.push((other, Some(Win { min: [0, 0], ..out })));
        Some(back)
    });
    let Some((other, pid, before)) = out else { return false };
    give_back(other, pid, before);
    save();
    relay();
    true
}

thread_local! {
    /// The dragged window's size when it was taken (zeros: it was maximized, so this can only be a move), and when its
    /// neighbours last followed it.
    static GRAB: Cell<((i32, i32), u64)> = const { Cell::new(((0, 0), 0)) };
    /// The window being dragged right now, tile or not.
    static HELD: Cell<HWND> = const { Cell::new(null_mut()) };
}

/// How often the neighbours of a tile being resized are resized with it: each one has to lay itself out again.
const FOLLOW_MS: u64 = 50;

unsafe fn size(w: HWND) -> (i32, i32) {
    let mut r: RECT = zeroed();
    GetWindowRect(w, &mut r);
    (r.right - r.left, r.bottom - r.top)
}

pub(super) unsafe fn taken(w: HWND) {
    let _aware = Aware::new();
    GRAB.set((if IsZoomed(w) != 0 { (0, 0) } else { size(w) }, 0));
    HELD.set(w);
}

pub(super) fn held() -> HWND {
    HELD.get()
}

/// The drag is over, wherever the window ended up.
pub(crate) fn released() {
    HELD.set(null_mut());
}

/// Takes over the splits a resize of `w` has moved and returns where the tiles now go.
unsafe fn reshape(s: &mut State, w: HWND, open: &[HWND]) -> Option<Vec<(HWND, Rect)>> {
    let was = s.order.iter().find(|o| o.w == w).and_then(|o| o.sent)?;
    // a tile dragged over from another monitor (its size changes with the DPI) says nothing about the splits
    let (_, work, _) = monitor(w)?;
    if was[0] < work[0] || was[1] < work[1] || was[2] > work[2] || was[3] > work[3] {
        return None;
    }
    let mut cuts = Vec::new();
    places_and_cuts(s, open, &mut cuts);
    for (node, share) in resized(&cuts, was, visible(w)) {
        if node == 0 {
            s.ratio = share;
        } else if let Some(to) = s.shares.get_mut(node) {
            *to = share as u8;
        }
    }
    Some(targets(s, open))
}

/// While a tile is being resized by its border its neighbours follow. False when it is only being moved.
pub(crate) unsafe fn follow(w: HWND) -> bool {
    if !owns(w) {
        return false;
    }
    let _aware = Aware::new();
    let (grabbed, last) = GRAB.get();
    if grabbed == (0, 0) || size(w) == grabbed {
        return false;
    }
    let now = GetTickCount64();
    if now.saturating_sub(last) < FOLLOW_MS {
        return true;
    }
    GRAB.set((grabbed, now));
    let open = open_windows();
    let moves = STATE.with_borrow_mut(|s| {
        let places = reshape(s, w, &open).unwrap_or_default();
        places.into_iter().filter(|&(o, to)| {
            let Some(win) = s.order.iter_mut().find(|win| win.w == o) else { return false };
            let new = win.sent != Some(to);
            win.sent = Some(to);
            new && o != w // the dragged one is the user's until it is let go
        }).collect::<Vec<_>>()
    });
    moves.into_iter().for_each(|(o, to)| put_now(o, to));
    true
}

/// The end of a drag: a moved tile trades places with the one under the pointer (or joins the monitor it was dropped on);
/// a resized one takes the splits it touches with it, and its neighbours follow.
pub(crate) unsafe fn dropped(w: HWND, moved: bool) {
    let _aware = Aware::new();
    if moved || GRAB.get().0 == (0, 0) {
        if let Some((other, _)) = under(w) {
            swap(w, other);
        }
    } else {
        let open = open_windows();
        STATE.with_borrow_mut(|s| reshape(s, w, &open));
        save();
    }
    relay();
}

/// Focus or move in a direction, from the window in front.
pub(super) unsafe fn go(dir: Dir, moving: bool) {
    let open = open_windows();
    let places = STATE.with_borrow(|s| targets(s, &open));
    let front = GetForegroundWindow();
    let rects: Vec<Rect> = places.iter().map(|p| p.1).collect();
    let Some(from) = places.iter().position(|p| p.0 == front) else { return };
    let Some(to) = neighbor(&rects, from, dir) else { return };
    let other = places[to].0;
    if !moving {
        bring(other);
        return;
    }
    if IsZoomed(front) != 0 || IsZoomed(other) != 0 {
        return; // a maximized window has no tile to trade
    }
    swap(front, other);
    // sent first: the relayout below asks which monitor each one is heading for
    put(front, rects[to]);
    put(other, rects[from]);
    relay();
}

/// The window in front takes the big tile of its monitor; from there it trades with the second one.
pub(super) unsafe fn promote() {
    let open = open_windows();
    let places = STATE.with_borrow(|s| targets(s, &open));
    let front = GetForegroundWindow();
    let Some((screen, ..)) = monitor(front) else { return };
    let here: Vec<HWND> = places.iter().map(|p| p.0).filter(|&w| monitor(w).is_some_and(|m| m.0 == screen)).collect();
    let Some(at) = here.iter().position(|&w| w == front) else { return };
    let Some(&other) = here.get(if at == 0 { 1 } else { 0 }) else { return };
    swap(front, other);
    relay();
}

pub(super) unsafe fn toggle_float() {
    let w = GetForegroundWindow();
    let tiled = STATE.with_borrow_mut(|s| {
        if let Some(i) = s.floating.iter().position(|f| f.0 == w) {
            if let Some(win) = s.floating.swap_remove(i).1 {
                s.order.push(Win { sent: None, min: [0, 0], ..win });
            }
            return None;
        }
        let i = s.order.iter().position(|o| o.w == w)?;
        s.floating.push((w, None));
        Some(s.order.remove(i))
    });
    if let Some(win) = tiled {
        give_back(win.w, win.pid, win.before);
        save();
    }
    sync(&open_windows());
}

/// Shortly after windows were moved: sends again the ones that did not go. One that stayed bigger than its tile has a
/// minimum size: the grid is laid out again with room for it, and only if there is no such room does it leave the grid.
pub(crate) unsafe fn settle() {
    if !held().is_null() {
        SetTimer(BAR.load(Relaxed) as HWND, SETTLE_TIMER, 500, None); // not out of the user's hand: look again later
        return;
    }
    let _aware = Aware::new();
    let sent: Vec<(HWND, Rect)> = STATE.with_borrow(|s| s.order.iter().filter_map(|o| Some((o.w, o.sent?))).collect());
    let mut learned = false;
    for (w, to) in sent {
        let now = visible(w);
        if !tileable(w) || IsZoomed(w) != 0 || now == to {
        } else if refused(to, now) {
            let size = [now[2] - now[0], now[3] - now[1]];
            let tile = [to[2] - to[0], to[3] - to[1]];
            STATE.with_borrow_mut(|s| {
                if let Some(o) = s.order.iter_mut().find(|o| o.w == w) {
                    // only the side it refused: on the other it took what was asked, and may take less
                    for i in 0..2 {
                        if size[i] > tile[i] + 24 {
                            learned |= o.min[i] != size[i];
                            o.min[i] = size[i];
                        }
                    }
                }
            });
        } else {
            put(w, to);
        }
    }
    if !learned {
        return;
    }
    let open = open_windows();
    while float_one_that_cannot_fit(&open) {}
    sync(&open);
}

/// Takes out of the grid the newest window whose tile is still too small for it.
unsafe fn float_one_that_cannot_fit(open: &[HWND]) -> bool {
    let places = STATE.with_borrow(|s| targets(s, open));
    let out = STATE.with_borrow_mut(|s| {
        let i = s.order.iter().rposition(|o| places.iter().any(|&(w, tile)| w == o.w && !holds(tile, o.min)))?;
        let o = s.order.remove(i);
        let w = o.w;
        s.floating.push((w, Some(o)));
        Some((w, s.floating.len() as i32))
    });
    let Some((w, nth)) = out else { return false };
    if let Some((_, work, _)) = monitor(w) {
        let now = visible(w);
        // a step aside for each floating window, so that they do not hide one another
        let shifted = [work[0] + nth * 48, work[1] + nth * 48, work[2] + nth * 48, work[3] + nth * 48];
        lift(w, [now[2] - now[0], now[3] - now[1]], shifted);
    }
    save();
    true
}
