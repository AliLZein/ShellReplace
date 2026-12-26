//! Pure monitor-geometry cache, edge-band fast-path early-out, and preview state transitions for `snapview`.
//! Kept free of Win32 calls so every multi-monitor layout and transition can be tested on any host.

use super::*;

/// Snapshot of one monitor in physical pixels (PMv2), captured once when a drag starts.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) struct MonitorSnap {
    pub monitor: Rt,
    pub work: Rt,
    pub dpi: i32,
}

impl MonitorSnap {
    pub(crate) fn new(monitor: RECT, work: RECT, dpi: i32) -> Self {
        Self { monitor: t(monitor), work: t(work), dpi: dpi.max(96) }
    }

    pub(crate) fn contains(self, pt: POINT) -> bool {
        pt.x >= self.monitor.0 && pt.x < self.monitor.2 && pt.y >= self.monitor.1 && pt.y < self.monitor.3
    }

    fn monitor_rect(self) -> RECT {
        RECT { left: self.monitor.0, top: self.monitor.1, right: self.monitor.2, bottom: self.monitor.3 }
    }

    fn work_rect(self) -> RECT {
        RECT { left: self.work.0, top: self.work.1, right: self.work.2, bottom: self.work.3 }
    }

    fn reach(self) -> i32 {
        14 * self.dpi / 96
    }

    fn inner_band(self) -> i32 {
        INNER_BAND * self.dpi / 96
    }

    /// Maximum distance from any monitor edge that can ever match `stretch`, `inner_edge`, or `edge_rule`.
    pub(crate) fn edge_margin(self) -> i32 {
        self.reach().max(self.inner_band()).max(2)
    }

    /// Fast-path test: false when `pt` lies strictly inside the interior away from all four edges,
    /// where `stretch`, `inner_edge`, and `edge_rule` are mathematically guaranteed to return `None`.
    pub(crate) fn in_edge_band(self, pt: POINT) -> bool {
        let margin = self.edge_margin();
        pt.x < self.monitor.0 + margin
            || pt.x >= self.monitor.2 - margin
            || pt.y < self.monitor.1 + margin
            || pt.y >= self.monitor.3 - margin
    }
}

/// Pure equivalent of `MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST)` over a cached monitor list.
pub(crate) fn pick_monitor(mons: &[MonitorSnap], pt: POINT) -> Option<MonitorSnap> {
    if let Some(&m) = mons.iter().find(|m| m.contains(pt)) {
        return Some(m);
    }
    mons.iter()
        .min_by_key(|m| {
            let dx = i64::from((m.monitor.0 - pt.x).max(0).max(pt.x - (m.monitor.2 - 1)));
            let dy = i64::from((m.monitor.1 - pt.y).max(0).max(pt.y - (m.monitor.3 - 1)));
            dx * dx + dy * dy
        })
        .copied()
}

/// Pure equivalent of `!MonitorFromPoint(pt, MONITOR_DEFAULTTONULL).is_null()`.
pub(crate) fn on_any_monitor(mons: &[MonitorSnap], pt: POINT) -> bool {
    mons.iter().any(|m| m.contains(pt))
}

/// Evaluates the rested (preview) snap edge for `pt` against cached monitors.
/// Returns `None` immediately in O(N) integer math when `pt` is not in any edge margin.
pub(crate) fn hover_edge(pt: POINT, mons: &[MonitorSnap]) -> Option<(Edge, RECT)> {
    let m = pick_monitor(mons, pt)?;
    if !m.in_edge_band(pt) {
        return None;
    }
    let mr = m.monitor_rect();
    let stretched = stretch(pt, mr, m.reach(), |q| !on_any_monitor(mons, q));
    let rested = inner_edge(stretched, mr, m.inner_band(), true, |q| on_any_monitor(mons, q));
    edge_rule(rested, mr, m.work_rect())
}

