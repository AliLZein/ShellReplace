//! Painting a drawn mod widget (#{ draw: [...] }): its parts in the theme's colours, anti-aliased through GDI+.
//! Shapes only take the text colour and shades mixed from the pill and the text, so a widget looks like
//! the bar it sits on in every theme.

use super::*;
use super::parts::layout;
use windows_sys::Win32::Graphics::GdiPlus as gp;
use winrust_common::mods::parts::{Icon, Part};

/// The parts' content width at this scale (the pill adds its padding).
pub(super) unsafe fn content_width(dc: HDC, f: HFONT, parts: &[Part]) -> i32 {
    layout(parts, |t| text_size(dc, f, t).0, sc).1
}

/// Paints `parts` centred in `r`; `pill` is the colour under them (a shape cut out of another is cut in it).
pub(super) unsafe fn pill(dc: HDC, f: HFONT, parts: &[Part], r: RECT, pill: u32) {
    let (pos, w) = layout(parts, |t| text_size(dc, f, t).0, sc);
    let x0 = r.left + (r.right - r.left - w) / 2;
    let mid = (r.top + r.bottom) / 2;
    let p = pal();
    let track = mix(pill, p.text, 0.16);
    let older = mix(pill, p.text, 0.55); // past graph bars: the theme's text, softened (an accent may be as dim as the track)
    SelectObject(dc, f);
    for (part, &(dx, w)) in parts.iter().zip(&pos) {
        let x = x0 + dx;
        match part {
            Part::Text(t) => text(dc, t, RECT { left: x, top: r.top, right: x + w + sc(2), bottom: r.bottom }, p.text, DT_LEFT),
            Part::Graph(v) => {
                let h = sc(16);
                for (i, &pct) in v.iter().enumerate() {
                    let b = RECT { left: x + sc(i as i32 * 4), right: x + sc(i as i32 * 4 + 3), top: mid - h / 2, bottom: mid - h / 2 + h };
                    fill(dc, b, track, sc(2));
                    let level = ((h * pct as i32 + 50) / 100).max(sc(2));
                    fill(dc, RECT { top: b.bottom - level, ..b }, if i + 1 == v.len() { p.text } else { older }, sc(2));
                }
            }
            Part::Meter(v) => {
                let b = RECT { left: x, right: x + w, top: mid - sc(3), bottom: mid + sc(3) };
                fill(dc, b, track, sc(6));
                if *v > 0 {
                    fill(dc, RECT { right: x + (w * *v as i32 / 100).max(sc(6)), ..b }, p.text, sc(6));
                }
            }
            Part::Ring(v) => ring(dc, x as f32 + w as f32 / 2.0, mid as f32, w as f32, *v, track, p.text),
            Part::Battery(v, charging) => battery(dc, x, mid, *v, *charging, pill),
            Part::Icon(i) => icon(dc, *i, x as f32, mid as f32, w as f32, p.text, pill),
        }
    }
}

/// A battery like the bar's own: outline, the charge, the nub; a bolt over it while charging.
unsafe fn battery(dc: HDC, x: i32, mid: i32, pct: u8, charging: bool, pill: u32) {
    let col = battery_color(pct as i32, charging, false, pal().text);
    let (bw, bh) = (sc(22), sc(11));
    let by = mid - bh / 2;
    fill(dc, RECT { left: x, top: by, right: x + bw, bottom: by + bh }, col, sc(4));
    fill(dc, RECT { left: x + sc(1), top: by + sc(1), right: x + bw - sc(1), bottom: by + bh - sc(1) }, pill, sc(3));
    let inner = bw - sc(4);
    fill(dc, RECT { left: x + sc(2), top: by + sc(2), right: x + sc(2) + (inner * pct as i32 / 100).max(sc(1)), bottom: by + bh - sc(2) }, col, sc(2));
    fill(dc, RECT { left: x + bw + sc(1), top: by + sc(3), right: x + bw + sc(3), bottom: by + bh - sc(3) }, col, sc(1));
    if charging {
        if let Some(cv) = Canvas::on(dc) {
            let (s, cx, top) = (sc(15) as f32, (x + bw / 2) as f32, mid as f32 - sc(15) as f32 / 2.0);
            let pts = [(0.6, 0.0), (0.0, 0.6), (0.4, 0.6), (0.3, 1.0), (1.0, 0.4), (0.6, 0.4), (0.8, 0.0)].map(|(a, b)| (cx - s * 0.33 + s * 0.66 * a, top + s * b));
            cv.poly(pill, &pts, sc(1) as f32);
            cv.poly(pal().text, &pts, 0.0);
        }
    }
}

