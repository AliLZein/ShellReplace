use std::ffi::c_void;
use std::mem::{size_of, zeroed};

use windows::Win32::Foundation::RECT as WRECT;
use windows::Win32::Graphics::Direct2D::Common::{D2D1_COLOR_F, D2D_RECT_F};
use windows::Win32::Graphics::Direct2D::{
    D2D1_DRAW_TEXT_OPTIONS, D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_MEASURING_MODE_NATURAL, DWRITE_TEXT_METRICS, IDWriteTextFormat,
};
use windows::Win32::Graphics::Gdi::HDC as WHDC;
use windows_sys::Win32::Foundation::RECT;
use windows_sys::Win32::Graphics::Gdi::{
    DT_CALCRECT, DrawTextW, GetCurrentObject, GetObjectW, HDC, LOGFONTW, OBJ_FONT, SetTextColor,
};

use super::engine::{is_premultiplied, with_engine};
use super::{FontSpec, FormatKey, colorref_to_rgb, parse_flags};

struct Label {
    font: windows_sys::Win32::Graphics::Gdi::HGDIOBJ, area: RECT, rgb: u32, style: u32,
    rect: D2D_RECT_F, clip: D2D_RECT_F, color: D2D1_COLOR_F,
    format: IDWriteTextFormat, flags: D2D1_DRAW_TEXT_OPTIONS, text: Vec<u16>,
}

thread_local! {
    static LABELS: std::cell::RefCell<Option<TextFrame>> = const { std::cell::RefCell::new(None) };
}

struct TextFrame {
    dc: HDC, bounds: WRECT, premul: bool, labels: Vec<Label>,
}

mod frame;
mod runs;
pub use frame::{begin_text_frame, finish_text_frame, flush_text_frame};
pub use runs::{Run, draw_runs, draw_text_batch};

unsafe fn active_font(dc: HDC) -> Option<FontSpec> {
    let hfont = unsafe { GetCurrentObject(dc, OBJ_FONT as u32) };
    if hfont.is_null() {
        return None;
    }
    let mut lf: LOGFONTW = unsafe { zeroed() };
    let got = unsafe { GetObjectW(hfont, size_of::<LOGFONTW>() as i32, &mut lf as *mut _ as *mut c_void) };
    if got < size_of::<LOGFONTW>() as i32 {
        return None;
    }
    let end = lf.lfFaceName.iter().position(|&c| c == 0).unwrap_or(lf.lfFaceName.len());
    let face = String::from_utf16_lossy(&lf.lfFaceName[..end]);
    if face.is_empty() {
        return None;
    }
    let px = lf.lfHeight.unsigned_abs() as i32;
    let px = if px == 0 { 13 } else { px };
    let weight = if lf.lfWeight <= 0 { 400 } else { lf.lfWeight.clamp(1, 999) };
    Some(FontSpec { face, px, weight, italic: lf.lfItalic != 0 })
}

fn draw_options(no_clip: bool) -> D2D1_DRAW_TEXT_OPTIONS {
    let base = D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT;
    if no_clip { base } else { base | D2D1_DRAW_TEXT_OPTIONS_CLIP }
}

unsafe fn gdi_fallback(dc: HDC, text: &str, mut r: RECT, color: u32, flags: u32) {
    let w: Vec<u16> = text.encode_utf16().chain([0]).collect();
    unsafe {
        SetTextColor(dc, color);
        DrawTextW(dc, w.as_ptr(), -1, &mut r, flags);
    }
}

/// Draws `text` into `r` on `dc` using the `HFONT` currently selected in `dc`, rendered with DirectWrite.
/// Falls back to GDI `DrawTextW` if Direct2D/DirectWrite is unavailable or fails.
///
/// # Safety
/// `dc` must be a valid Win32 device context for the duration of the call.
pub unsafe fn draw_text(dc: HDC, text: &str, r: RECT, color: u32, flags: u32) -> bool {
    unsafe { draw_text_clipped(dc, text, r, r, color, flags) }
}

