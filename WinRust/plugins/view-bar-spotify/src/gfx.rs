//! Desenho com o Direct2D do proprio Windows, sem placa de video: as janelas sao pequenas.
use crate::{cover::Pic, theme::Rgb};
use windows::{Win32::{Foundation::*, Graphics::{Direct2D::{Common::*, *}, DirectWrite::*, Dxgi::Common::*, Gdi::*}, UI::WindowsAndMessaging::*}, core::*};
use windows_numerics::{Matrix3x2, Vector2};

pub struct Gfx { d2d: ID2D1Factory, dw: IDWriteFactory, pub rt: ID2D1RenderTarget, dc: Option<ID2D1DCRenderTarget>, round: ID2D1StrokeStyle }

/// Imagem de uma janela, guardada entre os quadros.
pub struct Surface { dc: HDC, bmp: HBITMAP, old: HGDIOBJ, bits: *const u8, pub w: i32, pub h: i32 }

impl Surface {
    pub fn dc(&self) -> HDC { self.dc }
    /// Os pixels, em BGRA.
    pub fn px(&self) -> &[u8] { unsafe { let _ = GdiFlush(); std::slice::from_raw_parts(self.bits, (self.w * self.h * 4) as usize) } }
    pub fn new(w: i32, h: i32) -> Result<Surface> {
        unsafe {
            let dc = CreateCompatibleDC(None);
            let bi = BITMAPINFO { bmiHeader: BITMAPINFOHEADER { biSize: 40, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..Default::default() }, ..Default::default() };
            let mut bits = std::ptr::null_mut();
            match CreateDIBSection(Some(dc), &bi, DIB_RGB_COLORS, &mut bits, None, 0) {
                Ok(bmp) => Ok(Surface { dc, bmp, old: SelectObject(dc, bmp.into()), bits: bits as _, w, h }),
                Err(e) => { let _ = DeleteDC(dc); Err(e) }
            }
        }
    }
    pub fn show(&self, h: HWND, x: i32, y: i32, alpha: f64) {
        let b = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: (alpha.clamp(0.0, 1.0) * 255.0) as u8, AlphaFormat: AC_SRC_ALPHA as u8 };
        unsafe { let _ = UpdateLayeredWindow(h, None, Some(&POINT { x, y }), Some(&SIZE { cx: self.w, cy: self.h }), Some(self.dc), Some(&POINT::default()), COLORREF(0), Some(&b), ULW_ALPHA); }
    }
}
impl Drop for Surface { fn drop(&mut self) { unsafe { SelectObject(self.dc, self.old); let _ = DeleteObject(self.bmp.into()); let _ = DeleteDC(self.dc); } } }

pub fn rc(x: f64, y: f64, w: f64, h: f64) -> D2D_RECT_F { D2D_RECT_F { left: x as f32, top: y as f32, right: (x + w) as f32, bottom: (y + h) as f32 } }
pub fn pt(x: f64, y: f64) -> Vector2 { Vector2 { x: x as f32, y: y as f32 } }
fn col(c: Rgb, a: f64) -> D2D1_COLOR_F { D2D1_COLOR_F { r: c.0 as f32 / 255.0, g: c.1 as f32 / 255.0, b: c.2 as f32 / 255.0, a: a.clamp(0.0, 1.0) as f32 } }
pub const WHITE: Rgb = Rgb(255, 255, 255);

pub struct Text { full: IDWriteTextLayout, pub width: f64, cut: IDWriteTextLayout }

impl Gfx {
    pub fn new() -> Result<Gfx> {
        unsafe {
            let d2d: ID2D1Factory = D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)?;
            let p = D2D1_RENDER_TARGET_PROPERTIES { r#type: D2D1_RENDER_TARGET_TYPE_SOFTWARE, pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, ..Default::default() };
            let rt = d2d.CreateDCRenderTarget(&p)?;
            Gfx::over(rt.cast()?, Some(rt), d2d)
        }
    }

    /// O mesmo desenho em outro lugar: aqui, uma imagem da placa de video.
    pub fn over(rt: ID2D1RenderTarget, dc: Option<ID2D1DCRenderTarget>, d2d: ID2D1Factory) -> Result<Gfx> {
        unsafe {
            rt.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
            let round = d2d.CreateStrokeStyle(&D2D1_STROKE_STYLE_PROPERTIES { startCap: D2D1_CAP_STYLE_ROUND, endCap: D2D1_CAP_STYLE_ROUND, lineJoin: D2D1_LINE_JOIN_ROUND, miterLimit: 10.0, ..Default::default() }, None)?;
            Ok(Gfx { d2d, dw: DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?, rt, dc, round })
        }
    }

