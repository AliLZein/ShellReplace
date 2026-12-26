//! Where the tiled windows go: pure geometry, no Windows calls. A rectangle is [left, top, right, bottom].

pub(crate) type Rect = [i32; 4];

#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub(crate) enum Mode {
    /// The first window takes one side; the rest is halved again and again, cut across the longer side.
    #[default]
    Dwindle,
    /// One big window, the rest stacked beside it (below it on a portrait screen).
    Master,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Dir { Left, Right, Up, Down }

/// The two parts of `r` with `gap` between them, the first taking `part` of `of` shares of the room. `side_by_side` cuts along x.
fn cut(r: Rect, side_by_side: bool, (part, of): (i32, i32), gap: i32) -> (Rect, Rect) {
    let [l, t, rr, b] = r;
    let (from, to) = if side_by_side { (l, rr) } else { (t, b) };
    let end = from + ((to - from - gap) * part / of).max(1);
    let next = (end + gap).min(to - 1);
    if side_by_side { ([l, t, end, b], [next, t, rr, b]) } else { ([l, t, rr, end], [l, next, rr, b]) }
}

fn inset(r: Rect, gap: i32) -> Rect {
    [r[0] + gap, r[1] + gap, r[2] - gap, r[3] - gap]
}

fn wide(r: Rect) -> bool {
    r[2] - r[0] >= r[3] - r[1]
}

/// One rectangle inside `area` for each entry of `min` (the smallest width and height that window takes, zeros when
/// unknown), `gap` pixels from its edges and from each other. `ratio` is the first window's share in percent. A split
/// moves to make room for a minimum when both sides can still have theirs.
pub(crate) fn tile(mode: Mode, area: Rect, min: &[[i32; 2]], gap: i32, ratio: i32, shares: &Shares, cuts: &mut Vec<Cut>) -> Vec<Rect> {
    let (n, rest) = (min.len(), inset(area, gap));
    let mut out = Vec::with_capacity(n);
    if n < 2 {
        out.extend((n == 1).then_some(rest));
        return out;
    }
    let beside = wide(rest);
    let (first_plan, others_plan) = cut(rest, beside, (ratio, 100), gap);
    let axis = if beside { 0 } else { 1 };
    let others_need = match mode {
        Mode::Dwindle => need(others_plan, &min[1..], gap),
        Mode::Master => min[1..].iter().fold([0, 0], |a, m| [a[0].max(m[0]), a[1].max(m[1])]),
    };
    let (first, others) = make_room(rest, beside, (first_plan, others_plan), [min[0][axis], others_need[axis]], gap);
    cuts.push(Cut::new(0, rest, first, axis, gap));
    out.push(first);
    let mut node = 1;
    match mode {
        Mode::Dwindle => halve(others_plan, others, &min[1..], gap, shares, &mut node, cuts, &mut out),
        Mode::Master => {
            let mut stack = others;
            for left in (2..n).rev() {
                let (a, b) = cut(stack, !beside, share(shares, node, (1, left as i32)), gap);
                cuts.push(Cut::new(node, stack, a, if beside { 1 } else { 0 }, gap));
                node += 1;
                out.push(a);
                stack = b;
            }
            out.push(stack);
        }
    }
    out
}

/// The planned cut of `r`, its edge moved so that each side gets the length it needs, as far as both can.
fn make_room(r: Rect, side_by_side: bool, plan: (Rect, Rect), [a, b]: [i32; 2], gap: i32) -> (Rect, Rect) {
    let axis = if side_by_side { 0 } else { 1 };
    let (lo, hi) = (r[axis], r[axis + 2]);
    let room = hi - lo - gap;
    let planned = plan.0[axis + 2] - plan.0[axis];
    // where the planned lengths stand for the two, keep the plan; otherwise move the edge just far enough
    let len = if a + b > room {
        (room as i64 * a as i64 / (a + b).max(1) as i64) as i32
    } else {
        planned.max(a).min(room - b)
    };
    let len = len.clamp(1, room.max(1));
    cut(r, side_by_side, (len, room.max(1)), gap)
}

