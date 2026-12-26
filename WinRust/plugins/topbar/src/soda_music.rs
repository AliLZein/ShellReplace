//! Soda Music (汽水音乐) floats a separate player over the bottom right corner.
//! Put it in the free space before Search. Only inset the tray if the player has to stay on the right.

use super::*;
use windows_sys::Win32::Graphics::Dwm::DWMWA_CLOAKED;

#[derive(Clone, Copy)]
struct Placed {
    window: HWND,
    pid: u32,
    home: i32,
    x: i32,
    y: i32,
}

thread_local! {
    static PLACED: Cell<Option<Placed>> = const { Cell::new(None) };
    static SLOT: Cell<(i32, i32)> = const { Cell::new((0, 0)) }; // bar width, reserved pixels
}

// Ignore a stale measurement while the bar is changing size or switching sides.
pub(super) fn width(w: i32) -> i32 {
    let (measured, reserved) = SLOT.get();
    if reserved == 0 || w != measured || vert() || at_top() || dock() || second::lent() { 0 } else { reserved }
}

// The transparent margins can extend beyond the screen. Count the gap to the right as well,
// but ignore a floating player away from the corner, a popup or a window on another monitor.
fn reservation(bar: RECT, player: RECT) -> i32 {
    let (w, h) = (player.right - player.left, player.bottom - player.top);
    let height = bar.bottom - bar.top;
    let overlap = bar.bottom.min(player.bottom) - bar.top.max(player.top);
    let space = bar.right - player.left;
    if height <= 0 || h <= 0 || h > 2 * height || w < 3 * h || 2 * overlap < height.min(h)
        || (bar.right - player.right).abs() > height || space <= 0 || space > (bar.right - bar.left) / 2 {
        return 0;
    }
    space
}

// Use the unmodified layout even when the previous tick had to inset the tray.
// Otherwise the fallback can push Search left and keep the player stuck on the right.
fn before_search(bar: RECT, width: i32, left: i32, row: i32, gap: i32) -> Option<i32> {
    let x = row - gap - width;
    (x >= left + gap).then_some(bar.left + x)
}

fn target(bar: RECT, width: i32) -> Option<i32> {
    let l = buttons::layout_with_inset(bar.right - bar.left, 0);
    let mut left = if gear_on_bar() { l.gear_x + sc(GEAR_X.1) } else { 0 };
    if i18n::style::start_left() { left = left.max(l.start_x + l.bw); }
    // x0 is Search's left edge, or the first button's if Search is hidden or Start comes first.
    before_search(bar, width, left, l.x0, sc(8))
}

unsafe fn player_rect(h: HWND) -> Option<RECT> {
    let flags = WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE;
    let mut r = RECT::default();
    if GetWindowLongW(h, GWL_EXSTYLE) as u32 & flags != flags || GetWindowRect(h, &mut r) == 0
        || !exe_of(h).ends_with(r"\sodamusic.exe") { return None; } // exe_of lowercases the path
    Some(r)
}

unsafe fn visible(h: HWND) -> bool {
    if IsWindowVisible(h) == 0 || IsIconic(h) != 0 { return false; }
    let mut cloaked = 0u32;
    DwmGetWindowAttribute(h, DWMWA_CLOAKED as u32, &mut cloaked as *mut _ as *mut _, 4);
    cloaked == 0
}

unsafe fn find_player(bar: RECT) -> Option<(HWND, RECT)> {
    let class = wide("Chrome_WidgetWin_1");
    let mut h = null_mut();
    loop {
        h = FindWindowExW(null_mut(), h, class.as_ptr(), null());
        if h.is_null() { return None; }
        if let Some(r) = player_rect(h) {
            if reservation(bar, r) > 0 && visible(h) { return Some((h, r)); }
        }
    }
}

// Never resize, activate or reorder the player, or block the bar on its UI thread.
unsafe fn move_x(h: HWND, x: i32, y: i32) -> bool {
    SetWindowPos(h, null_mut(), x, y, 0, 0, SWP_ASYNCWINDOWPOS | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER) != 0
}

impl Placed {
    // If the player was dragged elsewhere or the handle reused, stop managing it.
    unsafe fn current(self) -> Option<RECT> {
        if tray::window_pid(self.window) != self.pid { return None; }
        player_rect(self.window).filter(|r| (r.left, r.top) == (self.x, self.y))
    }
}

pub(super) unsafe fn release() {
    if let Some(p) = PLACED.take() {
        if p.current().is_some() { move_x(p.window, p.home, p.y); }
    }
}

// Reuse the original right-hand position for the fallback, never the position we moved it to.
unsafe fn position(bar: RECT, window: HWND, r: RECT, home: i32) -> i32 {
    let width = r.right - r.left;
    let space = reservation(bar, RECT { left: home, right: home + width, ..r });
    if space == 0 || !visible(window) {
        release();
        return 0;
    }
    if let Some(x) = target(bar, width) {
        let pid = tray::window_pid(window);
        if pid != 0 && (x == r.left || move_x(window, x, r.top)) {
            PLACED.set(Some(Placed { window, pid, home, x, y: r.top }));
            return 0;
        }
    }
    release();
    space
}

unsafe fn place_player(bar: RECT) -> i32 {
    if let Some(p) = PLACED.get() {
        if let Some(r) = p.current() {
            return position(bar, p.window, r, p.home);
        }
        PLACED.set(None);
    }
    let Some((window, r)) = find_player(bar) else { return 0 };
    position(bar, window, r, r.left)
}

