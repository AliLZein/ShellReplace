//! One frame of the window: the picture behind, the view, the header, the sidebar, the caption buttons and what floats on top.

use super::cache::SURFACE;
use super::popups::{paint_bar, paint_pick};
use super::rows::paint_rows;
use super::*;
use std::cell::Cell;

thread_local! {
    // Only a complete, stationary frame can be reused across sidebar hovers.
    static STILL: Cell<Option<(i32, i32, i32)>> = const { Cell::new(None) };
    static NAV_DIRTY: Cell<bool> = const { Cell::new(false) };
}

pub(super) fn forget_frame() { STILL.set(None); }

fn can_reuse(a: &App) -> bool {
    if a.pick.is_some() || a.drag.is_some() || a.arr.is_some() || a.thumb.is_some()
        || a.pending != 0 || a.prompt.is_some() || a.edit != 0 || a.msg.is_some() || a.connecting.is_some() {
        return false;
    }
    // The clock and island previews read the current time while painting.
    a.home || a.page != TOPBAR_PAGE || !a.pages.get(a.page).is_some_and(|page| {
        page.rows.iter().any(|row| matches!(row, Row::BarPreview(0 | 1, _)))
    })
}

pub(crate) unsafe fn invalidate_sidebar(hwnd: HWND, rc: RECT) {
    let dpi = APP.with_borrow(|a| a.dpi);
    if STILL.get() == Some((rc.right, rc.bottom, dpi)) {
        let side = RECT { right: SIDE * dpi / 96, ..rc };
        NAV_DIRTY.set(true);
        unsafe { InvalidateRect(hwnd, &side, 0); }
    } else {
        unsafe { InvalidateRect(hwnd, null(), 0); }
    }
}

// Windows merges invalidations. A wider update must also paint the page.
fn sidebar_only(update: RECT, rc: RECT, dpi: i32, still: Option<(i32, i32, i32)>) -> bool {
    still == Some((rc.right, rc.bottom, dpi)) && update.left == 0 && update.top == 0
        && update.right == SIDE * dpi / 96 && update.right < rc.right && update.bottom == rc.bottom
}

unsafe fn paint_sidebar(hwnd: HWND, dc: HDC, rc: RECT, update: RECT) -> bool {
    let dpi = APP.with_borrow(|a| a.dpi);
    if !sidebar_only(update, rc, dpi, STILL.get()) { return false; }
    let Some((bmp, _, _)) = SURFACE.get().filter(|&(b, w, h)| !b.is_null() && (w, h) == (rc.right, rc.bottom)) else { return false };
    unsafe {
        let mem = CreateCompatibleDC(dc);
        if mem.is_null() { return false; }
        let old = SelectObject(mem, bmp);
        if old.is_null() { DeleteDC(mem); return false; }
        // Restrict both the cached backdrop copy and DirectWrite's BindDC.
        let clipped = IntersectClipRect(mem, 0, 0, update.right, update.bottom) > 1;
        if clipped {
            let t = theme();
            glass::backdrop(mem, rc.right, rc.bottom, &t, dpi);
            let searching = !GetDlgItem(hwnd, sidebar::NAV_SEARCH).is_null();
            APP.with_borrow(|a| {
                let mut ink = Ink::new(update, 1.0);
                sidebar::paint(mem, a, &t, rc.bottom, searching, &mut ink);
                ink.flush(mem, update, a);
            });
        }
        let copied = clipped && BitBlt(dc, 0, 0, update.right, update.bottom, mem, 0, 0, SRCCOPY) != 0;
        SelectObject(mem, old);
        DeleteDC(mem);
        copied
    }
}

