use super::*;

// ---------- painting ----------

/// The fence's colours follow the bar: the bar's background colour and the bar's opacity. The sheet tabs sit on it
/// with a lifted tint (grey on a dark bar, white on a light one) so they read against the body; the text is the
/// theme's own text colour, which is white in dark mode and black in light mode.
pub(crate) struct Colors { pub(crate) body: u32, pub(crate) tab: u32, pub(crate) tab_active: u32, pub(crate) accent: u32, pub(crate) text: u32, pub(crate) dim: u32, pub(crate) line: u32, pub(crate) dark: bool }

pub(crate) fn colors() -> Colors {
    let p = style::pal();
    // luminance of the bar colour: below half is a dark bar
    let dark = luminance(p.bg) < 0.5;
    let lift = if dark { style::mix(p.bg, 0xFFFFFF, 0.10) } else { style::mix(p.bg, 0x000000, 0.08) };
    let lift_active = if dark { style::mix(p.bg, 0xFFFFFF, 0.20) } else { style::mix(p.bg, 0x000000, 0.16) };
    Colors {
        body: p.bg,
        tab: lift,
        tab_active: lift_active,
        accent: p.accent,
        text: p.text,
        dim: p.dim,
        line: if dark { style::mix(p.bg, 0xFFFFFF, 0.16) } else { style::mix(p.bg, 0x000000, 0.14) },
        dark,
    }
}

/// Alpha mask for an icon shadow. Dark surfaces keep a near-black shadow for depth; light surfaces use a much lighter
/// neutral-gray drop shadow so colored icons do not acquire a heavy black outline. Text never uses this mask anymore:
/// DirectWrite draws crisp glyphs directly, while any underlay behind them only blurs the edges.
pub(crate) fn icon_shadow_pixels(pixels: &[u32], dark: bool) -> Vec<u32> {
    const GRAY: u32 = 0x0080_8080;
    pixels.iter().map(|p| {
        let a = (p >> 24) & 255;
        if a == 0 { 0 } else if dark { (a / 2) << 24 } else { (((a * 64 + 127) / 255) << 24) | GRAY }
    }).collect()
}

/// The inline name box reads as a recessed field: the active tab's tint pulled back toward the body, with an accent ring.
pub(crate) fn rename_bg(c: &Colors) -> u32 { style::mix(c.tab_active, c.body, 0.35) }

/// Relative luminance of a COLORREF (0..1), the simple perceived-brightness weight.
pub(crate) fn luminance(c: u32) -> f32 {
    let (r, g, b) = (c & 255, (c >> 8) & 255, (c >> 16) & 255);
    (0.299 * r as f32 + 0.587 * g as f32 + 0.114 * b as f32) / 255.0
}

/// The fence's compositor. A layered window shows one premultiplied ARGB surface; everything is composed into a
/// `Vec<u32>` here (straight alpha) and premultiplied at the end, because GDI+ drawing onto a DC loses the alpha
/// channel (it composites against the black behind). Shapes are filled by hand with their alpha; text and icons are
/// drawn by GDI+ onto a scratch surface each, read back, and source-over blended.
pub(crate) struct Surface { pub(crate) w: i32, pub(crate) h: i32, pub(crate) px: Vec<u32> }

impl Surface {
    pub(crate) fn new(w: i32, h: i32) -> Surface { Surface { w, h, px: vec![0; (w.max(1) * h.max(1)) as usize] } }

    /// Source-over of a straight-alpha colour onto the buffer, inside a rounded rect `r` (rad 0 = square).
    pub(crate) fn fill_round(&mut self, r: RECT, argb: u32, rad: i32) {
        let (l, t, rr, b) = (r.left.max(0), r.top.max(0), r.right.min(self.w), r.bottom.min(self.h));
        if rr <= l || b <= t { return; }
        let d = (rad as f32).min((rr - l) as f32).min((b - t) as f32);
        let (sa, sr, sg, sb) = ((argb >> 24) & 255, (argb >> 16) & 255, (argb >> 8) & 255, argb & 255);
        for y in t..b {
            for x in l..rr {
                if d > 0.0 {
                    // the four corner circles
                    let (xf, yf) = ((x as f32) + 0.5, (y as f32) + 0.5);
                    let (lt, rt, tt, bt) = ((l as f32) + d / 2.0, (rr as f32) - d / 2.0, (t as f32) + d / 2.0, (b as f32) - d / 2.0);
                    let (cx, cy) = if xf < lt && yf < tt { (lt, tt) }
                        else if xf > rt && yf < tt { (rt, tt) }
                        else if xf < lt && yf > bt { (lt, bt) }
                        else if xf > rt && yf > bt { (rt, bt) }
                        else { (-1.0, -1.0) };
                    if cx >= 0.0 && (xf - cx).powi(2) + (yf - cy).powi(2) > (d / 2.0).powi(2) { continue; }
                }
                self.blend(x, y, sa, sr, sg, sb);
            }
        }
    }

    #[inline]
    pub(crate) fn blend(&mut self, x: i32, y: i32, sa: u32, sr: u32, sg: u32, sb: u32) {
        let k = (y * self.w + x) as usize;
        let d = self.px[k];
        let da = (d >> 24) & 255;
        let oa = sa + da * (255 - sa) / 255;
        if oa == 0 { self.px[k] = 0; return; }
        let mix = |s: u32, d: u32| if sa == 255 { s } else { (s * sa + d * da * (255 - sa) / 255) / oa };
        self.px[k] = (oa << 24) | (mix(sr, (d >> 16) & 255) << 16) | (mix(sg, (d >> 8) & 255) << 8) | mix(sb, d & 255);
    }

