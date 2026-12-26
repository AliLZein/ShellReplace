//! The watch at the screen's edge: brings a hidden dock back when the pointer comes to it and sends it away after.

use super::*;

thread_local! {
    pub(super) static EDGE_MS: Cell<u32> = const { Cell::new(EDGE_NEAR_MS) }; // how often edge_watch looks now
    pub(super) static EDGE: Cell<(bool, u64)> = const { Cell::new((false, 0)) }; // (the dock hides where it is now, after this many ms): for edge_watch
}

pub(super) const EDGE_NEAR_MS: u32 = 20;
const EDGE_FAR_MS: u32 = 100;

/// How often the pointer is looked at while the dock may hide: rarely while it is in the upper three quarters of the
/// screen (or on another one) and the dock is away, as nothing can happen until it comes closer.
fn edge_ms(from_bottom: Option<i32>, height: i32, shown: bool) -> u32 {
    if shown || from_bottom.is_some_and(|d| d < height / 4) { EDGE_NEAR_MS } else { EDGE_FAR_MS }
}

/// The pointer at the screen's edge brings a hidden dock back, and a pointer gone from it sends it away: looked at
/// 50 times a second while either can happen. fs_update's own look, four times a second, made the dock answer up to a
/// quarter of a second late. It only reads the pointer; what lies under the dock is fs_update's to find out.
pub(super) unsafe fn edge_watch(hwnd: HWND) {
    let (hides, delay) = EDGE.get();
    if !hides || FULLSCREEN.load(Relaxed) {
        KillTimer(hwnd, 44);
        EDGE.set((false, delay)); // fs_update starts it again
        return;
    }
    let mut pt = POINT { x: 0, y: 0 };
    GetCursorPos(&mut pt);
    let [ml, mt, mr, mb] = crate::barmon::rect();
    let now = now_ms();
    let on_main = on_primary(pt.x - ml, pt.y - mt, mr - ml, mb - mt);
    // hidden: the last rows of the screen; shown: anywhere over the dock's strip
    let over = (on_main && (pt.y >= mb - sc(2).max(1) || (pt.y >= mb - bar_h() - dock_gap() && BAR_P.get() > 0.0))) || shelf::under(pt);
    let keep = primary_keep_open(pt, over);
    let desk = step_primary_autohide(false, true, keep, now, delay);
    if DESK_HIDE.swap(desk, Relaxed) != desk {
        bar_anim(hwnd);
        bar_step(hwnd); // the first step now, not a timer tick later
    }
    let ms = edge_ms(on_main.then_some(mb - pt.y), mb - mt, BAR_P.get() > 0.0);
    if EDGE_MS.replace(ms) != ms {
        SetTimer(hwnd, 44, ms, None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_edge_is_watched_closely_only_when_the_pointer_can_reach_it() {
        assert_eq!(edge_ms(Some(1), 1080, false), EDGE_NEAR_MS);
        assert_eq!(edge_ms(Some(269), 1080, false), EDGE_NEAR_MS);
        assert_eq!(edge_ms(Some(270), 1080, false), EDGE_FAR_MS);
        assert_eq!(edge_ms(None, 1080, false), EDGE_FAR_MS); // on another monitor
        assert_eq!(edge_ms(None, 1080, true), EDGE_NEAR_MS); // the dock stands: it leaves on time
    }
}
