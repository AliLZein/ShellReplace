//! Which columns of a table are shown, and in what order: hidden from the header's menu, moved by dragging a header.
//! A column keeps its index in `columns()` everywhere else (cells, sort keys, widths); only painting and hit-testing
//! go through this list. The first column (the name, with the icon and the tree) always stays first and shown.

/// (index in `columns()`, shown), left to right. A hidden column keeps its place for when it is shown again.
pub type Order = Vec<(usize, bool)>;

/// The saved order made whole for a page of `n` columns: unknown and repeated ones dropped, missing ones (added by a
/// newer version) appended as shown.
pub fn whole(saved: Option<&Order>, n: usize) -> Order {
    let mut out: Order = (n > 0).then_some((0, true)).into_iter().collect();
    for &(c, on) in saved.into_iter().flatten().chain((0..n).map(|c| (c, true)).collect::<Order>().iter()) {
        if c < n && !out.iter().any(|x| x.0 == c) {
            out.push((c, on));
        }
    }
    out
}

/// The shown columns, left to right.
pub fn shown(order: &Order) -> Vec<usize> {
    order.iter().filter(|x| x.1).map(|x| x.0).collect()
}

pub fn toggle(order: &mut Order, col: usize) {
    if let Some(x) = order.iter_mut().skip(1).find(|x| x.0 == col) {
        x.1 = !x.1;
    }
}

/// Moves the shown column number `from` to the gap `gap` (0 is left of the first shown column, their count is right of
/// the last one). Nothing goes left of the first column, and the first column does not move.
pub fn move_to(order: &mut Order, from: usize, gap: usize) {
    let vis = shown(order);
    let gap = gap.max(1);
    if from == 0 || from >= vis.len() || gap > vis.len() || gap == from || gap == from + 1 {
        return;
    }
    let at = |o: &Order, c: usize| o.iter().position(|x| x.0 == c).unwrap_or(0);
    let i = at(order, vis[from]);
    let col = order.remove(i);
    let to = if gap < vis.len() { at(order, vis[gap]) } else { at(order, vis[gap - 1]) + 1 };
    order.insert(to, col);
}

/// Where the shown column `from` lands when dropped at `x` (`xs`: the borders): over another header it takes that
/// header's place. None when it would stay.
pub fn drop_gap(xs: &[i32], from: usize, x: i32) -> Option<usize> {
    let n = xs.len().checked_sub(1).filter(|&n| from > 0 && from < n)?;
    let over = (0..n).rev().find(|&i| x >= xs[i]).unwrap_or(0);
    let gap = if over > from { over + 1 } else { over.max(1) };
    (gap != from).then_some(gap)
}

/// "0,2,-3,1": a hidden column has a minus.
pub fn render(order: &Order) -> String {
    order.iter().map(|(c, on)| format!("{}{c}", if *on { "" } else { "-" })).collect::<Vec<_>>().join(",")
}

pub fn parse(s: &str) -> Order {
    s.split(',').filter_map(|x| {
        let (on, c) = x.trim().strip_prefix('-').map_or((true, x.trim()), |c| (false, c));
        c.parse().ok().map(|c| (c, on))
    }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_order_is_made_whole() {
        assert_eq!(shown(&whole(None, 3)), [0, 1, 2]);
        // out of range and repeated ones go, the missing 1 comes at the end, the name returns to the front and is shown
        assert_eq!(whole(Some(&parse("3,-0,9,-2,3")), 4), [(0, true), (3, true), (2, false), (1, true)]);
        assert!(whole(Some(&parse("1,2")), 0).is_empty());
    }

    #[test]
    fn a_column_comes_back_to_its_place() {
        let mut o = whole(None, 4);
        toggle(&mut o, 2);
        assert_eq!(shown(&o), [0, 1, 3]);
        toggle(&mut o, 2);
        assert_eq!(shown(&o), [0, 1, 2, 3]);
        toggle(&mut o, 0); // the name cannot be hidden
        assert_eq!(shown(&o), [0, 1, 2, 3]);
    }

    #[test]
    fn columns_move_between_the_shown_ones() {
        let moved = |from, gap| {
            let mut o = whole(None, 5);
            toggle(&mut o, 2); // shown: 0 1 3 4
            move_to(&mut o, from, gap);
            assert_eq!(o.len(), 5);
            shown(&o)
        };
        assert_eq!(moved(3, 1), [0, 4, 1, 3]);
        assert_eq!(moved(1, 4), [0, 3, 4, 1]);
        assert_eq!(moved(1, 3), [0, 3, 1, 4]);
        assert_eq!(moved(3, 0), [0, 4, 1, 3], "nothing goes left of the name");
        for (from, gap) in [(0, 3), (2, 2), (2, 3), (9, 1), (1, 9)] {
            assert_eq!(moved(from, gap), [0, 1, 3, 4], "{from} -> {gap}");
        }
    }

    #[test]
    fn a_dropped_column_takes_the_place_of_the_header_under_it() {
        let xs = [0, 100, 200, 300, 400];
        assert_eq!([-50, 150, 199, 250, 301, 900].map(|x| drop_gap(&xs, 2, x)), [Some(1), Some(1), Some(1), None, Some(4), Some(4)]);
        assert_eq!([50, 150, 200].map(|x| drop_gap(&xs, 1, x)), [None, None, Some(3)]);
        assert_eq!([drop_gap(&xs, 0, 350), drop_gap(&xs, 4, 150), drop_gap(&[], 1, 0)], [None; 3]);
    }

    #[test]
    fn text_round_trip() {
        let o = vec![(0, true), (3, false), (1, true)];
        assert_eq!(render(&o), "0,-3,1");
        assert_eq!(parse("0,-3,1"), o);
        assert_eq!(parse("x,,-,2"), [(2, true)]);
    }
}
