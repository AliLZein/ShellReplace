//! What Windows 98 and 7 add on top of a flat fill: 3D bevels and etched lines, or Aero glass. Win7 Dark stays flat.
use super::{Style, pal, rgb, style};
use windows_sys::Win32::Foundation::RECT;
use windows_sys::Win32::Graphics::{Gdi::*, GdiPlus::*};

fn luma(c: u32) -> u32 {
    ((c & 255) * 30 + (c >> 8 & 255) * 59 + (c >> 16 & 255) * 11) / 100
}

/// Darker than the window face reads as pressed (the pressed and focused fills).
fn sunken(c: u32, face: u32) -> bool {
    luma(c) + 8 < luma(face)
}

unsafe fn solid(dc: HDC, l: i32, t: i32, r: i32, b: i32, c: u32) {
    unsafe {
        let old = SetDCBrushColor(dc, c);
        FillRect(dc, &RECT { left: l, top: t, right: r, bottom: b }, GetStockObject(DC_BRUSH) as HBRUSH);
        SetDCBrushColor(dc, old);
    }
}

/// Call right after filling `r` with colour `c`; `rad` > 0 means a button, card or field rather than a plain area.
/// Does nothing in the other styles. Win7's gloss needs GDI+ started by the program.
///
/// # Safety
/// `dc` must be a valid device context for the whole call.
pub unsafe fn finish(dc: HDC, r: RECT, c: u32, rad: i32) {
    let s = style();
    if !matches!(s, Style::Win98 | Style::Win7) {
        return;
    }
    let RECT { left: l, top: t, right, bottom: b } = r;
    let (w, h) = (right - l, b - t);
    unsafe {
        let px = (GetDeviceCaps(dc, LOGPIXELSX as _) / 96).max(1);
        if s == Style::Win98 {
            if rad <= 0 {
                // a hairline separator gets its white twin: the etched groove
                if c == pal().line && h <= 2 * px && w > 8 * px {
                    solid(dc, l, b, right, b + px, rgb(255, 255, 255));
                } else if c == pal().line && w <= 2 * px && h > 8 * px {
                    solid(dc, right, t, right + px, b, rgb(255, 255, 255));
                }
                return;
            }
            // small marks, and dots or pills (the radius is the whole side), stay flat
            if w < 12 * px || h < 12 * px || rad >= w.min(h) {
                return;
            }
            let (white, light, dark, black) = (rgb(255, 255, 255), rgb(223, 223, 223), rgb(128, 128, 128), rgb(10, 10, 10));
            let [outer_tl, inner_tl, inner_br, outer_br] = if sunken(c, pal().bg) { [dark, black, light, white] } else { [white, light, dark, black] };
            for (i, tl, br) in [(0, outer_tl, outer_br), (px, inner_tl, inner_br)] {
                solid(dc, l + i, t + i, right - i, t + i + px, tl);
                solid(dc, l + i, t + i, l + i + px, b - i, tl);
                solid(dc, l + i, b - i - px, right - i, b - i, br);
                solid(dc, right - i - px, t + i, right - i, b - i, br);
            }
        } else if rad > 0 && rad < w.min(h) && w >= 12 * px && h >= 12 * px && h <= 56 * px {
            // glass: a lighter upper half and a thin bright rim; large panels stay plain
            let mut g: *mut GpGraphics = std::ptr::null_mut();
            if GdipCreateFromHDC(dc, &mut g) != 0 || g.is_null() {
                return;
            }
            let white = |a: u32| a << 24 | 0x00FF_FFFF;
            let e = (rad / 2).clamp(px, w / 3);
            let mut br: *mut GpSolidFill = std::ptr::null_mut();
            GdipCreateSolidFill(white(36), &mut br);
            GdipFillRectangleI(g, br as *mut GpBrush, l + px, t + px, w - 2 * px, h / 2 - px);
            GdipSetSolidFillColor(br, white(70));
            for (x, y, cw, ch) in [(l + e, t, w - 2 * e, px), (l + e, b - px, w - 2 * e, px), (l, t + e, px, h - 2 * e), (right - px, t + e, px, h - 2 * e)] {
                GdipFillRectangleI(g, br as *mut GpBrush, x, y, cw, ch);
            }
            GdipDeleteBrush(br as *mut GpBrush);
            GdipDeleteGraphics(g);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pressed_fills_sink_and_hover_fills_do_not() {
        let face = rgb(192, 192, 192);
        assert!(sunken(rgb(160, 160, 160), face) && sunken(rgb(0, 0, 128), face));
        assert!(!sunken(face, face) && !sunken(rgb(212, 208, 200), face));
    }
}
