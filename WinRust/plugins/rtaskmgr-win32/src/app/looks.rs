//! What the parts of a table look like. A refresh asks Windows to paint only those that look different now: drawing the text
//! of every cell is most of what the task manager itself uses, and from one second to the next nearly all of them stay.
use super::*;
use std::hash::{DefaultHasher, Hash, Hasher};
use winapi::shared::windef::HWND;

/// Where a part is, and a number for everything it is drawn from.
pub type Look = (R, u64);

/// The rows on screen: the first one, and the one after the last.
pub fn rows_shown(ui: &Ui, area: R, row_h: i32) -> std::ops::Range<usize> {
    let first = (ui.scroll / row_h as f64).floor().max(0.0) as usize;
    let last = ((ui.scroll + area.h() as f64) / row_h as f64).ceil() as usize + 1;
    first.min(ui.rows.len())..last.min(ui.rows.len())
}

fn number(x: impl Hash) -> u64 {
    let mut h = DefaultHasher::new();
    x.hash(&mut h);
    h.finish()
}

/// The language and the style. A program that missed the message about a change finds out by itself, at any moment (an
/// elevated one always misses it); then everything is painted.
pub type Dress = (winrust_common::Lang, winrust_common::style::Style);

/// The parts of the page with a table. None: it is painted as a whole.
pub fn looks(ui: &Ui, d: &Data, scale: f64) -> Option<Vec<Look>> {
    let lay = ui.lay.as_ref().filter(|_| ui.has_table() && !ui.rows.is_empty())?;
    let th = &ui.th;
    let (cols, xs, area) = (columns(ui.page), &lay.col_x, lay.rows_area);
    let row_h = (crate::draw::ROW_H * scale).round() as i32;
    let picked = ui.sel.as_deref().and_then(|k| ui.rows.iter().find(|r| r.key == k));
    // a service that starts or stops changes which of its buttons can be pressed
    let buttons: Vec<bool> = lay.buttons.iter().map(|b| mouse::enabled(ui, d, b.1)).collect();
    // where the rows are, then the buttons above them
    let mut out = vec![(lay.body, number((ui.rows.len(), ui.scroll.to_bits()))), (lay.band, number((buttons, picked.is_some_and(crate::restart::offered))))];
    for (i, m) in lay.cols.iter().enumerate().filter_map(|(i, &c)| Some((i, cols[c].metric?))) {
        let look = (heat(th, crate::draw::agg_value(d, m), 100.0).c(), crate::draw::agg_text(d, m));
        out.push((R::new(xs[i], lay.header.t, xs[i + 1], lay.header.b), number(look)));
    }
    for i in rows_shown(ui, area, row_h) {
        let (row, y) = (&ui.rows[i], area.t + i as i32 * row_h - ui.scroll as i32);
        if row.header {
            out.push((R::new(area.l, y, area.r, y + row_h), number(&row.cells)));
            continue;
        }
        let base = (ui.sel.as_deref() == Some(row.key.as_str()), matches!(ui.hit, Hit::Row(j) | Hit::Chevron(j) if j == i), row.sev);
        for (n, &c) in lay.cols.iter().enumerate() {
            let hot = row.heat.get(c).copied().flatten().map(|(v, scale)| (heat(th, v, scale).c(), v < 0.05));
            // none, not there yet, or this one
            let icon = row.icon_path.as_deref().filter(|_| c == 0).map(|p| d.res.get(p).map_or(0, |r| r.icon));
            let look = (base, hot, row.cells.get(c), (row.depth, row.expandable, row.expanded, icon));
            out.push((R::new(xs[n], y, xs[n + 1], y + row_h), number(look)));
        }
    }
    Some(out)
}

/// The parts to paint again. None: they are not where they were.
fn changed(was: &[Look], now: &[Look]) -> Option<Vec<R>> {
    let same_places = was.len() == now.len() && was.iter().zip(now).all(|(a, b)| a.0 == b.0);
    same_places.then(|| was.iter().zip(now).filter(|(a, b)| a.1 != b.1).map(|(_, b)| b.0).collect())
}

impl App {
    /// After a refresh: only what looks different is painted.
    pub(super) fn invalidate_changed(&self) {
        let dress = Some((winrust_common::lang(), winrust_common::style::style()));
        if self.dress.replace(dress) != dress {
            return self.invalidate();
        }
        let now = looks(&self.ui.borrow(), &self.data.borrow(), self.scale);
        let (Some(parts), Some(h)) = (now.and_then(|n| changed(&self.painted.borrow(), &n)), self.win.handle.hwnd()) else { return self.invalidate() };
        for r in parts {
            unsafe { InvalidateRect(h as HWND, &r.rc(), 0) };
        }
    }

    /// Keeps what has just been painted. A part that was not reached keeps what it showed before.
    pub(super) fn keep_looks(&self, g: &G, ui: &Ui, d: &Data) {
        let mut was = self.painted.borrow_mut();
        let now = looks(ui, d, self.scale).unwrap_or_default();
        *was = now.into_iter().enumerate().map(|(i, (r, look))| {
            let before = || was.get(i).filter(|w| w.0 == r).map_or(!look, |w| w.1);
            (r, if g.shown(r) { look } else { before() })
        }).collect();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_looks_different_is_painted() {
        let r = |i| R::new(0, i, 10, i + 1);
        let was = [(r(0), 1), (r(1), 2), (r(2), 3)];
        assert!(changed(&was, &was).is_some_and(|c| c.is_empty()));
        assert!(changed(&was, &[(r(0), 1), (r(1), 9), (r(2), 3)]).is_some_and(|c| c == [r(1)]));
        assert!(changed(&was, &was[..2]).is_none(), "a row less");
        assert!(changed(&was, &[(r(0), 1), (r(1), 2), (r(5), 3)]).is_none(), "another place");
    }
}
