//! Bar settings: layout math, scrolling, keyboard navigation, and hit testing.

use super::*;

/// Middle-button autoscroll, the way the browser does it: a middle click anchors a mark, the pointer's
/// distance from it scrolls the rows at that speed, any button or key lets go again.
pub(super) unsafe fn autoscroll(h: HWND, on: bool, x: i32, y: i32) {
    if on && !MID_ON.get() {
        MID_ON.set(true);
        MIDS.set((x, y));
        MID_V.set(0);
        SetCapture(h);
        MID_AT.set((crate::now_ms(), 0.0));
        winrust_common::frames::next(h, MID_TIMER);
        InvalidateRect(h, null(), 0);
    } else if !on && MID_ON.get() {
        MID_ON.set(false);
        ReleaseCapture();
        KillTimer(h, MID_TIMER);
        InvalidateRect(h, null(), 0);
    }
}

thread_local!(pub(super) static SPACE_USED: Cell<bool> = const { Cell::new(false) }); // the last key was a Space that switched a row: its character is not for the search

thread_local! {
    // the wheel's glide: when it moved last, where it left the scroll and where it goes (logical px)
    static GLIDE: Cell<Option<(u64, i32, i32)>> = const { Cell::new(None) };
    static WHEEL: Cell<i32> = const { Cell::new(0) }; // what a touchpad's small steps leave over, in 1/120 px
}

/// The wheel turned by `delta` (120 a notch, a touchpad sends many small ones): the rows glide two rows a notch (#2485).
pub(super) unsafe fn wheel(h: HWND, delta: i32) {
    let turned = WHEEL.get() - delta * ROW * 2;
    WHEEL.set(turned % 120);
    let total = TOPS.with_borrow(|v| v.last().copied().unwrap_or(0));
    let at = SCROLL.get();
    // notches add up while the rows still move, and do not hold up the next frame
    let (last, from) = GLIDE.get().filter(|g| g.1 == at).map_or((crate::now_ms(), at), |g| (g.0, g.2));
    let to = (from + turned / 120).clamp(0, max_scroll(total, content_h(h)));
    if !winrust_common::motion::enabled() {
        SCROLL.set(to);
    } else if GLIDE.replace(Some((last, at, to))).is_none() {
        winrust_common::frames::next(h, GLIDE_TIMER);
    }
}

/// One frame of the glide. It ends when it is there, or when something else scrolled the rows meanwhile.
pub(super) unsafe fn glide(h: HWND) {
    let now = crate::now_ms();
    match GLIDE.get() {
        Some((last, at, to)) if at == SCROLL.get() && at != to => {
            let next = glide_step(at, to, now - last);
            SCROLL.set(next);
            GLIDE.set(Some((now, next, to)));
            InvalidateRect(h, null(), 0);
            winrust_common::frames::next(h, GLIDE_TIMER);
        }
        _ => stop_glide(h),
    }
}

pub(super) unsafe fn stop_glide(h: HWND) {
    GLIDE.set(None);
    KillTimer(h, GLIDE_TIMER);
}

/// Where the scroll is `ms` after it was at `at`: fast at first, slower near `to`, the same at any frame rate.
pub(super) fn glide_step(at: i32, to: i32, ms: u64) -> i32 {
    let left = (to - at) as f32;
    let by = left * (1.0 - (-0.014 * ms as f32).exp());
    at + if by.abs() < 1.0 { (to - at).signum() } else { by.round() as i32 }
}

/// Where a name longer than its place has slid to at `ms`: out to the end of its room and back, at 24 px a
/// second, so the whole word crosses the screen but never leaves its area. `span` = the room it has to gain.
pub(super) fn slide_offset(span: i32, ms: u32) -> i32 {
    if span <= 0 {
        return 0;
    }
    let path = span as u64;
    let t = (ms as u64 * 24 / 1000) % (2 * path);
    (if t <= path { t } else { 2 * path - t }) as i32
}