/// The smallest size a group laid out in `plan` can take.
fn need(plan: Rect, min: &[[i32; 2]], gap: i32) -> [i32; 2] {
    if min.len() < 2 {
        return min.first().copied().unwrap_or([0, 0]);
    }
    let beside = wide(plan);
    let (pa, pb) = cut(plan, beside, (1, 2), gap);
    let half = min.len() / 2;
    let (a, b) = (need(pa, &min[..half], gap), need(pb, &min[half..], gap));
    if beside { [a[0] + gap + b[0], a[1].max(b[1])] } else { [a[0].max(b[0]), a[1] + gap + b[1]] }
}

/// Places the windows of `min` in `real`, shared evenly between its halves: many windows make a grid, not ever thinner
/// slivers. `plan` is where they would be with no minimums, and decides which way each cut goes.
#[allow(clippy::too_many_arguments)]
fn halve(plan: Rect, real: Rect, min: &[[i32; 2]], gap: i32, shares: &Shares, node: &mut usize, cuts: &mut Vec<Cut>, out: &mut Vec<Rect>) {
    if min.len() < 2 {
        out.push(real);
        return;
    }
    let beside = wide(plan);
    let axis = if beside { 0 } else { 1 };
    let (pa, pb) = cut(plan, beside, (1, 2), gap);
    let half = min.len() / 2;
    let needs = [need(pa, &min[..half], gap)[axis], need(pb, &min[half..], gap)[axis]];
    let (a, b) = make_room(real, beside, cut(real, beside, share(shares, *node, (1, 2)), gap), needs, gap);
    cuts.push(Cut::new(*node, real, a, axis, gap));
    *node += 1;
    halve(pa, a, &min[..half], gap, shares, node, cuts, out);
    halve(pb, b, &min[half..], gap, shares, node, cuts, out);
}

/// The main split stays near the middle: a narrower side holds hardly any program.
pub(crate) const RATIO: (i32, i32) = (35, 65);

/// Did a window sent to `to` take the place but stay bigger than it? Then the program has a minimum size. `now` is its
/// frame; a move not carried out yet (a slow program) does not count.
pub(crate) fn refused(to: Rect, now: Rect) -> bool {
    let at = (now[0] - to[0]).abs() <= 24 && (now[1] - to[1]).abs() <= 24;
    at && (now[2] - now[0] > to[2] - to[0] + 24 || now[3] - now[1] > to[3] - to[1] + 24)
}

/// Is the tile big enough for a window that will not be smaller than `min`?
pub(crate) fn holds(tile: Rect, [w, h]: [i32; 2]) -> bool {
    tile[2] - tile[0] + 24 >= w && tile[3] - tile[1] + 24 >= h
}

/// The share in percent of each split's first side that was set by dragging, by the split's number; 0 = as planned.
/// Split 0 is the main one and lives in `ratio`.
pub(crate) type Shares = [u8; 16];

fn share(shares: &Shares, node: usize, planned: (i32, i32)) -> (i32, i32) {
    match shares.get(node) {
        Some(&p) if p > 0 => (p as i32, 100),
        _ => planned,
    }
}

/// A split as laid out: what a dragged tile edge is matched against.
pub(crate) struct Cut {
    node: usize,
    area: Rect,
    axis: usize,
    /// Where the first side ends.
    edge: i32,
    gap: i32,
}

impl Cut {
    fn new(node: usize, area: Rect, first: Rect, axis: usize, gap: i32) -> Self {
        Cut { node, area, axis, edge: first[axis + 2], gap }
    }
}

