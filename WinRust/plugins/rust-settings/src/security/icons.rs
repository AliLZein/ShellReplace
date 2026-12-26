//! GDI+ vector icons, status badges, and corner hints for Security cards.

use super::*;

fn gdip_argb(color: u32) -> u32 {
    0xFF00_0000 | (color & 255) << 16 | (color & 0xFF00) | (color >> 16 & 255)
}

unsafe fn make_round_pen(color: u32, width: f32) -> *mut windows_sys::Win32::Graphics::GdiPlus::GpPen {
    use windows_sys::Win32::Graphics::GdiPlus::*;
    let mut pen = null_mut();
    unsafe {
        if GdipCreatePen1(gdip_argb(color), width, UnitPixel, &mut pen) == Ok && !pen.is_null() {
            GdipSetPenLineCap197819(pen, LineCapRound, LineCapRound, DashCapRound);
            GdipSetPenLineJoin(pen, LineJoinRound);
        }
    }
    pen
}

unsafe fn fill_disc(g: *mut windows_sys::Win32::Graphics::GdiPlus::GpGraphics, cx: f32, cy: f32, rad: f32, color: u32) {
    use windows_sys::Win32::Graphics::GdiPlus::*;
    unsafe {
        let mut path = null_mut();
        GdipCreatePath(FillModeAlternate, &mut path);
        GdipAddPathArc(path, cx - rad, cy - rad, rad * 2.0, rad * 2.0, 0.0, 360.0);
        GdipClosePathFigure(path);
        let mut br = null_mut();
        if GdipCreateSolidFill(gdip_argb(color), &mut br) == Ok && !br.is_null() {
            GdipFillPath(g, br as *mut GpBrush, path);
            GdipDeleteBrush(br as *mut GpBrush);
        }
        GdipDeletePath(path);
    }
}

unsafe fn stroke_arc(g: *mut windows_sys::Win32::Graphics::GdiPlus::GpGraphics, pen: *mut windows_sys::Win32::Graphics::GdiPlus::GpPen, cx: f32, cy: f32, rad: f32, start_deg: f32, sweep_deg: f32, closed: bool) {
    use windows_sys::Win32::Graphics::GdiPlus::*;
    unsafe {
        let mut path = null_mut();
        GdipCreatePath(FillModeAlternate, &mut path);
        GdipAddPathArc(path, cx - rad, cy - rad, rad * 2.0, rad * 2.0, start_deg, sweep_deg);
        if closed {
            GdipClosePathFigure(path);
        }
        GdipDrawPath(g, pen, path);
        GdipDeletePath(path);
    }
}

unsafe fn stroke_round_box(g: *mut windows_sys::Win32::Graphics::GdiPlus::GpGraphics, pen: *mut windows_sys::Win32::Graphics::GdiPlus::GpPen, x: f32, y: f32, w: f32, h: f32, d: f32) {
    use windows_sys::Win32::Graphics::GdiPlus::*;
    unsafe {
        let mut path = null_mut();
        GdipCreatePath(FillModeAlternate, &mut path);
        let d = d.min(w).min(h).max(0.5);
        GdipAddPathArc(path, x, y, d, d, 180.0, 90.0);
        GdipAddPathArc(path, x + w - d, y, d, d, 270.0, 90.0);
        GdipAddPathArc(path, x + w - d, y + h - d, d, d, 0.0, 90.0);
        GdipAddPathArc(path, x, y + h - d, d, d, 90.0, 90.0);
        GdipClosePathFigure(path);
        GdipDrawPath(g, pen, path);
        GdipDeletePath(path);
    }
}

unsafe fn stroke_poly(g: *mut windows_sys::Win32::Graphics::GdiPlus::GpGraphics, pen: *mut windows_sys::Win32::Graphics::GdiPlus::GpPen, pts: &[(f32, f32)], closed: bool) {
    use windows_sys::Win32::Graphics::GdiPlus::*;
    if pts.len() < 2 {
        return;
    }
    unsafe {
        let mut path = null_mut();
        GdipCreatePath(FillModeAlternate, &mut path);
        for w in pts.windows(2) {
            GdipAddPathLine(path, w[0].0, w[0].1, w[1].0, w[1].1);
        }
        if closed {
            GdipClosePathFigure(path);
        }
        GdipDrawPath(g, pen, path);
        GdipDeletePath(path);
    }
}

