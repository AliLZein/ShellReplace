//! A window snapped to a half or a quarter gets its old size back when it is dragged away again, under the pointer,
//! as Windows does with the desktop's own snap.
use super::*;

/// The window, its size before the snap and the size the snap gave it.
type Snapped = (isize, (i32, i32), (i32, i32));

thread_local! {
    static SNAPPED: RefCell<Vec<Snapped>> = const { RefCell::new(Vec::new()) };
    /// The dragged window's size when it was taken hold of.
    static HELD: Cell<(i32, i32)> = const { Cell::new((0, 0)) };
}

unsafe fn outer(w: HWND) -> RECT {
    let mut r: RECT = zeroed();
    GetWindowRect(w, &mut r);
    r
}

fn size(r: RECT) -> (i32, i32) {
    (r.right - r.left, r.bottom - r.top)
}

/// The left edge of a window made `new` wide, keeping the pointer `x` at the same share of its title bar.
fn under_pointer(x: i32, left: i32, old: i32, new: i32) -> i32 {
    x - ((x - left).clamp(0, old) as i64 * new as i64 / old.max(1) as i64) as i32
}

pub(super) unsafe fn taken(w: HWND) {
    HELD.set(size(outer(w)));
}

/// `w` is about to be snapped into the frame rectangle `to`. A second snap keeps the size from before the first.
pub(super) unsafe fn remember(w: HWND, to: RECT) {
    let (now, seen) = (outer(w), frame(w));
    let given = (
        to.right - to.left + (now.right - now.left) - (seen.right - seen.left),
        to.bottom - to.top + (now.bottom - now.top) - (seen.bottom - seen.top),
    );
    SNAPPED.with_borrow_mut(|v| {
        let before = v.iter().find(|s| s.0 == w as isize && near(s.2, size(now))).map_or(size(now), |s| s.1);
        v.retain(|s| s.0 != w as isize && IsWindow(s.0 as HWND) != 0);
        v.push((w as isize, before, given));
    });
}

/// `w` was snapped with the keys; it was as large as `before`.
pub(super) unsafe fn snapped(w: HWND, before: RECT) {
    let given = size(outer(w));
    SNAPPED.with_borrow_mut(|v| {
        v.retain(|s| s.0 != w as isize && IsWindow(s.0 as HWND) != 0);
        v.push((w as isize, size(before), given));
    });
}

fn near(a: (i32, i32), b: (i32, i32)) -> bool {
    (a.0 - b.0).abs() <= 16 && (a.1 - b.1).abs() <= 16
}

/// A snapped window was dropped away from the edges: back to its old size. False when it was not snapped.
pub(super) unsafe fn restore(w: HWND) -> bool {
    let Some((_, before, given)) = SNAPPED.with_borrow_mut(|v| v.iter().position(|s| s.0 == w as isize).map(|i| v.swap_remove(i))) else { return false };
    let now = outer(w);
    let mut p: POINT = zeroed();
    // resized by hand since the snap: that size is the one wanted now
    if !near(given, HELD.get()) || GetCursorPos(&mut p) == 0 {
        return false;
    }
    let left = under_pointer(p.x, now.left, now.right - now.left, before.0);
    tiler::glide(w, [left, now.top, left + before.0, now.top + before.1]);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_restored_window_stays_under_the_pointer() {
        assert_eq!(under_pointer(500, 0, 1000, 600), 200);
        assert_eq!(under_pointer(1100, 100, 1000, 500), 600);
        assert!(near((960, 1040), (966, 1033)) && !near((960, 1040), (800, 1040)));
    }

    #[test]
    fn a_window_snapped_with_the_keys_and_then_with_the_mouse_keeps_its_first_size() {
        unsafe {
            let w = CreateWindowExW(0, wide("STATIC").as_ptr(), null(), WS_POPUP, 0, 0, 960, 1040, null_mut(), null_mut(), null_mut(), null());
            snapped(w, RECT { left: 100, top: 100, right: 800, bottom: 600 });
            remember(w, RECT { left: 960, top: 0, right: 1920, bottom: 1040 });
            assert_eq!(SNAPPED.with_borrow(|v| v.iter().map(|s| s.1).collect::<Vec<_>>()), [(700, 500)]);
            DestroyWindow(w);
        }
    }
}
