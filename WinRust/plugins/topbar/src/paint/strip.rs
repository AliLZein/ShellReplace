//! Repaint the widgets in the last full frame without redrawing the other controls.

use super::*;
use super::surface::{bg_layer, composite_pixel};

thread_local! {
    // Both horizontal layouts reserve Argus after the widgets.
    static SLOT: Cell<(i32, i32, i32)> = const { Cell::new((0, 0, 0)) }; // left, right, inset
    // Key of the style, palette, opacity and geometry rendered in the last full frame.
    static FRAME_KEY: Cell<u64> = const { Cell::new(0) };
}

fn frame_key(cr: RECT, alpha: u8) -> u64 {
    let p = pal();
    let s = style();
    super::surface::key_of((cr.right, cr.bottom, vert(), at_top(), i18n::style::side() == i18n::style::Side::Left, s.light(), format!("{s:?}"), [p.bg, p.text, p.line, p.accent, p.hover], SCALE.get().to_bits(), crate::opt(Opt::FlatBar) != 0, alpha))
}

pub(super) unsafe fn note_frame(cr: RECT, alpha: u8) {
    FRAME_KEY.set(frame_key(cr, alpha));
}

// Leave the tray's attention dot in the leading gap before the first pill or CPU meter.
fn strip_left(x: i32) -> i32 { x + sc(2) }

pub(crate) unsafe fn draw_widgets(dc: HDC, l: &Layout, top: i32, bot: i32) {
    if !second::lent() { // another monitor's dock has them elsewhere
        SLOT.set((l.wid.0, l.wid.1 - argus::width(), top));
    }
    widgets::paint(dc, l.wid.0, top, bot);
}

pub(crate) unsafe fn invalidate_widgets(hwnd: HWND) {
    if hwnd.is_null() || vert() { return; }
    let (left, right, _) = SLOT.get();
    if widgets::width() != right - left {
        InvalidateRect(hwnd, null(), 0); // a mod added, removed or widened a pill: the tray moves too
    } else if left < right {
        let mut cr: RECT = zeroed();
        GetClientRect(hwnd, &mut cr);
        InvalidateRect(hwnd, &RECT { left: strip_left(left), right, ..cr }, 0);
    }
}

pub(super) unsafe fn repaint(hwnd: HWND, wdc: HDC, dc: HDC, bits: *mut u32, cr: RECT, d: RECT, alpha: u8) -> bool {
    let (w, h) = (cr.right, cr.bottom);
    let (x, end, inset) = SLOT.get();
    let (left, right) = super::scope::paint_span((w, h), [d.left, d.top, d.right, d.bottom], (strip_left(x), end));
    if (left, right) == (0, w) || crate::dim::amount(hwnd) > 0 { return false; } // only the full repaint darkens a dimmed bar

    let glass = style().glass();
    if !super::scope::strip_matches(FRAME_KEY.get(), frame_key(cr, alpha)) {
        if alpha == 255 && !glass { InvalidateRect(hwnd, null(), 0); }
        return false; // theme, palette, opacity or layout changed since the last full frame
    }
    let strip = RECT { left, right, ..cr };
    let draw = || {
        let _frame = glass.then(|| liquid::frame(dc, bits, w, h));
        let _pm = winrust_common::dwrite::premultiplied_scope(!glass && alpha < 255);
        SetBkMode(dc, TRANSPARENT as i32);
        let old = SelectObject(dc, bar_fonts()[0]);
        widgets::paint(dc, x, inset, h - inset);
        SelectObject(dc, old);
    };
    if glass {
        if !liquid::repaint_strip(hwnd, bits, w, strip, draw) { return false; }
    } else {
        if BitBlt(dc, left, 0, right - left, h, bg_layer(wdc, cr), left, 0, SRCCOPY) == 0 { return false; }
        if bits.is_null() {
            draw();
            return BitBlt(wdc, left, 0, right - left, h, dc, left, 0, SRCCOPY) != 0;
        }
        // The rest of the DIB is already premultiplied. Only snapshot and composite these columns.
        let pixels = || {
            GdiFlush();
            std::slice::from_raw_parts_mut(bits, (w * h) as usize).chunks_exact_mut(w as usize)
                .flat_map(|row| &mut row[left as usize..right as usize])
        };
        let bg: Vec<_> = pixels().map(|p| { *p &= 0x00FF_FFFF; *p }).collect();
        draw();
        pixels().zip(bg).for_each(|(p, b)| *p = composite_pixel(b, *p, alpha));
    }
    let size = SIZE { cx: w, cy: h };
    let from = POINT { x: 0, y: 0 };
    let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
    let info = UPDATELAYEREDWINDOWINFO {
        cbSize: size_of::<UPDATELAYEREDWINDOWINFO>() as u32, psize: &size, hdcSrc: dc, pptSrc: &from,
        pblend: &blend, dwFlags: ULW_ALPHA, prcDirty: &strip, ..zeroed()
    };
    UpdateLayeredWindowIndirect(hwnd, &info) != 0
}
