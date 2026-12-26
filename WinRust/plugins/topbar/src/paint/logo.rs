//! Start button navigation metrics and Start/Windows logo rendering.

use super::*;

/// Persisted user choice for the Start button logo (`topbar-start-icon.txt`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u32)]
pub(crate) enum StartLogoStyle {
    FollowTheme = 0,
    Win10 = 1,
    Win11 = 2,
}

impl StartLogoStyle {
    pub(crate) fn from_opt(v: u32) -> Self {
        match v {
            1 => Self::Win10,
            2 => Self::Win11,
            _ => Self::FollowTheme,
        }
    }

    #[cfg(test)]
    pub(crate) fn next(self) -> Self {
        match self {
            Self::FollowTheme => Self::Win10,
            Self::Win10 => Self::Win11,
            Self::Win11 => Self::FollowTheme,
        }
    }
}

/// Concrete Start logo artwork to draw after applying theme fallback.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ResolvedStartLogo {
    Win7Orb,
    Win10,
    Win11,
}

pub(crate) fn resolve_start_logo(opt_val: u32, is_win7: bool) -> ResolvedStartLogo {
    match StartLogoStyle::from_opt(opt_val) {
        StartLogoStyle::FollowTheme => if is_win7 { ResolvedStartLogo::Win7Orb } else { ResolvedStartLogo::Win11 },
        StartLogoStyle::Win10 => ResolvedStartLogo::Win10,
        StartLogoStyle::Win11 => ResolvedStartLogo::Win11,
    }
}

/// Computes `(tile_px, gap_px)` for the four-square Windows 11 Start logo.
/// At 100% scale with Auto (`nav_px == None`), draws a 21 px logo (two 10 px tiles + 1 px gap)
/// when space permits, while respecting fixed navigation sizes and never clipping or overlapping.
pub(crate) fn win11_metrics(slot: i32, nav_px: Option<i32>, scale: f32, hover: f32, press: f32) -> (i32, i32) {
    let scale = scale.max(0.5);
    let gap = (scale as i32).max(1);
    let margin = (scale as i32).max(1);
    let max_total = (slot - 2 * margin).max(1);
    let max_tile = ((max_total - gap) / 2).max(1);
    let auto_tile = ((10.0 * scale).round() as i32).max(1);
    let base = app_icon::start_tile(nav_px, gap, auto_tile);
    let t = (base as f32 * (1.0 + 0.12 * hover) * (1.0 - 0.2 * press)).round() as i32;
    (t.clamp(1, max_tile), gap)
}

/// Computes the side length in pixels for the four perspective panes of the Windows 10 Start logo.
pub(crate) fn win10_side(slot: i32, nav_px: Option<i32>, scale: f32, hover: f32, press: f32, in_orb: bool) -> f32 {
    let scale = scale.max(0.5);
    let margin = (scale as i32).max(1);
    let max_side = (slot - 2 * margin).max(1) as f32;
    let min_side = 6.0f32.min(max_side);
    let base = if in_orb {
        slot as f32 * 0.40
    } else if let Some(px) = nav_px {
        px as f32
    } else {
        slot as f32 * 0.48
    };
    (base * (1.0 + 0.08 * hover) * (1.0 - 0.10 * press)).clamp(min_side, max_side)
}

/// Use the same scaled size on each bar without changing hit targets.
pub(crate) fn navigation_px(r: RECT) -> Option<i32> {
    app_icon::navigation_px(opt(Opt::NavigationIconPx), display_scale(), (r.right - r.left).min(r.bottom - r.top))
}

pub(crate) unsafe fn start_logo(dc: HDC, r: RECT, hover: f32, press: f32) {
    match resolve_start_logo(opt(Opt::StartLogo), win7()) {
        ResolvedStartLogo::Win7Orb => {
            if win7_aero() {
                // the round glass orb under the logo, brighter on hover
                let d = (r.bottom - r.top).min(r.right - r.left) as f32 * 0.94;
                let (x, y) = ((r.left + r.right) as f32 / 2.0 - d / 2.0, (r.top + r.bottom) as f32 / 2.0 - d / 2.0);
                crate::mac::fill_round(dc, x, y, d, d, d / 2.0, mix(rgb(24, 92, 168), pal().accent, 0.5 * hover), 1.0);
                crate::mac::fill_round(dc, x + d * 0.15, y + d * 0.05, d * 0.7, d * 0.42, d * 0.21, rgb(255, 255, 255), 0.25 + 0.15 * hover);
            }
            win10_logo(dc, r, hover, press, true);
        }
        ResolvedStartLogo::Win10 => win10_logo(dc, r, hover, press, false),
        ResolvedStartLogo::Win11 => win11_logo(dc, r, hover, press),
    }
}

