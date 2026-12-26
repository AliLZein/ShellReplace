//! rust-settings: the window's glass. The picture behind everything (computed once per size and style, then only copied),
//! the translucent cards on it, sliders, and fading things back into that picture.

use super::*;
use windows_sys::Win32::Graphics::GdiPlus::*;
use winrust_common::style::{self, Style};

mod back;
pub(super) use back::{aurora_enabled, backdrop, dib, fade, reload_aurora, set_aurora_enabled, solid_base_color, use_aurora};

const WHITE: u32 = 0xFF_FFFF;

pub(super) fn argb(color: u32, a: f32) -> u32 {
    ((a.clamp(0.0, 1.0) * 255.0) as u32) << 24 | (color & 255) << 16 | (color & 0xFF00) | (color >> 16 & 255)
}

/// Runs `f` on an anti-aliased GDI+ canvas for `dc`, always releasing it afterwards. When `dc` draws into a `dib`, GDI+
/// writes its pixels directly: through the DC every translucent shape is read back and copied, ten times slower.
pub(super) unsafe fn with_canvas(dc: HDC, f: impl FnOnce(*mut GpGraphics)) {
    const RGB32: i32 = 0x0002_2009; // PixelFormat32bppRGB
    unsafe {
        let (mut g, mut img) = (null_mut(), null_mut());
        let mut d: DIBSECTION = std::mem::zeroed();
        let n = GetObjectW(GetCurrentObject(dc, OBJ_BITMAP as u32), size_of::<DIBSECTION>() as i32, &mut d as *mut _ as _);
        if n == size_of::<DIBSECTION>() as i32 && !d.dsBm.bmBits.is_null() && d.dsBm.bmBitsPixel == 32 && d.dsBmih.biHeight < 0 {
            GdiFlush();
            if GdipCreateBitmapFromScan0(d.dsBm.bmWidth, d.dsBm.bmHeight, d.dsBm.bmWidthBytes, RGB32, d.dsBm.bmBits as _, &mut img) == Ok && GdipGetImageGraphicsContext(img as _, &mut g) == Ok {
                let mut c: RECT = std::mem::zeroed();
                GetClipBox(dc, &mut c); // the window clips by rectangles only
                GdipSetClipRectI(g, c.left, c.top, c.right - c.left, c.bottom - c.top, CombineModeReplace);
            }
        } else {
            GdipCreateFromHDC(dc, &mut g);
        }
        if !g.is_null() {
            GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
            GdipSetPixelOffsetMode(g, PixelOffsetModeHalf);
            f(g);
            GdipDeleteGraphics(g);
        }
        if !img.is_null() {
            GdipDisposeImage(img as _);
        }
    }
}

unsafe fn rounded(x: f32, y: f32, w: f32, h: f32, d: f32) -> *mut GpPath {
    unsafe {
        let mut path = null_mut();
        GdipCreatePath(FillModeAlternate, &mut path);
        if d <= 0.5 {
            GdipAddPathRectangle(path, x, y, w, h);
            return path;
        }
        let d = d.min(w).min(h);
        GdipAddPathArc(path, x, y, d, d, 180.0, 90.0);
        GdipAddPathArc(path, x + w - d, y, d, d, 270.0, 90.0);
        GdipAddPathArc(path, x + w - d, y + h - d, d, d, 0.0, 90.0);
        GdipAddPathArc(path, x, y + h - d, d, d, 90.0, 90.0);
        GdipClosePathFigure(path);
        path
    }
}