    /// Source-over a premultiplied RGBA scratch surface (DirectWrite grayscale coverage on a layered surface). The
    /// destination stores straight alpha, so recover each covered pixel's color by dividing out its coverage (`over`
    /// would multiply by alpha a second time and darken antialiased edges).
    pub(crate) fn over_premultiplied(&mut self, scratch: &[u32], sw: i32, sh: i32, x0: i32, y0: i32) {
        for sy in 0..sh {
            let y = y0 + sy;
            if y < 0 || y >= self.h { continue; }
            for sx in 0..sw {
                let x = x0 + sx;
                if x < 0 || x >= self.w { continue; }
                let s = scratch[(sy * sw + sx) as usize];
                let sa = (s >> 24) & 255;
                if sa == 0 { continue; }
                let straight = |c: u32| ((c * 255 + sa / 2) / sa).min(255);
                self.blend(x, y, sa, straight((s >> 16) & 255), straight((s >> 8) & 255), straight(s & 255));
            }
        }
    }

    /// Source-over a straight-alpha scratch surface (read back from a GDI+ bitmap) at (x0, y0).
    pub(crate) fn over(&mut self, scratch: &[u32], sw: i32, sh: i32, x0: i32, y0: i32) {
        for sy in 0..sh {
            let y = y0 + sy;
            if y < 0 || y >= self.h { continue; }
            for sx in 0..sw {
                let x = x0 + sx;
                if x < 0 || x >= self.w { continue; }
                let s = scratch[(sy * sw + sx) as usize];
                let sa = (s >> 24) & 255;
                if sa == 0 { continue; }
                self.blend(x, y, sa, (s >> 16) & 255, (s >> 8) & 255, s & 255);
            }
        }
    }

    /// Premultiplies the buffer in place for UpdateLayeredWindow.
    pub(crate) fn premultiply(&mut self) {
        for p in self.px.iter_mut() {
            let v = *p;
            let a = (v >> 24) & 255;
            if a == 255 || a == 0 { continue; }
            let f = |c: u32| (c * a + 127) / 255;
            *p = (a << 24) | (f((v >> 16) & 255) << 16) | (f((v >> 8) & 255) << 8) | f(v & 255);
        }
    }
}

/// A GDI+ scratch surface: a 32-bit DIB section with a memory DC, read back as straight alpha pixels.
pub(crate) struct Scratch { pub(crate) dc: HDC, pub(crate) bmp: HBITMAP, pub(crate) bits: *mut std::ffi::c_void, pub(crate) w: i32, pub(crate) h: i32, pub(crate) old: HGDIOBJ }

impl Scratch {
    pub(crate) unsafe fn new(w: i32, h: i32) -> Option<Scratch> {
        unsafe {
        let (w, h) = (w.max(1), h.max(1));
        let mut bmi: BITMAPINFO = std::mem::zeroed();
        bmi.bmiHeader.biSize = size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = w;
        bmi.bmiHeader.biHeight = -h;
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        let mut bits: *mut std::ffi::c_void = ptr::null_mut();
        let bmp = CreateDIBSection(ptr::null_mut(), &bmi, DIB_RGB_COLORS, &mut bits, ptr::null_mut(), 0);
        if bmp.is_null() || bits.is_null() { return None; }
        let screen = GetDC(ptr::null_mut());
        let dc = CreateCompatibleDC(screen);
        ReleaseDC(ptr::null_mut(), screen);
        let old = SelectObject(dc, bmp);
        std::ptr::write_bytes(bits as *mut u32, 0, (w * h) as usize);
        Some(Scratch { dc, bmp, bits, w, h, old })
        }
    }

    pub(crate) unsafe fn pixels(&self) -> Vec<u32> {
        unsafe { std::slice::from_raw_parts(self.bits as *const u32, (self.w * self.h) as usize).to_vec() }
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        unsafe { SelectObject(self.dc, self.old); DeleteDC(self.dc); DeleteObject(self.bmp); }
    }
}

/// Decodes the signed client x/y packed into a mouse message's lParam. Both halves must be extracted independently.
pub(crate) fn mouse_point(lp: LPARAM) -> POINT { POINT { x: lp as i16 as i32, y: (lp >> 16) as i16 as i32 } }

/// Keeps a fence just above its desktop owner but below every ordinary application window. An owned popup can be
/// raised by activation/focus on its own. `HWND_BOTTOM` joins the owner's z-order group, so it must NOT be combined
/// with `SWP_NOOWNERZORDER`: that placed the popup below the desktop and made it disappear. Windows needs a second
/// pass when the popup was previously below its owner; verify the adjacency and retry until the desktop is next below.
pub(crate) fn lower_fence(h: HWND) {
    unsafe {
        let owner = GetWindow(h, GW_OWNER);
        for _ in 0..2 {
            let _ = SetWindowPos(h, HWND_BOTTOM, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            if !owner.is_null() && GetWindow(h, GW_HWNDNEXT) == owner { break; }
        }
    }
}