pub(crate) unsafe fn paint(hwnd: HWND) {
    unsafe {
        let nav_dirty = NAV_DIRTY.replace(false);
        // A message can invalidate row values after the hover but before BeginPaint.
        if nav_dirty && STILL.get().is_none() { InvalidateRect(hwnd, null(), 0); }
        let mut ps: PAINTSTRUCT = std::mem::zeroed();
        let dc = BeginPaint(hwnd, &mut ps);
        let mut rc: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut rc);
        let (cw, ch) = (rc.right, rc.bottom);
        if cw <= 0 || ch <= 0 || IsIconic(hwnd) != 0 {
            forget_frame();
            EndPaint(hwnd, &ps);
            frame::set_animating(hwnd, 60, false);
            return;
        }
        if nav_dirty && paint_sidebar(hwnd, dc, rc, ps.rcPaint) {
            EndPaint(hwnd, &ps);
            return;
        }
        forget_frame();
        refresh_fonts();
        let mem = CreateCompatibleDC(dc);
        let bmp = SURFACE.with(|c| match c.get() {
            Some((bmp, w, h)) if !bmp.is_null() && (w, h) == (cw, ch) => bmp,
            _ => {
                if let Some((old, ..)) = c.get() {
                    DeleteObject(old as _);
                }
                let bmp = glass::dib(dc, cw.max(1), ch.max(1)).map_or(null_mut(), |b| b.0);
                c.set(Some((bmp, cw, ch)));
                bmp
            }
        });
        let old = if mem.is_null() || bmp.is_null() { null_mut() } else { SelectObject(mem, bmp) };
        if old.is_null() {
            if !mem.is_null() { DeleteDC(mem); }
            shape(dc, rc, theme().bg, 0);
            EndPaint(hwnd, &ps);
            frame::set_animating(hwnd, 60, false);
            return;
        }
        let t = theme();
        let hz = frame::display_refresh_hz(hwnd);
        fx::FX.with_borrow_mut(|f| f.begin(hz));
        let has = |id: i32| !GetDlgItem(hwnd, id).is_null();
        let (searching, app_search) = (has(sidebar::NAV_SEARCH), has(APP_SEARCH));
        APP.with_borrow(|a| {
            let p = |v: i32| v * a.dpi / 96;
            glass::backdrop(mem, cw, ch, &t, a.dpi);
            let view = RECT { left: p(SIDE) + 1, top: p(HEAD), right: cw, bottom: ch };
            let target = a.scroll.min(view_max(a, cw, ch));
            let (scroll, come) = fx::FX.with_borrow_mut(|f| (f.scroll(p(target)), fx::ease_out(f.appear())));
            // the view comes in a little from below; no highlight while the rows move under the pointer
            let hover = a.hover.filter(|_| scroll == p(target));
            let scroll = scroll - ((1.0 - come) * p(14) as f32) as i32;
            let mut ink = Ink::new(view, come);
            let saved = SaveDC(mem);
            IntersectClipRect(mem, view.left, view.top, view.right, view.bottom);
            if a.home {
                overview::paint(mem, a, &t, cw, ch, scroll, &mut ink);
            } else if a.page == SECURITY_PAGE && security::is_home() {
                security::paint_home(mem, a, &t, cw, ch, scroll);
            } else if a.page == TOPBAR_PAGE && topbar_opts::is_home() {
                topbar_opts::paint_home(mem, a, &t, cw, ch, scroll, &mut ink);
            } else {
                paint_rows(mem, a, t, view, scroll, hover, &mut ink);
            }
            keys::paint(mem, a, &t, cw, scroll);
            RestoreDC(mem, saved);
            glass::fade(mem, view, 1.0 - come);
            (ink.clip, ink.alpha) = (rc, 1.0);
            paint_header(mem, a, &t, cw, app_search, &mut ink);
            sidebar::paint(mem, a, &t, ch, searching, &mut ink);
            if let Some(r) = chrome::thumb_rect(a, cw, ch) {
                let k = if a.thumb.is_some() { 0.5 } else { 0.25 };
                glass::with_canvas(mem, |g| glass::fill_rounded_on(g, r, t.fg, k, if t.square { 0 } else { r.right - r.left }));
            }
            chrome::paint_buttons(mem, a, &t, cw, IsZoomed(hwnd) != 0, &mut ink);
            ink.flush(mem, rc, a);
            paint_bar(mem, a, &t, cw, ch);
            paint_pick(mem, a, &t, cw, ch);
        });
        let copied = BitBlt(dc, 0, 0, cw, ch, mem, 0, 0, SRCCOPY) != 0;
        SelectObject(mem, old);
        DeleteDC(mem);
        EndPaint(hwnd, &ps);
        // the next frame, at the display's own rate, only while something moves
        let moving = fx::FX.with_borrow(|f| f.moving());
        frame::set_animating(hwnd, hz, moving);
        if !moving {
            fx::FX.with_borrow_mut(|f| f.idle());
            APP.with_borrow(|a| {
                if copied && can_reuse(a) { STILL.set(Some((cw, ch, a.dpi))); }
            });
        }
    }
}