/// Draws `text` into `r` clipped strictly to `clip` via `BindDC` sub-rect (needed when `r` extends
/// outside a scrolled input field, because `BindDC` does not reliably honor GDI `IntersectClipRect`).
///
/// # Safety
/// `dc` must be a valid Win32 device context for the duration of the call.
pub unsafe fn draw_text_clipped(
    dc: HDC,
    text: &str,
    r: RECT,
    clip: RECT,
    color: u32,
    flags: u32,
) -> bool {
    if text.is_empty() || r.right <= r.left || r.bottom <= r.top || clip.right <= clip.left || clip.bottom <= clip.top {
        return true;
    }
    let Some(spec) = (unsafe { active_font(dc) }) else {
        unsafe { gdi_fallback(dc, text, r, color, flags) };
        return false;
    };
    let parsed = parse_flags(flags);
    let key = FormatKey::new(spec, parsed);
    let premul = is_premultiplied();
    let (cr, cg, cb) = colorref_to_rgb(color);
    let d2d_col = D2D1_COLOR_F { r: cr, g: cg, b: cb, a: 1.0 };
    let wrc = WRECT { left: clip.left, top: clip.top, right: clip.right, bottom: clip.bottom };
    let dr = D2D_RECT_F {
        left: (r.left - clip.left) as f32,
        top: (r.top - clip.top) as f32,
        right: (r.right - clip.left) as f32,
        bottom: (r.bottom - clip.top) as f32,
    };
    let opts = draw_options(parsed.no_clip);

    let ok = with_engine(|slot| {
        let Some(eng) = slot.as_mut() else {
            return false;
        };
        let fmt = match unsafe { eng.format(key) } {
            Some(f) => f.clone(),
            None => return false,
        };
        let (rt, brush) = if premul {
            // Never fall back to opaque ClearType on translucent surfaces (avoids opaque halo).
            match (&eng.rt_alpha, &eng.brush_alpha) {
                (Some(rt), Some(br)) => (rt, br),
                _ => return false,
            }
        } else {
            (&eng.rt_opaque, &eng.brush_opaque)
        };
        if LABELS.with_borrow_mut(|slot| {
            let Some(frame) = slot.as_mut().filter(|f| f.dc == dc && f.premul == premul) else { return false };
            use windows_sys::Win32::Graphics::Gdi::{GetClipBox, GetCurrentObject, OBJ_FONT};
            let mut c = RECT::default();
            unsafe { GetClipBox(dc, &mut c); }
            let visible = D2D_RECT_F {
                left: clip.left.max(c.left) as f32, top: clip.top.max(c.top) as f32,
                right: clip.right.min(c.right) as f32, bottom: clip.bottom.min(c.bottom) as f32,
            };
            if visible.right > visible.left && visible.bottom > visible.top {
                frame.labels.push(Label {
                    font: unsafe { GetCurrentObject(dc, OBJ_FONT as u32) }, area: r, rgb: color, style: flags,
                    rect: D2D_RECT_F { left: r.left as _, top: r.top as _, right: r.right as _, bottom: r.bottom as _ },
                    clip: visible, color: d2d_col, format: fmt.clone(), flags: opts, text: text.encode_utf16().collect(),
                });
            }
            true
        }) { return true; }
        let utf16: Vec<u16> = text.encode_utf16().collect();
        if unsafe { rt.BindDC(WHDC(dc as _), &wrc) }.is_err() {
            *slot = None;
            return false;
        }
        unsafe {
            rt.BeginDraw();
            brush.SetColor(&d2d_col);
            rt.DrawText(&utf16, &fmt, &dr, brush, opts, DWRITE_MEASURING_MODE_NATURAL);
        }
        if unsafe { rt.EndDraw(None, None) }.is_err() {
            *slot = None; // recreate cleanly after GPU reset / RDP reconnect
            return false;
        }
        true
    });

    if !ok {
        unsafe { gdi_fallback(dc, text, r, color, flags) };
    }
    ok
}

/// Measures `text` using the `HFONT` currently selected in `dc` via DirectWrite `IDWriteTextLayout`.
/// Pass `max_w > 0` with `DT_WORDBREAK` for wrapped height measurement, or `0` for single-line width.
///
/// # Safety
/// `dc` must be a valid Win32 device context for the duration of the call.
pub unsafe fn measure_text(dc: HDC, text: &str, max_w: i32, flags: u32) -> (i32, i32) {
    if text.is_empty() {
        return (0, 0);
    }
    let parsed = parse_flags(flags);
    let measured = unsafe { active_font(dc) }.and_then(|spec| {
        let key = FormatKey::new(spec, parsed);
        let utf16: Vec<u16> = text.encode_utf16().collect();
        let mw = if max_w > 0 && parsed.word_break { max_w as f32 } else { 100_000.0 };
        with_engine(|slot| {
            let eng = slot.as_mut()?;
            let fmt = unsafe { eng.format(key) }?.clone();
            let layout = unsafe { eng.dw.CreateTextLayout(&utf16, &fmt, mw, 100_000.0) }.ok()?;
            let mut m = DWRITE_TEXT_METRICS::default();
            unsafe { layout.GetMetrics(&mut m) }.ok()?;
            Some((m.widthIncludingTrailingWhitespace.ceil() as i32, m.height.ceil() as i32))
        })
    });

    if let Some(sz) = measured {
        return sz;
    }

    // GDI fallback when DirectWrite is unavailable.
    let w: Vec<u16> = text.encode_utf16().chain([0]).collect();
    let mut r = RECT { left: 0, top: 0, right: max_w.max(0), bottom: 0 };
    unsafe { DrawTextW(dc, w.as_ptr(), -1, &mut r, flags | DT_CALCRECT) };
    (r.right, r.bottom)
}