/// Evaluates `[rested, plain]` snap edges on drop for `pt` against cached monitors.
pub(crate) fn drop_edges(pt: POINT, mons: &[MonitorSnap]) -> [Option<(Edge, RECT)>; 2] {
    let Some(m) = pick_monitor(mons, pt) else { return [None; 2] };
    if !m.in_edge_band(pt) {
        return [None; 2];
    }
    let mr = m.monitor_rect();
    let wr = m.work_rect();
    let stretched = stretch(pt, mr, m.reach(), |q| !on_any_monitor(mons, q));
    let band = m.inner_band();
    let rested = inner_edge(stretched, mr, band, true, |q| on_any_monitor(mons, q));
    let plain = inner_edge(stretched, mr, band, false, |q| on_any_monitor(mons, q));
    [edge_rule(rested, mr, wr), edge_rule(plain, mr, wr)]
}

/// Side effect needed to move the snap preview from `shown` to `want`.
/// Redundant states (`None -> None` and `Some(z) -> Some(z)` for the same window) yield `Noop`
/// so no `SetWindowPos`, `ShowWindow`, `InvalidateRect`, or tiler mutex lock runs.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum PreviewAction {
    Noop,
    Show(Rt),
    Hide,
}

pub(crate) fn preview_transition(shown: Option<(isize, Rt)>, w: isize, want: Option<Rt>) -> PreviewAction {
    match (shown, want) {
        (None, None) => PreviewAction::Noop,
        (Some((sw, sr)), Some(r)) if sw == w && sr == r => PreviewAction::Noop,
        (_, Some(r)) => PreviewAction::Show(r),
        (Some(_), None) => PreviewAction::Hide,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(left: i32, top: i32, right: i32, bottom: i32) -> RECT {
        RECT { left, top, right, bottom }
    }

    fn p(x: i32, y: i32) -> POINT {
        POINT { x, y }
    }

    /// Issue #3135 setup: two 1920x1080 landscape monitors + one 1080x1920 portrait monitor,
    /// each with a 48 px bar at the bottom.
    fn three_monitors_with_portrait() -> [MonitorSnap; 3] {
        [
            MonitorSnap::new(r(0, 0, 1920, 1080), r(0, 0, 1920, 1032), 96),
            MonitorSnap::new(r(1920, 0, 3840, 1080), r(1920, 0, 3840, 1032), 96),
            MonitorSnap::new(r(3840, -420, 4920, 1500), r(3840, -420, 4920, 1452), 96),
        ]
    }

    #[test]
    fn fast_path_skips_interior_points_on_three_monitors_including_portrait() {
        let mons = three_monitors_with_portrait();
        // Margin at 96 DPI is max(14, 12, 2) = 14 px.
        assert_eq!(mons[0].edge_margin(), 14);
        for interior in [
            p(14, 14),
            p(960, 540),
            p(1905, 1065),
            p(1934, 540),
            p(3825, 540),
            p(3854, 500),
            p(4380, 500),
            p(4905, 1485),
        ] {
            let m = pick_monitor(&mons, interior).unwrap();
            assert!(!m.in_edge_band(interior), "expected interior fast-out at ({}, {})", interior.x, interior.y);
            assert!(hover_edge(interior, &mons).is_none());
            assert!(drop_edges(interior, &mons).iter().all(Option::is_none));
        }
    }

    #[test]
    fn edge_and_shared_edge_hit_testing_matches_three_monitor_layout() {
        let mons = three_monitors_with_portrait();
        let hover = |x, y| hover_edge(p(x, y), &mons).map(|(e, rect)| (e, t(rect)));
        let drop = |x, y| drop_edges(p(x, y), &mons).map(|o| o.map(|(e, rect)| (e, t(rect))));

        // Monitor 0 outer left (reach 14 px -> 0..13)
        assert_eq!(hover(13, 500), Some((Edge::Left, (0, 0, 960, 1032))));
        assert_eq!(hover(14, 500), None);
        // Monitor 0 top outer edge
        assert_eq!(hover(960, 13), Some((Edge::Max, (0, 0, 1920, 1032))));
        assert_eq!(hover(960, 14), None);
        // Monitor 0 bottom outer edge away from corners (landscape: no snap)
        assert_eq!(hover(960, 1075), None);

        // Shared edge between Monitor 0 and Monitor 1 (x = 1920): 12 px inner band needs rest
        assert_eq!(drop(1915, 500), [Some((Edge::Right, (960, 0, 1920, 1032))), None]);
        assert_eq!(drop(1925, 500), [Some((Edge::Left, (1920, 0, 2880, 1032))), None]);
        assert_eq!(hover(1907, 500), None);
        assert_eq!(hover(1932, 500), None);

        // Shared edge between Monitor 1 (landscape) and Monitor 2 (portrait) at x = 3840
        assert_eq!(drop(3835, 500), [Some((Edge::Right, (2880, 0, 3840, 1032))), None]);
        assert_eq!(drop(3845, 200), [Some((Edge::Top, (3840, -420, 4920, 516))), None]);
        assert_eq!(drop(3845, 800), [Some((Edge::Bottom, (3840, 516, 4920, 1452))), None]);

        // Portrait monitor overhang above y = 0 has an outer left edge (stretch 14 px, immediate plain snap)
        let top_half = Some((Edge::Top, (3840, -420, 4920, 516)));
        assert_eq!(drop(3850, -100), [top_half, top_half]);
        // Portrait monitor outer right and bottom edges
        assert_eq!(hover(4915, 100), top_half);
        assert_eq!(hover(4380, 1495), Some((Edge::Bottom, (3840, 516, 4920, 1452))));
    }

    #[test]
    fn high_dpi_scales_edge_margin_and_matches_direct_rules() {
        let mons = [
            MonitorSnap::new(r(0, 0, 3840, 2160), r(0, 0, 3840, 2076), 144),
            MonitorSnap::new(r(3840, -196, 5280, 2364), r(3840, -196, 5280, 2364), 120),
        ];
        // At 150% (144 DPI): reach = 14 * 144 / 96 = 21, band = 12 * 144 / 96 = 18
        assert_eq!(mons[0].edge_margin(), 21);
        assert_eq!(hover_edge(p(20, 900), &mons).map(|(e, _)| e), Some(Edge::Left));
        assert!(hover_edge(p(21, 900), &mons).is_none());
        // Shared edge on 150% monitor: 18 px band (3822..3839)
        assert_eq!(hover_edge(p(3822, 900), &mons).map(|(e, _)| e), Some(Edge::Right));
        assert!(hover_edge(p(3821, 900), &mons).is_none());
        // Shared edge on 125% (120 DPI) portrait monitor: band = 12 * 120 / 96 = 15 (3840..3854)
        assert_eq!(hover_edge(p(3854, 900), &mons).map(|(e, _)| e), Some(Edge::Top));
        assert!(hover_edge(p(3855, 900), &mons).is_none());
    }

    #[test]
    fn preview_transitions_suppress_redundant_updates() {
        let z1 = (8, 8, 952, 1024);
        let z2 = (968, 8, 1912, 1024);
        let w1 = 0x100isize;
        let w2 = 0x200isize;

        // None -> None: no hide/cancel/ShowWindow work.
        assert_eq!(preview_transition(None, w1, None), PreviewAction::Noop);
        // None -> Some(z1): single Show.
        assert_eq!(preview_transition(None, w1, Some(z1)), PreviewAction::Show(z1));
        // Some(z1) -> Some(z1) for same window: Noop (no SetWindowPos / glide / InvalidateRect).
        assert_eq!(preview_transition(Some((w1, z1)), w1, Some(z1)), PreviewAction::Noop);
        // Some(z1) -> Some(z2): single Show for the new zone.
        assert_eq!(preview_transition(Some((w1, z1)), w1, Some(z2)), PreviewAction::Show(z2));
        // Different dragged window with same rect: single Show to re-anchor z-order.
        assert_eq!(preview_transition(Some((w1, z1)), w2, Some(z1)), PreviewAction::Show(z1));
        // Some(z1) -> None: single Hide.
        assert_eq!(preview_transition(Some((w1, z1)), w1, None), PreviewAction::Hide);
    }
}