/// The Windows 11 Start logo: four flat accent-tinted squares, growing gently on hover and squeezing on click.
unsafe fn win11_logo(dc: HDC, r: RECT, hover: f32, press: f32) {
    let slot = (r.right - r.left).min(r.bottom - r.top);
    let (t, gap) = win11_metrics(slot, navigation_px(r), display_scale(), hover, press);
    let total = 2 * t + gap;
    let x0 = (r.left + r.right - total) / 2;
    let y0 = (r.top + r.bottom - total) / 2;
    let step = t + gap;
    let tint = [mix(pal().accent, pal().text, 0.35), mix(pal().accent, pal().text, 0.15), mix(pal().accent, pal().text, 0.15), pal().accent];
    for (k, (dx, dy)) in [(0, 0), (1, 0), (0, 1), (1, 1)].into_iter().enumerate() {
        let (px, py) = (x0 + dx * step, y0 + dy * step);
        unsafe { fill(dc, RECT { left: px, top: py, right: px + t, bottom: py + t }, tint[k], sc(3)) };
    }
}

/// The Windows 10 Start logo: four light panes in a gentle perspective (the right side a little taller), growing on
/// hover and squeezing on click. Tinted to match the active theme's text and accent colours.
unsafe fn win10_logo(dc: HDC, r: RECT, hover: f32, press: f32, in_orb: bool) {
    use windows_sys::Win32::Graphics::GdiPlus::{GdipFillPolygonI, Point};
    let p = pal();
    let slot = (r.right - r.left).min(r.bottom - r.top);
    let (cx, cy) = ((r.left + r.right) as f32 / 2.0, (r.top + r.bottom) as f32 / 2.0);
    let side = win10_side(slot, navigation_px(r), display_scale(), hover, press, in_orb);
    let col = mix(p.text, p.accent, (0.55 * hover).min(1.0));
    let (x0, x1) = (cx - side / 2.0, cx + side / 2.0);
    let (tl, bl) = (cy - side * 0.42, cy + side * 0.42);
    let (tr, br) = (cy - side * 0.50, cy + side * 0.50);
    let gap = (side * 0.085).max(1.0);
    let half = gap / 2.0;
    let xm = (x0 + x1) / 2.0;
    let edge = |x: f32| {
        let t = ((x - x0) / side).clamp(0.0, 1.0);
        (tl + (tr - tl) * t, bl + (br - bl) * t)
    };
    let mut g: *mut GpGraphics = null_mut();
    if GdipCreateFromHDC(dc, &mut g) != 0 || g.is_null() {
        // no GDI+: four plain panes, better than nothing
        let q = side * 0.42;
        for (sx, sy) in [(-1.0f32, -1.0f32), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
            let l = (cx + sx * (q + gap) / 2.0 - q / 2.0).round() as i32;
            let t = (cy + sy * (q + gap) / 2.0 - q / 2.0).round() as i32;
            fill(dc, RECT { left: l, top: t, right: l + q.round() as i32, bottom: t + q.round() as i32 }, col, 0);
        }
        return;
    }
    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
    GdipSetPixelOffsetMode(g, PixelOffsetModeHalf);
    let mut br: *mut GpSolidFill = null_mut();
    let argb = 0xFF00_0000 | (col & 255) << 16 | (col & 0xFF00) | (col >> 16 & 255);
    GdipCreateSolidFill(argb, &mut br);
    let pane = |xa: f32, xb: f32, top: bool| {
        if br.is_null() {
            return;
        }
        let (ta, ba) = edge(xa);
        let (tb, bb) = edge(xb);
        let (ma, mb) = ((ta + ba) / 2.0, (tb + bb) / 2.0);
        let q = |x: f32, y: f32| Point { X: x.round() as i32, Y: y.round() as i32 };
        let pts = if top { [q(xa, ta), q(xb, tb), q(xb, mb - half), q(xa, ma - half)] } else { [q(xa, ma + half), q(xb, mb + half), q(xb, bb), q(xa, ba)] };
        GdipFillPolygonI(g, br as *mut GpBrush, pts.as_ptr(), 4, FillModeAlternate);
    };
    for (xa, xb) in [(x0, xm - half), (xm + half, x1)] {
        pane(xa, xb, true);
        pane(xa, xb, false);
    }
    if !br.is_null() {
        GdipDeleteBrush(br as *mut GpBrush);
    }
    GdipDeleteGraphics(g);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_start_logo_dispatches_all_modes_and_out_of_range() {
        assert_eq!(resolve_start_logo(0, true), ResolvedStartLogo::Win7Orb);
        assert_eq!(resolve_start_logo(0, false), ResolvedStartLogo::Win11);
        assert_eq!(resolve_start_logo(1, true), ResolvedStartLogo::Win10);
        assert_eq!(resolve_start_logo(1, false), ResolvedStartLogo::Win10);
        assert_eq!(resolve_start_logo(2, true), ResolvedStartLogo::Win11);
        assert_eq!(resolve_start_logo(2, false), ResolvedStartLogo::Win11);
        for bad in [3, 99, u32::MAX] {
            assert_eq!(resolve_start_logo(bad, true), ResolvedStartLogo::Win7Orb);
            assert_eq!(resolve_start_logo(bad, false), ResolvedStartLogo::Win11);
        }
    }

    #[test]
    fn start_logo_style_cycles_in_order_and_falls_back_on_invalid() {
        let s0 = StartLogoStyle::from_opt(0);
        assert_eq!(s0, StartLogoStyle::FollowTheme);
        let s1 = s0.next();
        assert_eq!(s1, StartLogoStyle::Win10);
        assert_eq!(s1 as u32, 1);
        let s2 = s1.next();
        assert_eq!(s2, StartLogoStyle::Win11);
        assert_eq!(s2 as u32, 2);
        assert_eq!(s2.next(), StartLogoStyle::FollowTheme);
        assert_eq!(StartLogoStyle::from_opt(42), StartLogoStyle::FollowTheme);
    }

    #[test]
    fn win11_metrics_draws_21px_at_100_percent_auto_and_respects_fixed_and_narrow_slots() {
        // 100% scale, Auto, normal 48 px bar (slot ~ 40 px): 2 * 10 + 1 = 21 px
        let (t, gap) = win11_metrics(40, None, 1.0, 0.0, 0.0);
        assert_eq!((t, gap), (10, 1));
        assert_eq!(2 * t + gap, 21);

        // 200% scale, Auto: 2 * 20 + 2 = 42 px
        let (t2, gap2) = win11_metrics(80, None, 2.0, 0.0, 0.0);
        assert_eq!((t2, gap2), (20, 2));
        assert_eq!(2 * t2 + gap2, 42);

        // Fixed navigation icon size takes precedence via app_icon::start_tile
        let (tf, gf) = win11_metrics(40, Some(24), 1.0, 0.0, 0.0);
        assert_eq!(tf, app_icon::start_tile(Some(24), gf, 10));
        assert_eq!((tf, gf), (11, 1));
        let (ts, gs) = win11_metrics(40, Some(16), 1.0, 0.0, 0.0);
        assert_eq!((ts, gs), (7, 1));

        // Narrow and tiny bar slots clamp without clipping or overlapping
        for slot in [6, 12, 18, 22] {
            let (tn, gn) = win11_metrics(slot, None, 1.0, 1.0, 0.0);
            assert!(tn >= 1 && gn >= 1);
            assert!(2 * tn + gn <= slot - 2, "slot={slot} total={} > {}", 2 * tn + gn, slot - 2);
        }
        let (tmin, gmin) = win11_metrics(2, None, 1.0, 0.0, 0.0);
        assert_eq!((tmin, gmin), (1, 1));
    }

    #[test]
    fn win10_side_respects_orb_auto_fixed_and_narrow_bounds() {
        // Win7 orb keeps original 0.40 proportion
        assert!((win10_side(40, None, 1.0, 0.0, 0.0, true) - 16.0).abs() < 0.01);
        // Standalone Auto scales cleanly and stays inside slot
        let auto = win10_side(40, None, 1.0, 0.0, 0.0, false);
        assert!((16.0..=24.0).contains(&auto), "auto={auto}");
        // Fixed navigation icon size overrides Auto when standalone
        assert!((win10_side(40, Some(28), 1.0, 0.0, 0.0, false) - 28.0).abs() < 0.01);
        // Narrow slots clamp within slot - 2*margin
        for slot in [8, 14, 20] {
            let s = win10_side(slot, Some(32), 1.0, 1.0, 0.0, false);
            assert!(s <= (slot - 2) as f32 && s >= 1.0, "slot={slot} side={s}");
        }
    }
}

