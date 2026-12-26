//! rust-settings: the window's own frame. The page reaches the top edge: the caption buttons are drawn here and answered as
//! Windows' own (snap layouts, the system menu, dragging and double clicks keep working), and the scrollbar is a thin thumb.

use super::*;

const BTN_W: i32 = 46;
const BTN_H: i32 = 34;
const MIN: (i32, i32) = (680, 440); // the smallest window, logical px

thread_local! {
    /// (the caption button under the pointer, the one held down) as HT* codes, 0: none.
    static BTN: std::cell::Cell<(u32, u32)> = const { std::cell::Cell::new((0, 0)) };
}

/// The caption buttons from the left: hit code and rectangle (device px).
fn buttons(cw: i32, dpi: i32) -> [(u32, RECT); 3] {
    let p = |v: i32| v * dpi / 96;
    [HTMINBUTTON, HTMAXBUTTON, HTCLOSE].map(|h| {
        let k = match h {
            HTMINBUTTON => 3,
            HTMAXBUTTON => 2,
            _ => 1,
        };
        (h, RECT { left: cw - p(BTN_W * k), top: 0, right: cw - p(BTN_W * (k - 1)), bottom: p(BTN_H) })
    })
}

/// The right end of what may stand beside the caption buttons (device px).
pub(super) fn title_right(cw: i32, dpi: i32) -> i32 {
    cw - (BTN_W * 3 + 10) * dpi / 96
}

fn within(r: &RECT, x: i32, y: i32) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}

/// WM_NCCALCSIZE: the client area keeps Windows' side and bottom borders (they resize) and takes the caption's place.
unsafe fn calc_size(hwnd: HWND, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        if wp == 0 {
            return DefWindowProcW(hwnd, WM_NCCALCSIZE, wp, lp);
        }
        let r = &mut (*(lp as *mut NCCALCSIZE_PARAMS)).rgrc[0];
        let top = r.top;
        let res = DefWindowProcW(hwnd, WM_NCCALCSIZE, wp, lp);
        // a maximized window hangs over the screen's edges by its border
        r.top = top + if IsZoomed(hwnd) != 0 { GetSystemMetrics(SM_CYSIZEFRAME) + GetSystemMetrics(SM_CXPADDEDBORDER) } else { 0 };
        res
    }
}

unsafe fn hit(hwnd: HWND, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
        let def = DefWindowProcW(hwnd, WM_NCHITTEST, wp, lp);
        if def != HTCLIENT as LRESULT {
            return def;
        }
        let mut pt = POINT { x: lp as i16 as i32, y: (lp >> 16) as i16 as i32 };
        ScreenToClient(hwnd, &mut pt);
        let mut rc: RECT = std::mem::zeroed();
        GetClientRect(hwnd, &mut rc);
        let zoomed = IsZoomed(hwnd) != 0;
        APP.with_borrow(|a| hit_at(a, pt.x, pt.y, rc.right, zoomed)) as LRESULT
    }
}

/// What the client point (x, y) is for Windows: a caption button, the top resize edge, the draggable caption or the page.
fn hit_at(a: &App, x: i32, y: i32, cw: i32, zoomed: bool) -> u32 {
    let p = |v: i32| v * a.dpi / 96;
    if let Some((h, _)) = buttons(cw, a.dpi).iter().find(|(_, r)| within(r, x, y) && (zoomed || y >= p(4) || x >= cw - p(BTN_W))) {
        return *h;
    }
    if !zoomed && y < p(6) {
        return HTTOP;
    }
    let free = if x < p(SIDE) {
        y < p(sidebar::SEARCH.0 - 6) && !within(&sidebar::logo(a.dpi), x, y)
    } else {
        y < p(HEAD) && !(show_back(a) && within(&back_rect(cw, a.dpi), x, y)) && !(!a.home && a.page == APPS_PAGE && within(&search_rect(cw, a.dpi).0, x, y))
    };
    if free { HTCAPTION } else { HTCLIENT }
}

