//! Where the parts of the batch rename window are, and which lines of its preview are in view.
use crate::*;

pub(super) const ROW: i32 = 20; // a line of the preview

pub(super) struct Lay { pub modes: [RECT; 2], pub pills: [RECT; 2], pub preview: RECT, pub problem: RECT, pub cancel: RECT, pub rename: RECT }

impl Lay {
    /// How many lines the preview has room for.
    pub fn lines(&self) -> usize { ((self.preview.bottom - self.preview.top) / ui::sc(ROW)) as usize }
}

/// The lines of the preview: the first one and their number. When not all `total` fit, the last line is for "and N more".
pub(super) fn in_view(total: usize, lines: usize, first: usize) -> (usize, usize) {
    if total <= lines { return (0, total); }
    let shown = lines.saturating_sub(1);
    (first.min(total - shown), shown)
}

pub(super) fn lay(w: i32, h: i32, replace: bool) -> Lay {
    let (pad, gap) = (ui::sc(24), ui::sc(8));
    let r = |left, top, right, bottom| RECT { left, top, right, bottom };
    let mid = w / 2;
    let modes = [r(pad, ui::sc(18), mid - gap / 2, ui::sc(50)), r(mid + gap / 2, ui::sc(18), w - pad, ui::sc(50))];
    let pills = [r(pad, ui::sc(84), w - pad, ui::sc(116)), r(pad, ui::sc(146), w - pad, ui::sc(178))];
    let (bw, bottom) = (ui::sc(120), h - ui::sc(20));
    let rename = r(w - pad - bw, bottom - ui::sc(32), w - pad, bottom);
    let cancel = r(rename.left - gap - bw, rename.top, rename.left - gap, bottom);
    let problem = r(pad, rename.top - ui::sc(30), w - pad, rename.top - ui::sc(8));
    let preview = r(pad, pills[usize::from(replace)].bottom + ui::sc(12), w - pad, problem.top - ui::sc(4));
    Lay { modes, pills, preview, problem, cancel, rename }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_preview_reaches_every_name() {
        use super::in_view;
        assert_eq!(in_view(5, 9, 3), (0, 5)); // all of them fit
        assert_eq!(in_view(9, 9, 0), (0, 9));
        assert_eq!(in_view(10, 9, 0), (0, 8)); // "and 2 more"
        assert_eq!(in_view(10, 9, 1), (1, 8));
        assert_eq!(in_view(10, 9, 7), (2, 8)); // the last name, nothing below it
        assert_eq!(in_view(3, 0, 1), (1, 0)); // no room at all
    }
}