/// The next row the keyboard can stand on after `from`, downwards or upwards; stays put at the ends.
pub(super) fn step(live: &[bool], from: Option<usize>, down: bool) -> Option<usize> {
    let mut i = from;
    loop {
        i = match (i, down) {
            (None, true) => Some(0),
            (None, false) => live.len().checked_sub(1),
            (Some(k), true) => (k + 1 < live.len()).then_some(k + 1),
            (Some(k), false) => k.checked_sub(1),
        };
        match i {
            None => return from.or_else(|| live.iter().position(|&l| l)),
            Some(k) if live[k] => return Some(k),
            _ => {}
        }
    }
}

/// Where each row starts, from the heights of the rows (logical px from the first row), with the end of the last one.
pub(super) fn row_tops(heights: &[i32]) -> Vec<i32> {
    let mut v = Vec::with_capacity(heights.len() + 1);
    let mut y = 0;
    v.push(y);
    for h in heights {
        y += h;
        v.push(y);
    }
    v
}

/// How far rows `total` logical px tall can scroll in a content area `h` logical px high.
pub(super) fn max_scroll(total: i32, h: i32) -> i32 {
    (TOP + total + 24 - h).max(0)
}

/// The scroll that shows the row from `top` to `bottom` (logical px from the first row) whole, moving as little as
/// possible from `now`.
pub(super) fn keep_visible(now: i32, top: i32, bottom: i32, h: i32) -> i32 {
    now.min(top).max(TOP + bottom + 12 - h)
}

/// The height in logical px of `s` wrapped at `w` device px in the font selected into `dc`.
pub(super) unsafe fn wrapped_h(dc: HDC, s: &str, w: i32) -> i32 {
    let ws = wide(s);
    let mut r = RECT { left: 0, top: 0, right: w.max(1), bottom: 0 };
    DrawTextW(dc, ws.as_ptr(), -1, &mut r, DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX | DT_LEFT);
    (r.bottom as f32 / SCALE.get()).ceil() as i32
}


pub(super) unsafe fn frame(h: HWND) {
    let p = pal();
    let set = |attr: u32, v: u32| windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute(h, attr, &v as *const u32 as _, 4);
    set(20, !style().light() as u32); // dark caption buttons, except on the light styles
    set(35, mix(p.bg, p.text, 0.03)); // caption: one surface with the section list
    set(36, p.text);
    set(34, mix(p.bg, p.text, 0.1));
    set(33, if style().square() { 1 } else { 2 });
}

/// The content height in logical px.
pub(super) unsafe fn content_h(h: HWND) -> i32 {
    let mut rc: RECT = zeroed();
    GetClientRect(h, &mut rc);
    (rc.bottom as f32 / SCALE.get()) as i32
}

pub(super) unsafe fn goto(h: HWND, s: usize) {
    RESET_ARMED.set(false); // a reset that was asked for the last section stays behind
    if s != SEC.get() {
        SEC.set(s); FOCUS.set(None); SCROLL.set(0); ARMED.set(false);
        FIELD.with(|f| *f.borrow_mut() = None);
        COPIED.set(None);
    }
    if Q.with_borrow(|q| !q.text.is_empty()) {
        Q.take(); // a section picked while the search is on: its own rows come back
        SEARCH_F.set(false);
        SCROLL.set(0);
    }
    InvalidateRect(h, null(), 0);
}

/// Runs row `i` (chip `opt` of a row of choices; a click beside the chips only puts the focus there) and shows the result.
pub(super) unsafe fn activate(h: HWND, i: usize, opt: Option<usize>) {
    if bar_settings_locked() && !matches!(SEC.get(), 7 | about::SECTION) {
        return; // the policy forbids changing bar settings
    }
    let rows = page();
    let Some(r) = rows.get(i).filter(|r| r.live()) else { return };
    let armed = ARMED.replace(false);
    if r.confirm && !armed {
        ARMED.set(true);
    } else if opt.is_some() || !matches!(r.kind, Kind::Choice(..) | Kind::MenuList | Kind::PosPicker) {
        (r.act)(opt.unwrap_or(0));
    }
    if IsWindow(h) == 0 {
        return; // the action closed the window
    }
    SetWindowTextW(h, wide(title()).as_ptr()); // the language may have changed
    frame(h);
    InvalidateRect(h, null(), 0);
}