/// The strip above the page: its title and, under it, what the page is about (the names of its sections).
unsafe fn paint_header(mem: HDC, a: &App, t: &Theme, cw: i32, app_search: bool, ink: &mut Ink) {
    let p = |v: i32| v * a.dpi / 96;
    let rd = |v: i32| if t.square { 0 } else { p(v) };
    let (mut l, r) = col(cw, a.dpi);
    let mut right = r;
    let Some(pg) = a.pages.get(a.page) else { return };
    unsafe {
        if show_back(a) {
            let (b, lit) = (back_rect(cw, a.dpi), fx::FX.with_borrow_mut(|f| f.back()));
            glass::with_canvas(mem, |g| glass::field(g, b, t, rd(36), lit));
            ink.icon(13.0, "\u{E72B}", b, t.fg, DT_CENTER);
            l = b.right + p(12);
        }
        if !a.home && a.page == APPS_PAGE && app_search {
            let (box_r, ed) = search_rect(cw, a.dpi);
            right = box_r.left - p(12);
            glass::with_canvas(mem, |g| {
                glass::field(g, box_r, t, rd(16), 0.0);
                glass::fill_rounded_on(g, inset(box_r, 1), t.card, 1.0, rd(16) - 2); // the solid colour of the edit control in it
            });
            ink.icon(14.0, "\u{E721}", RECT { right: ed.left, ..box_r }, t.dim, DT_CENTER);
        }
        let (name, sub) = if a.home {
            (overview::title().to_string(), overview::subtitle())
        } else if a.page == SECURITY_PAGE && security::is_home() {
            (pg.title.clone(), security::subtitle().to_string())
        } else if a.page == TOPBAR_PAGE && topbar_opts::is_home() {
            (pg.title.clone(), topbar_opts::subtitle().to_string())
        } else {
            let name = match a.page {
                SECURITY_PAGE => security::page_title(),
                TOPBAR_PAGE => topbar_opts::page_title(),
                _ => pg.title.clone(),
            };
            let heads: Vec<&str> = pg.rows.iter().filter_map(|r| if let Row::Header(s) = r { Some(s.as_str()) } else { None }).filter(|s| *s != pg.title && *s != name).collect();
            (name, heads.join(" • "))
        };
        // the title ends before the caption buttons, the line under it runs below them
        ink.bold(25.0, &name, RECT { left: l, top: p(18), right: right.min(chrome::title_right(cw, a.dpi)), bottom: p(56) }, t.fg, DT_LEFT);
        ink.body(13.5, &sub, RECT { left: l, top: p(56), right, bottom: p(78) }, t.dim, DT_LEFT);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sidebar_needs_a_matching_frame_and_no_page_damage() {
        let rc = RECT { left: 0, top: 0, right: 1280, bottom: 900 };
        let side = RECT { right: SIDE * 144 / 96, ..rc };
        let still = Some((1280, 900, 144));
        assert!(sidebar_only(side, rc, 144, still));
        assert!(!sidebar_only(rc, rc, 144, still));
        assert!(!sidebar_only(RECT { right: side.right + 1, ..side }, rc, 144, still));
        assert!(!sidebar_only(side, RECT { right: 1400, ..rc }, 144, still));
        assert!(!sidebar_only(side, rc, 120, still));
        STILL.set(still);
        stale();
        assert!(!sidebar_only(side, rc, 144, STILL.get()));
    }

    #[test]
    fn prompts_countdowns_and_live_clocks_keep_the_full_paint_path() {
        let mut a = App { page: TOPBAR_PAGE, ..App::default() };
        a.pages.resize_with(TOPBAR_PAGE + 1, || Page { title: String::new(), rows: Vec::new() });
        for kind in [0, 1] {
            a.pages[TOPBAR_PAGE].rows = vec![Row::BarPreview(kind, 0), Row::BarPreview(kind, 1)];
            assert!(!can_reuse(&a));
        }
        a.home = true;
        assert!(can_reuse(&a));
        a.prompt = Some(Prompt::Ssid);
        assert!(!can_reuse(&a));
        a.prompt = None;
        a.pending = 1;
        assert!(!can_reuse(&a));
        a.pending = 0;
        a.thumb = Some(0);
        assert!(!can_reuse(&a));
    }
}
