//! The pictures of the two see-through windows. A text is drawn once, as a mask, and then laid down at any part of a pixel:
//! a slow movement is smooth only that way, and no frame has to draw text again.
use crate::bar::Area;
use crate::lyrics::NOTE;
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::{HWND, POINT, RECT, SIZE};
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::UI::WindowsAndMessaging::{ULW_ALPHA, UpdateLayeredWindow};
use winrust_common::dwrite;

/// A picture with transparency (premultiplied BGRA).
pub struct Canvas {
    dc: HDC,
    bitmap: HBITMAP,
    old: HGDIOBJ,
    bits: *mut u32,
    pub w: i32,
    pub h: i32,
}

impl Canvas {
    pub fn new(w: i32, h: i32) -> Option<Canvas> {
        if w <= 0 || h <= 0 { return None; }
        unsafe {
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..info.bmiHeader };
            let mut bits = null_mut();
            let bitmap = CreateDIBSection(null_mut(), &info, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if bitmap.is_null() { return None; }
            let dc = CreateCompatibleDC(null_mut());
            Some(Canvas { dc, bitmap, old: SelectObject(dc, bitmap), bits: bits.cast(), w, h })
        }
    }

    pub fn px(&mut self) -> &mut [u32] {
        // the bitmap has w * h pixels and lives as long as self
        unsafe { std::slice::from_raw_parts_mut(self.bits, (self.w * self.h) as usize) }
    }

    /// A filled rectangle with round corners.
    pub fn round(&mut self, r: Area, radius: f32, color: u32, seen: f32) {
        let (hw, hh) = (r.w as f32 / 2.0, r.h as f32 / 2.0);
        let radius = radius.min(hw).min(hh);
        let (w, h, px) = (self.w, self.h, self.px());
        for y in r.y.max(0)..(r.y + r.h).min(h) {
            for x in r.x.max(0)..(r.x + r.w).min(w) {
                // how far this pixel is outside of the edge
                let dx = ((x - r.x) as f32 + 0.5 - hw).abs() - hw + radius;
                let dy = ((y - r.y) as f32 + 0.5 - hh).abs() - hh + radius;
                let out = dx.max(0.0).hypot(dy.max(0.0)) + dx.max(dy).min(0.0) - radius;
                let p = &mut px[(y * w + x) as usize];
                *p = over(*p, color, seen * (0.5 - out).clamp(0.0, 1.0));
            }
        }
    }

    /// The same with a thin line around it.
    pub fn frame(&mut self, r: Area, radius: i32, line: u32, fill: u32, seen: f32) {
        self.round(r, radius as f32, line, seen);
        self.round(Area { x: r.x + 1, y: r.y + 1, w: r.w - 2, h: r.h - 2 }, (radius - 1).max(0) as f32, fill, seen);
    }

    /// Lays a text at (x, y). `seen` says how much of it shows at a point of the picture (0 to 1).
    pub fn put(&mut self, m: &Mask, x: f32, y: f32, color: u32, seen: impl Fn(i32, i32) -> f32) {
        let (left, top) = (x.floor() as i32, y.floor() as i32);
        let (fx, fy) = (x - x.floor(), y - y.floor());
        let (w, h, px) = (self.w, self.h, self.px());
        for y in top.max(0)..(top + m.h + 1).min(h) {
            for x in left.max(0)..(left + m.w + 1).min(w) {
                let row = |v| m.at(x - left - 1, v) * fx + m.at(x - left, v) * (1.0 - fx);
                let ink = row(y - top - 1) * fy + row(y - top) * (1.0 - fy);
                if ink > 0.0 {
                    let p = &mut px[(y * w + x) as usize];
                    *p = over(*p, color, ink / 255.0 * seen(x, y));
                }
            }
        }
    }

    /// What is on this part of the screen.
    pub fn of_screen(a: Area) -> Option<Canvas> {
        let c = Canvas::new(a.w, a.h)?;
        unsafe {
            let screen = GetDC(null_mut());
            let done = BitBlt(c.dc, 0, 0, a.w, a.h, screen, a.x, a.y, SRCCOPY);
            ReleaseDC(null_mut(), screen);
            GdiFlush();
            (done != 0).then_some(c)
        }
    }