/// The messages of the frame; None leaves the message to the window procedure.
pub(super) unsafe fn message(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<LRESULT> {
    let is_btn = |h: usize| matches!(h as u32, HTMINBUTTON | HTMAXBUTTON | HTCLOSE);
    let set = |v: (u32, u32)| {
        if BTN.replace(v) != v {
            unsafe { InvalidateRect(hwnd, null(), 0) };
        }
    };
    unsafe {
        match msg {
            WM_NCCALCSIZE => Some(calc_size(hwnd, wp, lp)),
            WM_NCHITTEST => Some(hit(hwnd, wp, lp)),
            WM_GETMINMAXINFO => {
                let dpi = APP.with(|a| a.try_borrow().map_or(96, |a| a.dpi.max(96)));
                (*(lp as *mut MINMAXINFO)).ptMinTrackSize = POINT { x: MIN.0 * dpi / 96, y: MIN.1 * dpi / 96 };
                Some(0)
            }
            WM_NCMOUSEMOVE => {
                set((if is_btn(wp) { wp as u32 } else { 0 }, BTN.get().1));
                let mut te = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE | TME_NONCLIENT, hwndTrack: hwnd, dwHoverTime: 0 };
                TrackMouseEvent(&mut te);
                is_btn(wp).then_some(0)
            }
            WM_NCMOUSELEAVE => {
                set((0, 0));
                None
            }
            WM_NCLBUTTONDOWN | WM_NCLBUTTONDBLCLK => {
                if APP.with_borrow_mut(|a| a.pick.take().is_some()) {
                    InvalidateRect(hwnd, null(), 0);
                }
                // Windows' own handling would draw its old buttons over the page
                is_btn(wp).then(|| {
                    set((wp as u32, wp as u32));
                    0
                })
            }
            WM_NCLBUTTONUP if is_btn(wp) => {
                let held = BTN.get().1;
                set((wp as u32, 0));
                if held == wp as u32 {
                    let cmd = match held {
                        HTMINBUTTON => SC_MINIMIZE,
                        HTMAXBUTTON if IsZoomed(hwnd) != 0 => SC_RESTORE,
                        HTMAXBUTTON => SC_MAXIMIZE,
                        _ => SC_CLOSE,
                    };
                    PostMessageW(hwnd, WM_SYSCOMMAND, cmd as usize, 0);
                }
                Some(0)
            }
            _ => None,
        }
    }
}

pub(super) unsafe fn paint_buttons(mem: HDC, a: &App, t: &Theme, cw: i32, zoomed: bool, ink: &mut Ink) {
    let (hot, held) = BTN.get();
    let red = rgb(196, 43, 28);
    unsafe {
        glass::with_canvas(mem, |g| {
            for (h, r) in buttons(cw, a.dpi) {
                if hot == h {
                    let k = if held == h { 0.6 } else { 1.0 };
                    if h == HTCLOSE { glass::fill_rounded_on(g, r, red, k, 0) } else { glass::fill_rounded_on(g, r, t.fg, 0.12 * k, 0) }
                }
            }
        });
        for (h, r) in buttons(cw, a.dpi) {
            let glyph = match h {
                HTMINBUTTON => "\u{E921}",
                HTMAXBUTTON if zoomed => "\u{E923}",
                HTMAXBUTTON => "\u{E922}",
                _ => "\u{E8BB}",
            };
            ink.icon(10.0, glyph, r, if hot == h && h == HTCLOSE { rgb(255, 255, 255) } else { t.fg }, DT_CENTER);
        }
    }
}

// ---- the scroll thumb ----

/// The client height in logical px: one step of Page Up / Page Down.
pub(super) fn page_height(ch: i32, dpi: i32) -> i32 {
    (ch * 96 / dpi.max(1) - HEAD).max(1)
}

/// The thumb (device px) for a view scrolled by `scroll` of `max` (logical px); None when everything fits.
fn thumb(scroll: i32, max: i32, cw: i32, ch: i32, dpi: i32) -> Option<RECT> {
    let p = |v: i32| v * dpi / 96;
    let (top, len) = (p(HEAD + 6), ch - p(HEAD + 12));
    if max <= 0 || len <= p(40) {
        return None;
    }
    let page = page_height(ch, dpi);
    let h = ((len as i64 * page as i64 / (page + max) as i64) as i32).max(p(36));
    let y = top + ((len - h) as i64 * scroll.clamp(0, max) as i64 / max as i64) as i32;
    Some(RECT { left: cw - p(9), top: y, right: cw - p(4), bottom: y + h })
}