/// Crisp 38x38 vector card icon on a 24x24 grid + concentric vector status badge and corner hint.
pub(super) unsafe fn draw_card_art(dc: HDC, r: RECT, idx: usize, badge: Badge, is_ext: bool, dpi: i32, bg: u32, icon_color: u32, hint_color: u32) {
    use windows_sys::Win32::Graphics::GdiPlus::*;
    let mut g = null_mut();
    unsafe {
        if GdipCreateFromHDC(dc, &mut g) != Ok || g.is_null() {
            return;
        }
        GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
        GdipSetPixelOffsetMode(g, PixelOffsetModeHalf);

        let s = dpi as f32 / 96.0;
        let ox = r.left as f32 + 16.0 * s;
        let oy = r.top as f32 + 16.0 * s;
        let k = (42.0 / 24.0) * s;
        let ax = |u: f32| ox + u * k;
        let ay = |v: f32| oy + v * k;

        let pen = make_round_pen(icon_color, 2.0 * s);
        if !pen.is_null() {
            match idx {
                0 => {
                    // Shield outline
                    let mut p = null_mut();
                    GdipCreatePath(FillModeAlternate, &mut p);
                    GdipAddPathLine(p, ax(12.0), ay(2.4), ax(19.6), ay(5.4));
                    GdipAddPathLine(p, ax(19.6), ay(5.4), ax(19.6), ay(11.3));
                    GdipAddPathBezier(p, ax(19.6), ay(11.3), ax(19.6), ay(16.1), ax(16.3), ay(19.5), ax(12.0), ay(21.5));
                    GdipAddPathBezier(p, ax(12.0), ay(21.5), ax(7.7), ay(19.5), ax(4.4), ay(16.1), ax(4.4), ay(11.3));
                    GdipAddPathLine(p, ax(4.4), ay(11.3), ax(4.4), ay(5.4));
                    GdipClosePathFigure(p);
                    GdipDrawPath(g, pen, p);
                    GdipDeletePath(p);
                }
                1 => {
                    // Person head + rounded shoulder capsule
                    stroke_arc(g, pen, ax(12.0), ay(7.2), 3.5 * k, 0.0, 360.0, true);
                    let mut p = null_mut();
                    GdipCreatePath(FillModeAlternate, &mut p);
                    GdipAddPathBezier(p, ax(4.8), ay(18.2), ax(4.8), ay(14.7), ax(7.7), ay(13.2), ax(12.0), ay(13.2));
                    GdipAddPathBezier(p, ax(12.0), ay(13.2), ax(16.3), ay(13.2), ax(19.2), ay(14.7), ax(19.2), ay(18.2));
                    GdipAddPathBezier(p, ax(19.2), ay(18.2), ax(19.2), ay(19.7), ax(17.8), ay(20.3), ax(12.0), ay(20.3));
                    GdipAddPathBezier(p, ax(12.0), ay(20.3), ax(6.2), ay(20.3), ax(4.8), ay(19.7), ax(4.8), ay(18.2));
                    GdipClosePathFigure(p);
                    GdipDrawPath(g, pen, p);
                    GdipDeletePath(p);
                }
                2 => {
                    // Firewall radio tower & symmetric waves
                    fill_disc(g, ax(12.0), ay(10.5), 1.55 * k, icon_color);
                    stroke_poly(g, pen, &[(ax(12.0), ay(12.3)), (ax(12.0), ay(20.6))], false);
                    stroke_arc(g, pen, ax(12.0), ay(10.5), 4.6 * k, 138.0, 84.0, false);
                    stroke_arc(g, pen, ax(12.0), ay(10.5), 4.6 * k, -42.0, 84.0, false);
                    stroke_arc(g, pen, ax(12.0), ay(10.5), 8.2 * k, 138.0, 84.0, false);
                    stroke_arc(g, pen, ax(12.0), ay(10.5), 8.2 * k, -42.0, 84.0, false);
                }
                3 => {
                    // App & browser window
                    stroke_round_box(g, pen, ax(3.4), ay(3.8), 17.2 * k, 16.4 * k, 4.8 * k);
                    stroke_poly(g, pen, &[(ax(3.6), ay(8.8)), (ax(20.4), ay(8.8))], false);
                }
                4 => {
                    // Laptop
                    stroke_round_box(g, pen, ax(4.0), ay(5.0), 16.0 * k, 10.8 * k, 3.0 * k);
                    stroke_poly(g, pen, &[(ax(2.0), ay(19.0)), (ax(22.0), ay(19.0))], false);
                }
                5 => {
                    // Heart + ECG pulse
                    let mut top_h = null_mut();
                    GdipCreatePath(FillModeAlternate, &mut top_h);
                    GdipAddPathBezier(top_h, ax(3.8), ay(9.8), ax(3.4), ay(6.0), ax(7.8), ay(3.6), ax(12.0), ay(7.0));
                    GdipAddPathBezier(top_h, ax(12.0), ay(7.0), ax(16.2), ay(3.6), ax(20.6), ay(6.0), ax(20.2), ay(9.8));
                    GdipAddPathBezier(top_h, ax(20.2), ay(9.8), ax(20.0), ay(11.0), ax(19.6), ay(11.8), ax(19.2), ay(12.2));
                    GdipDrawPath(g, pen, top_h);
                    GdipDeletePath(top_h);

                    let mut bot_h = null_mut();
                    GdipCreatePath(FillModeAlternate, &mut bot_h);
                    GdipAddPathBezier(bot_h, ax(5.4), ay(14.2), ax(7.2), ay(16.4), ax(9.6), ay(18.4), ax(12.0), ay(20.3));
                    GdipAddPathBezier(bot_h, ax(12.0), ay(20.3), ax(14.4), ay(18.4), ax(16.8), ay(16.4), ax(18.6), ay(14.2));
                    GdipDrawPath(g, pen, bot_h);
                    GdipDeletePath(bot_h);

                    stroke_poly(g, pen, &[
                        (ax(3.0), ay(12.2)),
                        (ax(8.3), ay(12.2)),
                        (ax(10.1), ay(8.8)),
                        (ax(12.3), ay(15.6)),
                        (ax(14.1), ay(12.2)),
                        (ax(19.2), ay(12.2)),
                    ], false);
                }
                6 => {
                    // Family group (triangular 3-person cluster: back-left, back-right, front-center)
                    stroke_arc(g, pen, ax(7.2), ay(5.8), 2.1 * k, 0.0, 360.0, true);
                    let mut pl = null_mut();
                    GdipCreatePath(FillModeAlternate, &mut pl);
                    GdipAddPathBezier(pl, ax(5.8), ay(14.0), ax(3.4), ay(14.0), ax(2.8), ay(13.2), ax(2.8), ay(12.2));
                    GdipAddPathBezier(pl, ax(2.8), ay(12.2), ax(2.8), ay(10.3), ax(4.6), ay(9.4), ax(7.2), ay(9.4));
                    GdipAddPathBezier(pl, ax(7.2), ay(9.4), ax(8.0), ay(9.4), ax(8.7), ay(9.5), ax(9.2), ay(9.8));
                    GdipDrawPath(g, pen, pl);
                    GdipDeletePath(pl);

                    stroke_arc(g, pen, ax(17.0), ay(7.6), 2.2 * k, 0.0, 360.0, true);
                    let mut pr = null_mut();
                    GdipCreatePath(FillModeAlternate, &mut pr);
                    GdipAddPathBezier(pr, ax(14.8), ay(11.6), ax(15.5), ay(11.3), ax(16.2), ay(11.2), ax(17.0), ay(11.2));
                    GdipAddPathBezier(pr, ax(17.0), ay(11.2), ax(19.6), ay(11.2), ax(21.2), ay(12.3), ax(21.2), ay(14.5));
                    GdipAddPathBezier(pr, ax(21.2), ay(14.5), ax(21.2), ay(15.5), ax(20.2), ay(15.9), ax(17.4), ay(15.9));
                    GdipDrawPath(g, pen, pr);
                    GdipDeletePath(pr);

                    stroke_arc(g, pen, ax(11.2), ay(11.8), 2.5 * k, 0.0, 360.0, true);
                    let mut pf = null_mut();
                    GdipCreatePath(FillModeAlternate, &mut pf);
                    GdipAddPathBezier(pf, ax(6.0), ay(19.2), ax(6.0), ay(16.6), ax(8.1), ay(15.5), ax(11.2), ay(15.5));
                    GdipAddPathBezier(pf, ax(11.2), ay(15.5), ax(14.3), ay(15.5), ax(16.4), ay(16.6), ax(16.4), ay(19.2));
                    GdipAddPathBezier(pf, ax(16.4), ay(19.2), ax(16.4), ay(20.2), ax(15.2), ay(20.6), ax(11.2), ay(20.6));
                    GdipAddPathBezier(pf, ax(11.2), ay(20.6), ax(7.2), ay(20.6), ax(6.0), ay(20.2), ax(6.0), ay(19.2));
                    GdipClosePathFigure(pf);
                    GdipDrawPath(g, pen, pf);
                    GdipDeletePath(pf);
                }
                _ => {
                    // Protection history (counter-clockwise arrow + clock hands)
                    stroke_arc(g, pen, ax(12.4), ay(12.2), 7.8 * k, 206.0, 304.0, false);
                    stroke_poly(g, pen, &[(ax(5.4), ay(4.5)), (ax(5.4), ay(8.8)), (ax(9.7), ay(8.8))], false);
                    stroke_poly(g, pen, &[(ax(12.4), ay(7.8)), (ax(12.4), ay(12.2)), (ax(15.6), ay(14.0))], false);
                }
            }
            GdipDeletePen(pen);
        }

        // Status badge (16x16 logical px vs 42x42 icon) snapped to pixel grid for dead-center symmetry
        let cx = (r.left as f32 + 50.0 * s).round();
        let cy = (r.top as f32 + 50.0 * s).round();
        let badge_r = (8.0 * s).round();
        let ring_r = badge_r + (2.2 * s).round().max(2.0);
        match badge {
            Badge::Ok => {
                fill_disc(g, cx, cy, ring_r, bg);
                fill_disc(g, cx, cy, badge_r, rgb(46, 176, 67));
                let wpen = make_round_pen(rgb(255, 255, 255), 1.85 * s);
                if !wpen.is_null() {
                    stroke_poly(g, wpen, &[
                        (cx - 3.1 * s, cy + 0.1 * s),
                        (cx - 0.8 * s, cy + 2.4 * s),
                        (cx + 3.3 * s, cy - 2.1 * s),
                    ], false);
                    GdipDeletePen(wpen);
                }
            }
            Badge::Warn => {
                fill_disc(g, cx, cy, ring_r, bg);
                fill_disc(g, cx, cy, badge_r, rgb(240, 180, 16));
                let dpen = make_round_pen(rgb(20, 20, 20), 1.85 * s);
                if !dpen.is_null() {
                    stroke_poly(g, dpen, &[(cx, cy - 3.65 * s), (cx, cy + 0.05 * s)], false);
                    GdipDeletePen(dpen);
                }
                fill_disc(g, cx, cy + 2.95 * s, 1.0 * s, rgb(20, 20, 20));
            }
            Badge::None => {}
        }

        // Bottom-right corner vector hint (chevron `>` or open-external `↗`)
        let hx = (r.right as f32 - 19.0 * s).round();
        let hy = (r.bottom as f32 - 18.0 * s).round();
        let hpen = make_round_pen(hint_color, 1.55 * s);
        if !hpen.is_null() {
            if is_ext {
                stroke_poly(g, hpen, &[
                    (hx - 0.8 * s, hy - 4.5 * s),
                    (hx - 4.8 * s, hy - 4.5 * s),
                    (hx - 4.8 * s, hy + 4.8 * s),
                    (hx + 4.5 * s, hy + 4.8 * s),
                    (hx + 4.5 * s, hy + 0.8 * s),
                ], false);
                stroke_poly(g, hpen, &[(hx - 0.4 * s, hy + 0.4 * s), (hx + 4.8 * s, hy - 4.8 * s)], false);
                stroke_poly(g, hpen, &[
                    (hx + 1.0 * s, hy - 4.8 * s),
                    (hx + 4.8 * s, hy - 4.8 * s),
                    (hx + 4.8 * s, hy - 1.0 * s),
                ], false);
            } else {
                stroke_poly(g, hpen, &[
                    (hx - 2.2 * s, hy - 4.4 * s),
                    (hx + 2.2 * s, hy),
                    (hx - 2.2 * s, hy + 4.4 * s),
                ], false);
            }
            GdipDeletePen(hpen);
        }

        GdipDeleteGraphics(g);
    }
}