    /// Into a window that is not see-through.
    pub fn copy(&self, to: HDC) {
        unsafe { BitBlt(to, 0, 0, self.w, self.h, self.dc, 0, 0, SRCCOPY) };
    }

    pub fn show(&self, hwnd: HWND, x: i32, y: i32, seen: f32) {
        let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: (seen * 255.0) as u8, AlphaFormat: AC_SRC_ALPHA as u8 };
        let (at, size, from) = (POINT { x, y }, SIZE { cx: self.w, cy: self.h }, POINT { x: 0, y: 0 });
        unsafe { UpdateLayeredWindow(hwnd, null_mut(), &at, &size, self.dc, &from, 0, &blend, ULW_ALPHA) };
    }
}

impl Drop for Canvas {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bitmap);
            DeleteDC(self.dc);
        }
    }
}

/// `color` (a COLORREF) laid over a pixel.
fn over(under: u32, color: u32, a: f32) -> u32 {
    let mix = |shift: u32, c: u32| ((c & 255) as f32 * a + (under >> shift & 255) as f32 * (1.0 - a)).round() as u32;
    mix(24, 255) << 24 | mix(16, color) << 16 | mix(8, color >> 8) << 8 | mix(0, color >> 16)
}

/// How much ink each pixel of a text has.
pub struct Mask {
    pub w: i32,
    pub h: i32,
    ink: Vec<u8>,
}

pub struct Font {
    pub face: &'static str,
    pub px: i32,
    pub weight: i32,
}

impl Mask {
    /// One line in the middle of `h` pixels, cut with "…" at `max`.
    pub fn line(text: &str, font: &Font, max: i32, h: i32) -> Mask {
        Mask::new(text, font, max, DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS, |w, _| (w.min(max), h))
    }

    /// As many lines as it takes at this width.
    pub fn block(text: &str, font: &Font, width: i32) -> Mask {
        Mask::new(text, font, width, DT_WORDBREAK, |_, h| (width, h)) // not its own width: in less room it could wrap once more
    }

    /// `size` makes the picture's size out of the text's.
    fn new(text: &str, font: &Font, max: i32, flags: u32, size: impl Fn(i32, i32) -> (i32, i32)) -> Mask {
        let flags = flags | DT_NOPREFIX;
        unsafe {
            let face = if text == NOTE { "Segoe UI Symbol" } else { font.face }; // Segoe UI Variable has only a tiny one
            let face: Vec<u16> = face.encode_utf16().chain([0]).collect();
            let hfont = CreateFontW(-font.px, 0, 0, 0, font.weight, 0, 0, 0, DEFAULT_CHARSET as u32, 0, 0, ANTIALIASED_QUALITY as u32, 0, face.as_ptr());
            let dc = CreateCompatibleDC(null_mut());
            let old = SelectObject(dc, hfont);
            let measured = dwrite::measure_text(dc, text, max, flags);
            SelectObject(dc, old);
            DeleteDC(dc);
            let (w, h) = size(measured.0, measured.1);
            let mask = Canvas::new(w, h).filter(|_| !text.is_empty()).map_or(Mask { w: 0, h, ink: vec![] }, |mut c| {
                let old = SelectObject(c.dc, hfont);
                SetBkMode(c.dc, TRANSPARENT as i32);
                let grey = dwrite::premultiplied_scope(true);
                dwrite::draw_text(c.dc, text, RECT { left: 0, top: 0, right: c.w, bottom: c.h }, 0xFF_FFFF, flags);
                drop(grey);
                GdiFlush();
                SelectObject(c.dc, old);
                // white ink on nothing: any colour of a pixel is its ink, also where GDI had to draw it
                Mask { w: c.w, h: c.h, ink: c.px().iter().map(|p| (p >> 8) as u8).collect() }
            });
            DeleteObject(hfont);
            mask
        }
    }

