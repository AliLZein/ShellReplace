//! Colours, the painter and the small controls.
use super::*;

/// The installer window's accent, Rust's own colour. It shadows the crate's lime one, which the update windows keep.
pub(crate) const ACCENT: u32 = rgb(206, 66, 43);

// ---------- drawing ----------
//
// One back buffer per paint: GDI+ for the anti-aliased shapes, then GDI (ClearType) for text on top.

pub(crate) fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain([0]).collect()
}

/// COLORREF (0x00BBGGRR) + alpha -> GDI+ ARGB.
pub(crate) const fn argb(c: u32, a: u8) -> u32 {
    (a as u32) << 24 | (c & 255) << 16 | (c >> 8 & 255) << 8 | (c >> 16 & 255)
}

pub(crate) fn lerp(a: u32, b: u32, t: f32) -> u32 {
    let m = |sh: u32| (((a >> sh & 255) as f32) * (1.0 - t) + ((b >> sh & 255) as f32) * t) as u32;
    m(0) | m(8) << 8 | m(16) << 16
}

pub(crate) type Box4 = [f32; 4]; // left, top, right, bottom in logical px

pub(crate) struct Ui {
    pub(crate) dc: HDC,
    pub(crate) g: *mut GpGraphics,
    pub(crate) s: f32,
}
impl Ui {
    pub(crate) fn px(&self, v: f32) -> i32 {
        (v * self.s).round() as i32
    }
    pub(crate) unsafe fn shape(&self, b: Box4, rad: f32, color: u32) {
        let (s, mut path) = (self.s, null_mut::<GpPath>());
        let (x, y, w, h) = (b[0] * s, b[1] * s, (b[2] - b[0]) * s, (b[3] - b[1]) * s);
        let d = (rad * 2.0 * s).min(h).min(w).max(0.01);
        GdipCreatePath(FillModeAlternate, &mut path);
        GdipAddPathArc(path, x, y, d, d, 180.0, 90.0);
        GdipAddPathArc(path, x + w - d, y, d, d, 270.0, 90.0);
        GdipAddPathArc(path, x + w - d, y + h - d, d, d, 0.0, 90.0);
        GdipAddPathArc(path, x, y + h - d, d, d, 90.0, 90.0);
        GdipClosePathFigure(path);
        let mut br = null_mut::<GpSolidFill>();
        GdipCreateSolidFill(color, &mut br);
        GdipFillPath(self.g, br as *mut GpBrush, path);
        GdipDeleteBrush(br as *mut GpBrush);
        GdipDeletePath(path);
    }
    /// Rounded box with a 1 px outline (`line` == `fill` for none).
    pub(crate) unsafe fn round(&self, b: Box4, rad: f32, fill: u32, line: u32) {
        if line != fill {
            self.shape(b, rad, argb(line, 255));
            let i = 1.0 / self.s;
            self.shape([b[0] + i, b[1] + i, b[2] - i, b[3] - i], rad - i, argb(fill, 255));
        } else {
            self.shape(b, rad, argb(fill, 255));
        }
    }
    /// A box filled from its top left to its bottom right corner.
    pub(crate) unsafe fn gradient(&self, b: Box4, from: u32, to: u32) {
        let r = RectF { X: b[0] * self.s, Y: b[1] * self.s, Width: (b[2] - b[0]) * self.s, Height: (b[3] - b[1]) * self.s };
        let mut br = null_mut::<GpLineGradient>();
        GdipCreateLineBrushFromRect(&r, argb(from, 255), argb(to, 255), LinearGradientModeForwardDiagonal, WrapModeTileFlipXY, &mut br);
        GdipFillRectangle(self.g, br as *mut GpBrush, r.X, r.Y, r.Width, r.Height);
        GdipDeleteBrush(br as *mut GpBrush);
    }
    pub(crate) unsafe fn polygon(&self, pts: &[(f32, f32)], color: u32) {
        let p = self.points(pts);
        let mut br = null_mut::<GpSolidFill>();
        GdipCreateSolidFill(color, &mut br);
        GdipFillPolygon(self.g, br as *mut GpBrush, p.as_ptr(), p.len() as i32, FillModeAlternate);
        GdipDeleteBrush(br as *mut GpBrush);
    }
    pub(crate) unsafe fn polyline(&self, pts: &[(f32, f32)], width: f32, color: u32) {
        let p = self.points(pts);
        let mut pen = null_mut::<GpPen>();
        GdipCreatePen1(color, width * self.s, UnitPixel, &mut pen);
        GdipDrawLines(self.g, pen, p.as_ptr(), p.len() as i32);
        GdipDeletePen(pen);
    }
    pub(crate) fn points(&self, pts: &[(f32, f32)]) -> Vec<PointF> {
        pts.iter().map(|&(x, y)| PointF { X: x * self.s, Y: y * self.s }).collect()
    }
    pub(crate) unsafe fn font(&self, size: f32, weight: i32, face: &str) -> HFONT {
        CreateFontW(-self.px(size), 0, 0, 0, weight, 0, 0, 0, 1, 0, 0, 5, 0, wide(face).as_ptr())
    }
    pub(crate) unsafe fn text_in(&self, s: &str, b: Box4, size: f32, weight: i32, color: u32, flags: u32, face: &str) {
        let f = self.font(size, weight, face);
        let of = SelectObject(self.dc, f);
        SetTextColor(self.dc, color);
        SetBkMode(self.dc, TRANSPARENT as i32);
        let mut r = RECT { left: self.px(b[0]), top: self.px(b[1]), right: self.px(b[2]), bottom: self.px(b[3]) };
        DrawTextW(self.dc, wide(s).as_ptr(), -1, &mut r, flags | DT_NOPREFIX);
        SelectObject(self.dc, of);
        DeleteObject(f);
    }
    pub(crate) unsafe fn text(&self, s: &str, b: Box4, size: f32, weight: i32, color: u32, flags: u32) {
        self.text_in(s, b, size, weight, color, flags, winrust_common::style::sans_face());
    }
    /// Width of a single line of text, logical px.
    pub(crate) unsafe fn width(&self, s: &str, size: f32, weight: i32) -> f32 {
        let f = self.font(size, weight, winrust_common::style::sans_face());
        let of = SelectObject(self.dc, f);
        let mut r: RECT = zeroed();
        DrawTextW(self.dc, wide(s).as_ptr(), -1, &mut r, DT_CALCRECT | DT_SINGLELINE | DT_NOPREFIX);
        SelectObject(self.dc, of);
        DeleteObject(f);
        r.right as f32 / self.s
    }
}