unsafe fn ring(dc: HDC, cx: f32, cy: f32, d: f32, pct: u8, track: u32, c: u32) {
    let Some(cv) = Canvas::on(dc) else { return };
    let t = (d * 0.16).max(1.5);
    let d = d - t;
    cv.arc(track, t, cx, cy, d, 0.0, 360.0);
    if pct > 0 {
        cv.arc(c, t, cx, cy, d, -90.0, 360.0 * pct as f32 / 100.0);
    }
}

/// An icon in an `s` px box whose left edge is `x`, centred on `cy`.
unsafe fn icon(dc: HDC, i: Icon, x: f32, cy: f32, s: f32, c: u32, pill: u32) {
    let Some(cv) = Canvas::on(dc) else { return };
    let y = cy - s / 2.0;
    let (cx, t) = (x + s / 2.0, (s * 0.09).max(1.2));
    let sun = |cx: f32, cy: f32, k: f32| {
        cv.disc(c, cx, cy, s * 0.44 * k);
        for n in 0..8 {
            let a = n as f32 * std::f32::consts::FRAC_PI_4;
            let (dx, dy) = (a.cos(), a.sin());
            cv.line(c, t * k.max(0.8), cx + dx * s * 0.34 * k, cy + dy * s * 0.34 * k, cx + dx * s * 0.48 * k, cy + dy * s * 0.48 * k);
        }
    };
    match i {
        Icon::Sun => sun(cx, cy, 1.0),
        Icon::Moon => {
            cv.disc(c, cx, cy, s * 0.72);
            cv.disc(pill, cx + s * 0.22, cy - s * 0.16, s * 0.62);
        }
        Icon::Cloud => cv.cloud(c, x, y, s, 0.0),
        Icon::Partly => {
            sun(x + s * 0.34, y + s * 0.34, 0.66);
            cv.cloud(pill, x + s * 0.14, y + s * 0.16, s * 0.86, t * 1.2); // a margin between the sun and the cloud
            cv.cloud(c, x + s * 0.14, y + s * 0.16, s * 0.86, 0.0);
        }
        Icon::Rain | Icon::Snow | Icon::Storm => {
            cv.cloud(c, x, y - s * 0.14, s, 0.0);
            for k in 0..3 {
                let lx = x + s * (0.3 + 0.2 * k as f32);
                match i {
                    Icon::Rain => cv.line(c, t, lx, y + s * 0.74, lx - s * 0.07, y + s * 0.94),
                    Icon::Snow => cv.disc(c, lx - s * 0.03, y + s * 0.84, s * 0.13),
                    _ => {}
                }
            }
            if i == Icon::Storm {
                let pts = [(0.56, 0.58), (0.4, 0.8), (0.5, 0.8), (0.44, 1.0), (0.64, 0.74), (0.54, 0.74), (0.62, 0.58)].map(|(a, b)| (x + s * a, y + s * b));
                cv.poly(c, &pts, 0.0);
            }
        }
        Icon::Fog => {
            for (k, (a, b)) in [(0.14, 0.86), (0.24, 0.92), (0.1, 0.72)].into_iter().enumerate() {
                let ly = y + s * (0.3 + 0.2 * k as f32);
                cv.line(c, t * 1.1, x + s * a, ly, x + s * b, ly);
            }
        }
        Icon::Up => cv.poly(c, &[(cx, y + s * 0.26), (x + s * 0.8, y + s * 0.7), (x + s * 0.2, y + s * 0.7)], 0.0),
        Icon::Down => cv.poly(c, &[(cx, y + s * 0.74), (x + s * 0.8, y + s * 0.3), (x + s * 0.2, y + s * 0.3)], 0.0),
        Icon::Dot => cv.disc(c, cx, cy, s * 0.42),
        Icon::Clock => {
            cv.arc(c, t, cx, cy, s * 0.8, 0.0, 360.0);
            cv.line(c, t, cx, cy, cx, cy - s * 0.26);
            cv.line(c, t, cx, cy, cx + s * 0.18, cy);
        }
    }
}