    /// Um quadro inteiro: comeca transparente e termina pronto para mostrar. As medidas sao em pixels de 96 DPI.
    pub fn paint(&self, s: &Surface, scale: f64, draw: impl FnOnce(&Gfx)) -> Result<()> {
        unsafe {
            self.dc.as_ref().ok_or_else(Error::empty)?.BindDC(s.dc, &RECT { left: 0, top: 0, right: s.w, bottom: s.h })?;
            self.rt.SetDpi(96.0 * scale as f32, 96.0 * scale as f32);
            self.rt.BeginDraw();
            self.rt.SetTransform(&Matrix3x2::identity());
            self.rt.Clear(Some(&D2D1_COLOR_F::default()));
            draw(self);
            self.rt.EndDraw(None, None)
        }
    }

    pub fn brush(&self, c: Rgb, a: f64) -> ID2D1SolidColorBrush { unsafe { self.rt.CreateSolidColorBrush(&col(c, a), None).expect("brush") } }

    pub fn rect(&self, r: D2D_RECT_F, radius: f64, c: Rgb, a: f64) {
        if a <= 0.0 { return }
        let b = self.brush(c, a);
        unsafe { if radius > 0.0 { self.rt.FillRoundedRectangle(&round(r, radius), &b) } else { self.rt.FillRectangle(&r, &b) } }
    }

    pub fn border(&self, r: D2D_RECT_F, radius: f64, c: Rgb, a: f64) {
        let r = D2D_RECT_F { left: r.left + 0.5, top: r.top + 0.5, right: r.right - 0.5, bottom: r.bottom - 0.5 };
        let b = self.brush(c, a);
        unsafe { self.rt.DrawRoundedRectangle(&round(r, (radius - 0.5).max(0.0)), &b, 1.0, None) }
    }

