//! Unlike blur, the mosaic receives only a destination, a rectangle and a
//! per-stroke random key. Repainting or exporting reuses the same pattern.
use super::*;
use std::hash::{BuildHasher, RandomState};

fn tiles(key: &RandomState, cols: i32, rows: i32) -> Vec<u32> {
    (0..rows).flat_map(|y| (0..cols).map(move |x| {
        let value = key.hash_one((x, y));
        let grey = 85 + (value as u32 & 127);
        let blue = grey + ((value >> 8) as u32 & 15);
        0xff00_0000 | (grey << 16) | (grey << 8) | blue
    })).collect()
}

unsafe fn cover(dc: HDC, r: Rect, ox: i32, oy: i32, scale: f32, key: &RandomState) -> bool {
    if r.w() == 0 || r.h() == 0 { return true; }
    let block = (10.0 * scale).round().max(1.0) as i32;
    let (w, h) = ((r.w() + block - 1) / block, (r.h() + block - 1) / block);
    let grid = tiles(key, w, h);
    let mut info: BITMAPINFO = zeroed();
    info.bmiHeader = BITMAPINFOHEADER {
        biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h,
        biPlanes: 1, biBitCount: 32, biCompression: BI_RGB, ..zeroed()
    };
    let old = SetStretchBltMode(dc, COLORONCOLOR);
    let copied = StretchDIBits(dc, r.left - ox, r.top - oy, r.w(), r.h(), 0, 0, w, h,
        grid.as_ptr().cast(), &info, DIB_RGB_COLORS, SRCCOPY);
    SetStretchBltMode(dc, old);
    copied > 0
}

unsafe fn paint_mask(dc: HDC, stroke: &Stroke, ox: i32, oy: i32, scale: f32) -> bool {
    match stroke {
        Stroke::Redact(a, b, key) => cover(dc, Rect::from_corners(*a, *b), ox, oy, scale, key),
        _ => true,
    }
}

// Apply redactions last so even a later blur cannot reintroduce source pixels.
pub(super) unsafe fn masks(dc: HDC, s: &St, ox: i32, oy: i32) -> bool {
    s.strokes.iter().chain(&s.active_stroke).all(|st| paint_mask(dc, st, ox, oy, s.scale))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn same_stroke_replays_identically_over_different_pixels() {
        unsafe {
            let mut stroke = Stroke::begin(Tool::Redact, (35, 38));
            stroke.extend((8, 15));
            let dc = CreateCompatibleDC(null_mut());
            let mut info: BITMAPINFO = zeroed();
            info.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: 30, biHeight: -25, biPlanes: 1, biBitCount: 32, ..zeroed() };
            let mut data = null_mut();
            let bmp = CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut data, null_mut(), 0);
            assert!(!bmp.is_null());
            let old = SelectObject(dc, bmp);
            let render = |background: u32| {
                let pixels = std::slice::from_raw_parts_mut(data.cast::<u32>(), 750);
                pixels.fill(background);
                assert!(paint_mask(dc, &stroke, 7, 14, 1.0));
                GdiFlush();
                assert_eq!(pixels[0], background);
                assert_eq!(pixels[749], background);
                (1..24).flat_map(|y| pixels[30 * y + 1..30 * y + 28].iter().copied()).collect::<Vec<_>>()
            };
            let ink = render(0);
            assert_eq!(ink, render(u32::MAX));
            assert!(ink.iter().any(|px| px != &ink[0]));
            SelectObject(dc, old);
            DeleteObject(bmp);
            DeleteDC(dc);
        }
    }
}
