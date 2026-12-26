//! topbar flyouts: fractional WM_MOUSEWHEEL accumulation for Start and calendar flyouts.

use super::*;

const WHEEL_UNIT: i32 = 120;
/// Logical pixels scrolled per standard 120-unit wheel detent in Start's continuous list.
pub(super) const START_WHEEL_STEP_PX: i32 = 60;

thread_local! {
    static START_WHEEL_REM: Cell<i32> = const { Cell::new(0) };
    static START_WHEEL_ACC: Cell<i32> = const { Cell::new(0) };
}

/// Resets Start's fractional wheel accumulators so sub-detent remainders never leak across sessions or views.
pub(super) fn reset_start_wheel() {
    START_WHEEL_REM.set(0);
    START_WHEEL_ACC.set(0);
}

/// Accumulates fractional `WM_MOUSEWHEEL` deltas (`120` per detent) into proportional pixels (`step_px` per detent).
/// Positive `delta` (wheel up) emits positive pixels; reversing direction resets any leftover remainder first.
pub(super) fn wheel_scroll_px(rem: &mut i32, delta: i16, step_px: i32) -> i32 {
    let d = i32::from(delta);
    if d == 0 || step_px <= 0 {
        return 0;
    }
    if (*rem > 0 && d < 0) || (*rem < 0 && d > 0) {
        *rem = 0;
    }
    let unit = i64::from(WHEEL_UNIT);
    let total = i64::from(*rem) + i64::from(d) * i64::from(step_px);
    *rem = (total % unit) as i32;
    (total / unit).clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

/// Accumulates fractional `WM_MOUSEWHEEL` deltas into whole 120-unit detents (positive = up, negative = down).
/// Reversing direction resets any leftover remainder first.
pub(super) fn wheel_detents(acc: &mut i32, delta: i16) -> i32 {
    let d = i32::from(delta);
    if d == 0 {
        return 0;
    }
    if (*acc > 0 && d < 0) || (*acc < 0 && d > 0) {
        *acc = 0;
    }
    let unit = i64::from(WHEEL_UNIT);
    let total = i64::from(*acc) + i64::from(d);
    *acc = (total % unit) as i32;
    (total / unit).clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

pub(super) fn start_wheel_px(delta: i16) -> i32 {
    let mut rem = START_WHEEL_REM.get();
    let px = wheel_scroll_px(&mut rem, delta, START_WHEEL_STEP_PX);
    START_WHEEL_REM.set(rem);
    px
}

pub(super) fn start_wheel_steps(delta: i16) -> i32 {
    let mut acc = START_WHEEL_ACC.get();
    let steps = wheel_detents(&mut acc, delta);
    START_WHEEL_ACC.set(acc);
    steps
}

/// Applies a pixel scroll delta (`px > 0` scrolls up toward 0; `px < 0` scrolls down toward `max_y`).
fn apply_scroll_y(cur: i32, px: i32, max_y: i32) -> i32 {
    if px > 0 {
        cur.saturating_sub(px).max(0)
    } else {
        cur.saturating_sub(px).min(max_y.max(0))
    }
}

/// Handles `WM_MOUSEWHEEL` for `Kind::Start`: smooth proportional pixel scrolling on the app list,
/// and accumulated 120-unit discrete steps on macOS Launchpad rows and open Pinned Group cards.
pub(super) unsafe fn wheel_start(hw: HWND, delta: i16) {
    if delta == 0 {
        return;
    }
    if crate::start_mac() {
        let steps = start_wheel_steps(delta);
        if steps == 0 {
            return;
        }
        let st = (if grid() { GRID_COLS } else { 2 }).saturating_mul(steps.unsigned_abs() as usize);
        let cur = SCROLL.get();
        let next = if steps > 0 { cur.saturating_sub(st) } else { cur.saturating_add(st).min(scroll_max()) };
        if next != cur {
            SCROLL.set(next);
            InvalidateRect(hw, null(), 0);
        }
    } else if crate::start_win7() && !(OPEN_PIN_GROUP.get().is_some() && QUERY.with_borrow(|q| q.is_empty())) {
        let px = start_wheel_px(delta);
        if px == 0 {
            return;
        }
        let max_y = win7_max_scroll();
        let cur = SCROLL_Y.get();
        let next = apply_scroll_y(cur, px, max_y);
        if next != cur {
            SCROLL_Y.set(next);
            clear_tile_glide();
            InvalidateRect(hw, null(), 0);
        }
    } else if OPEN_PIN_GROUP.get().is_some() {
        let steps = start_wheel_steps(delta);
        let mut changed = false;
        for _ in 0..steps.unsigned_abs().min(32) {
            changed |= scroll_pin_group(steps > 0);
        }
        if changed {
            InvalidateRect(hw, null(), 0);
        }
    } else if !start_letters_active() {
        let px = start_wheel_px(delta);
        if px == 0 {
            return;
        }
        let max_y = max_scroll_y(start_layout(size(Kind::Start).0).content_h);
        let cur = SCROLL_Y.get();
        let next = apply_scroll_y(cur, px, max_y);
        if next != cur {
            SCROLL_Y.set(next);
            clear_tile_glide();
            InvalidateRect(hw, null(), 0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pixel_scroll_standard_mouse_detents() {
        let mut rem = 0;
        assert_eq!(wheel_scroll_px(&mut rem, 120, START_WHEEL_STEP_PX), 60);
        assert_eq!(rem, 0);
        assert_eq!(wheel_scroll_px(&mut rem, -120, START_WHEEL_STEP_PX), -60);
        assert_eq!(rem, 0);
        assert_eq!(wheel_scroll_px(&mut rem, 240, START_WHEEL_STEP_PX), 120);
        assert_eq!(rem, 0);
        assert_eq!(wheel_scroll_px(&mut rem, -240, START_WHEEL_STEP_PX), -120);
        assert_eq!(rem, 0);
    }

    #[test]
    fn pixel_scroll_touchpad_fractional_bursts() {
        // Single tiny Precision Touchpad event (+10) scrolls proportionally by 5 logical px, not 80 px.
        let mut rem = 0;
        assert_eq!(wheel_scroll_px(&mut rem, 10, START_WHEEL_STEP_PX), 5);
        assert_eq!(rem, 0);

        // Twelve +10 events sum to exact +60 logical px (= one +120 detent) with zero overshoot.
        let mut rem = 0;
        let total: i32 = (0..12).map(|_| wheel_scroll_px(&mut rem, 10, START_WHEEL_STEP_PX)).sum();
        assert_eq!((total, rem), (60, 0));

        // Twelve -10 events sum to exact -60 logical px.
        let total_down: i32 = (0..12).map(|_| wheel_scroll_px(&mut rem, -10, START_WHEEL_STEP_PX)).sum();
        assert_eq!((total_down, rem), (-60, 0));

        // Sub-pixel deltas carry remainder accurately until whole pixels complete.
        let mut rem = 0;
        assert_eq!(wheel_scroll_px(&mut rem, 1, START_WHEEL_STEP_PX), 0);
        assert_eq!(rem, 60);
        assert_eq!(wheel_scroll_px(&mut rem, 1, START_WHEEL_STEP_PX), 1);
        assert_eq!(rem, 0);

        // Odd fractional bursts (+7 x 12 = 84 units -> 84 * 60 / 120 = 42 px exact).
        let mut rem = 0;
        let total_odd: i32 = (0..12).map(|_| wheel_scroll_px(&mut rem, 7, START_WHEEL_STEP_PX)).sum();
        assert_eq!((total_odd, rem), (42, 0));
    }

    #[test]
    fn pixel_scroll_resets_remainder_on_direction_reversal() {
        let mut rem = 0;
        assert_eq!(wheel_scroll_px(&mut rem, 1, START_WHEEL_STEP_PX), 0);
        assert_eq!(rem, 60);
        // Reversing drops the positive remainder instead of cancelling against it.
        assert_eq!(wheel_scroll_px(&mut rem, -1, START_WHEEL_STEP_PX), 0);
        assert_eq!(rem, -60);
        assert_eq!(wheel_scroll_px(&mut rem, -1, START_WHEEL_STEP_PX), -1);
        assert_eq!(rem, 0);

        // Negative remainder resets cleanly on upward reversal too.
        assert_eq!(wheel_scroll_px(&mut rem, -1, START_WHEEL_STEP_PX), 0);
        assert_eq!(rem, -60);
        assert_eq!(wheel_scroll_px(&mut rem, 120, START_WHEEL_STEP_PX), 60);
        assert_eq!(rem, 0);
    }

    #[test]
    fn detent_scroll_accumulates_fractional_deltas_and_multi_steps() {
        let mut acc = 0;
        for i in 1..=11 {
            assert_eq!(wheel_detents(&mut acc, 10), 0);
            assert_eq!(acc, i * 10);
        }
        assert_eq!(wheel_detents(&mut acc, 10), 1);
        assert_eq!(acc, 0);

        // Multi-detent event emits exact whole steps and keeps remainder.
        assert_eq!(wheel_detents(&mut acc, 250), 2);
        assert_eq!(acc, 10);
        assert_eq!(wheel_detents(&mut acc, 110), 1);
        assert_eq!(acc, 0);

        // Standard detents in both directions.
        assert_eq!(wheel_detents(&mut acc, 120), 1);
        assert_eq!(wheel_detents(&mut acc, -120), -1);
        assert_eq!(wheel_detents(&mut acc, 240), 2);
        assert_eq!(wheel_detents(&mut acc, -240), -2);
        assert_eq!(acc, 0);
    }

    #[test]
    fn detent_scroll_resets_on_direction_reversal() {
        let mut acc = 0;
        assert_eq!(wheel_detents(&mut acc, 100), 0);
        assert_eq!(acc, 100);
        assert_eq!(wheel_detents(&mut acc, -10), 0);
        assert_eq!(acc, -10);
        assert_eq!(wheel_detents(&mut acc, -110), -1);
        assert_eq!(acc, 0);

        assert_eq!(wheel_detents(&mut acc, -100), 0);
        assert_eq!(wheel_detents(&mut acc, 120), 1);
        assert_eq!(acc, 0);
    }

    #[test]
    fn zero_delta_and_extreme_values_are_safe() {
        let mut rem = 42;
        assert_eq!(wheel_scroll_px(&mut rem, 0, START_WHEEL_STEP_PX), 0);
        assert_eq!(rem, 42);
        assert_eq!(wheel_scroll_px(&mut rem, 120, 0), 0);
        assert_eq!(rem, 42);

        let mut acc = 55;
        assert_eq!(wheel_detents(&mut acc, 0), 0);
        assert_eq!(acc, 55);

        // Extreme i16 bounds never overflow or panic.
        let mut rem = 0;
        assert_eq!(wheel_scroll_px(&mut rem, i16::MIN, START_WHEEL_STEP_PX), -16384);
        assert_eq!(rem, 0);
        assert_eq!(wheel_scroll_px(&mut rem, i16::MAX, START_WHEEL_STEP_PX), 16383);
        assert_eq!(rem, 60);

        let mut acc = 0;
        assert_eq!(wheel_detents(&mut acc, i16::MIN), -273);
        assert_eq!(acc, -8);
        assert_eq!(wheel_detents(&mut acc, i16::MAX), 273);
        assert_eq!(acc, 7);
    }

    #[test]
    fn reset_start_wheel_clears_both_accumulators() {
        reset_start_wheel();
        assert_eq!(start_wheel_px(1), 0);
        assert_eq!(start_wheel_steps(100), 0);
        reset_start_wheel();
        // After reset, leftover remainders do not trigger an immediate step/pixel.
        assert_eq!(start_wheel_px(1), 0);
        assert_eq!(start_wheel_steps(20), 0);
        reset_start_wheel();
    }
}
