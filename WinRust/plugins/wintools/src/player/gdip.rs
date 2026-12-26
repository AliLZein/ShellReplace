//! Anti-aliased shapes through GDI+ for the hand-painted Player: plain GDI rounds and glyphs look jagged at small sizes.
use super::paint::inset;
use super::state::r;
use crate::{draw, gui::*};
use windows_sys::Win32::Graphics::Gdi::HDC;
use winrust_common::style;
use std::ptr::null_mut;
use windows_sys::Win32::Graphics::GdiPlus::*;

pub fn start() {
    unsafe {
        let (mut token, mut input): (usize, GdiplusStartupInput) = (0, std::mem::zeroed());
        input.GdiplusVersion = 1;
        GdiplusStartup(&mut token, &input, null_mut());
    }
}

fn argb(c: u32) -> u32 {
    0xFF00_0000 | ((c & 255) << 16) | (c & 0xFF00) | (c >> 16 & 255)
}

fn paint(dc: HDC, f: impl FnOnce(*mut GpGraphics)) -> bool {
    unsafe {
        let mut gr: *mut GpGraphics = null_mut();
        if GdipCreateFromHDC(dc, &mut gr) != 0 || gr.is_null() {
            return false;
        }
        GdipSetSmoothingMode(gr, SmoothingModeAntiAlias);
        GdipSetPixelOffsetMode(gr, PixelOffsetModeHalf);
        f(gr);
        GdipDeleteGraphics(gr);
        true
    }
}

fn rr_path(x: f32, y: f32, w: f32, h: f32, d: f32) -> *mut GpPath {
    unsafe {
        let mut path: *mut GpPath = null_mut();
        GdipCreatePath(FillModeAlternate, &mut path);
        let d = d.min(w).min(h).max(0.0);
        if d <= 0.0 {
            GdipAddPathRectangle(path, x, y, w, h);
        } else {
            GdipAddPathArc(path, x, y, d, d, 180.0, 90.0);
            GdipAddPathArc(path, x + w - d, y, d, d, 270.0, 90.0);
            GdipAddPathArc(path, x + w - d, y + h - d, d, d, 0.0, 90.0);
            GdipAddPathArc(path, x, y + h - d, d, d, 90.0, 90.0);
            GdipClosePathFigure(path);
        }
        path
    }
}

unsafe fn fill_path(gr: *mut GpGraphics, path: *mut GpPath, colour: u32) {
    unsafe {
        let mut br: *mut GpSolidFill = null_mut();
        if GdipCreateSolidFill(argb(colour), &mut br) == 0 && !br.is_null() {
            GdipFillPath(gr, br as *mut GpBrush, path);
            GdipDeleteBrush(br as *mut GpBrush);
        }
    }
}

/// Filled rounded rectangle; `d` is the corner diameter. Square styles get sharp corners.
pub fn round_fill(dc: HDC, rc: RECT, colour: u32, d: i32) {
    let (w, h) = ((rc.right - rc.left) as f32, (rc.bottom - rc.top) as f32);
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    let d = if style::style().square() { 0.0 } else { d.min(rc.right - rc.left).min(rc.bottom - rc.top).max(0) as f32 };
    let ok = paint(dc, |gr| unsafe {
        let path = rr_path(rc.left as f32, rc.top as f32, w, h, d);
        fill_path(gr, path, colour);
        GdipDeletePath(path);
    });
    if !ok {
        draw::fill(dc, &rc, colour);
    }
}

/// A rounded rectangle with an optional 1 px border inside its bounds.
pub fn panel(dc: HDC, rc: RECT, fill: u32, border: Option<u32>, d: i32) {
    match border {
        Some(b) => {
            round_fill(dc, rc, b, d);
            round_fill(dc, inset(rc, 1, 1), fill, (d - 2).max(0));
        }
        None => round_fill(dc, rc, fill, d),
    }
}

