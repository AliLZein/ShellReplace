//! Per-pixel background for the two window preview popups. A normal DWM window, rather than a
//! layered window, keeps native thumbnails composited above its own paint.
use super::*;
use windows_sys::Win32::Graphics::Dwm::{DWM_BB_ENABLE, DWM_BLURBEHIND, DwmEnableBlurBehindWindow};

struct Buffer {
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u8,
}

impl Buffer {
    unsafe fn new(dc: HDC, w: i32, h: i32, dib: bool) -> Option<Self> {
        if w <= 0 || h <= 0 { return None; }
        let mut bits = null_mut();
        let bmp = if dib {
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, biCompression: BI_RGB,
                    ..Default::default()
                },
                ..Default::default()
            };
            CreateDIBSection(dc, &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0)
        } else {
            CreateCompatibleBitmap(dc, w, h)
        };
        if bmp.is_null() { return None; }
        let memory = CreateCompatibleDC(dc);
        if memory.is_null() {
            DeleteObject(bmp);
            return None;
        }
        let old = SelectObject(memory, bmp);
        Some(Self { dc: memory, bmp, old, bits: bits.cast() })
    }
}

impl Drop for Buffer {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bmp);
            DeleteDC(self.dc);
        }
    }
}

struct CachedBuffers {
    color: Buffer,
    coverage: Option<Buffer>,
    w: i32,
    h: i32,
    color_dib: bool,
}

thread_local! {
    static FRAME_CACHE: RefCell<HashMap<usize, CachedBuffers>> = RefCell::new(HashMap::new());
}

/// Drops cached offscreen buffers for `host` when the popup hides.
pub(super) fn release(host: HWND) {
    if !host.is_null() {
        FRAME_CACHE.with_borrow_mut(|cache| { cache.remove(&(host as usize)); });
    }
}

pub(super) struct Frame {
    host: usize,
    buffers: Option<CachedBuffers>,
    bounds: RECT,
    paint: RECT,
    alpha: bool,
}

impl Frame {
    pub(super) unsafe fn new(host: HWND, dc: HDC, bounds: RECT, rc_paint: RECT, glass: bool) -> Option<Self> {
        let (w, h) = (bounds.right - bounds.left, bounds.bottom - bounds.top);
        if w <= 0 || h <= 0 { return None; }
        let old = !host.is_null() && GetWindowLongPtrW(host, GWLP_USERDATA) != 0;
        let full = RECT { left: 0, top: 0, right: w, bottom: h };
        if glass == old && thumbs::clamp_paint_rect(rc_paint, full).is_none() {
            return None;
        }
        let need_dib = glass || old;
        let cached = if host.is_null() { None } else { FRAME_CACHE.with_borrow_mut(|c| c.remove(&(host as usize))) };
        let (color, mut coverage) = match cached {
            Some(c) if c.w == w && c.h == h && c.color_dib == need_dib => {
                let cov = if glass { c.coverage.or_else(|| Buffer::new(dc, w, h, true)) } else { None };
                (c.color, cov)
            }
            _ => {
                let color = Buffer::new(dc, w, h, need_dib)?;
                let cov = if glass { Buffer::new(dc, w, h, true) } else { None };
                (color, cov)
            }
        };
        let want = coverage.is_some();
        let mut alpha = if host.is_null() { want } else { old };
        if !host.is_null() && want != old {
            // The DWM API retains its original name, but on modern Windows it honours alpha without blur.
            let effect = DWM_BLURBEHIND { dwFlags: DWM_BB_ENABLE, fEnable: want as i32, hRgnBlur: null_mut(), fTransitionOnMaximized: 0 };
            if DwmEnableBlurBehindWindow(host, &effect) >= 0 {
                SetWindowLongPtrW(host, GWLP_USERDATA, want as isize);
                alpha = want;
            }
        }
        if !alpha { coverage = None; }
        let paint = if !host.is_null() && alpha != old { full } else { thumbs::clamp_paint_rect(rc_paint, full)? };
        SelectClipRgn(color.dc, null_mut());
        IntersectClipRect(color.dc, paint.left, paint.top, paint.right, paint.bottom);
        PatBlt(color.dc, paint.left, paint.top, paint.right - paint.left, paint.bottom - paint.top, BLACKNESS);
        if let Some(mask) = &coverage {
            SelectClipRgn(mask.dc, null_mut());
            IntersectClipRect(mask.dc, paint.left, paint.top, paint.right, paint.bottom);
            fill(mask.dc, full, rgb(224, 224, 224), 0);
            let rim = sc(7);
            let interior = RECT { left: rim, top: rim, right: w - rim, bottom: h - rim };
            // Keep the interior quiet, even when the window behind the preview is full of text.
            fill(mask.dc, interior, rgb(251, 251, 251), sc(6));
        }
        Some(Self {
            host: host as usize,
            buffers: Some(CachedBuffers { color, coverage, w, h, color_dib: need_dib }),
            bounds: full,
            paint,
            alpha,
        })
    }

    pub(super) fn dc(&self) -> HDC { self.buffers.as_ref().unwrap().color.dc }

