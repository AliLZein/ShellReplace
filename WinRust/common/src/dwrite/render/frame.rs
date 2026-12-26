//! One deferred D2D pass per panel, with a GDI fallback.
use super::*;

/// Collect labels for a single Direct2D submission on this thread. GDI paints
/// the backgrounds first. Only the selected back buffer participates.
///
/// # Safety
/// Keep the DC, bitmap and fonts valid until finish_text_frame on this thread.
pub unsafe fn begin_text_frame(dc: HDC, w: i32, h: i32) {
    LABELS.set(Some(TextFrame {
        dc, bounds: WRECT { left: 0, top: 0, right: w, bottom: h },
        premul: is_premultiplied(), labels: Vec::with_capacity(96),
    }));
}

/// Draws the labels collected so far and goes on collecting: called before something is painted over them (a popup,
/// a dragged tile). Nothing without a frame.
///
/// # Safety
/// As `finish_text_frame`.
pub unsafe fn flush_text_frame() {
    let Some((dc, w, h)) = LABELS.with_borrow(|f| f.as_ref().map(|f| (f.dc, f.bounds.right, f.bounds.bottom))) else { return };
    unsafe {
        finish_text_frame();
        begin_text_frame(dc, w, h);
    }
}

/// # Safety
/// The buffer passed to begin_text_frame must still be selected.
pub unsafe fn finish_text_frame() {
    let Some(frame) = LABELS.take() else { return };
    if frame.labels.is_empty() { return; }
    let drawn = with_engine(|slot| {
        let Some(e) = slot.as_ref() else { return false };
        let (rt, brush) = if frame.premul {
            let (Some(rt), Some(b)) = (&e.rt_alpha, &e.brush_alpha) else { return false };
            (rt, b)
        } else { (&e.rt_opaque, &e.brush_opaque) };
        unsafe {
            if rt.BindDC(WHDC(frame.dc as _), &frame.bounds).is_err() {
                *slot = None;
                return false;
            }
            rt.BeginDraw();
            for item in &frame.labels {
                rt.PushAxisAlignedClip(&item.clip, windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_ALIASED);
                brush.SetColor(&item.color);
                rt.DrawText(&item.text, &item.format, &item.rect, brush, item.flags, DWRITE_MEASURING_MODE_NATURAL);
                rt.PopAxisAlignedClip();
            }
            if rt.EndDraw(None, None).is_err() { *slot = None; return false; }
        }
        true
    });
    if !drawn {
        use windows_sys::Win32::Graphics::Gdi::*;
        for l in frame.labels {
            unsafe {
                let saved = SaveDC(frame.dc);
                IntersectClipRect(frame.dc, l.clip.left as _, l.clip.top as _, l.clip.right as _, l.clip.bottom as _);
                SelectObject(frame.dc, l.font);
                gdi_fallback(frame.dc, &String::from_utf16_lossy(&l.text), l.area, l.rgb, l.style);
                RestoreDC(frame.dc, saved);
            }
        }
    }
}
