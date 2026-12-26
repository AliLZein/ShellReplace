//! Many texts in one Direct2D pass.
use super::*;
use windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_ALIASED;

/// Draws a batch of strings with a single `BindDC` / `BeginDraw` / `EndDraw` pass (e.g. emoji grids).
/// Each item is `(text, rect, px, colorref)`.
///
/// # Safety
/// `dc` must be a valid Win32 device context for the duration of the call.
pub unsafe fn draw_text_batch(
    dc: HDC,
    bounds: RECT,
    face: &str,
    weight: i32,
    flags: u32,
    draws: &[(&str, RECT, i32, u32)],
) -> bool {
    let runs: Vec<Run> = draws
        .iter()
        .map(|&(text, rect, px, color)| Run { text, face, weight, px, flags, rect, clip: bounds, color, alpha: 1.0 })
        .collect();
    unsafe { draw_runs(dc, bounds, &runs) }
}

/// One text of [`draw_runs`]: `flags` are `DrawTextW`'s, `clip` cuts it off, `color` is a `COLORREF`, `alpha` its opacity.
pub struct Run<'a> {
    pub text: &'a str,
    pub face: &'a str,
    pub weight: i32,
    pub px: i32,
    pub flags: u32,
    pub rect: RECT,
    pub clip: RECT,
    pub color: u32,
    pub alpha: f32,
}

/// Draws texts of any fonts and sizes in one pass: a pass copies all of `bounds` in and out of Direct2D, so a window with
/// many texts should make only one. False when nothing was drawn.
///
/// # Safety
/// `dc` must be a valid Win32 device context for the duration of the call.
pub unsafe fn draw_runs(dc: HDC, bounds: RECT, runs: &[Run]) -> bool {
    if runs.is_empty() {
        return true;
    }
    let wrc = WRECT { left: bounds.left, top: bounds.top, right: bounds.right, bottom: bounds.bottom };
    let local = |r: &RECT| D2D_RECT_F {
        left: (r.left - bounds.left) as f32,
        top: (r.top - bounds.top) as f32,
        right: (r.right - bounds.left) as f32,
        bottom: (r.bottom - bounds.top) as f32,
    };

    with_engine(|slot| {
        let Some(eng) = slot.as_mut() else {
            return false;
        };
        let mut fmts: Vec<IDWriteTextFormat> = Vec::with_capacity(runs.len());
        for run in runs {
            let spec = FontSpec { face: run.face.to_string(), px: run.px.max(1), weight: run.weight, italic: false };
            match unsafe { eng.format(FormatKey::new(spec, parse_flags(run.flags))) } {
                Some(f) => fmts.push(f.clone()),
                None => return false,
            }
        }
        if unsafe { eng.rt_opaque.BindDC(WHDC(dc as _), &wrc) }.is_err() {
            *slot = None;
            return false;
        }
        unsafe { eng.rt_opaque.BeginDraw() };
        for (run, fmt) in runs.iter().zip(fmts.iter()) {
            let (r, g, b) = colorref_to_rgb(run.color);
            let utf16: Vec<u16> = run.text.encode_utf16().collect();
            let (rect, clip) = (&run.rect, &run.clip);
            let cut = rect.left < clip.left || rect.top < clip.top || rect.right > clip.right || rect.bottom > clip.bottom;
            unsafe {
                if cut {
                    eng.rt_opaque.PushAxisAlignedClip(&local(clip), D2D1_ANTIALIAS_MODE_ALIASED);
                }
                eng.brush_opaque.SetColor(&D2D1_COLOR_F { r, g, b, a: run.alpha });
                let opts = draw_options(parse_flags(run.flags).no_clip);
                eng.rt_opaque.DrawText(&utf16, fmt, &local(rect), &eng.brush_opaque, opts, DWRITE_MEASURING_MODE_NATURAL);
                if cut {
                    eng.rt_opaque.PopAxisAlignedClip();
                }
            }
        }
        if unsafe { eng.rt_opaque.EndDraw(None, None) }.is_err() {
            *slot = None;
            return false;
        }
        true
    })
}