    pub(super) fn paint(&self) -> RECT { self.paint }

    pub(super) unsafe fn opaque(&self, r: RECT, radius: i32) {
        if let Some(mask) = &self.buffers.as_ref().unwrap().coverage {
            fill(mask.dc, r, rgb(255, 255, 255), radius);
        }
    }

    pub(super) unsafe fn present(&self, dc: HDC) {
        let buf = self.buffers.as_ref().unwrap();
        let (w, h) = (self.bounds.right, self.bounds.bottom);
        let p = self.paint;
        if self.alpha {
            GdiFlush();
            let len = w as usize * h as usize * 4;
            let pixels = std::slice::from_raw_parts_mut(buf.color.bits, len);
            if let Some(mask) = &buf.coverage {
                premultiply_rect(pixels, std::slice::from_raw_parts(mask.bits, len), w as usize, h as usize, p);
            } else {
                // If DWM refused to disable alpha, a fully opaque alpha channel still draws solid.
                opaque_alpha_rect(pixels, w as usize, h as usize, p);
            }
        }
        BitBlt(dc, p.left, p.top, p.right - p.left, p.bottom - p.top, buf.color.dc, p.left, p.top, SRCCOPY);
    }
}

impl Drop for Frame {
    fn drop(&mut self) {
        if let Some(buf) = self.buffers.take() {
            unsafe {
                SelectClipRgn(buf.color.dc, null_mut());
                if let Some(mask) = &buf.coverage {
                    SelectClipRgn(mask.dc, null_mut());
                }
            }
            if self.host != 0 {
                FRAME_CACHE.with_borrow_mut(|cache| { cache.insert(self.host, buf); });
            }
        }
    }
}

fn premultiply(pixels: &mut [u8], mask: &[u8]) {
    for (p, &a) in pixels.as_chunks_mut::<4>().0.iter_mut().zip(mask.iter().step_by(4)) {
        if a != 255 {
            for c in &mut p[..3] { *c = ((u16::from(*c) * u16::from(a) + 127) / 255) as u8; }
        }
        p[3] = a;
    }
}

/// Premultiplies only the rows and columns inside `rect` of a top-down 32-bit DIB (`biHeight: -h`).
fn premultiply_rect(pixels: &mut [u8], mask: &[u8], w: usize, h: usize, rect: RECT) {
    let Some(r) = thumbs::clamp_paint_rect(rect, RECT { left: 0, top: 0, right: w as i32, bottom: h as i32 }) else { return; };
    let row_bytes = w * 4;
    let (x0, x1) = (r.left as usize * 4, r.right as usize * 4);
    for y in r.top as usize..r.bottom as usize {
        let base = y * row_bytes;
        premultiply(&mut pixels[base + x0..base + x1], &mask[base + x0..base + x1]);
    }
}

fn opaque_alpha_rect(pixels: &mut [u8], w: usize, h: usize, rect: RECT) {
    let Some(r) = thumbs::clamp_paint_rect(rect, RECT { left: 0, top: 0, right: w as i32, bottom: h as i32 }) else { return; };
    let row_bytes = w * 4;
    let (x0, x1) = (r.left as usize * 4, r.right as usize * 4);
    for y in r.top as usize..r.bottom as usize {
        let base = y * row_bytes;
        for a in pixels[base + x0..base + x1].iter_mut().skip(3).step_by(4) { *a = 255; }
    }
}

#[cfg(test)]
mod tests {
    use super::{opaque_alpha_rect, premultiply, premultiply_rect};
    use windows_sys::Win32::Foundation::RECT;

    #[test]
    fn popup_alpha_only_blends_the_background() {
        let mut pixels = [200, 100, 0, 0, 0, 90, 215, 7];
        premultiply(&mut pixels, &[128, 128, 128, 0, 255, 255, 255, 0]);
        assert_eq!(pixels, [100, 50, 0, 128, 0, 90, 215, 255]);
    }

    #[test]
    fn premultiply_rect_touches_only_top_down_subrect() {
        // 4x3 top-down DIB: row 0 is y=0, row 2 is y=2.
        let (w, h) = (4usize, 3usize);
        let mut pixels = vec![200u8; w * h * 4];
        let mask = vec![128u8; w * h * 4];
        let sub = RECT { left: 1, top: 1, right: 3, bottom: 3 };
        premultiply_rect(&mut pixels, &mask, w, h, sub);
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) * 4;
                let inside = (1..3).contains(&x) && (1..3).contains(&y);
                let expected = if inside { [100, 100, 100, 128] } else { [200, 200, 200, 200] };
                assert_eq!(&pixels[i..i + 4], &expected, "pixel ({x}, {y})");
            }
        }
        let mut opaque = vec![10u8; w * h * 4];
        opaque_alpha_rect(&mut opaque, w, h, RECT { left: 2, top: 0, right: 4, bottom: 2 });
        for y in 0..h {
            for x in 0..w {
                let a = opaque[(y * w + x) * 4 + 3];
                assert_eq!(a, if (2..4).contains(&x) && (0..2).contains(&y) { 255 } else { 10 });
            }
        }
    }
}
