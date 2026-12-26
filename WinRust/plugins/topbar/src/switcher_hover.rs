//! topbar: when the pointer may take the Alt+Tab selection.
//!
//! Entering a card only arms it: the selection changes after the pointer has rested on it
//! for `HOVER_DWELL_MS`. A keyboard step disarms it, and the card has to be left before it
//! can arm again; a card that was already under a still pointer when the grid opened was
//! never entered, so nudging the mouse there does not pick it (#2322).

use super::*;

/// The Alt+Tab window timer that completes a hover pick (SW_CLIP_TIMER is 9).
pub(super) const SW_HOVER_TIMER: usize = 10;
/// How long the pointer rests on a newly entered card before it takes the selection.
pub(super) const HOVER_DWELL_MS: u64 = 200;

/// What a mouse move means for the pointer pick.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Move {
    /// Same card (or gap) as before: a running dwell is not restarted.
    Same,
    /// Entered a card: start its dwell.
    Armed,
    /// Left the armed card for a gap: the dwell is over.
    Cleared,
}

/// The pointer's path through the grid. `seen` is the card it was last on (also the card
/// that sat under it when the grid was laid out); `armed` is the card waiting for its dwell.
#[derive(Default)]
pub(super) struct AltHover {
    seen: Option<usize>,
    armed: Option<usize>,
    since: u64,
}

impl AltHover {
    /// The grid was laid out again at this pointer card. That card has not been entered:
    /// the pointer has to leave it and enter a card before hover can pick anything.
    pub(super) fn reset(&mut self, under: Option<usize>) {
        self.seen = under;
        self.armed = None;
        self.since = 0;
    }

    pub(super) fn moved(&mut self, hit: Option<usize>, now: u64) -> Move {
        if hit == self.seen { return Move::Same; }
        self.seen = hit;
        self.armed = hit;
        self.since = now;
        if hit.is_some() { Move::Armed } else { Move::Cleared }
    }

    /// The keyboard moved the selection: a waiting hover must lose, and staying on the same
    /// card must not arm it again. Only leaving the card and entering one can arm anew.
    pub(super) fn cancel(&mut self) { self.armed = None; }

    /// The pointer left the grid window.
    pub(super) fn left(&mut self) { self.seen = None; self.armed = None; }

    /// The dwell timer fired at `now`: the card to pick once the delay has passed. An
    /// early (already posted before the timer was restarted) tick leaves the dwell armed.
    pub(super) fn due(&mut self, now: u64) -> Option<usize> {
        let k = self.armed?;
        if now.saturating_sub(self.since) < HOVER_DWELL_MS { return None; }
        self.armed = None;
        Some(k)
    }
}

thread_local! {
    static ALT_HOVER: RefCell<AltHover> = RefCell::new(AltHover::default());
}

/// Called when the grid is laid out: `under` is the card at the pointer (if any).
pub(super) unsafe fn reset(sw: HWND, under: Option<usize>) {
    ALT_HOVER.with_borrow_mut(|h| h.reset(under));
    KillTimer(sw, SW_HOVER_TIMER);
}

/// A WM_MOUSEMOVE hit. With hover picking on, entering a card starts its dwell timer.
/// Never changes the selection itself.
pub(super) unsafe fn moved(sw: HWND, hit: Option<usize>, enabled: bool) {
    let ev = ALT_HOVER.with_borrow_mut(|h| h.moved(hit, now_ms()));
    match ev {
        Move::Same => {}
        Move::Cleared => { KillTimer(sw, SW_HOVER_TIMER); }
        Move::Armed if enabled => { SetTimer(sw, SW_HOVER_TIMER, HOVER_DWELL_MS as u32, None); }
        Move::Armed => {
            // Hover picking is off: keep `seen` (so a later move behaves) but never arm a pick.
            ALT_HOVER.with_borrow_mut(|h| h.cancel());
            KillTimer(sw, SW_HOVER_TIMER);
        }
    }
}

/// A keyboard step on an open switcher: drop the waiting hover, if any.
pub(super) unsafe fn cancel(sw: HWND) {
    ALT_HOVER.with_borrow_mut(|h| h.cancel());
    KillTimer(sw, SW_HOVER_TIMER);
}