/// Fills a rounded (sharp when `d <= 0`) rect with opacity `a`; skips empty rects and zero alpha.
pub(super) unsafe fn fill_rounded_on(g: *mut GpGraphics, r: RECT, color: u32, a: f32, d: i32) {
    if a <= 0.0 || r.right <= r.left || r.bottom <= r.top {
        return;
    }
    unsafe {
        let mut br = null_mut();
        if GdipCreateSolidFill(argb(color, a), &mut br) != Ok || br.is_null() {
            return;
        }
        let (x, y, w, h) = (r.left as f32, r.top as f32, (r.right - r.left) as f32, (r.bottom - r.top) as f32);
        if d <= 0 {
            GdipFillRectangle(g, br as *mut GpBrush, x, y, w, h);
        } else {
            let path = rounded(x, y, w, h, d as f32);
            GdipFillPath(g, br as *mut GpBrush, path);
            GdipDeletePath(path);
        }
        GdipDeleteBrush(br as *mut GpBrush);
    }
}

/// A rounded rect with a left-to-right (`across`) or top-to-bottom gradient of two ARGB colours.
unsafe fn gradient(g: *mut GpGraphics, r: RECT, from: u32, to: u32, d: i32, across: bool) {
    if r.right <= r.left || r.bottom <= r.top {
        return;
    }
    unsafe {
        let (x, y, w, h) = (r.left as f32, r.top as f32, (r.right - r.left) as f32, (r.bottom - r.top) as f32);
        let end = if across { PointF { X: x + w, Y: y } } else { PointF { X: x, Y: y + h } };
        let mut br = null_mut();
        if GdipCreateLineBrush(&PointF { X: x, Y: y }, &end, from, to, WrapModeTileFlipXY, &mut br) != Ok || br.is_null() {
            return;
        }
        let path = rounded(x, y, w, h, d as f32);
        GdipFillPath(g, br as *mut GpBrush, path);
        GdipDeletePath(path);
        GdipDeleteBrush(br as *mut GpBrush);
    }
}

pub(super) unsafe fn outline(g: *mut GpGraphics, r: RECT, color: u32, a: f32, width: f32, d: i32) {
    unsafe {
        let mut pen = null_mut();
        if GdipCreatePen1(argb(color, a), width, UnitPixel, &mut pen) != Ok || pen.is_null() {
            return;
        }
        let half = width / 2.0;
        let path = rounded(r.left as f32 + half, r.top as f32 + half, (r.right - r.left) as f32 - width, (r.bottom - r.top) as f32 - width, d as f32 - width);
        GdipDrawPath(g, pen, path);
        GdipDeletePath(path);
        GdipDeletePen(pen);
    }
}

/// A card on the picture. Glass: a white film, denser at the top, with a hairline edge; other styles get their own surface.
pub(super) unsafe fn card(g: *mut GpGraphics, r: RECT, t: &Theme, d: i32) {
    unsafe {
        if !t.glass {
            fill_rounded_on(g, r, t.card, 1.0, d);
            outline(g, r, t.sep, 1.0, 1.0, d);
        } else if t.light {
            gradient(g, r, argb(WHITE, 0.78), argb(WHITE, 0.62), d, false);
            outline(g, r, 0, 0.09, 1.0, d);
        } else {
            gradient(g, r, argb(WHITE, 0.125), argb(WHITE, 0.07), d, false);
            outline(g, r, WHITE, 0.17, 1.0, d);
        }
    }
}

/// A field, a button or a tile inside a card; `lit` 0..1 brightens it under the pointer.
pub(super) unsafe fn field(g: *mut GpGraphics, r: RECT, t: &Theme, d: i32, lit: f32) {
    unsafe {
        fill_rounded_on(g, r, t.fg, if t.light { 0.045 } else { 0.085 } + 0.06 * lit, d);
        outline(g, r, t.fg, 0.12 + 0.14 * lit, 1.0, d);
    }
}

/// The chosen thing (a page in the sidebar, a segment, a status that is fine): a tinted film with a glowing edge.
pub(super) unsafe fn chosen(g: *mut GpGraphics, r: RECT, t: &Theme, d: i32) {
    let glow = if t.light { t.accent } else { mix(t.accent, WHITE, 0.35) };
    unsafe {
        if !t.square {
            // the edge glows outwards
            for (k, a) in [(3, 0.05), (2, 0.08), (1, 0.12)] {
                fill_rounded_on(g, RECT { left: r.left - k, top: r.top - k, right: r.right + k, bottom: r.bottom + k }, glow, a, d + 2 * k);
            }
        }
        gradient(g, r, argb(mix(t.accent, WHITE, 0.5), 0.26), argb(t.accent, 0.20), d, false);
        outline(g, r, glow, 0.85, 1.3, d);
    }
}