fn argb(c: u32) -> u32 {
    0xFF00_0000 | (c & 255) << 16 | (c & 0xFF00) | (c >> 16 & 255)
}

/// A GDI+ canvas over the bar's DC, freed when dropped.
struct Canvas(*mut gp::GpGraphics);

impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe { gp::GdipDeleteGraphics(self.0) };
    }
}

impl Canvas {
    unsafe fn on(dc: HDC) -> Option<Canvas> {
        let g = crate::mac::canvas(dc);
        (!g.is_null()).then_some(Canvas(g))
    }

    unsafe fn with_brush(&self, c: u32, f: impl FnOnce(*mut gp::GpBrush)) {
        let mut b: *mut gp::GpSolidFill = null_mut();
        if gp::GdipCreateSolidFill(argb(c), &mut b) == 0 {
            f(b as *mut gp::GpBrush);
            gp::GdipDeleteBrush(b as *mut gp::GpBrush);
        }
    }

    unsafe fn with_pen(&self, c: u32, w: f32, f: impl FnOnce(*mut gp::GpPen)) {
        let mut p: *mut gp::GpPen = null_mut();
        if gp::GdipCreatePen1(argb(c), w, gp::UnitPixel, &mut p) == 0 {
            gp::GdipSetPenStartCap(p, gp::LineCapRound);
            gp::GdipSetPenEndCap(p, gp::LineCapRound);
            gp::GdipSetPenLineJoin(p, gp::LineJoinRound);
            f(p);
            gp::GdipDeletePen(p);
        }
    }

    unsafe fn disc(&self, c: u32, cx: f32, cy: f32, d: f32) {
        self.with_brush(c, |b| _ = gp::GdipFillEllipse(self.0, b, cx - d / 2.0, cy - d / 2.0, d, d));
    }

    unsafe fn line(&self, c: u32, w: f32, x1: f32, y1: f32, x2: f32, y2: f32) {
        self.with_pen(c, w, |p| _ = gp::GdipDrawLine(self.0, p, x1, y1, x2, y2));
    }

    unsafe fn arc(&self, c: u32, w: f32, cx: f32, cy: f32, d: f32, start: f32, sweep: f32) {
        self.with_pen(c, w, |p| _ = gp::GdipDrawArc(self.0, p, cx - d / 2.0, cy - d / 2.0, d, d, start, sweep));
    }

    /// A filled polygon; `grow` > 0 also strokes its edge that wide (a margin cut round it).
    unsafe fn poly(&self, c: u32, pts: &[(f32, f32)], grow: f32) {
        let pts: Vec<gp::PointF> = pts.iter().map(|&(x, y)| gp::PointF { X: x, Y: y }).collect();
        self.with_brush(c, |b| _ = gp::GdipFillPolygon(self.0, b, pts.as_ptr(), pts.len() as i32, gp::FillModeAlternate));
        if grow > 0.0 {
            self.with_pen(c, grow * 2.0, |p| _ = gp::GdipDrawPolygon(self.0, p, pts.as_ptr(), pts.len() as i32));
        }
    }

    /// A cloud in an `s` px box at (x, y): three puffs on a flat base; `grow` widens it all round.
    unsafe fn cloud(&self, c: u32, x: f32, y: f32, s: f32, grow: f32) {
        self.disc(c, x + s * 0.3, y + s * 0.62, s * 0.36 + 2.0 * grow);
        self.disc(c, x + s * 0.52, y + s * 0.48, s * 0.5 + 2.0 * grow);
        self.disc(c, x + s * 0.72, y + s * 0.62, s * 0.34 + 2.0 * grow);
        let (l, r, t, b) = (x + s * 0.3, x + s * 0.72, y + s * 0.5, y + s * 0.8 + grow);
        self.poly(c, &[(l, t), (r, t), (r, b), (l, b)], 0.0);
    }
}