pub(super) unsafe fn poll() {
    let hwnd = BAR.load(Relaxed) as HWND;
    let mut bar = RECT::default();
    let next = if hwnd.is_null() || CLOSING.load(Relaxed) || vert() || at_top() || dock() {
        release();
        (0, 0)
    } else if bar_off() != 0 || GetWindowRect(hwnd, &mut bar) == 0 {
        return;
    } else {
        (bar.right - bar.left, place_player(bar))
    };
    if SLOT.replace(next) != next && !hwnd.is_null() {
        InvalidateRect(hwnd, null(), 0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BAR_RECT: RECT = RECT { left: 0, top: 1032, right: 1920, bottom: 1080 };
    const PLAYER: RECT = RECT { left: 1520, top: 1036, right: 1908, bottom: 1100 };

    #[test]
    fn fits_between_the_gear_and_search_with_air_on_both_sides() {
        let width = PLAYER.right - PLAYER.left;
        assert_eq!(before_search(BAR_RECT, width, 42, 654, 8), Some(258));
        assert_eq!(before_search(BAR_RECT, width, 42, 446, 8), Some(50));
        assert_eq!(before_search(BAR_RECT, width, 42, 445, 8), None);
        assert_eq!(before_search(BAR_RECT, width, 86, 446, 8), None); // Start pinned left
        let bar = RECT { left: -2880, right: 0, ..BAR_RECT };
        assert_eq!(before_search(bar, 582, 63, 981, 12), Some(-2493));
    }

    #[test]
    fn counts_the_right_margin_and_clipped_shadow() {
        assert_eq!(reservation(BAR_RECT, PLAYER), 400);
        let bar = RECT { left: -2880, top: 1548, right: 0, bottom: 1620 };
        let player = RECT { left: -600, top: 1554, right: -18, bottom: 1650 };
        assert_eq!(reservation(bar, player), 600);
    }

    #[test]
    fn other_windows_and_positions_leave_the_clock_in_place() {
        for r in [
            RECT { bottom: 1032, top: 968, ..PLAYER },
            RECT { top: 1080, bottom: 1144, ..PLAYER },
            RECT { left: 1000, right: 1388, ..PLAYER },
            RECT { left: 1920, right: 2308, ..PLAYER },
            RECT { top: 600, ..PLAYER },
            RECT { left: 1820, ..PLAYER },
        ] {
            assert_eq!(reservation(BAR_RECT, r), 0);
        }
    }

    #[test]
    fn moves_only_the_player_and_restores_it_unless_dragged() {
        if vert() || at_top() || dock() || i18n::style::align_left() { return; }
        unsafe {
            // A private off-screen stand-in. No search for or movement of any real player.
            let flags = WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE;
            let h = CreateWindowExW(flags, wide("STATIC").as_ptr(), null(), WS_POPUP | WS_VISIBLE,
                -20400, -20044, 388, 64, null_mut(), null_mut(), GetModuleHandleW(null()), null());
            assert!(!h.is_null());
            EXE_CACHE.with_borrow_mut(|c| c.insert(h as usize, (tray::window_pid(h), r"c:\test\sodamusic.exe".into())));
            let bar = RECT { left: -21920, top: -20048, right: -20000, bottom: -20000 };
            let home = player_rect(h).unwrap();
            let before = layout(1920);
            assert_eq!(position(bar, h, home, home.left), 0);
            let moved = player_rect(h).unwrap();
            assert_eq!(moved.right, bar.left + before.x0 - sc(8));
            assert_eq!((moved.top, moved.bottom, moved.right - moved.left), (home.top, home.bottom, 388));
            assert_eq!(layout(1920).clock, before.clock);
            assert_eq!(layout(1920).sys, before.sys);
            release();
            assert_eq!(player_rect(h).unwrap().left, home.left);
            assert_eq!(position(bar, h, home, home.left), 0);
            assert!(move_x(h, moved.left - 50, moved.top));
            release();
            assert_eq!(player_rect(h).unwrap().left, moved.left - 50);
            EXE_CACHE.with_borrow_mut(|c| c.remove(&(h as usize)));
            DestroyWindow(h);
        }
    }

    #[test]
    fn fallback_insets_the_tray_but_keeps_the_desktop_corner() {
        if vert() || at_top() || dock() { return; }
        unsafe {
            let bar = CreateWindowExW(0, wide("STATIC").as_ptr(), null(), WS_POPUP, 0, 0, 1920, 48,
                HWND_MESSAGE, null_mut(), GetModuleHandleW(null()), null());
            assert!(!bar.is_null());
            let before = layout(1920);
            SLOT.set((1920, reservation(BAR_RECT, PLAYER)));
            let moved = layout(1920);
            assert_eq!(moved.clock.1, before.clock.1 - 400);
            assert_eq!(moved.sys.0, before.sys.0 - 400);
            assert_eq!(moved.apps.0, before.apps.0 - 400);
            assert_eq!(moved.showdesk_x, before.showdesk_x);
            assert_eq!(hit(bar, moved.clock.1 - 1, 24), CLOCK);
            assert_eq!(hit(bar, 1600, 24), NONE);
            assert_eq!(hit(bar, 1919, 24), SHOWDESK);
            assert_eq!(width(1280), 0);
            SLOT.set((1920, 0));
            assert_eq!(layout(1920).clock, before.clock);
            DestroyWindow(bar);
        }
    }
}
