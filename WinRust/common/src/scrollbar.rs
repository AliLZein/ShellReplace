//! The arithmetic of a scrollbar a window draws itself: where the thumb is, what a press on the strip does and where a
//! held thumb takes the view. The strip is in device px; the view may be scrolled in any unit (px, logical px, rows).

/// A strip and the view it scrolls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bar {
    pub top: i32, // the strip's top end, device px
    pub len: i32, // its length, device px
    pub page: i32, // what the view shows at once, in the view's unit
    pub max: i32, // the furthest the view scrolls, in the same unit
    pub min_thumb: i32, // device px
}

/// What a press on the strip does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    Grab(i32), // the thumb is held this far (px) below its top: pass it to `drag`
    Page(i32), // beside the thumb: the view goes here, a page towards the pointer
}

impl Bar {
    fn thumb_len(&self) -> i32 {
        let page = i64::from(self.page.max(1));
        let h = i64::from(self.len) * page / (page + i64::from(self.max));
        (h as i32).max(self.min_thumb)
    }

    /// The thumb's (top, bottom) with the view at `scroll`; None when everything fits or the strip is too short for one.
    pub fn thumb(&self, scroll: i32) -> Option<(i32, i32)> {
        if self.max <= 0 || self.len <= self.min_thumb {
            return None;
        }
        let h = self.thumb_len();
        let y = self.top + (i64::from(self.len - h) * i64::from(scroll.clamp(0, self.max)) / i64::from(self.max)) as i32;
        Some((y, y + h))
    }

    /// A press at height `y` with the view at `scroll`; None when there is nothing to scroll.
    pub fn press(&self, scroll: i32, y: i32) -> Option<Press> {
        let (top, bottom) = self.thumb(scroll)?;
        Some(if y >= top && y < bottom {
            Press::Grab(y - top)
        } else {
            let by = if y < top { -self.page.max(1) } else { self.page.max(1) };
            Press::Page(scroll.saturating_add(by).clamp(0, self.max))
        })
    }

    /// Where the view goes when the thumb, held `grab` px below its top, is taken to height `y`.
    pub fn drag(&self, grab: i32, y: i32) -> i32 {
        if self.thumb(0).is_none() {
            return 0;
        }
        let run = i64::from((self.len - self.thumb_len()).max(1));
        let at = i64::from(y) - i64::from(grab) - i64::from(self.top);
        ((at * i64::from(self.max) + run / 2).div_euclid(run)).clamp(0, i64::from(self.max)) as i32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const BAR: Bar = Bar { top: 100, len: 400, page: 400, max: 1200, min_thumb: 30 };

    #[test]
    fn the_thumb_runs_the_whole_strip() {
        assert_eq!(BAR.thumb(0), Some((100, 200))); // a quarter is in view
        assert_eq!(BAR.thumb(1200), Some((400, 500)));
        assert_eq!(BAR.thumb(9999), Some((400, 500)));
        assert_eq!(Bar { max: 1_000_000, ..BAR }.thumb(0), Some((100, 130))); // never too small to hit
    }

    #[test]
    fn nothing_to_scroll_has_no_thumb() {
        for bar in [Bar { max: 0, ..BAR }, Bar { len: 30, ..BAR }, Bar { len: -5, ..BAR }] {
            assert_eq!((bar.thumb(0), bar.press(0, 110), bar.drag(0, 300)), (None, None, 0));
        }
    }

    #[test]
    fn a_held_thumb_follows_the_pointer_to_both_ends() {
        assert_eq!(BAR.press(0, 120), Some(Press::Grab(20)));
        assert_eq!(BAR.drag(20, 120), 0); // a press alone moves nothing
        assert_eq!(BAR.drag(20, 270), 600);
        assert_eq!(BAR.drag(20, 5000), 1200);
        assert_eq!(BAR.drag(20, -5000), 0);
    }

    #[test]
    fn a_press_without_a_move_keeps_the_place() {
        for scroll in (0..=1200).step_by(4) {
            let (top, _) = BAR.thumb(scroll).unwrap();
            assert!((BAR.drag(7, top + 7) - scroll).abs() <= 4, "at {scroll}"); // within the pixel the thumb stands on
        }
    }

    #[test]
    fn a_press_beside_the_thumb_turns_a_page() {
        assert_eq!(BAR.press(0, 450), Some(Press::Page(400)));
        assert_eq!(BAR.press(1000, 499), Some(Press::Page(1200)));
        assert_eq!(BAR.press(300, 101), Some(Press::Page(0)));
    }

    #[test]
    fn a_list_scrolled_by_rows_reaches_its_last_row() {
        let rows = Bar { page: 8, max: 5, ..BAR };
        assert_eq!((rows.drag(0, 100), rows.drag(0, 500)), (0, 5));
        assert_eq!(rows.press(1, 499), Some(Press::Page(5)));
    }
}
