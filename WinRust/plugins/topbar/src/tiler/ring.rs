//! The gradient ring with a soft glow around the tile in front: a click-through layered window kept just under its
//! window, so only the part outside the window is seen. Lives on the animator's thread.
use super::*;
use std::time::Instant;
use windows_sys::Win32::Graphics::GdiPlus::*;

/// Room around the window for the ring and its glow, at 96 DPI.
const PAD: i32 = 7;
const FADE: f32 = 0.45; // seconds

#[derive(Default)]
pub(super) struct Ring {
    hwnd: usize,
    dc: usize,
    bits: usize,
    bitmap: usize,
    cap: (i32, i32),
    /// What is on screen: window, colour, rectangle.
    shown: Option<(isize, u32, [i32; 4])>,
    since: Option<Instant>,
}

/// The hue turned by 60 degrees: the ring's second colour. `c` is a COLORREF (0xBBGGRR).
pub(super) fn second(c: u32) -> u32 {
    let [r, g, b] = [c & 255, c >> 8 & 255, c >> 16 & 255];
    let mirror = r.max(g).max(b) + r.min(g).min(b); // +60° of hue is the mirrored channels, shifted by one
    (mirror - g) | (mirror - b) << 8 | (mirror - r) << 16
}

fn argb(c: u32, alpha: u32) -> u32 {
    alpha << 24 | (c & 255) << 16 | (c & 0xFF00) | (c >> 16 & 255)
}

impl Ring {
    /// Brings the ring to `target`; true while it is still fading in.
    pub(super) unsafe fn update(&mut self, target: Option<(isize, u32)>) -> bool {
        let seen = target.and_then(|(w, color)| {
            let h = w as HWND;
            let mut cloaked = 0u32;
            DwmGetWindowAttribute(h, 14, &mut cloaked as *mut u32 as _, 4); // DWMWA_CLOAKED: another desktop
            let gone = IsWindow(h) == 0 || IsWindowVisible(h) == 0 || IsIconic(h) != 0 || IsZoomed(h) != 0 || cloaked != 0
                || crate::snapview::moving(h); // dragged: it would trail behind
            let f = frame(h);
            (!gone).then_some((w, color, [f.left, f.top, f.right, f.bottom]))
        });
        let Some((w, color, rect)) = seen else {
            if self.shown.take().is_some() {
                ShowWindow(self.hwnd as HWND, SW_HIDE);
            }
            return false;
        };
        if self.shown.is_none_or(|s| s.0 != w) {
            self.since = Some(Instant::now());
        }
        let t = self.since.map_or(1.0, |s| (s.elapsed().as_secs_f32() / FADE).min(1.0));
        if self.shown != seen || self.since.is_some() {
            self.draw(w as HWND, color, rect, super::anim::ease(t).min(1.0));
            self.shown = seen;
        }
        if t >= 1.0 {
            self.since = None;
        }
        self.since.is_some()
    }

    /// The window and a bitmap at least `w` x `h`; both are kept and reused.
    unsafe fn room(&mut self, w: i32, h: i32) -> bool {
        if self.hwnd == 0 {
            let class = wide("STATIC");
            let ex = WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
            self.hwnd = CreateWindowExW(ex, class.as_ptr(), null(), WS_POPUP, 0, 0, 0, 0, null_mut(), null_mut(), null_mut(), null()) as usize;
            self.dc = CreateCompatibleDC(null_mut()) as usize;
        }
        if w > self.cap.0 || h > self.cap.1 {
            let (w, h) = (w.max(self.cap.0), h.max(self.cap.1));
            let mut bmi: BITMAPINFO = zeroed();
            bmi.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..zeroed() };
            let mut bits = null_mut();
            let bitmap = CreateDIBSection(null_mut(), &bmi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
            if bitmap.is_null() {
                return false;
            }
            SelectObject(self.dc as HDC, bitmap);
            if self.bitmap != 0 {
                DeleteObject(self.bitmap as _);
            }
            (self.bitmap, self.bits, self.cap) = (bitmap as usize, bits as usize, (w, h));
        }
        self.hwnd != 0
    }