    /// Pincel em degrade, de um ponto a outro. Cada parada: lugar (0 a 1), cor e opacidade.
    pub fn linear(&self, from: Vector2, to: Vector2, stops: &[(f64, Rgb, f64)]) -> Option<ID2D1Brush> {
        let s: Vec<_> = stops.iter().map(|(p, c, a)| D2D1_GRADIENT_STOP { position: *p as f32, color: col(*c, *a) }).collect();
        unsafe {
            let s = self.rt.CreateGradientStopCollection(&s, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP).ok()?;
            self.rt.CreateLinearGradientBrush(&D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: from, endPoint: to }, None, &s).ok()?.cast().ok()
        }
    }

    /// Pincel em degrade do ponto "from" ate a elipse de centro c e raios rx, ry.
    pub fn radial(&self, c: Vector2, rx: f64, ry: f64, from: Vector2, stops: &[(f64, Rgb, f64)]) -> Option<ID2D1Brush> {
        let s: Vec<_> = stops.iter().map(|(p, c, a)| D2D1_GRADIENT_STOP { position: *p as f32, color: col(*c, *a) }).collect();
        unsafe {
            let s = self.rt.CreateGradientStopCollection(&s, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP).ok()?;
            let p = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES { center: c, gradientOriginOffset: Vector2 { x: from.x - c.x, y: from.y - c.y }, radiusX: rx as f32, radiusY: ry as f32 };
            self.rt.CreateRadialGradientBrush(&p, None, &s).ok()?.cast().ok()
        }
    }

    pub fn fill(&self, r: D2D_RECT_F, radius: f64, b: Option<ID2D1Brush>) { if let Some(b) = b { unsafe { self.rt.FillRoundedRectangle(&round(r, radius), &b) } } }

    /// Contorno por dentro do retangulo.
    pub fn line(&self, r: D2D_RECT_F, radius: f64, b: Option<ID2D1Brush>, w: f64) {
        let h = w as f32 / 2.0;
        let r = D2D_RECT_F { left: r.left + h, top: r.top + h, right: r.right - h, bottom: r.bottom - h };
        if let Some(b) = b { unsafe { self.rt.DrawRoundedRectangle(&round(r, radius - w / 2.0), &b, w as f32, None) } }
    }


    /// Vidro: degrade claro com borda brilhante.
    pub fn glass(&self, r: D2D_RECT_F, radius: f64) {
        let at = |a: u8| a as f64 / 255.0;
        let from = Vector2 { x: r.left, y: r.top };
        self.fill(r, radius, self.linear(from, Vector2 { x: r.left, y: r.bottom }, &[(0.0, WHITE, at(0x4C)), (0.45, WHITE, at(0x22)), (0.55, WHITE, at(0x14)), (1.0, WHITE, at(0x2E))]));
        self.line(r, radius, self.linear(from, Vector2 { x: r.left + (r.right - r.left) * 0.15, y: r.bottom }, &[(0.0, WHITE, at(0xA0)), (0.6, WHITE, at(0x28)), (1.0, WHITE, at(0x60))]), 1.0);
    }

    pub fn clip(&self, r: D2D_RECT_F, draw: impl FnOnce()) {
        unsafe { self.rt.PushAxisAlignedClip(&r, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE) };
        draw();
        unsafe { self.rt.PopAxisAlignedClip() };
    }

    pub fn moved(&self, m: Matrix3x2, draw: impl FnOnce()) {
        unsafe { self.rt.SetTransform(&m) };
        draw();
        unsafe { self.rt.SetTransform(&Matrix3x2::identity()) };
    }

    pub fn bitmap(&self, p: &Pic) -> Option<ID2D1Bitmap> {
        let f = D2D1_BITMAP_PROPERTIES { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 96.0, dpiY: 96.0 };
        unsafe { self.rt.CreateBitmap(D2D_SIZE_U { width: p.w as u32, height: p.h as u32 }, Some(p.px.as_ptr() as _), p.w as u32 * 4, &f).ok() }
    }

    /// Imagem preenchendo o retangulo, com cantos redondos, cortando o que sobra.
    pub fn picture(&self, b: &ID2D1Bitmap, r: D2D_RECT_F, radius: f64, alpha: f64) {
        if alpha <= 0.0 { return }
        unsafe {
            let s = b.GetSize();
            let (w, h) = (r.right - r.left, r.bottom - r.top);
            let k = (w / s.width).max(h / s.height);
            let m = Matrix3x2 { m11: k, m12: 0.0, m21: 0.0, m22: k, m31: r.left + (w - s.width * k) / 2.0, m32: r.top + (h - s.height * k) / 2.0 };
            let p = D2D1_BRUSH_PROPERTIES { opacity: alpha as f32, transform: m };
            let e = D2D1_BITMAP_BRUSH_PROPERTIES { extendModeX: D2D1_EXTEND_MODE_CLAMP, extendModeY: D2D1_EXTEND_MODE_CLAMP, interpolationMode: D2D1_BITMAP_INTERPOLATION_MODE_LINEAR };
            if let Ok(brush) = self.rt.CreateBitmapBrush(b, Some(&e), Some(&p)) { self.rt.FillRoundedRectangle(&round(r, radius), &brush) }
        }
    }

    pub fn shape(&self, g: &ID2D1PathGeometry, x: f64, y: f64, k: f64, c: Rgb, a: f64, stroke: Option<f64>) {
        let b = self.brush(c, a);
        let m = Matrix3x2 { m11: k as f32, m12: 0.0, m21: 0.0, m22: k as f32, m31: x as f32, m32: y as f32 };
        self.moved(m, || unsafe { match stroke { Some(w) => self.rt.DrawGeometry(g, &b, w as f32, &self.round), None => self.rt.FillGeometry(g, &b, None) } });
    }

    /// Desenho no formato dos caminhos do SVG, so com letras maiusculas: M L H V Q A Z.
    pub fn path(&self, data: &str) -> Result<ID2D1PathGeometry> {
        let mut parts: Vec<(char, Vec<f64>)> = vec![];
        let mut num = String::new();
        let flush = |num: &mut String, parts: &mut Vec<(char, Vec<f64>)>| { if let Ok(v) = num.parse() { parts.last_mut().unwrap().1.push(v) } num.clear() };
        for c in data.chars() {
            match c {
                'A'..='Z' => { flush(&mut num, &mut parts); parts.push((c, vec![])) }
                ' ' | ',' => flush(&mut num, &mut parts),
                _ => num.push(c),
            }
        }
        flush(&mut num, &mut parts);
        unsafe {
            let g = self.d2d.CreatePathGeometry()?;
            let s = g.Open()?;
            let (mut x, mut y, mut open) = (0.0, 0.0, false);
            for (c, v) in parts {
                match c {
                    'M' => {
                        if open { s.EndFigure(D2D1_FIGURE_END_OPEN) }
                        (x, y, open) = (v[0], v[1], true);
                        s.BeginFigure(pt(x, y), D2D1_FIGURE_BEGIN_FILLED);
                    }
                    'L' | 'H' | 'V' => {
                        match c { 'H' => x = v[0], 'V' => y = v[0], _ => (x, y) = (v[0], v[1]) }
                        s.AddLine(pt(x, y));
                    }
                    'Q' => { (x, y) = (v[2], v[3]); s.AddQuadraticBezier(&D2D1_QUADRATIC_BEZIER_SEGMENT { point1: pt(v[0], v[1]), point2: pt(x, y) }) }
                    'A' => {
                        (x, y) = (v[5], v[6]);
                        let sweep = if v[4] == 1.0 { D2D1_SWEEP_DIRECTION_CLOCKWISE } else { D2D1_SWEEP_DIRECTION_COUNTER_CLOCKWISE };
                        let size = if v[3] == 1.0 { D2D1_ARC_SIZE_LARGE } else { D2D1_ARC_SIZE_SMALL };
                        s.AddArc(&D2D1_ARC_SEGMENT { point: pt(x, y), size: D2D_SIZE_F { width: v[0] as f32, height: v[1] as f32 }, rotationAngle: v[2] as f32, sweepDirection: sweep, arcSize: size });
                    }
                    _ => { s.EndFigure(D2D1_FIGURE_END_CLOSED); open = false }
                }
            }
            if open { s.EndFigure(D2D1_FIGURE_END_OPEN) }
            s.Close()?;
            Ok(g)
        }
    }

    /// Primeira fonte da lista que existe neste Windows.
    pub fn font(&self, names: &[String]) -> String {
        unsafe {
            let mut all = None;
            if self.dw.GetSystemFontCollection(&mut all, false).is_ok() && let Some(all) = all {
                for n in names {
                    let (mut i, mut ok) = (0, BOOL(0));
                    if all.FindFamilyName(&HSTRING::from(n.as_str()), &mut i, &mut ok).is_ok() && ok.as_bool() { return n.clone() }
                }
            }
        }
        "Segoe UI".into()
    }

    /// Texto medido uma vez e guardado. max = largura para cortar com reticencias; line = altura da linha.
    pub fn text(&self, s: &str, font: &str, size: f64, bold: bool, line: Option<f64>, max: f64, rows: f64) -> Option<Text> { self.words(s, font, size, if bold { 600 } else { 400 }, line, max, rows) }

    /// O mesmo, com o peso da letra de 100 a 900.
    #[allow(clippy::too_many_arguments)]
    pub fn words(&self, s: &str, font: &str, size: f64, weight: i32, line: Option<f64>, max: f64, rows: f64) -> Option<Text> {
        unsafe {
            let weight = DWRITE_FONT_WEIGHT(weight);
            let f = self.dw.CreateTextFormat(&HSTRING::from(font), None, weight, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_STRETCH_NORMAL, size as f32, w!("")).ok()?;
            if let Some(l) = line { f.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, l as f32, l as f32 * 0.8).ok()? }
            if rows <= 1.0 { f.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP).ok()? }
            let u: Vec<u16> = s.encode_utf16().collect();
            let full = self.dw.CreateTextLayout(&u, &f, if rows > 1.0 { max as f32 } else { 10000.0 }, 1000.0).ok()?;
            let mut m = DWRITE_TEXT_METRICS::default();
            full.GetMetrics(&mut m).ok()?;
            let cut = self.dw.CreateTextLayout(&u, &f, max.max(1.0) as f32, line.unwrap_or(size * 1.4) as f32 * rows as f32).ok()?;
            let sign = self.dw.CreateEllipsisTrimmingSign(&f).ok()?;
            cut.SetTrimming(&DWRITE_TRIMMING { granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER, delimiter: 0, delimiterCount: 0 }, &sign).ok()?;
            Some(Text { full, width: m.widthIncludingTrailingWhitespace.ceil() as f64, cut })
        }
    }

    pub fn write(&self, t: &Option<Text>, x: f64, y: f64, c: Rgb, a: f64, whole: bool) {
        if let Some(t) = t && a > 0.0 {
            let b = self.brush(c, a);
            unsafe { self.rt.DrawTextLayout(pt(x, y), if whole { &t.full } else { &t.cut }, &b, D2D1_DRAW_TEXT_OPTIONS_CLIP) }
        }
    }
}