pub(super) fn thumb_rect(a: &App, cw: i32, ch: i32) -> Option<RECT> {
    thumb(a.scroll, view_max(a, cw, ch), cw, ch, a.dpi)
}

/// Whether (x, y) is on the strip the thumb runs in.
pub(super) fn on_track(a: &App, cw: i32, x: i32, y: i32) -> bool {
    x >= cw - 13 * a.dpi / 96 && y >= HEAD * a.dpi / 96
}

/// A press on the strip: grabs the thumb, or turns a page towards the pointer. False when there is nothing to scroll.
pub(super) fn press_track(a: &mut App, cw: i32, ch: i32, y: i32) -> bool {
    let Some(r) = thumb_rect(a, cw, ch) else { return false };
    if y >= r.top && y < r.bottom {
        a.thumb = Some(y - r.top);
    } else {
        let by = page_height(ch, a.dpi) * if y < r.top { -1 } else { 1 };
        a.scroll = (a.scroll + by).clamp(0, view_max(a, cw, ch));
    }
    true
}

/// The held thumb follows the pointer.
pub(super) fn drag_thumb(a: &mut App, cw: i32, ch: i32, y: i32) {
    let (max, Some(grab)) = (view_max(a, cw, ch), a.thumb) else { return };
    let Some(r) = thumb(0, max, cw, ch, a.dpi) else { return };
    let run = (ch - 12 * a.dpi / 96 - HEAD * a.dpi / 96 - (r.bottom - r.top)).max(1);
    a.scroll = ((y - grab - r.top) as i64 * max as i64 / run as i64).clamp(0, max as i64) as i32;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(rows: usize, dpi: i32) -> App {
        let mut pages: Vec<Page> = (0..PAGE_KEYS.len()).map(|_| Page { title: String::new(), rows: Vec::new() }).collect();
        pages[0].rows = (0..rows).map(|i| Row::Info(i.to_string(), String::new())).collect();
        App { pages, dpi, ..App::default() }
    }

    #[test]
    fn the_thumb_runs_the_whole_strip_and_a_long_page_is_dragged_to_its_end() {
        for dpi in [96, 120, 144, 192] {
            let (cw, ch) = (1010 * dpi / 96, 720 * dpi / 96);
            assert!(thumb_rect(&app(3, dpi), cw, ch).is_none(), "a page that fits has no thumb");
            for rows in [20, 1500] {
                let mut a = app(rows, dpi);
                let max = view_max(&a, cw, ch);
                let first = thumb_rect(&a, cw, ch).unwrap();
                assert!(first.top >= HEAD * dpi / 96);
                assert!(press_track(&mut a, cw, ch, first.top + 2));
                drag_thumb(&mut a, cw, ch, ch * 2);
                assert_eq!(a.scroll, max);
                assert!(thumb_rect(&a, cw, ch).unwrap().bottom <= ch);
                drag_thumb(&mut a, cw, ch, -50);
                assert_eq!(a.scroll, 0);
            }
        }
    }

    #[test]
    fn a_press_beside_the_thumb_turns_one_page() {
        let mut a = app(100, 96);
        assert!(press_track(&mut a, 1010, 720, 700));
        assert_eq!((a.scroll, a.thumb), (720 - HEAD, None));
        assert!(press_track(&mut a, 1010, 720, HEAD + 7));
        assert_eq!(a.scroll, 0);
    }

    #[test]
    fn the_header_drags_the_window_and_its_controls_do_not() {
        let a = App { home: true, ..app(3, 96) };
        let at = |x, y| hit_at(&a, x, y, 1010, false);
        assert_eq!((at(1000, 10), at(950, 10), at(900, 10)), (HTCLOSE, HTMAXBUTTON, HTMINBUTTON));
        assert_eq!((at(500, 2), at(500, 50), at(500, HEAD + 5)), (HTTOP, HTCAPTION, HTCLIENT));
        assert_eq!((at(40, 40), at(SIDE - 8, 40), at(60, 105)), (HTCLIENT, HTCAPTION, HTCLIENT)); // the logo, beside it, the search
        assert_eq!(hit_at(&a, 950, 1, 1010, true), HTMAXBUTTON); // maximized: the top edge belongs to the buttons
    }
}