/// WM_MOUSELEAVE: the pointer is no longer on any card.
pub(super) unsafe fn left(sw: HWND) {
    ALT_HOVER.with_borrow_mut(|h| h.left());
    KillTimer(sw, SW_HOVER_TIMER);
}

/// The hover timer fired: pick the armed card once its dwell is over.
pub(super) unsafe fn fired(sw: HWND) {
    let Some(k) = ALT_HOVER.with_borrow_mut(|h| h.due(now_ms())) else { return; };
    KillTimer(sw, SW_HOVER_TIMER);
    let old = SW.with_borrow_mut(|(_, i)| std::mem::replace(i, k));
    if old != k {
        invalidate_sw_cards(sw, &[Some(old), Some(k)]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_card_already_under_the_pointer_is_not_armed_by_moving_inside_it() {
        let mut h = AltHover::default();
        h.reset(Some(0));
        assert_eq!(h.moved(Some(0), 100), Move::Same);
        assert_eq!(h.due(1000), None);
        assert_eq!(h.moved(None, 1100), Move::Cleared);
        assert_eq!(h.moved(Some(0), 1200), Move::Armed);
    }

    #[test]
    fn entering_a_card_needs_the_whole_dwell_before_it_can_be_picked() {
        let mut h = AltHover::default();
        h.reset(None);
        assert_eq!(h.moved(Some(1), 1000), Move::Armed);
        assert_eq!(h.due(1000 + HOVER_DWELL_MS - 1), None);
        assert_eq!(h.due(1000 + HOVER_DWELL_MS), Some(1));
        assert_eq!(h.due(1000 + HOVER_DWELL_MS + 1), None);
    }

    #[test]
    fn moving_inside_the_same_card_does_not_restart_the_dwell() {
        let mut h = AltHover::default();
        h.reset(None);
        assert_eq!(h.moved(Some(1), 0), Move::Armed);
        assert_eq!(h.moved(Some(1), 150), Move::Same);
        assert_eq!(h.due(HOVER_DWELL_MS), Some(1));
    }

    #[test]
    fn moving_to_another_card_restarts_the_dwell_for_that_card() {
        let mut h = AltHover::default();
        h.reset(None);
        assert_eq!(h.moved(Some(1), 0), Move::Armed);
        assert_eq!(h.moved(Some(2), 100), Move::Armed);
        assert_eq!(h.due(100 + HOVER_DWELL_MS - 1), None);
        assert_eq!(h.due(100 + HOVER_DWELL_MS), Some(2));
    }

    #[test]
    fn a_gap_clears_the_armed_card_and_does_not_pick() {
        let mut h = AltHover::default();
        h.reset(None);
        assert_eq!(h.moved(Some(1), 0), Move::Armed);
        assert_eq!(h.moved(None, 100), Move::Cleared);
        assert_eq!(h.due(10_000), None);
        assert_eq!(h.moved(None, 10_100), Move::Same);
        assert_eq!(h.moved(Some(1), 10_200), Move::Armed);
        assert_eq!(h.due(10_200 + HOVER_DWELL_MS), Some(1));
    }

    #[test]
    fn a_keyboard_step_cancels_the_wait_and_the_same_card_cannot_rearm() {
        let mut h = AltHover::default();
        h.reset(None);
        assert_eq!(h.moved(Some(1), 0), Move::Armed);
        h.cancel();
        assert_eq!(h.due(HOVER_DWELL_MS), None);
        assert_eq!(h.moved(Some(1), HOVER_DWELL_MS + 10), Move::Same);
        assert_eq!(h.due(HOVER_DWELL_MS * 2), None);
        assert_eq!(h.moved(Some(2), HOVER_DWELL_MS * 2 + 10), Move::Armed);
        assert_eq!(h.due(HOVER_DWELL_MS * 3 + 10), Some(2));
    }

    #[test]
    fn leaving_the_grid_forgets_the_card_so_reentry_arms_again() {
        let mut h = AltHover::default();
        h.reset(Some(0));
        h.left();
        assert_eq!(h.moved(Some(0), 50), Move::Armed);
        assert_eq!(h.due(50 + HOVER_DWELL_MS), Some(0));
    }
}
