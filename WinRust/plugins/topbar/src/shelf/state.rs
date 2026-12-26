//! What a notch keeps between two steps, one for each dock, and its way to new glass.
use super::*;
use crate::paint::FrameBuf;

pub(super) struct State {
    pub(super) hwnd: HWND,
    pub(super) inner: Cell<FrameBuf>, // the glass with what stands on it, and
    pub(super) outer: Cell<FrameBuf>, // the notch cut from it: kept, a clock with seconds draws them every second
    pub(super) dc: HDC, // belongs to `outer`
    pub(super) bits: *mut u32, // the picture's pixels
    pub(super) w: i32,
    pub(super) h: i32,
    pub(super) sig: u64,      // what the kept picture shows (0: none)
    pub(super) still: u64,    // the same without the time
    pub(super) v: f32,        // how far out it is, 0..1
    pub(super) at: u64,       // when v was last moved
    pub(super) look: u64,     // when the glass last looked behind itself
    pub(super) glass: bool,   // new glass is there, or a step nearer
    pub(super) drawn: (u8, i32), // the opacity and the place on screen now
    pub(super) shown: bool,
    pub(super) font: (HFONT, u32),
    /// The picture on its way to one with new glass: where from, where to, since when (see fade.rs).
    pub(super) fade: Option<(Vec<u32>, Vec<u32>, u64)>,
}

impl State {
    fn new() -> State {
        State {
            hwnd: null_mut(), inner: Cell::new(FrameBuf::EMPTY), outer: Cell::new(FrameBuf::EMPTY), dc: null_mut(), bits: null_mut(), w: 0, h: 0,
            sig: 0, still: 0, v: 0.0, at: 0, look: 0, glass: false, drawn: (0, 0), shown: false, font: (null_mut(), 0), fade: None,
        }
    }
}

/// The key of the main dock's notch. Another monitor's goes by the window of its dock.
pub(super) const MAIN: isize = 0;

thread_local! {
    static ST: RefCell<HashMap<isize, State>> = RefCell::new(HashMap::new());
}

pub(super) fn st<R>(key: isize, f: impl FnOnce(&mut State) -> R) -> R {
    ST.with_borrow_mut(|all| f(all.entry(key).or_insert_with(State::new)))
}

/// The notch whose window is `h`.
pub(super) fn key_of(h: HWND) -> Option<isize> {
    ST.with_borrow(|all| all.iter().find(|(_, s)| s.hwnd == h).map(|(&key, _)| key))
}

/// Closes a notch's window; its glass is made anew, for what is behind it then.
unsafe fn close(hwnd: HWND) {
    KillTimer(hwnd, 1);
    KillTimer(hwnd, 2);
    liquid::aside(hwnd, false);
    liquid::forget(hwnd);
    DestroyWindow(hwnd);
}

/// The notch `key` goes while its dock stands. Not merely hidden: a hidden window still gets WM_PAINT painted, and the
/// flood starves the bar's timers. Its bitmaps and font are kept for the next time.
pub(super) unsafe fn hide(key: isize) {
    let hwnd = st(key, |s| {
        s.glass = false;
        (s.shown, s.sig, s.drawn, s.fade) = (false, 0, (0, 0), None);
        std::mem::replace(&mut s.hwnd, null_mut())
    });
    if !hwnd.is_null() {
        close(hwnd);
    }
}

/// The dock `key` closes or may leave no notch any more: its notch goes, with its bitmaps and font.
pub(crate) unsafe fn gone(key: isize) {
    let Some(s) = ST.with_borrow_mut(|all| all.remove(&key)) else { return };
    if !s.hwnd.is_null() {
        close(s.hwnd);
    }
    s.inner.get().release();
    s.outer.get().release();
    if !s.font.0.is_null() {
        DeleteObject(s.font.0);
    }
}

/// Every dock's notch goes: Oxid is left, or the bar closes.
pub(crate) unsafe fn release() {
    let keys: Vec<isize> = ST.with_borrow(|all| all.keys().copied().collect());
    for key in keys {
        gone(key);
    }
}

/// A step of the notch's way to its new glass: the two pictures mixed and shown where the notch is.
pub(super) unsafe fn fade_step(key: isize) {
    st(key, |s| {
        let n = (s.w * s.h) as usize;
        let k = match &s.fade {
            Some((from, to, t0)) if !s.bits.is_null() && from.len() == n => {
                // Animation effects turned off mid-fade: jump to the final frame instead
                // of freezing on the half-blended one. `mix(.., 256)` writes exactly `to`,
                // which the tail below presents once before ending the way.
                let k = if winrust_common::motion::enabled() {
                    crate::fade::part(now_ms().saturating_sub(*t0) as u32, crate::fade::length_ms(i18n::style::glass_cfg().look))
                } else {
                    256
                };
                crate::fade::mix(from, to, std::slice::from_raw_parts_mut(s.bits, n), k);
                k
            }
            _ => 256,
        };
        if s.fade.is_some() && s.shown {
            let (size, src) = (SIZE { cx: s.w, cy: s.h }, POINT { x: 0, y: 0 });
            let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: s.drawn.0, AlphaFormat: AC_SRC_ALPHA as u8 };
            UpdateLayeredWindow(s.hwnd, null_mut(), null(), &size, s.dc, &src, 0, &blend, ULW_ALPHA);
        }
        if k >= 256 || !s.shown || s.hwnd.is_null() {
            s.fade = None;
            if !s.hwnd.is_null() {
                KillTimer(s.hwnd, 2);
            }
        } else {
            winrust_common::frames::next(s.hwnd, 2);
        }
    });
}

/// Another app may have put itself over the notch: on top again (no move, no size, no activation).
pub(crate) unsafe fn retop() {
    ST.with_borrow(|all| {
        for s in all.values().filter(|s| s.shown) {
            SetWindowPos(s.hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_dock_keeps_a_notch_of_its_own() {
        let (a, b) = (0x1234_5670isize, 0x1234_5680isize);
        st(MAIN, |s| s.v = 0.25);
        st(a, |s| (s.v, s.hwnd) = (1.0, 0x11 as HWND));
        st(b, |s| (s.v, s.hwnd) = (0.5, 0x22 as HWND));
        assert_eq!((st(MAIN, |s| s.v), st(a, |s| s.v), st(b, |s| s.v)), (0.25, 1.0, 0.5));
        assert_eq!((key_of(0x11 as HWND), key_of(0x22 as HWND), key_of(0x33 as HWND)), (Some(a), Some(b), None));
        st(a, |s| s.hwnd = null_mut());
        unsafe { gone(a) };
        assert_eq!((key_of(0x11 as HWND), key_of(0x22 as HWND)), (None, Some(b)));
        assert_eq!(st(MAIN, |s| s.v), 0.25);
        st(b, |s| s.hwnd = null_mut());
        unsafe { release() };
        assert!(ST.with_borrow(|all| all.is_empty()));
    }
}
