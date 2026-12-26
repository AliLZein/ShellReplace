//! The row picked with the keyboard: moving it, keeping it in view, finding it in the window.
use crate::state::*;
use winrust_common::shortcuts::Action;

/// Picks the row `by` rows away from the picked one (`i32::MIN` and `i32::MAX`: the first and the last), or the first row in
/// view when none is picked, and scrolls it into the list, `page` tall. The first row brings the header above it.
pub(crate) fn pick_row(a: &mut App, by: i32, page: i32) {
    let (mut rows, mut y) = (vec![], 0);
    for it in visible_items(a) {
        if let Item::Action(act) = it {
            rows.push((act, y));
        }
        y += item_height(&it);
    }
    let Some(last) = rows.len().checked_sub(1) else { return };
    let to = match rows.iter().position(|r| Some(r.0) == a.row) {
        Some(i) => i.saturating_add_signed(by as isize).min(last),
        None if by == i32::MIN => 0,
        None if by == i32::MAX => last,
        None => rows.iter().position(|r| r.1 >= a.scroll).unwrap_or(last),
    };
    let (act, top) = rows[to];
    a.row = Some(act);
    let highest = if to == 0 { 0 } else { top };
    a.scroll = a.scroll.clamp((top + ROW_H - page).min(highest), highest);
}

/// The top of `act`'s row in the window. None: it is not listed.
pub(crate) fn row_top(a: &App, act: Action) -> Option<i32> {
    let mut y = HEAD_H + 8 - a.scroll;
    visible_items(a).iter().find_map(|it| {
        let top = y;
        y += item_height(it);
        matches!(it, Item::Action(x) if *x == act).then_some(top)
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use winrust_common::shortcuts::{self as sc, TOOLS};

    #[test]
    fn the_keyboard_walks_over_the_headers_and_keeps_the_row_in_view() {
        let mut a = App { installed: [true; TOOLS.len()], ..App::default() };
        let page = 3 * ROW_H;
        let count = sc::ALL.len();
        pick_row(&mut a, 1, page);
        let first = a.row.unwrap();
        assert_eq!((a.scroll, row_top(&a, first)), (0, Some(HEAD_H + 8 + GROUP_H)), "the first press picks the first row");
        let mut seen = vec![first];
        for _ in 1..count {
            pick_row(&mut a, 1, page);
            let top = row_top(&a, a.row.unwrap()).unwrap() - HEAD_H - 8;
            assert!(top >= 0 && top + ROW_H <= page, "{top}");
            seen.push(a.row.unwrap());
        }
        seen.dedup();
        assert_eq!(seen.len(), count, "each row once");
        pick_row(&mut a, 1, page);
        assert_eq!(a.row, seen.last().copied(), "it stops at the end");
        pick_row(&mut a, i32::MIN, page);
        assert_eq!((a.row, a.scroll), (Some(first), 0));

        a.row = None;
        a.scroll = GROUP_H + ROW_H; // the wheel went one row down
        pick_row(&mut a, -1, page);
        assert_eq!((a.row, a.scroll), (Some(seen[1]), GROUP_H + ROW_H), "the first row in view");
        a.query = "no such shortcut".into();
        pick_row(&mut a, 1, page);
        assert!(row_top(&a, seen[1]).is_none());
    }
}
