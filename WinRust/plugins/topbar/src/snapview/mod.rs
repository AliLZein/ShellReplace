//! Drag-to-edge snap (snap_proc in snap.rs): the rule that decides where a dropped window goes, and a translucent
//! rectangle that shows that place while the window is still being dragged, before the button is released (as Windows
//! does). The drop and the preview both ask `targets`, so the preview always shows what the drop will do.
//! topbar is only system aware: on a monitor whose scale differs from the primary's, its coordinates are scaled
//! (virtualized). The rule therefore runs in a per-monitor (PMv2) scope, where the cursor, the monitors and the target
//! are all in physical pixels; the preview window is per-monitor aware too.
use super::*;
use windows_sys::Win32::{
    Graphics::Dwm::{DWMWA_WINDOW_CORNER_PREFERENCE, DWMWCP_ROUND, DwmGetColorizationColor},
    UI::HiDpi::{DPI_AWARENESS_CONTEXT, DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, GetDpiForWindow, SetThreadDpiAwarenessContext},
};

/// RECT as a tuple: windows-sys gives it neither PartialEq nor Debug.
type Rt = (i32, i32, i32, i32);

fn t(r: RECT) -> Rt {
    (r.left, r.top, r.right, r.bottom)
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Edge {
    /// top edge: maximized (the preview shows the work area)
    Max,
    Left,
    Right,
    Top,
    Bottom,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

pub(crate) fn is_portrait(r: RECT) -> bool {
    crate::winkeys::is_portrait([r.left, r.top, r.right, r.bottom])
}

/// Four corners tile the corresponding quarter of the work area. On landscape monitors the top and side bands keep
/// maximize and left/right halves. On portrait monitors the bottom and side bands snap to top/bottom halves.
/// Use this rule for both the preview and the drop.
pub(crate) fn edge_rule(pt: POINT, m: RECT, a: RECT) -> Option<(Edge, RECT)> {
    let mid_x = a.left + (a.right - a.left) / 2;
    let mid_y = a.top + (a.bottom - a.top) / 2;
    let left_edge = pt.x <= m.left + 1;
    let right_edge = pt.x >= m.right - 2;
    let top_edge = pt.y <= m.top + 1;
    let bottom_edge = pt.y >= m.bottom - 2;
    let portrait = is_portrait(m);
    let r = |left, top, right, bottom| RECT { left, top, right, bottom };
    match (left_edge, right_edge, top_edge, bottom_edge) {
        (true, _, true, _) => Some((Edge::TopLeft, r(a.left, a.top, mid_x, mid_y))),
        (_, true, true, _) => Some((Edge::TopRight, r(mid_x, a.top, a.right, mid_y))),
        (true, _, _, true) => Some((Edge::BottomLeft, r(a.left, mid_y, mid_x, a.bottom))),
        (_, true, _, true) => Some((Edge::BottomRight, r(mid_x, mid_y, a.right, a.bottom))),
        (_, _, true, _) => Some((Edge::Max, a)),
        (_, _, _, true) if portrait => Some((Edge::Bottom, r(a.left, mid_y, a.right, a.bottom))),
        (true, _, _, _) | (_, true, _, _) if portrait && pt.y < mid_y => Some((Edge::Top, r(a.left, a.top, a.right, mid_y))),
        (true, _, _, _) | (_, true, _, _) if portrait => Some((Edge::Bottom, r(a.left, mid_y, a.right, a.bottom))),
        (true, _, _, _) => Some((Edge::Left, r(a.left, a.top, mid_x, a.bottom))),
        (_, true, _, _) => Some((Edge::Right, r(mid_x, a.top, a.right, a.bottom))),
        _ => None,
    }
}

/// A pointer within `reach` of an edge of monitor `m` counts as on it, so that snapping does not ask for the very last
/// pixel. Not on an edge shared with another monitor (`outside` of it is no screen at all): windows cross there.
pub(crate) fn stretch(mut pt: POINT, m: RECT, reach: i32, outside: impl Fn(POINT) -> bool) -> POINT {
    let at = |x, y| POINT { x, y };
    if pt.x - m.left < reach && outside(at(m.left - 1, pt.y)) {
        pt.x = m.left;
    } else if m.right - 1 - pt.x < reach && outside(at(m.right, pt.y)) {
        pt.x = m.right - 1;
    }
    if pt.y - m.top < reach && outside(at(pt.x, m.top - 1)) {
        pt.y = m.top;
    } else if m.bottom - 1 - pt.y < reach && outside(at(pt.x, m.bottom)) {
        pt.y = m.bottom - 1;
    }
    pt
}

/// `edge_rule` for a window: only a resizable window that is not maximized snaps.
#[cfg(test)]
pub(crate) fn decide(pt: POINT, m: RECT, a: RECT, resizable: bool, maximized: bool) -> Option<(Edge, RECT)> {
    if !resizable || maximized {
        return None;
    }
    edge_rule(pt, m, a)
}

/// How near (px at 100 %) the pointer has to be to a side edge shared with another monitor. Nothing stops it there, so the
/// 2 px of an outer edge are too few to aim at.
pub(crate) const INNER_BAND: i32 = 12;

/// The point `edge_rule` gets for a pointer near a side edge that leads to another monitor. The pointer passes over such an
/// edge on its way to the next monitor, so it counts only where it `rested`: then the whole band is the edge, before that
/// none of it is. An edge is shared only as far as the other monitor reaches: above and
/// below that the pointer stops, as at an outer edge. `on_monitor`: is there a monitor at this point? `band`: its width in px.
pub(crate) fn inner_edge(pt: POINT, m: RECT, band: i32, rested: bool, on_monitor: impl Fn(POINT) -> bool) -> POINT {
    let at = |x| POINT { x, y: pt.y };
    if pt.x < m.left + band && on_monitor(at(m.left - 1)) {
        at(if rested { m.left } else { m.left + band })
    } else if pt.x >= m.right - band && on_monitor(at(m.right)) {
        at(if rested { m.right - 1 } else { m.right - 1 - band })
    } else {
        pt
    }
}

/// Is the window being resized (not moved)? A resize leaves a side edge and a top or bottom edge where they were; a move
/// to a monitor with another scale changes the size too, but moves all four. `from`: the rectangle when the drag started.
pub(crate) fn resized(from: Rt, now: Rt) -> bool {
    (from.2 - from.0, from.3 - from.1) != (now.2 - now.0, now.3 - now.1) && (from.0 == now.0 || from.2 == now.2) && (from.1 == now.1 || from.3 == now.3)
}

/// The pointer must stay on one target this long before the preview appears: a drag across the shared edge of two
/// monitors passes through both bands and must not flash. A drop on a shared edge snaps only after this time too.
pub(crate) const DWELL_MS: u64 = 150;
/// A drag never lasts this long: the preview gives up (it must never stay on screen).
pub(crate) const CAP_MS: u64 = 120_000;
/// The preview sits this far inside the target, like Windows'.
pub(crate) const INSET: i32 = 8;
const TICK_MS: u32 = 16;
/// Slower liveness poll when neither drag-snap nor auto-tiling can show a preview during this drag.
const LIVENESS_TICK_MS: u32 = 250;
const TIMER: usize = 1;
/// Snap groups are read again once the dropped window has arrived.
const ARRIVED: usize = 2;
/// Opacity of the whole preview (fill and border).
const ALPHA: u8 = 0x70;

pub(crate) fn inset(r: RECT, d: i32) -> RECT {
    RECT { left: r.left + d, top: r.top + d, right: r.right - d, bottom: r.bottom - d }
}

/// The preview's memory between ticks: the target the pointer is on and since when.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub(crate) struct Dwell {
    on: Option<(Edge, Rt, u64)>,
}

/// One tick of the preview: the target under the pointer now (None: on no edge, or no snap for this window) and the time
/// in ms. Returns the rectangle to show, or None to hide. A new or changed target starts the dwell again.
pub(crate) fn tick(d: &mut Dwell, target: Option<(Edge, RECT)>, now: u64) -> Option<RECT> {
    let Some((e, r)) = target else {
        d.on = None;
        return None;
    };
    let since = match d.on {
        Some((pe, pr, s)) if pe == e && pr == t(r) => s,
        _ => now,
    };
    d.on = Some((e, t(r), since));
    (now.saturating_sub(since) >= DWELL_MS).then(|| inset(r, INSET))
}

/// Where a drop goes: `rested`, the target counting shared edges, once the pointer has been on it for the dwell; until then
/// `plain`, the target without them.
pub(crate) fn drop_target(d: &Dwell, rested: Option<(Edge, RECT)>, plain: Option<(Edge, RECT)>, now: u64) -> Option<(Edge, RECT)> {
    match (d.on, rested) {
        (Some((pe, pr, since)), Some((e, r))) if pe == e && pr == t(r) && now.saturating_sub(since) >= DWELL_MS => rested,
        _ => plain,
    }
}

/// Should the preview keep running? `age`: ms since the drag started; `exists`: the window is still there; `moving`: its
/// thread is still in the move/size loop; `hung`: it stopped answering.
pub(crate) fn alive(age: u64, exists: bool, moving: bool, hung: bool) -> bool {
    age <= CAP_MS && exists && moving && !hung
}

/// Ends a drag watch: tears down the preview state and releases `DRAG_HOOK`.
pub(crate) fn end_drag(clear_preview: impl FnOnce(), release_hook: impl FnOnce()) {
    clear_preview();
    release_hook();
}

/// Checks on a timer tick whether the watched drag is still alive; when not, stops the watch and releases `DRAG_HOOK`.
pub(crate) fn check_drag(
    drag_started: Option<u64>,
    now: u64,
    exists: bool,
    moving: bool,
    hung: bool,
    clear_preview: impl FnOnce(),
    release_hook: impl FnOnce(),
) -> bool {
    if drag_started.is_some_and(|t0| alive(now.saturating_sub(t0), exists, exists && moving, exists && hung)) {
        return true;
    }
    end_drag(clear_preview, release_hook);
    false
}


mod cache;
mod overlay;
mod window;

pub(crate) use window::{edge_target, from, invalidate_monitors, moving, refresh_later, start, stop};
#[cfg(test)]
use overlay::{Pmv2, PREVIEW, show_at};
#[cfg(test)]
use window::DRAG;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapping_reaches_from_an_outer_edge_but_not_from_one_between_monitors() {
        let m = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
        let right_is_a_monitor = |p: POINT| p.x < 1920;
        let s = |x, y| { let p = stretch(POINT { x, y }, m, 14, right_is_a_monitor); (p.x, p.y) };
        assert_eq!(s(10, 500), (0, 500));
        assert_eq!(s(1915, 500), (1915, 500));
        assert_eq!(s(5, 1070), (0, 1079));
        assert_eq!(s(900, 500), (900, 500));
    }

    fn p(x: i32, y: i32) -> POINT {
        POINT { x, y }
    }
    // two monitors as measured in a PMv2 scope: a 3840x2160 primary at 150 % (bar at the bottom) and a 1440x2560
    // portrait monitor at 125 % to its right
    const PRI: (RECT, RECT) = (RECT { left: 0, top: 0, right: 3840, bottom: 2160 }, RECT { left: 0, top: 0, right: 3840, bottom: 2076 });
    const POR: (RECT, RECT) = (RECT { left: 3840, top: -196, right: 5280, bottom: 2364 }, RECT { left: 3840, top: -196, right: 5280, bottom: 2364 });
    // the same two monitors as topbar (system aware, 144 dpi) sees them: the portrait one scaled by 144/120 = 1.2
    const POR_SYS: (RECT, RECT) = (RECT { left: 4608, top: -235, right: 6336, bottom: 2837 }, RECT { left: 4608, top: -235, right: 6336, bottom: 2837 });

    /// MonitorFromPoint(.., NEAREST) for a list: the monitor holding the point, else the nearest.
    fn pick(mons: &[(RECT, RECT)], pt: POINT) -> (RECT, RECT) {
        let dist = |m: &RECT| {
            let dx = (m.left - pt.x).max(0).max(pt.x - (m.right - 1));
            let dy = (m.top - pt.y).max(0).max(pt.y - (m.bottom - 1));
            dx * dx + dy * dy
        };
        *mons.iter().min_by_key(|(m, _)| dist(m)).unwrap()
    }
    fn at(mons: &[(RECT, RECT)], pt: POINT) -> Option<(Edge, Rt)> {
        let (m, a) = pick(mons, pt);
        decide(pt, m, a, true, false).map(|(e, r)| (e, t(r)))
    }

    #[test]
    fn primary_edges_snap_in_its_work_area() {
        let mons = [PRI, POR];
        assert_eq!(at(&mons, p(1000, 0)), Some((Edge::Max, (0, 0, 3840, 2076))));
        assert_eq!(at(&mons, p(1000, 1)), Some((Edge::Max, (0, 0, 3840, 2076))));
        assert_eq!(at(&mons, p(1000, 2)), None);
        assert_eq!(at(&mons, p(0, 900)), Some((Edge::Left, (0, 0, 1920, 2076))));
        assert_eq!(at(&mons, p(1, 900)), Some((Edge::Left, (0, 0, 1920, 2076))));
        assert_eq!(at(&mons, p(2, 900)), None);
        assert_eq!(at(&mons, p(3838, 900)), Some((Edge::Right, (1920, 0, 3840, 2076))));
        assert_eq!(at(&mons, p(3839, 900)), Some((Edge::Right, (1920, 0, 3840, 2076))));
        assert_eq!(at(&mons, p(3837, 900)), None);
    }

    #[test]
    fn four_corners_partition_an_odd_work_area_on_a_negative_monitor() {
        let m = RECT { left: -1600, top: -850, right: 1, bottom: 51 };
        let a = RECT { left: -1570, top: -841, right: -3, bottom: 12 };
        let mons = [(m, a)];
        assert_eq!(at(&mons, p(-1600, -850)), Some((Edge::TopLeft, (-1570, -841, -787, -415))));
        assert_eq!(at(&mons, p(0, -850)), Some((Edge::TopRight, (-787, -841, -3, -415))));
        assert_eq!(at(&mons, p(-1600, 50)), Some((Edge::BottomLeft, (-1570, -415, -787, 12))));
        assert_eq!(at(&mons, p(0, 50)), Some((Edge::BottomRight, (-787, -415, -3, 12))));
        assert_eq!(at(&mons, p(-800, -850)), Some((Edge::Max, t(a))));
        assert_eq!(at(&mons, p(0, -400)), Some((Edge::Right, (-787, -841, -3, 12))));
        assert_eq!(at(&mons, p(-800, 50)), None);
        assert_eq!(at(&mons, p(-1599, -848)), Some((Edge::Left, (-1570, -841, -787, 12))));
    }

    #[test]
    fn portrait_monitor_with_negative_coordinates() {
        let mons = [PRI, POR];
        assert_eq!(at(&mons, p(4500, -196)), Some((Edge::Max, (3840, -196, 5280, 2364))));
        assert_eq!(at(&mons, p(4500, -195)), Some((Edge::Max, (3840, -196, 5280, 2364))));
        assert_eq!(at(&mons, p(4500, -194)), None);
        assert_eq!(at(&mons, p(3840, 100)), Some((Edge::Top, (3840, -196, 5280, 1084))));
        assert_eq!(at(&mons, p(3841, -100)), Some((Edge::Top, (3840, -196, 5280, 1084))));
        assert_eq!(at(&mons, p(3842, 100)), None);
        assert_eq!(at(&mons, p(5279, 2000)), Some((Edge::Bottom, (3840, 1084, 5280, 2364))));
        assert_eq!(at(&mons, p(5278, 2000)), Some((Edge::Bottom, (3840, 1084, 5280, 2364))));
        assert_eq!(at(&mons, p(5277, 2000)), None);
        assert_eq!(at(&mons, p(4500, 2363)), Some((Edge::Bottom, (3840, 1084, 5280, 2364))));
        assert_eq!(at(&mons, p(3840, -196)), Some((Edge::TopLeft, (3840, -196, 4560, 1084))));
        assert_eq!(at(&mons, p(5279, -196)), Some((Edge::TopRight, (4560, -196, 5280, 1084))));
        assert_eq!(at(&mons, p(3840, 2363)), Some((Edge::BottomLeft, (3840, 1084, 4560, 2364))));
        assert_eq!(at(&mons, p(5279, 2363)), Some((Edge::BottomRight, (4560, 1084, 5280, 2364))));
        assert_eq!(at(&mons, p(3840, 1083)), Some((Edge::Top, (3840, -196, 5280, 1084))));
        assert_eq!(at(&mons, p(3840, 1084)), Some((Edge::Bottom, (3840, 1084, 5280, 2364))));
        assert!(is_portrait(POR.1) && !is_portrait(PRI.1));
        // Orientation follows the monitor rectangle, not a taskbar-trimmed work area.
        let near_square_m = RECT { left: 0, top: 0, right: 1080, bottom: 1120 };
        let near_square_a = RECT { left: 0, top: 0, right: 1080, bottom: 1036 };
        assert_eq!(edge_rule(p(0, 200), near_square_m, near_square_a).map(|(e, r)| (e, t(r))), Some((Edge::Top, (0, 0, 1080, 518))));
        assert!(!is_portrait(RECT { left: 0, top: 0, right: 1000, bottom: 1000 }));
    }

    #[test]
    fn fixed_size_and_maximized_windows_never_snap() {
        let (m, a) = PRI;
        for pt in [p(1000, 0), p(0, 900), p(3839, 900)] {
            assert!(decide(pt, m, a, false, false).is_none());
            assert!(decide(pt, m, a, true, true).is_none());
            assert!(decide(pt, m, a, true, false).is_some());
        }
        let mut d = Dwell::default();
        for i in 0..20 {
            assert_eq!(tick(&mut d, decide(p(0, 900), m, a, false, false), i * 16).map(t), None);
        }
    }

    #[test]
    fn the_preview_waits_for_the_dwell_and_shows_the_inset_target() {
        let (m, a) = PRI;
        let mut d = Dwell::default();
        let left = decide(p(0, 900), m, a, true, false);
        assert_eq!(tick(&mut d, left, 1000).map(t), None);
        assert_eq!(tick(&mut d, left, 1000 + DWELL_MS - 1).map(t), None);
        assert_eq!(tick(&mut d, left, 1000 + DWELL_MS).map(t), Some((8, 8, 1912, 2068)));
        // off the edge: hidden at once; back on it: the dwell starts again
        assert_eq!(tick(&mut d, None, 1200).map(t), None);
        assert_eq!(tick(&mut d, left, 1216).map(t), None);
        assert_eq!(tick(&mut d, left, 1216 + DWELL_MS).map(t), Some((8, 8, 1912, 2068)));
        // A corner and the center of the top edge are distinct targets.
        let corner = decide(p(0, 0), m, a, true, false);
        assert_eq!(tick(&mut d, corner, 1300).map(t), None);
        assert_eq!(tick(&mut d, corner, 1300 + DWELL_MS).map(t), Some((8, 8, 1912, 1030)));
        let top = decide(p(1000, 0), m, a, true, false);
        assert_eq!(tick(&mut d, top, 1500).map(t), None);
        assert_eq!(tick(&mut d, top, 1500 + DWELL_MS).map(t), Some((8, 8, 3832, 2068)));
    }

    #[test]
    fn crossing_the_shared_edge_does_not_flash_but_a_pause_there_does() {
        let mons = [PRI, POR];
        let tick_at = |d: &mut Dwell, x: i32, now: u64| {
            let pt = p(x, 900);
            let (m, a) = pick(&mons, pt);
            tick(d, decide(pt, m, a, true, false), now).map(t)
        };
        // a slow drag, 1 px every 16 ms tick, from the primary to the portrait monitor: 4 ticks in the bands, nothing shown
        let mut d = Dwell::default();
        for (i, x) in (3830..3850).enumerate() {
            assert_eq!(tick_at(&mut d, x, i as u64 * 16), None, "x {x}");
        }
        // the same drag resting 200 ms on the primary's last pixel: its right half, then the portrait's left half after
        // its own dwell (never both at once, never the old one on the new monitor)
        let mut d = Dwell::default();
        let mut now = 0;
        let mut seen = Vec::new();
        for x in 3830..3850 {
            let stay = if x == 3839 || x == 3840 { 200 } else { 16 };
            let end = now + stay;
            while now < end {
                if let Some(r) = tick_at(&mut d, x, now)
                    && seen.last().map(|s: &(i32, Rt)| s.1) != Some(r)
                {
                    seen.push((x, r));
                }
                now += 16;
            }
        }
        let rects: Vec<_> = seen.iter().map(|&(_, r)| r).collect();
        assert_eq!(rects, vec![(1928, 8, 3832, 2068), (3848, -188, 5272, 1076)]);
        assert_eq!(seen[0].0, 3839);
        assert_eq!(seen[1].0, 3840);
    }

    /// (what the preview's target is, where a drop before the dwell goes) with the pointer at `pt`, 12 px bands.
    fn both(mons: &[(RECT, RECT)], pt: POINT) -> (Option<(Edge, Rt)>, Option<(Edge, Rt)>) {
        let (m, a) = pick(mons, pt);
        let on = |q: POINT| mons.iter().any(|(m, _)| q.x >= m.left && q.x < m.right && q.y >= m.top && q.y < m.bottom);
        let to = |rested| decide(inner_edge(pt, m, INNER_BAND, rested, on), m, a, true, false).map(|(e, r)| (e, t(r)));
        (to(true), to(false))
    }

    #[test]
    fn inner_edges_have_a_wide_band_that_needs_a_rest() {
        let mons = [PRI, POR];
        let right = Some((Edge::Right, (1920, 0, 3840, 2076)));
        let left = Some((Edge::Top, (3840, -196, 5280, 1084)));
        assert_eq!(both(&mons, p(3827, 900)), (None, None));
        assert_eq!(both(&mons, p(3828, 900)), (right, None));
        assert_eq!(both(&mons, p(3839, 900)), (right, None));
        assert_eq!(both(&mons, p(3840, 900)), (left, None));
        assert_eq!(both(&mons, p(3851, 900)), (left, None));
        assert_eq!(both(&mons, p(3852, 900)), (None, None));
        // the outer edges stay as they were: 2 px, at once
        assert_eq!(both(&mons, p(1, 900)).1, Some((Edge::Left, (0, 0, 1920, 2076))));
        assert_eq!(both(&mons, p(2, 900)), (None, None));
        assert_eq!(both(&mons, p(5277, 900)), (None, None));
        assert_eq!(both(&mons, p(5278, 900)).1, Some((Edge::Top, (3840, -196, 5280, 1084))));
        // the top edge keeps maximizing without a rest right up to the shared corner, which takes a quarter after one
        assert_eq!(both(&mons, p(3835, 0)), (Some((Edge::TopRight, (1920, 0, 3840, 1038))), Some((Edge::Max, (0, 0, 3840, 2076)))));
    }

    #[test]
    fn an_edge_is_shared_only_as_far_as_the_neighbour_reaches() {
        // the portrait monitor is taller than the primary: above y 0 and below y 2159 its left edge stops the pointer
        let mons = [PRI, POR];
        let left = Some((Edge::Top, (3840, -196, 5280, 1084)));
        let low = Some((Edge::Bottom, (3840, 1084, 5280, 2364)));
        assert_eq!(both(&mons, p(3840, -100)), (left, left));
        assert_eq!(both(&mons, p(3845, -100)), (None, None));
        assert_eq!(both(&mons, p(3845, 0)), (left, None));
        assert_eq!(both(&mons, p(3845, 2159)), (low, None));
        assert_eq!(both(&mons, p(3845, 2160)), (None, None));
        assert_eq!(both(&mons, p(3841, 2160)), (low, low));
        // stacked monitors share no side edge
        let below = (RECT { left: 0, top: 2160, right: 1920, bottom: 3240 }, RECT { left: 0, top: 2160, right: 1920, bottom: 3240 });
        assert_eq!(both(&[PRI, below], p(3835, 900)), (None, None));
        assert_eq!(both(&[PRI, below], p(1919, 2500)).1, Some((Edge::Right, (960, 2160, 1920, 3240))));
    }

    #[test]
    fn the_middle_of_three_monitors_has_two_inner_edges() {
        let mon = |l, r| (RECT { left: l, top: 0, right: r, bottom: 1080 }, RECT { left: l, top: 0, right: r, bottom: 1040 });
        let mons = [mon(0, 1920), mon(-1920, 0), mon(1920, 3840)];
        assert_eq!(both(&mons, p(5, 500)), (Some((Edge::Left, (0, 0, 960, 1040))), None));
        assert_eq!(both(&mons, p(1915, 500)), (Some((Edge::Right, (960, 0, 1920, 1040))), None));
        assert_eq!(both(&mons, p(-5, 500)), (Some((Edge::Right, (-960, 0, 0, 1040))), None));
        assert_eq!(both(&mons, p(1925, 500)), (Some((Edge::Left, (1920, 0, 2880, 1040))), None));
        assert_eq!(both(&mons, p(-1920, 500)).1, Some((Edge::Left, (-1920, 0, -960, 1040))));
    }

    #[test]
    fn a_drop_on_a_shared_edge_snaps_only_after_the_rest() {
        let (m, a) = PRI;
        let (rested, plain) = (decide(p(3839, 900), m, a, true, false), None);
        let drop = |d: &Dwell, r, now| drop_target(d, r, plain, now).map(|(e, _)| e);
        let mut d = Dwell::default();
        assert_eq!(drop(&d, rested, 1000), None);
        tick(&mut d, rested, 1000);
        assert_eq!(drop(&d, rested, 1000 + DWELL_MS - 1), None);
        assert_eq!(drop(&d, rested, 1000 + DWELL_MS), Some(Edge::Right));
        // gone from the band, or on another target, by the time of the drop
        assert_eq!(drop(&d, None, 1000 + DWELL_MS), None);
        assert_eq!(drop(&d, decide(p(0, 900), m, a, true, false), 1000 + DWELL_MS), None);
        // an outer edge needs no rest
        let left = decide(p(0, 900), m, a, true, false);
        assert_eq!(drop_target(&Dwell::default(), left, left, 0).map(|(e, _)| e), Some(Edge::Left));
    }

    #[test]
    fn a_resize_is_told_from_a_move() {
        let from = (100, 100, 900, 700);
        assert!(resized(from, (100, 100, 1910, 700))); // right edge
        assert!(resized(from, (5, 100, 900, 700))); // left edge
        assert!(resized(from, (5, 40, 900, 700))); // top left corner
        assert!(!resized(from, from));
        assert!(!resized(from, (1500, 100, 2300, 700))); // moved along a row
        assert!(!resized(from, (3000, 160, 3640, 640))); // moved to a monitor with a smaller scale
    }

    #[test]
    fn system_aware_rectangles_are_not_mixed_with_physical_ones() {
        // topbar's own (system-aware) view of the portrait monitor starts at x 4608, physical x 3840. A
        // physical pointer on the portrait's left edge against those rectangles lands on the primary's right edge: the
        // wrong monitor. That is why edge_target reads pointer and monitors in one PMv2 scope.
        let mixed = [PRI, POR_SYS];
        assert_eq!(at(&mixed, p(3840, 900)), Some((Edge::Right, (1920, 0, 3840, 2076))));
        let physical = [PRI, POR];
        assert_eq!(at(&physical, p(3840, 900)), Some((Edge::Top, (3840, -196, 5280, 1084))));
        // and the drop lands where today's system-aware drop put it: its target, scaled back by 120/144, is the same
        // half within a pixel
        let (_, old) = at(&mixed, p(4608, 900)).unwrap();
        assert_eq!(old, (4608, -235, 6336, 1301));
        let back = |v: i32| (v as f64 * 120.0 / 144.0).round() as i32;
        let (l, tp, rt, b) = (back(old.0), back(old.1), back(old.2), back(old.3));
        let new = (3840, -196, 5280, 1084);
        assert!((l - new.0).abs() <= 1 && (tp - new.1).abs() <= 1 && (rt - new.2).abs() <= 1 && (b - new.3).abs() <= 1, "{:?}", (l, tp, rt, b));
    }

    #[test]
    fn the_watch_gives_up() {
        assert!(alive(0, true, true, false));
        assert!(alive(CAP_MS, true, true, false));
        assert!(!alive(CAP_MS + 1, true, true, false));
        assert!(!alive(10, false, false, false));
        assert!(!alive(10, true, false, false));
        assert!(!alive(10, true, true, true));
    }

    #[test]
    fn aborted_drag_stops_preview_and_releases_drag_hook() {
        // Active drag keeps running without tearing down preview or DRAG_HOOK.
        let (mut preview_stopped, mut hook_released) = (false, false);
        assert!(check_drag(Some(1_000), 1_500, true, true, false, || preview_stopped = true, || hook_released = true));
        assert!(!preview_stopped && !hook_released);

        // Every abort condition (closed window, exited move-size, hung, timed out, missing drag state) releases DRAG_HOOK.
        for (started, now, exists, moving, hung) in [
            (Some(1_000), 1_100, false, false, false),
            (Some(1_000), 1_100, true, false, false),
            (Some(1_000), 1_100, true, true, true),
            (Some(1_000), 1_000 + CAP_MS + 1, true, true, false),
            (None, 1_100, true, true, false),
        ] {
            let order = RefCell::new(Vec::new());
            assert!(!check_drag(started, now, exists, moving, hung, || order.borrow_mut().push("preview"), || order.borrow_mut().push("hook")));
            assert_eq!(order.take(), ["preview", "hook"]);
        }

        // Direct stop path also releases DRAG_HOOK.
        let order = RefCell::new(Vec::new());
        end_drag(|| order.borrow_mut().push("preview"), || order.borrow_mut().push("hook"));
        assert_eq!(order.take(), ["preview", "hook"]);
    }

    /// Live: shows the preview for every target on every monitor under a scratch window of this test, in a process that
    /// is system aware like topbar, and measures it from a screen copy. Never activates anything and never moves the
    /// pointer. SNAPVIEW_OUT = a folder for the captures (BMP, reduced) and the log.
    /// cargo test -p topbar --release live_preview -- --ignored --nocapture --test-threads=1
    #[test]
    #[ignore]
    fn live_preview() {
        unsafe { live::run() }
    }

    mod live {
        use super::super::*;
        use std::fmt::Write as _;

        struct Shot {
            rect: RECT,
            px: Vec<u32>,
        }

        impl Shot {
            /// A screen copy (BitBlt from the screen, physical pixels).
            unsafe fn take(rect: RECT) -> Shot {
                let _pm = Pmv2::enter();
                let (w, h) = (rect.right - rect.left, rect.bottom - rect.top);
                let sdc = GetDC(null_mut());
                let mdc = CreateCompatibleDC(sdc);
                let bmp = CreateCompatibleBitmap(sdc, w, h);
                let old = SelectObject(mdc, bmp as _);
                BitBlt(mdc, 0, 0, w, h, sdc, rect.left, rect.top, SRCCOPY);
                SelectObject(mdc, old);
                let mut bi: BITMAPINFO = zeroed();
                bi.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB, ..zeroed() };
                let mut px = vec![0u32; (w * h) as usize];
                GetDIBits(mdc, bmp, 0, h as u32, px.as_mut_ptr() as *mut _, &mut bi, DIB_RGB_COLORS);
                DeleteObject(bmp as _);
                DeleteDC(mdc);
                ReleaseDC(null_mut(), sdc);
                Shot { rect, px }
            }
            fn at(&self, x: i32, y: i32) -> u32 {
                let w = self.rect.right - self.rect.left;
                self.px[((y - self.rect.top) * w + (x - self.rect.left)) as usize] & 0xFF_FFFF
            }
            /// Saved at a quarter of its size as a 24-bit BMP.
            fn save(&self, path: &std::path::Path) {
                let (w, h) = ((self.rect.right - self.rect.left) / 4, (self.rect.bottom - self.rect.top) / 4);
                let row = (w * 3 + 3) & !3;
                let mut b = Vec::with_capacity((54 + row * h) as usize);
                let le = |b: &mut Vec<u8>, v: u32| b.extend_from_slice(&v.to_le_bytes());
                b.extend_from_slice(b"BM");
                le(&mut b, (54 + row * h) as u32);
                le(&mut b, 0);
                le(&mut b, 54);
                le(&mut b, 40);
                le(&mut b, w as u32);
                le(&mut b, h as u32);
                b.extend_from_slice(&1u16.to_le_bytes());
                b.extend_from_slice(&24u16.to_le_bytes());
                for _ in 0..6 {
                    le(&mut b, 0);
                }
                for y in (0..h).rev() {
                    let start = b.len();
                    for x in 0..w {
                        let c = self.at(self.rect.left + x * 4, self.rect.top + y * 4);
                        b.extend_from_slice(&[c as u8, (c >> 8) as u8, (c >> 16) as u8]);
                    }
                    b.resize(start + row as usize, 0);
                }
                let _ = std::fs::write(path, b);
            }
        }

        fn differs(a: u32, b: u32) -> bool {
            let ch = |s: u32| ((a >> s) & 255).abs_diff((b >> s) & 255);
            ch(0) + ch(8) + ch(16) > 24
        }

        /// The changed run through `mid` along a row (y fixed) or a column (x fixed) of the two copies, within
        /// `from..to`: it ends where 6 pixels in a row are unchanged (other changes on the screen further along that line,
        /// the user's own work, do not count).
        fn span(a: &Shot, b: &Shot, fixed: i32, mid: i32, from: i32, to: i32, row: bool) -> Option<(i32, i32)> {
            let ch = |v: i32| if row { differs(a.at(v, fixed), b.at(v, fixed)) } else { differs(a.at(fixed, v), b.at(fixed, v)) };
            if !ch(mid) {
                return None;
            }
            let walk = |step: i32| {
                let (mut v, mut last, mut gap) = (mid, mid, 0);
                while gap < 6 && v + step >= from && v + step < to {
                    v += step;
                    if ch(v) { (last, gap) = (v, 0) } else { gap += 1 }
                }
                last
            };
            Some((walk(-1), walk(1) + 1))
        }

        /// Class name and process id of a window, for the log.
        unsafe fn who(h: HWND) -> String {
            let mut c = [0u16; 64];
            let n = GetClassNameW(h, c.as_mut_ptr(), 64).max(0) as usize;
            let mut pid = 0;
            GetWindowThreadProcessId(h, &mut pid);
            format!("{} pid {pid}{}", String::from_utf16_lossy(&c[..n]), if pid == std::process::id() { " (this test)" } else { "" })
        }

        unsafe fn pump(ms: u64) {
            let end = GetTickCount64() + ms;
            while GetTickCount64() < end {
                let mut m: MSG = zeroed();
                while PeekMessageW(&mut m, null_mut(), 0, 0, PM_REMOVE) != 0 {
                    TranslateMessage(&m);
                    DispatchMessageW(&m);
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
        }

        unsafe extern "system" fn collect(m: HMONITOR, _: HDC, _: *mut RECT, l: LPARAM) -> windows_sys::core::BOOL {
            let mut mi: MONITORINFO = zeroed();
            mi.cbSize = size_of::<MONITORINFO>() as u32;
            GetMonitorInfoW(m, &mut mi);
            (*(l as *mut Vec<(RECT, RECT)>)).push((mi.rcMonitor, mi.rcWork));
            1
        }

        pub(super) unsafe fn run() {
            SetProcessDPIAware(); // like topbar: system aware
            let out = std::env::var_os("SNAPVIEW_OUT").map(PathBuf::from);
            let mut log = String::new();
            let mut fails = 0;
            let mons = {
                let _pm = Pmv2::enter();
                let mut v: Vec<(RECT, RECT)> = Vec::new();
                EnumDisplayMonitors(null_mut(), null(), Some(collect), &mut v as *mut _ as LPARAM);
                v
            };
            let _ = writeln!(log, "monitors (PMv2): {:?}", mons.iter().map(|&(m, a)| (t(m), t(a))).collect::<Vec<_>>());
            // the scratch "dragged" window: created system aware, like most apps' windows would be to topbar
            let cls = wide("snapview_test");
            let wc = WNDCLASSW { lpfnWndProc: Some(DefWindowProcW), hInstance: GetModuleHandleW(null()), lpszClassName: cls.as_ptr(), hbrBackground: GetStockObject(WHITE_BRUSH) as _, ..zeroed() };
            RegisterClassW(&wc);
            let scratch = CreateWindowExW(0, cls.as_ptr(), cls.as_ptr(), WS_OVERLAPPEDWINDOW, 0, 0, 300, 200, null_mut(), null_mut(), wc.hInstance, null());
            let fg0 = GetForegroundWindow();
            for (mi, &(m, a)) in mons.iter().enumerate() {
                // the scratch window in the bottom-right corner of the work area, away from the scan lines
                {
                    let _pm = Pmv2::enter();
                    SetWindowPos(scratch, null_mut(), a.right - 420, a.bottom - 320, 300, 200, SWP_NOZORDER | SWP_NOACTIVATE);
                }
                ShowWindow(scratch, SW_SHOWNOACTIVATE);
                pump(300);
                let cy = (m.top + m.bottom) / 2;
                for (name, pt) in [("top", POINT { x: (m.left + m.right) / 2, y: m.top }), ("left", POINT { x: m.left, y: cy }), ("right", POINT { x: m.right - 1, y: cy })] {
                    let (_, target) = edge_rule(pt, m, a).expect("an edge point");
                    let want = inset(target, INSET);
                    stop(); // the previous target's preview must not be in the copy taken before
                    pump(200);
                    let before = Shot::take(m);
                    show_at(scratch, want);
                    pump(250);
                    let after = Shot::take(m);
                    let p = PREVIEW.get();
                    let mut wr: RECT = zeroed();
                    {
                        let _pm = Pmv2::enter();
                        GetWindowRect(p, &mut wr);
                    }
                    // measured from the copies: a row a quarter down and a column a quarter across the preview
                    let (qy, qx) = (want.top + (want.bottom - want.top) / 4, want.left + (want.right - want.left) / 4);
                    let h = span(&before, &after, qy, (want.left + want.right) / 2, m.left, m.right, true);
                    let v = span(&before, &after, qx, (want.top + want.bottom) / 2, m.top, m.bottom, false);
                    let measured = h.zip(v).map(|((l, r), (tp, b))| (l, tp, r, b));
                    let corner = differs(before.at(want.left, want.top), after.at(want.left, want.top));
                    let inner = differs(before.at(want.left + 24, want.top + 24), after.at(want.left + 24, want.top + 24));
                    let hit = {
                        let _pm = Pmv2::enter();
                        WindowFromPoint(POINT { x: qx, y: qy })
                    };
                    let below = GetWindow(scratch, GW_HWNDNEXT);
                    let fg = GetForegroundWindow();
                    let topmost = GetWindowLongW(p, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST != 0;
                    let ok = measured == Some(t(want)) && t(wr) == t(want) && fg != p && hit != p && below == p && !topmost && inner;
                    if !ok {
                        fails += 1;
                    }
                    let _ = writeln!(
                        log,
                        "mon {mi} {name:<5} target {:?} want {:?} window {:?} measured {:?} corner-pixel changed {corner} inner changed {inner} \
                         foreground-is-preview {} hit-is-preview {} below-scratch-is-preview {} topmost {topmost} -> {}",
                        t(target), t(want), t(wr), measured, fg == p, hit == p, below == p, if ok { "OK" } else { "FAIL" }
                    );
                    if let Some(dir) = &out {
                        after.save(&dir.join(format!("snap-preview-mon{mi}-{name}.bmp")));
                    }
                }
                stop();
                pump(100);
            }
            // a topmost dragged window: the preview goes topmost, still just below it
            {
                let _pm = Pmv2::enter();
                SetWindowPos(scratch, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            }
            let (m, a) = mons[0];
            let want = inset(edge_rule(POINT { x: m.left, y: (m.top + m.bottom) / 2 }, m, a).unwrap().1, INSET);
            show_at(scratch, want);
            pump(200);
            let p = PREVIEW.get();
            let (topmost, below) = (GetWindowLongW(p, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST != 0, GetWindow(scratch, GW_HWNDNEXT));
            let st = GetWindowLongW(scratch, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST != 0;
            let ok = st && topmost && below == p;
            fails += !ok as i32;
            let _ = writeln!(log, "topmost dragged window (scratch topmost {st}): preview topmost {topmost}, just below it {} -> {}", below == p, if ok { "OK" } else { "FAIL" });
            stop();
            pump(100);
            let ok = IsWindowVisible(p) == 0;
            fails += !ok as i32;
            let _ = writeln!(log, "after stop: preview visible {} -> {}", !ok, if ok { "OK" } else { "FAIL" });
            // the guard: a watch on a window that is not in a move/size loop gives up at its first tick
            start(scratch);
            pump(200);
            let ok = DRAG.get().is_none() && IsWindowVisible(p) == 0;
            fails += !ok as i32;
            let _ = writeln!(log, "watch on a window not being dragged: stopped {} hidden {} -> {}", DRAG.get().is_none(), IsWindowVisible(p) == 0, if ok { "OK" } else { "FAIL" });
            // the foreground may change by the user's hand while this runs: it fails only when it went to this test's windows
            let fg1 = GetForegroundWindow();
            let mut pid = 0;
            GetWindowThreadProcessId(fg1, &mut pid);
            let ok = pid != std::process::id();
            fails += !ok as i32;
            let _ = writeln!(log, "foreground at start {}, at end {} -> {}", who(fg0), who(fg1), if ok { "OK" } else { "FAIL" });
            DestroyWindow(scratch);
            print!("{log}");
            if let Some(dir) = &out {
                let _ = std::fs::write(dir.join("snap-preview-live.log"), &log);
            }
            assert_eq!(fails, 0, "live checks failed");
        }
    }
}