    /// `k` runs from 0 to 1 as the ring appears: it brightens and its gradient turns into place.
    unsafe fn draw(&mut self, target: HWND, color: u32, [l, t, r, b]: [i32; 4], k: f32) {
        let dpi = windows_sys::Win32::UI::HiDpi::GetDpiForWindow(target).max(96) as f32 / 96.0;
        let pad = (PAD as f32 * dpi).round() as i32;
        let (w, h) = (r - l + 2 * pad, b - t + 2 * pad);
        if w <= 2 * pad || h <= 2 * pad || !self.room(w, h) {
            return;
        }
        for y in 0..h {
            std::ptr::write_bytes((self.bits as *mut u32).add((y * self.cap.0) as usize), 0, w as usize);
        }
        let mut image = null_mut();
        GdipCreateBitmapFromScan0(w, h, self.cap.0 * 4, 0x000E_200B /* PixelFormat32bppPARGB */, self.bits as *const u8, &mut image);
        let mut g = null_mut();
        GdipGetImageGraphicsContext(image as *mut GpImage, &mut g);
        if !g.is_null() {
            GdipSetSmoothingMode(g, SmoothingModeAntiAlias);
            let area = RectF { X: 0.0, Y: 0.0, Width: w as f32, Height: h as f32 };
            // width, how far outside the window its middle runs, opacity
            for (width, out, alpha) in [(7.0, 3.5, 22), (4.5, 2.25, 55), (2.5, 0.75, 255)] {
                let (mut brush, mut pen, mut path) = (null_mut(), null_mut(), null_mut());
                GdipCreateLineBrushFromRectWithAngle(&area, argb(color, alpha), argb(second(color), alpha), 45.0 - 135.0 * (1.0 - k), 0, WrapModeTileFlipXY, &mut brush);
                GdipCreatePen2(brush as *mut GpBrush, width * dpi, UnitPixel, &mut pen);
                GdipCreatePath(FillModeAlternate, &mut path);
                let at = pad as f32 - out * dpi;
                let (x, y, pw, ph) = (at, at, w as f32 - 2.0 * at, h as f32 - 2.0 * at);
                let d = 2.0 * (8.0 + out) * dpi; // Windows 11 rounds its windows by 8
                GdipAddPathArc(path, x, y, d, d, 180.0, 90.0);
                GdipAddPathArc(path, x + pw - d, y, d, d, 270.0, 90.0);
                GdipAddPathArc(path, x + pw - d, y + ph - d, d, d, 0.0, 90.0);
                GdipAddPathArc(path, x, y + ph - d, d, d, 90.0, 90.0);
                GdipClosePathFigure(path);
                GdipDrawPath(g, pen, path);
                GdipDeletePath(path);
                GdipDeletePen(pen);
                GdipDeleteBrush(brush as *mut GpBrush);
            }
            GdipDeleteGraphics(g);
        }
        GdipDisposeImage(image as *mut GpImage);
        let (pos, size, src) = (POINT { x: l - pad, y: t - pad }, SIZE { cx: w, cy: h }, POINT { x: 0, y: 0 });
        let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: (k * 255.0) as u8, AlphaFormat: AC_SRC_ALPHA as u8 };
        let me = self.hwnd as HWND;
        UpdateLayeredWindow(me, null_mut(), &pos, &size, self.dc as HDC, &src, 0, &blend, ULW_ALPHA);
        SetWindowPos(me, target, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_second_colour_differs_and_argb_swaps_the_channels() {
        assert_eq!(second(0x0000_00FF), 0x0000_FFFF); // red turns yellow
        assert_eq!(second(0x0080_8080), 0x0080_8080);
        assert_eq!(argb(0x0033_2211, 0xFF), 0xFF11_2233);
    }
}