pub(super) unsafe fn key(h: HWND, vk: u16) {
    let rs = page();
    let live: Vec<bool> = rs.iter().map(Row::live).collect();
    let n = sections().len();
    FOCUS.set(FOCUS.get().filter(|&i| i < live.len())); // a deleted template took its row away
    KEYS.set(true);
    match vk {
        VK_ESCAPE => {
            if Q.with_borrow(|q| !q.text.is_empty()) {
                // the search goes first: Esc clears it, the next Esc closes the window
                Q.take();
                SEARCH_F.set(false);
                SCROLL.set(0);
                FOCUS.set(None);
            } else {
                DestroyWindow(h);
                return;
            }
        }
        VK_TAB => IN_SIDE.set(!IN_SIDE.get()),
        VK_UP | VK_DOWN if IN_SIDE.get() => goto(h, if vk == VK_UP { SEC.get().saturating_sub(1) } else { (SEC.get() + 1).min(n - 1) }),
        VK_RIGHT | VK_RETURN if IN_SIDE.get() => IN_SIDE.set(false),
        VK_UP | VK_DOWN | VK_HOME | VK_END if !IN_SIDE.get() => {
            let to = match vk {
                VK_HOME => step(&live, None, true),
                VK_END => step(&live, None, false),
                _ => step(&live, FOCUS.get(), vk == VK_DOWN),
            };
            FOCUS.set(to);
        }
        VK_LEFT | VK_RIGHT if !IN_SIDE.get() => match FOCUS.get().and_then(|i| rs.get(i).map(|r| (i, &r.kind))) {
            Some((i, Kind::Choice(o, cur))) if cur.is_some() => {
                let c = cur.unwrap_or(0);
                let to = if vk == VK_LEFT { c.saturating_sub(1) } else { (c + 1).min(o.len() - 1) };
                if Some(to) != *cur {
                    activate(h, i, Some(to));
                }
            }
            _ if vk == VK_LEFT => IN_SIDE.set(true),
            _ => {}
        },
        VK_RETURN if !IN_SIDE.get() => {
            if let Some(i) = FOCUS.get() {
                activate(h, i, None);
            }
        }
        // Space switches too — unless it belongs to the search: typing there never runs a row
        VK_SPACE if !IN_SIDE.get() && !SEARCH_F.get() && Q.with_borrow(|q| q.text.is_empty()) => {
            SPACE_USED.set(true);
            if let Some(i) = FOCUS.get() {
                activate(h, i, None);
            }
        }
        _ => return,
    }
    if !IN_SIDE.get() {
        FOCUS.set(FOCUS.get().or_else(|| step(&live, None, true)));
        if let Some(i) = FOCUS.get() {
            // the rows as the last paint laid them out (a note may be taller than a row)
            let (t, b) = TOPS.with_borrow(|v| match (v.get(i), v.get(i + 1)) {
                (Some(&t), Some(&b)) => (t, b),
                _ => (ROW * i as i32, ROW * (i as i32 + 1)),
            });
            SCROLL.set(keep_visible(SCROLL.get(), t, b, content_h(h)));
        }
    }
    InvalidateRect(h, null(), 0);
}

pub(super) unsafe fn hit(x: i32, y: i32) -> Option<Hit> {
    HITS.with_borrow(|v| pick(v, x, y))
}

/// Hover follows the rectangles being painted. The last frame's hits still serve clicks
/// and tell us whether a pointer move needs a repaint.
pub(super) fn over(r: &RECT, pointer: Option<(i32, i32)>) -> bool {
    pointer.is_some_and(|(x, y)| x >= r.left && x < r.right && y >= r.top && y < r.bottom)
}

/// What is under (x, y). A chip lies inside its row's rectangle, and the row alone does nothing on a row of choices,
/// so a chip wins whatever order the rectangles were recorded in (#414, #420, #432).
pub(super) fn pick(v: &[(RECT, Hit)], x: i32, y: i32) -> Option<Hit> {
    let mut under = v.iter().rev().filter(|(r, _)| over(r, Some((x, y)))).map(|&(_, h)| h);
    let first = under.next()?;
    Some(if matches!(first, Hit::Chip(..)) { first } else { under.find(|h| matches!(h, Hit::Chip(..))).unwrap_or(first) })
}