    fn at(&self, x: i32, y: i32) -> f32 {
        if x < 0 || y < 0 || x >= self.w || y >= self.h { 0.0 } else { f32::from(self.ink[(y * self.w + x) as usize]) }
    }
}

#[cfg(test)]
impl Canvas {
    /// As a .bmp file.
    pub fn save(mut self, file: &std::path::Path) {
        let (w, h) = (self.w, self.h);
        let head = [54 + w * h * 4, 0, 54, 40, w, -h, 1 | 32 << 16, 0, 0, 0, 0, 0, 0];
        let body = head.into_iter().chain(self.px().iter().map(|&p| p as i32)).flat_map(i32::to_le_bytes);
        std::fs::write(file, b"BM".iter().copied().chain(body).collect::<Vec<_>>()).unwrap();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FONT: Font = Font { face: "Segoe UI", px: 20, weight: 400 };

    #[test]
    fn colours_mix_by_how_much_they_show() {
        assert_eq!(over(0, 0x0000FF, 1.0), 0xFFFF_0000); // a COLORREF has red last, a pixel has it first
        assert_eq!(over(0xFFFF_0000, 0x0000FF, 0.5), 0xFFFF_0000);
        assert_eq!(over(0xFF00_0000, 0xFF_FFFF, 0.5), 0xFF80_8080);
        assert_eq!(over(0x1234_5678, 0xFF_FFFF, 0.0), 0x1234_5678);
    }

    #[test]
    fn a_frame_has_round_corners_and_stays_in_its_place() {
        let mut c = Canvas::new(40, 30).unwrap();
        c.round(Area { x: 5, y: 5, w: 30, h: 20 }, 8.0, 0xFF_FFFF, 1.0);
        let alpha = |c: &mut Canvas, x: i32, y: i32| c.px()[(y * 40 + x) as usize] >> 24;
        assert_eq!([(20, 15), (5, 15), (20, 5), (34, 24 - 9)].map(|(x, y)| alpha(&mut c, x, y)), [255; 4]);
        assert_eq!([(4, 15), (20, 4), (5, 5), (34, 24)].map(|(x, y)| alpha(&mut c, x, y)), [0; 4]);
        let mut square = Canvas::new(40, 30).unwrap();
        square.round(Area { x: 5, y: 5, w: 30, h: 20 }, 0.0, 0xFF_FFFF, 1.0);
        assert_eq!(alpha(&mut square, 5, 5), 255);
    }

    #[test]
    fn a_text_is_cut_on_the_bar_and_wrapped_in_the_card() {
        let long = "many words that do not fit ".repeat(5);
        let (short, cut) = (Mask::line("mm", &FONT, 200, 30), Mask::line(&long, &FONT, 200, 30));
        assert!(short.w > 10 && short.w < 60 && (cut.w, cut.h) == (200, 30), "{} {}", short.w, cut.w);
        let (one, more) = (Mask::block("mm", &FONT, 200), Mask::block(&long, &FONT, 200));
        assert!(one.h > 15 && more.h >= 3 * one.h, "{} {}", one.h, more.h);
        for m in [&short, &cut, &one, &more] { assert!(m.ink.iter().any(|&i| i > 200)); }
        let empty = Mask::line("", &FONT, 200, 30);
        assert_eq!((empty.w, empty.h), (0, 30));
    }

    #[test]
    fn a_text_moves_by_parts_of_a_pixel_and_never_leaves_the_picture() {
        let m = Mask { w: 1, h: 1, ink: vec![255] };
        let mut c = Canvas::new(3, 3).unwrap();
        c.put(&m, 0.75, 1.0, 0xFF_FFFF, |_, _| 1.0);
        assert_eq!([3, 4, 5].map(|i| c.px()[i] >> 24), [64, 191, 0]);
        for (x, y) in [(-5.0, 1.0), (2.5, 2.5), (99.0, -0.5)] { c.put(&m, x, y, 0, |_, _| 1.0); }
    }
}