// layout, logical px: the desktop (layout.rs), under it a footer with the links on the left and the buttons on the right.

/// A button: `kind` 0 = primary (accent), 1 = secondary (outlined), 2 = danger (red), 3 = disabled.
pub(crate) unsafe fn button(ui: &Ui, b: Box4, label: &str, kind: u8, hot: bool) {
    let (fill, line, fg, wt) = match kind {
        0 => (ACCENT, ACCENT, ON_ACCENT, 700),
        1 => (rgb(38, 46, 56), rgb(110, 124, 140), TEXT, 600),
        2 => (BAD, BAD, rgb(255, 255, 255), 700),
        _ => (rgb(52, 52, 52), rgb(52, 52, 52), lerp(DIM, BG, 0.3), 600),
    };
    let (fill, line) = if hot && kind != 3 { (lerp(fill, rgb(255, 255, 255), 0.12), lerp(line, rgb(255, 255, 255), 0.2)) } else { (fill, line) };
    ui.round(b, 4.0, fill, line);
    ui.text(label, b, 13.5, wt, fg, DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS);
}

/// The on/off switch of the settings panel.
pub(crate) unsafe fn switch(ui: &Ui, b: Box4, on: bool, dim: bool) {
    let track = if on { ACCENT } else { rgb(72, 72, 74) };
    let track = if dim { lerp(track, PANEL, 0.5) } else { track };
    let h = b[3] - b[1];
    ui.round(b, h / 2.0, track, track);
    let k = h - 4.0;
    let x = if on { b[2] - 2.0 - k } else { b[0] + 2.0 };
    ui.round([x, b[1] + 2.0, x + k, b[3] - 2.0], k / 2.0, rgb(255, 255, 255), rgb(255, 255, 255));
}

/// The colour of a component's picture.
pub(crate) fn tile_color(name: &str) -> u32 {
    match name {
        "rust-search" => rgb(10, 132, 255),
        "rtaskmgr-win32" => rgb(48, 209, 88),
        "topbar" => rgb(94, 92, 230),
        "rust-explorer" | "rust-explorer-app" => rgb(255, 159, 10),
        "wiztree" => rgb(191, 90, 242),
        "photoview" => rgb(255, 55, 95),
        "rust-shortcuts" => rgb(50, 173, 230),
        "wintools" => rgb(48, 176, 199),
        "debloat" => rgb(100, 210, 255),
        "purge" => rgb(255, 69, 58),
        _ => rgb(142, 142, 147),
    }
}

pub(crate) fn names(v: &[usize]) -> String {
    v.iter().map(|&i| PLUGINS[i].title.get()).collect::<Vec<_>>().join(", ")
}
