//! Smooth reveal/hide animation for secondary Oxid docks: matches the main dock's wall-clock timing, cubic ease-out
//! slide, and in-place fold/unfold (`liquid::tilt`), with a first-frame `WS_EX_LAYERED` paint guard.

use super::*;
use crate::liquid;

pub(super) const ANIM_TIMER: usize = 45;
const DOCK_SHOW_MS: f32 = 200.0;
const DOCK_HIDE_MS: f32 = 150.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Slide {
    pub(super) t0: u64,
    pub(super) p0: f32,
    pub(super) target: f32,
    pub(super) show_ms: f32,
    pub(super) hide_ms: f32,
}

impl Slide {
    pub(super) fn progress(self, now: u64) -> f32 {
        let span = (self.target - self.p0).abs();
        if span <= f32::EPSILON {
            return self.target;
        }
        let dur = span * if self.target > self.p0 { self.show_ms } else { self.hide_ms };
        if dur <= f32::EPSILON {
            return self.target;
        }
        let t = (now.saturating_sub(self.t0) as f32 / dur).clamp(0.0, 1.0);
        self.p0 + (self.target - self.p0) * t
    }
}

/// Vertical pixel offset below a dock's resting `home` rect at progress `p` (0 = hidden, 1 = shown).
/// When `leans` is true (shelf fold mode outside fullscreen), the dock stays in place and folds via `liquid::tilt`.
pub(super) fn slide_offset(p: f32, travel: i32, leans: bool) -> i32 {
    if leans {
        return 0;
    }
    let p = p.clamp(0.0, 1.0);
    let e = 1.0 - (1.0 - p) * (1.0 - p) * (1.0 - p);
    ((1.0 - e) * travel.max(0) as f32) as i32
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct DockAnim {
    pub(super) p: f32,
    pub(super) slide: Option<Slide>,
    pub(super) home: [i32; 4],
    pub(super) monitor_bottom: i32,
    pub(super) painted_once: bool,
    pub(super) last_pos: Option<(i32, i32)>,
    pub(super) fullscreen: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct StepAction {
    pub(super) p: f32,
    pub(super) tilt: f32,
    pub(super) show: bool,
    pub(super) raise: bool,
    pub(super) move_to: Option<(i32, i32)>,
    pub(super) refresh: bool,
    pub(super) redraw_now: bool,
    pub(super) invalidate: bool,
    pub(super) hide: bool,
    pub(super) finished: bool,
}

impl DockAnim {
    pub(super) fn new(home: [i32; 4], monitor_bottom: i32, visible: bool) -> Self {
        Self {
            p: if visible { 1.0 } else { 0.0 },
            slide: None,
            home,
            monitor_bottom,
            painted_once: visible,
            last_pos: None,
            fullscreen: false,
        }
    }

    pub(super) fn set_home(&mut self, home: [i32; 4], monitor_bottom: i32) {
        let old_size = (self.home[2] - self.home[0], self.home[3] - self.home[1]);
        let new_size = (home[2] - home[0], home[3] - home[1]);
        if old_size != new_size {
            self.painted_once = false;
            self.last_pos = None;
        } else if self.home != home || self.monitor_bottom != monitor_bottom {
            self.last_pos = None;
        }
        self.home = home;
        self.monitor_bottom = monitor_bottom;
    }

    pub(super) fn pos(&self, leans: bool) -> (i32, i32) {
        let travel = (self.monitor_bottom - self.home[1]).max(self.home[3] - self.home[1]);
        (self.home[0], self.home[1] + slide_offset(self.p, travel, leans))
    }

    /// Updates the desired visibility target. Returns `true` when an animation step should be scheduled.
    pub(super) fn set_target(&mut self, show: bool, fullscreen: bool, is_visible: bool, now: u64, motion: bool) -> bool {
        self.fullscreen = fullscreen;
        if self.slide.is_none() {
            if !is_visible && self.p >= 1.0 {
                self.p = 0.0;
            } else if is_visible && self.p <= 0.0 {
                self.p = 1.0;
            }
        }
        let target = if show { 1.0 } else { 0.0 };
        if self.p == target {
            self.slide = None;
            return false;
        }
        if self.slide.is_some_and(|s| s.target == target) {
            return false;
        }
        let (show_ms, hide_ms) = if motion { (DOCK_SHOW_MS, DOCK_HIDE_MS) } else { (0.0, 0.0) };
        self.slide = Some(Slide { t0: now, p0: self.p, target, show_ms, hide_ms });
        true
    }

    /// Advances the active slide to `now` and returns the Win32 operations to perform outside the state borrow.
    pub(super) fn step(&mut self, now: u64, is_visible: bool, shelf_on: bool, motion: bool) -> Option<StepAction> {
        let slide = self.slide?;
        let p = slide.progress(now);
        self.p = p;
        let leans = shelf_on && !self.fullscreen;
        let tilt = if leans && motion { crate::lie(p) } else { 0.0 };
        let becoming_visible = p > 0.0 && !is_visible;
        let finished = p == slide.target;
        let pos = self.pos(leans);
        let move_to = if becoming_visible || finished || self.last_pos != Some(pos) {
            self.last_pos = Some(pos);
            Some(pos)
        } else {
            None
        };
        let visible_now = is_visible || becoming_visible;
        let on_screen = pos.1 < self.monitor_bottom;
        // First-frame WS_EX_LAYERED guard: force a synchronous paint once the dock is visible and on-screen so
        // the first hover after launch never reveals a blank transparent surface.
        let redraw_now = !self.painted_once && visible_now && p > 0.0 && on_screen;
        let hide = finished && p == 0.0;
        let invalidate = finished && p > 0.0;
        if finished {
            self.slide = None;
        }
        Some(StepAction {
            p,
            tilt,
            show: becoming_visible,
            raise: becoming_visible && !self.fullscreen,
            move_to,
            refresh: becoming_visible,
            redraw_now,
            invalidate,
            hide,
            finished,
        })
    }
}

thread_local! {
    pub(super) static ANIMS: RefCell<HashMap<isize, DockAnim>> = RefCell::new(HashMap::new());
}

/// Registers or updates the resting `home` rect of secondary dock `hwnd` and returns where its window belongs now.
pub(super) unsafe fn sync_home(hwnd: HWND, home: [i32; 4], monitor_bottom: i32, visible: bool) -> (i32, i32) {
    let id = hwnd as isize;
    let shelf_on = crate::shelf::on();
    let (added, pos) = ANIMS.with_borrow_mut(|m| {
        if let Some(a) = m.get_mut(&id) {
            a.set_home(home, monitor_bottom);
            (false, a.pos(shelf_on && !a.fullscreen))
        } else {
            let a = DockAnim::new(home, monitor_bottom, visible);
            let pos = a.pos(shelf_on);
            m.insert(id, a);
            (true, pos)
        }
    });
    if added {
        liquid::tilt(hwnd, 0.0); // adopt into TILT so the first frame is cached for smooth folding
    }
    pos
}

/// Updates `home` after a content-driven width change (`dock::follow`) and returns the current animated `(x, y)`.
pub(super) fn update_home(hwnd: HWND, home: [i32; 4], monitor_bottom: i32) -> (i32, i32) {
    let shelf_on = crate::shelf::on();
    ANIMS.with_borrow_mut(|m| {
        let a = m.entry(hwnd as isize).or_insert_with(|| DockAnim::new(home, monitor_bottom, true));
        a.set_home(home, monitor_bottom);
        a.pos(shelf_on && !a.fullscreen)
    })
}

pub(super) fn home_rect(hwnd: HWND) -> Option<[i32; 4]> {
    ANIMS.with_borrow(|m| m.get(&(hwnd as isize)).map(|a| a.home))
}

pub(super) fn home_pos(hwnd: HWND) -> Option<(i32, i32)> {
    ANIMS.with_borrow(|m| m.get(&(hwnd as isize)).map(|a| (a.home[0], a.home[1])))
}

/// Marks `hwnd` as having presented at least one layered frame on screen.
pub(super) fn note_painted(hwnd: HWND) {
    ANIMS.with_borrow_mut(|m| {
        if let Some(a) = m.get_mut(&(hwnd as isize)) {
            a.painted_once = true;
        }
    });
}

/// True while secondary dock `hwnd` is mid-slide or mid-fold.
pub(crate) fn is_sliding(hwnd: HWND) -> bool {
    ANIMS.with_borrow(|m| m.get(&(hwnd as isize)).is_some_and(|a| a.slide.is_some()))
}

/// Drives secondary dock `hwnd` toward `show` (smoothly when animation effects are on, immediately when off).
pub(super) unsafe fn set_target(hwnd: HWND, monitor: [i32; 4], show: bool, fullscreen: bool) {
    let now = crate::now_ms();
    let is_visible = IsWindowVisible(hwnd) != 0;
    let motion = winrust_common::motion::enabled();
    let fallback = || dock::stands(hwnd);
    let (start, canceled, notch) = ANIMS.with_borrow_mut(|m| {
        let a = m.entry(hwnd as isize).or_insert_with(|| DockAnim::new(fallback(), monitor[3], is_visible));
        let (was_active, was_fullscreen) = (a.slide.is_some(), a.fullscreen);
        let start = a.set_target(show, fullscreen, is_visible, now, motion);
        (start, was_active && a.slide.is_none(), was_fullscreen != fullscreen)
    });
    if start {
        if motion {
            winrust_common::frames::next(hwnd, ANIM_TIMER);
        } else {
            step(hwnd);
        }
    } else if canceled {
        KillTimer(hwnd, ANIM_TIMER);
    }
    if notch {
        super::notch(hwnd); // a dock that is down already takes no step: its notch goes and comes back here
    }
}

/// Advances one animation frame for secondary dock `hwnd` in its own monitor's per-monitor DPI context.
pub(super) unsafe fn step(hwnd: HWND) {
    at_monitor(hwnd, || {
        let now = crate::now_ms();
        let is_visible = IsWindowVisible(hwnd) != 0;
        let shelf_on = crate::shelf::on();
        let motion = winrust_common::motion::enabled();
        let action = ANIMS.with_borrow_mut(|m| m.get_mut(&(hwnd as isize))?.step(now, is_visible, shelf_on, motion));
        let Some(act) = action else {
            KillTimer(hwnd, ANIM_TIMER);
            return;
        };
        liquid::tilt(hwnd, act.tilt);
        if act.show {
            ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        }
        if let Some((px, py)) = act.move_to {
            let z = if act.raise { 0 } else { SWP_NOZORDER };
            SetWindowPos(hwnd, HWND_TOPMOST, px, py, 0, 0, SWP_NOSIZE | SWP_NOACTIVATE | z);
        }
        if act.refresh {
            dock::refresh(hwnd);
        }
        if act.redraw_now {
            RedrawWindow(hwnd, null(), null_mut(), RDW_INVALIDATE | RDW_UPDATENOW);
        } else if act.invalidate {
            InvalidateRect(hwnd, null(), 0);
        }
        if act.finished {
            KillTimer(hwnd, ANIM_TIMER);
            if act.hide {
                ShowWindow(hwnd, SW_HIDE);
            }
        } else {
            winrust_common::frames::next(hwnd, ANIM_TIMER);
        }
        super::notch(hwnd); // it comes as the dock goes
    });
}

/// Stops any active animation and drops state for a closed or non-dock secondary bar.
pub(super) unsafe fn forget(hwnd: HWND) {
    KillTimer(hwnd, ANIM_TIMER);
    ANIMS.with_borrow_mut(|m| {
        m.remove(&(hwnd as isize));
    });
    crate::shelf::gone(hwnd as isize);
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOME: [i32; 4] = [1960, 1028, 2960, 1076];
    const MON_BOTTOM: i32 = 1080;

    #[test]
    fn slide_tracks_wall_clock_and_cubic_ease_out() {
        let mut a = DockAnim::new(HOME, MON_BOTTOM, false);
        assert!(a.set_target(true, false, false, 1000, true));
        // Re-triggering the same target mid-flight must not reset t0.
        assert!(!a.set_target(true, false, false, 1050, true));
        assert_eq!(a.slide.unwrap().t0, 1000);

        let mid = a.step(1100, false, false, true).unwrap();
        assert!((mid.p - 0.5).abs() < 0.001);
        assert_eq!(mid.tilt, 0.0);
        assert!(mid.show && mid.raise && mid.refresh);
        assert!(mid.redraw_now, "first reveal frame must force synchronous paint");
        assert!(!mid.finished && !mid.hide);
        // Cubic ease-out at p = 0.5: e = 0.875, remaining travel = 0.125 * 52 = 6 px.
        assert_eq!(mid.move_to, Some((1960, 1028 + 6)));

        a.painted_once = true;
        let end = a.step(1200, true, false, true).unwrap();
        assert_eq!(end.p, 1.0);
        assert_eq!(end.move_to, Some((1960, 1028)));
        assert!(!end.show && !end.refresh && !end.redraw_now);
        assert!(end.invalidate && end.finished && !end.hide);
        assert!(a.slide.is_none());
    }

    #[test]
    fn fold_mode_leans_in_place_and_fullscreen_falls_back_to_slide() {
        let mut a = DockAnim::new(HOME, MON_BOTTOM, true);
        assert!(a.set_target(false, false, true, 2000, true));
        let mid = a.step(2075, true, true, true).unwrap();
        assert!((mid.p - 0.5).abs() < 0.001);
        assert!((mid.tilt - 0.25).abs() < 0.001, "lie(0.5) = (1 - 0.5)^2 = 0.25");
        assert_eq!(mid.move_to, Some((1960, 1028)), "fold mode stays at resting home_y");
        assert!(!mid.raise && !mid.hide && !mid.finished);

        let end = a.step(2150, true, true, true).unwrap();
        assert_eq!(end.p, 0.0);
        assert_eq!(end.tilt, 1.0);
        assert!(end.hide && end.finished);

        // Fullscreen forces sliding off-screen rather than tilting in place, and never raises z-order.
        let mut fs = DockAnim::new(HOME, MON_BOTTOM, true);
        assert!(fs.set_target(false, true, true, 3000, true));
        let fs_mid = fs.step(3075, true, true, true).unwrap();
        assert_eq!(fs_mid.tilt, 0.0);
        assert_eq!(fs_mid.move_to, Some((1960, 1028 + 6)));
        assert!(!fs_mid.raise);
    }

    #[test]
    fn mid_hide_reversal_resumes_from_current_progress() {
        let mut a = DockAnim::new(HOME, MON_BOTTOM, true);
        assert!(a.set_target(false, false, true, 2000, true));
        let _ = a.step(2075, true, true, true).unwrap(); // p = 0.5

        // Cursor returns mid-hide: proportional remaining show duration is 0.5 * 200 = 100 ms.
        assert!(a.set_target(true, false, true, 2075, true));
        let rev_mid = a.step(2125, true, true, true).unwrap();
        assert!((rev_mid.p - 0.75).abs() < 0.001);
        assert!(!rev_mid.finished);
        let rev_end = a.step(2175, true, true, true).unwrap();
        assert_eq!(rev_end.p, 1.0);
        assert_eq!(rev_end.tilt, 0.0);
        assert!(rev_end.finished && !rev_end.hide);
    }

    #[test]
    fn first_frame_guard_retries_until_on_screen_paint_and_on_resize() {
        let mut a = DockAnim::new(HOME, MON_BOTTOM, false);
        assert!(a.set_target(true, false, false, 1000, true));

        // Tiny progress that keeps the sliding window at y == MON_BOTTOM (off-screen): no forced paint yet.
        let off = a.step(1001, false, false, true).unwrap();
        assert!(off.show && off.refresh);
        assert_eq!(off.move_to, Some((1960, 1079)));
        assert!(off.redraw_now, "1 px inside monitor triggers immediate first-frame paint");

        // If the OS skipped WM_PAINT (painted_once still false), the next on-screen frame retries redraw_now.
        let retry = a.step(1016, true, false, true).unwrap();
        assert!(retry.redraw_now);
        assert!(!retry.show && !retry.refresh);

        // Once painted, subsequent frames and subsequent reveals do not force synchronous RDW_UPDATENOW.
        a.painted_once = true;
        let steady = a.step(1200, true, false, true).unwrap();
        assert!(!steady.redraw_now && steady.invalidate && steady.finished);

        // Hide then reveal again: refreshes glass on reveal, no synchronous first-frame stall.
        assert!(a.set_target(false, false, true, 2000, true));
        let _ = a.step(2150, true, false, true).unwrap();
        assert!(a.set_target(true, false, false, 3000, true));
        let second = a.step(3020, false, false, true).unwrap();
        assert!(second.show && second.refresh && !second.redraw_now);

        // Resizing while hidden resets painted_once so the next reveal paints at the new size before leaning.
        let _ = a.step(3200, true, false, true).unwrap();
        assert!(a.set_target(false, false, true, 4000, true));
        let _ = a.step(4150, true, false, true).unwrap();
        a.set_home([1900, 1028, 3020, 1076], MON_BOTTOM);
        assert!(!a.painted_once);
        assert!(a.set_target(true, false, false, 5000, true));
        let resized = a.step(5020, false, true, true).unwrap();
        assert!(resized.show && resized.refresh && resized.redraw_now);
    }

    #[test]
    fn disabled_motion_snaps_in_one_step_without_tilt() {
        let mut a = DockAnim::new(HOME, MON_BOTTOM, false);
        assert!(a.set_target(true, false, false, 1000, false));
        let show = a.step(1000, false, true, false).unwrap();
        assert_eq!(show.p, 1.0);
        assert_eq!(show.tilt, 0.0);
        assert!(show.show && show.raise && show.refresh && show.redraw_now && show.finished && !show.hide);

        a.painted_once = true;
        assert!(a.set_target(false, false, true, 2000, false));
        let hide = a.step(2000, true, true, false).unwrap();
        assert_eq!(hide.p, 0.0);
        assert_eq!(hide.tilt, 0.0);
        assert!(hide.hide && hide.finished && !hide.show);
    }

    #[test]
    fn self_heals_if_window_visibility_drifts_while_settled() {
        let mut a = DockAnim::new(HOME, MON_BOTTOM, true);
        // External hide while settled at p = 1.0: requesting show restarts from p = 0.0.
        assert!(a.set_target(true, false, false, 1000, true));
        assert_eq!(a.p, 0.0);
        assert_eq!(a.slide.unwrap().target, 1.0);
    }
}