impl Text {
    /// Centraliza as linhas entre si.
    pub fn centre(&self) { unsafe { let _ = self.full.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER); } }
    /// Onde a tinta aparece de verdade: esquerda, topo, largura e altura.
    pub fn ink(&self) -> (f64, f64, f64, f64) {
        unsafe {
            let Ok(o) = self.full.GetOverhangMetrics() else { return (0.0, 0.0, 1.0, 1.0) };
            let (w, h) = (self.full.GetMaxWidth(), self.full.GetMaxHeight());
            (-o.left as f64, -o.top as f64, (w + o.right + o.left) as f64, (h + o.bottom + o.top) as f64)
        }
    }
    pub fn rows(&self) -> f64 { let mut m = DWRITE_TEXT_METRICS::default(); unsafe { let _ = self.cut.GetMetrics(&mut m); } m.lineCount as f64 }
    pub fn height(&self) -> f64 { let mut m = DWRITE_TEXT_METRICS::default(); unsafe { let _ = self.cut.GetMetrics(&mut m); } m.height as f64 }
}

fn round(r: D2D_RECT_F, radius: f64) -> D2D1_ROUNDED_RECT {
    let m = (radius as f32).min((r.right - r.left) / 2.0).min((r.bottom - r.top) / 2.0);
    D2D1_ROUNDED_RECT { rect: r, radiusX: m, radiusY: m }
}
