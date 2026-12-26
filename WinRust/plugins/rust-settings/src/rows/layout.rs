//! Row heights and where a row sits: the right-click menu's expanded detail lines are shorter and indented.

use crate::*;

/// The height (logical px) of a row: an expanded detail line is shorter than a normal row.
pub(crate) fn row_height(row: &Row) -> i32 {
    match row {
        Row::Detail(_) => DETAIL_H,
        _ => ROW_H,
    }
}

/// The top (logical px, from the top of the rows) of each row; the last value is the total height.
pub(crate) fn row_tops(rows: &[Row]) -> Vec<i32> {
    let mut tops = Vec::with_capacity(rows.len() + 1);
    let mut y = 0;
    tops.push(0);
    for r in rows {
        y += row_height(r);
        tops.push(y);
    }
    tops
}

/// The top (logical px) of row `i`; the total height when `i` is past the last row.
pub(crate) fn row_top(rows: &[Row], i: usize) -> i32 {
    rows.iter().take(i).map(row_height).sum()
}

/// The row under `y` (device px), scrolled by `scroll` (device px), when the rows start at `top` (device px).
pub(crate) fn row_at(rows: &[Row], y: i32, top: i32, scroll: i32, p: &dyn Fn(i32) -> i32) -> Option<usize> {
    if y < top {
        return None;
    }
    let y = y + scroll - top;
    let i = row_tops(rows).partition_point(|&t| p(t) <= y).checked_sub(1)?;
    (i < rows.len()).then_some(i)
}

/// The most the rows of a page can be scrolled (logical px) in a client area `ch` px high (logical px).
pub(crate) fn max_scroll(rows: &[Row], ch: i32) -> i32 {
    let total: i32 = rows.iter().map(row_height).sum();
    (ROWS_TOP + total + 24 - ch).max(0)
}

/// The scroll (logical px) that shows the expanded right-click menu entry and its detail lines in a page `ch` high.
pub(crate) fn reveal_open_menu(rows: &[Row], scroll: i32, ch: i32) -> i32 {
    let Some(start) = rows.iter().position(|r| matches!(r, Row::Menu(e) if menu::is_open(&e.clsid))) else { return scroll };
    let mut end = start + 1;
    while matches!(rows.get(end), Some(Row::Detail(_))) {
        end += 1;
    }
    let (top, bottom) = (row_top(rows, start), row_top(rows, end));
    let view = (ch - ROWS_TOP).max(0);
    let mut s = scroll;
    if bottom + 12 > s + view {
        s = bottom + 12 - view; // bring the bottom of the details into view when they run past it
    }
    if top < s {
        s = top; // longer than the view: show the entry from its top
    }
    s.clamp(0, max_scroll(rows, ch))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows() -> Vec<Row> {
        let d = |s: &str| Row::Detail(menu::Detail::Info(s.into(), String::new()));
        vec![Row::Header("H".into()), d("a"), d("b"), Row::Info("x".into(), String::new())]
    }

    #[test]
    fn detail_rows_are_shorter_and_hit_by_their_own_height() {
        let rows = rows();
        assert_eq!(row_height(&rows[0]), ROW_H);
        assert_eq!(row_height(&rows[1]), DETAIL_H);
        assert_eq!(row_tops(&rows), [0, ROW_H, ROW_H + DETAIL_H, ROW_H + 2 * DETAIL_H, 2 * ROW_H + 2 * DETAIL_H]);
        let p = |v: i32| v;
        assert_eq!(row_at(&rows, ROW_H - 1, 0, 0, &p), Some(0));
        assert_eq!(row_at(&rows, ROW_H, 0, 0, &p), Some(1));
        assert_eq!(row_at(&rows, ROW_H + 2 * DETAIL_H, 0, 0, &p), Some(3));
        assert_eq!(row_at(&rows, 2 * ROW_H + 2 * DETAIL_H, 0, 0, &p), None);
        assert_eq!(row_at(&rows, 0, ROW_H, 0, &p), None);
    }

    #[test]
    fn max_scroll_counts_the_shorter_detail_rows() {
        let rows = rows();
        assert!(max_scroll(&rows, 620) == 0);
        assert_eq!(max_scroll(&rows, 100), ROWS_TOP + 2 * ROW_H + 2 * DETAIL_H + 24 - 100);
    }

    #[test]
    fn opening_an_entry_scrolls_its_details_into_view() {
        let entry = |i: usize| Row::Menu(menu::Entry {
            name: format!("m{i}"),
            subtitle: String::new(),
            clsid: format!("{{{i:08X}-0000-0000-0000-000000000000}}"),
            on: true,
            details: vec![],
        });
        let mut rows: Vec<Row> = (0..30).map(entry).collect();
        let clsid = match &rows[20] { Row::Menu(e) => e.clsid.clone(), _ => unreachable!() };
        rows.insert(21, Row::Detail(menu::Detail::Info("x".into(), String::new())));
        rows.insert(22, Row::Detail(menu::Detail::Info("y".into(), String::new())));
        menu::toggle_open(&clsid);
        // entry 20 and its details end 1172 px down; a 620 px window shows 514 px of rows, so it scrolls by 658
        assert_eq!(reveal_open_menu(&rows, 0, 620), 658);
        assert_eq!(reveal_open_menu(&rows, 900, 620), 900, "already fully in view");
        assert_eq!(reveal_open_menu(&rows, 1200, 620), 1040, "the entry itself came closer, its top comes back");
        menu::toggle_open(&clsid);
    }
}