pub fn circle(dc: HDC, cx: f32, cy: f32, diam: f32, colour: u32) {
    if diam <= 0.0 {
        return;
    }
    let ok = paint(dc, |gr| unsafe {
        let mut br: *mut GpSolidFill = null_mut();
        if GdipCreateSolidFill(argb(colour), &mut br) == 0 && !br.is_null() {
            GdipFillEllipse(gr, br as *mut GpBrush, cx - diam / 2.0, cy - diam / 2.0, diam, diam);
            GdipDeleteBrush(br as *mut GpBrush);
        }
    });
    if !ok {
        let h = (diam / 2.0).round() as i32;
        let (x, y) = (cx.round() as i32, cy.round() as i32);
        draw::fill(dc, &r(x - h, y - h, x + h, y + h), colour);
    }
}

/// Filled polygon with rounded corners (`round` = corner radius in pixels).
pub fn poly(dc: HDC, pts: &[(f32, f32)], colour: u32, round: f32) {
    if pts.len() < 3 {
        return;
    }
    paint(dc, |gr| unsafe {
        let pf: Vec<PointF> = pts.iter().map(|&(x, y)| PointF { X: x, Y: y }).collect();
        let mut path: *mut GpPath = null_mut();
        GdipCreatePath(FillModeWinding, &mut path);
        GdipAddPathPolygon(path, pf.as_ptr(), pf.len() as i32);
        if round > 0.0 {
            let mut pen: *mut GpPen = null_mut();
            if GdipCreatePen1(argb(colour), round * 2.0, UnitPixel, &mut pen) == 0 && !pen.is_null() {
                GdipSetPenLineJoin(pen, LineJoinRound);
                let mut wide: *mut GpPath = null_mut();
                if GdipClonePath(path, &mut wide) == 0 && !wide.is_null() {
                    GdipWidenPath(wide, pen, null_mut(), 0.25);
                    fill_path(gr, wide, colour);
                    GdipDeletePath(wide);
                }
                GdipDeletePen(pen);
            }
        } else {
            fill_path(gr, path, colour);
        }
        GdipDeletePath(path);
    });
}

pub fn arc(dc: HDC, cx: f32, cy: f32, radius: f32, colour: u32, width: f32, start: f32, sweep: f32) {
    if radius <= 0.0 {
        return;
    }
    paint(dc, |gr| unsafe {
        let mut path: *mut GpPath = null_mut();
        GdipCreatePath(FillModeAlternate, &mut path);
        GdipAddPathArc(path, cx - radius, cy - radius, radius * 2.0, radius * 2.0, start, sweep);
        let mut pen: *mut GpPen = null_mut();
        if GdipCreatePen1(argb(colour), width, UnitPixel, &mut pen) == 0 && !pen.is_null() {
            GdipSetPenStartCap(pen, LineCapRound);
            GdipSetPenEndCap(pen, LineCapRound);
            GdipDrawPath(gr, pen, path);
            GdipDeletePen(pen);
        }
        GdipDeletePath(path);
    });
}

pub fn line(dc: HDC, x1: f32, y1: f32, x2: f32, y2: f32, colour: u32, width: f32) {
    paint(dc, |gr| unsafe {
        let mut pen: *mut GpPen = null_mut();
        if GdipCreatePen1(argb(colour), width, UnitPixel, &mut pen) == 0 && !pen.is_null() {
            GdipSetPenStartCap(pen, LineCapRound);
            GdipSetPenEndCap(pen, LineCapRound);
            GdipDrawLine(gr, pen, x1, y1, x2, y2);
            GdipDeletePen(pen);
        }
    });
}

/// Soft vertical gradient (for the audio stage). False when GDI+ is not available.
pub fn gradient(dc: HDC, rc: RECT, top: u32, bottom: u32) -> bool {
    paint(dc, |gr| unsafe {
        let (p1, p2) = (Point { X: rc.left, Y: rc.top }, Point { X: rc.left, Y: rc.bottom });
        let mut br: *mut GpLineGradient = null_mut();
        if GdipCreateLineBrushI(&p1, &p2, argb(top), argb(bottom), WrapModeTile, &mut br) == 0 && !br.is_null() {
            GdipFillRectangleI(gr, br as *mut GpBrush, rc.left, rc.top, rc.right - rc.left, rc.bottom - rc.top);
            GdipDeleteBrush(br as *mut GpBrush);
        }
    })
}