/// A slider from `l` to `r` (device px) at height `cy`, filled to `v` in the two colours; without a value only its track.
pub(super) unsafe fn slider(g: *mut GpGraphics, l: i32, r: i32, cy: i32, v: Option<f32>, colors: (u32, u32), t: &Theme, dpi: i32) {
    let p = |v: i32| v * dpi / 96;
    let (h, rd) = (p(6), |v: i32| if t.square { 0 } else { v });
    let bar = RECT { left: l, top: cy - h / 2, right: r, bottom: cy - h / 2 + h };
    unsafe {
        fill_rounded_on(g, bar, t.fg, 0.16, rd(h));
        let Some(v) = v else { return };
        let x = l + ((r - l) as f32 * v.clamp(0.0, 1.0)) as i32;
        gradient(g, RECT { right: x, ..bar }, argb(colors.0, 1.0), argb(colors.1, 1.0), rd(h), true);
        let disc = |rad: i32, color: u32, a: f32| fill_rounded_on(g, RECT { left: x - rad, top: cy - rad, right: x + rad, bottom: cy + rad }, color, a, rd(rad * 2));
        disc(p(13), colors.1, 0.22);
        disc(p(10), WHITE, 0.92);
        disc(p(9), colors.1, 1.0);
    }
}

/// A switch that ends at `right`; `at` 0 (off) .. 1 (on), None: disabled. `warm`: the night light's amber knob.
pub(super) unsafe fn switch(g: *mut GpGraphics, right: i32, cy: i32, at: Option<f32>, t: &Theme, dpi: i32, warm: bool) {
    let p = |v: i32| v * dpi / 96;
    let (w, h, rd) = (p(42), p(24), |v: i32| if t.square { 0 } else { v });
    let r = RECT { left: right - w, top: cy - h / 2, right, bottom: cy - h / 2 + h };
    unsafe {
        let Some(at) = at else {
            fill_rounded_on(g, r, t.fg, 0.08, rd(h));
            let k = RECT { left: r.left + p(2), top: r.top + p(2), right: r.left + h - p(2), bottom: r.bottom - p(2) };
            return fill_rounded_on(g, k, t.fg, 0.25, rd(h - p(4)));
        };
        fill_rounded_on(g, r, t.fg, 0.2 * (1.0 - at), rd(h));
        let end = if warm { rgb(255, 205, 140) } else { blue(t).1 };
        gradient(g, r, argb(t.accent, at), argb(mix(t.accent, end, if warm { 0.75 } else { 0.35 }), at), rd(h), true);
        let x = r.left + p(2) + ((w - h) as f32 * at) as i32;
        let knob = if warm { mix(WHITE, rgb(255, 232, 196), at) } else { WHITE };
        fill_rounded_on(g, RECT { left: x, top: r.top + p(2), right: x + h - p(4), bottom: r.bottom - p(2) }, knob, 1.0, rd(h - p(4)));
    }
}

/// The colours of the sound's sliders: indigo to lilac, the style's own accent on the square ones.
pub(super) fn sound(t: &Theme) -> (u32, u32) {
    if t.square { blue(t) } else { (rgb(112, 112, 242), rgb(196, 170, 255)) }
}

/// The colours of the screen's slider and of a switch that is on.
pub(super) fn blue(t: &Theme) -> (u32, u32) {
    (t.accent, mix(t.accent, if t.glass { rgb(200, 245, 255) } else { WHITE }, 0.65))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn colours_keep_their_channels() {
        assert_eq!(argb(rgb(1, 2, 3), 1.0), 0xFF01_0203);
        assert_eq!(argb(rgb(1, 2, 3), 0.0), 0x0001_0203);
    }
}