/// The splits a tile moved when it was resized by hand from `was` to `now`: each with its new share in percent.
pub(crate) fn resized(cuts: &[Cut], was: Rect, now: Rect) -> Vec<(usize, i32)> {
    let mut out = Vec::new();
    for c in cuts {
        let i = c.axis;
        let inside = was[0] >= c.area[0] && was[1] >= c.area[1] && was[2] <= c.area[2] && was[3] <= c.area[3];
        let end = if inside && was[i + 2] == c.edge && now[i + 2] != was[i + 2] {
            now[i + 2]
        } else if inside && was[i] == c.edge + c.gap && now[i] != was[i] {
            now[i] - c.gap
        } else {
            continue;
        };
        let (lo, room) = (c.area[i], c.area[i + 2] - c.area[i] - c.gap);
        let (min, max) = if c.node == 0 { RATIO } else { (15, 85) };
        if room > 0 {
            // rounded, so that asking for the same place again gives the same number
            out.push((c.node, (((end - lo) * 100 + room / 2) / room).clamp(min, max)));
        }
    }
    out
}

/// The window to go to from `rects[from]`: the nearest one lying that way, those in the same row or column first.
pub(crate) fn neighbor(rects: &[Rect], from: usize, dir: Dir) -> Option<usize> {
    let centre = |r: &Rect| ((r[0] + r[2]) / 2, (r[1] + r[3]) / 2);
    let a = rects.get(from)?;
    let (x, y) = centre(a);
    rects.iter().enumerate().filter_map(|(i, r)| {
        let (cx, cy) = centre(r);
        let (ahead, aside) = match dir {
            Dir::Left => (x - cx, (y - cy).abs()),
            Dir::Right => (cx - x, (y - cy).abs()),
            Dir::Up => (y - cy, (x - cx).abs()),
            Dir::Down => (cy - y, (x - cx).abs()),
        };
        let overlaps = match dir {
            Dir::Left | Dir::Right => r[1] < a[3] && r[3] > a[1],
            Dir::Up | Dir::Down => r[0] < a[2] && r[2] > a[0],
        };
        (i != from && ahead > 0).then_some(((!overlaps, ahead + aside), i))
    }).min().map(|(_, i)| i)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Rect = [0, 0, 1920, 1080];

    fn overlap(a: Rect, b: Rect) -> bool {
        a[0] < b[2] && b[0] < a[2] && a[1] < b[3] && b[1] < a[3]
    }

    #[test]
    fn every_window_gets_a_place_inside_the_screen_and_none_overlap() {
        for mode in [Mode::Dwindle, Mode::Master] {
            for area in [SCREEN, [-1080, 0, 0, 1920]] {
                for n in 0..8 {
                    let v = tile(mode, area, &vec![[0, 0]; n], 8, 50, &[0; 16], &mut Vec::new());
                    assert_eq!(v.len(), n);
                    for (i, &a) in v.iter().enumerate() {
                        assert!(a[0] >= area[0] + 8 && a[1] >= area[1] + 8 && a[2] <= area[2] - 8 && a[3] <= area[3] - 8, "{mode:?} {n} {a:?}");
                        assert!(a[2] > a[0] && a[3] > a[1]);
                        assert!(v[i + 1..].iter().all(|&b| !overlap(a, b)), "{mode:?} {n} {v:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn the_gap_is_the_same_at_the_edges_and_between() {
        assert_eq!(tile(Mode::Dwindle, SCREEN, &[[0, 0]; 1], 10, 50, &[0; 16], &mut Vec::new()), [[10, 10, 1910, 1070]]);
        let v = tile(Mode::Dwindle, SCREEN, &[[0, 0]; 2], 10, 50, &[0; 16], &mut Vec::new());
        assert_eq!(v[1][0] - v[0][2], 10);
    }

    #[test]
    fn dwindle_turns_and_master_stacks() {
        let d = tile(Mode::Dwindle, SCREEN, &[[0, 0]; 3], 0, 50, &[0; 16], &mut Vec::new());
        assert_eq!(d, [[0, 0, 960, 1080], [960, 0, 1920, 540], [960, 540, 1920, 1080]]);
        let m = tile(Mode::Master, SCREEN, &[[0, 0]; 4], 0, 55, &[0; 16], &mut Vec::new());
        assert_eq!(m[0], [0, 0, 1056, 1080]);
        assert!(m[1..].iter().all(|r| r[0] == 1056 && r[3] - r[1] == 360));
    }

    #[test]
    fn many_windows_make_a_grid_not_slivers() {
        for n in 2..10 {
            let v = tile(Mode::Dwindle, SCREEN, &vec![[0, 0]; n], 0, 50, &[0; 16], &mut Vec::new());
            assert!(v.iter().all(|r| r[2] - r[0] >= 240 && r[3] - r[1] >= 270), "{n} {v:?}");
        }
    }

    #[test]
    fn a_split_moves_to_give_a_window_its_minimum() {
        // the lower right pair: one of them will not be narrower than 700
        let min = [[0, 0], [0, 0], [700, 0], [0, 0]];
        let v = tile(Mode::Dwindle, SCREEN, &min, 0, 50, &[0; 16], &mut Vec::new());
        assert!(v.iter().zip(min).all(|(&r, m)| holds(r, m)), "{v:?}");
        assert!(v.iter().enumerate().all(|(i, &a)| v[i + 1..].iter().all(|&b| !overlap(a, b))), "{v:?}");
        // more than the screen has: nothing to move for, the caller floats one
        let v = tile(Mode::Dwindle, SCREEN, &[[1500, 0], [1500, 0]], 0, 50, &[0; 16], &mut Vec::new());
        assert_eq!(v, [[0, 0, 960, 1080], [960, 0, 1920, 1080]]);
    }

    #[test]
    fn any_split_can_be_dragged_from_either_side() {
        let (mut shares, mut cuts) = ([0u8; 16], Vec::new());
        let v = tile(Mode::Dwindle, SCREEN, &[[0, 0]; 3], 8, 50, &shares, &mut cuts);
        // the main split, from the first window
        let mut wider = v[0];
        wider[2] += 190;
        assert_eq!(resized(&cuts, v[0], wider), [(0, 60)]);
        // the split between the two on the right, from below
        let mut higher = v[2];
        higher[1] -= 106;
        let got = resized(&cuts, v[2], higher);
        assert_eq!(got, [(1, 40)]);
        shares[got[0].0] = got[0].1 as u8;
        let after = tile(Mode::Dwindle, SCREEN, &[[0, 0]; 3], 8, 50, &shares, &mut Vec::new());
        assert_eq!((after[2][1], after[1][3]), (higher[1], higher[1] - 8));
        // an outer edge moves no split
        let mut off = v[0];
        off[0] += 50;
        assert!(resized(&cuts, v[0], off).is_empty());
    }

    #[test]
    fn a_window_that_refuses_its_tile_is_told_from_one_not_moved_yet() {
        let tile = [1631, 770, 2080, 1510];
        assert!(refused(tile, [1631, 770, 2831, 1670]));
        assert!(!refused(tile, [1631, 770, 2080, 1510]));
        assert!(!refused(tile, [100, 100, 1900, 1400]));
        assert!(holds(tile, [449, 760]) && !holds(tile, [660, 740]));
    }

    #[test]
    fn focus_goes_to_the_window_that_way() {
        let v = tile(Mode::Dwindle, SCREEN, &[[0, 0]; 3], 8, 50, &[0; 16], &mut Vec::new());
        assert_eq!(neighbor(&v, 0, Dir::Right), Some(1));
        assert_eq!(neighbor(&v, 1, Dir::Down), Some(2));
        assert_eq!(neighbor(&v, 2, Dir::Left), Some(0));
        assert_eq!(neighbor(&v, 0, Dir::Left), None);
        assert_eq!(neighbor(&v, 1, Dir::Up), None);
    }
}
