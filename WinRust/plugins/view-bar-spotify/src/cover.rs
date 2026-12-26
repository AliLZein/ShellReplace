//! Capa: abre, reduz e acha a cor mais viva.
use crate::theme::Rgb;
use windows::{Win32::{Graphics::Imaging::*, System::Com::*}, core::*};

/// Imagem BGRA.
pub struct Pic { pub w: usize, pub h: usize, pub px: Vec<u8> }

impl Pic {
    /// Reduz ja na leitura: uma capa enorme nunca fica inteira na memoria.
    pub fn decode(bytes: &[u8], height: u32) -> Result<Pic> {
        unsafe {
            let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
            let s = wic.CreateStream()?;
            s.InitializeFromMemory(bytes)?;
            let frame = wic.CreateDecoderFromStream(&s, std::ptr::null(), WICDecodeMetadataCacheOnDemand)?.GetFrame(0)?;
            let (mut w, mut h) = (0, 0);
            frame.GetSize(&mut w, &mut h)?;
            if w == 0 || h == 0 { return Err(Error::empty()) }
            let to = h.min(height);
            let tw = ((w as u64 * to as u64 / h as u64) as u32).max(1);
            let small = wic.CreateBitmapScaler()?;
            small.Initialize(&frame, tw, to, WICBitmapInterpolationModeFant)?;
            let c = wic.CreateFormatConverter()?;
            c.Initialize(&small, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
            let mut px = vec![0; (tw * to * 4) as usize];
            c.CopyPixels(std::ptr::null(), tw * 4, &mut px)?;
            Ok(Pic { w: tw as usize, h: to as usize, px })
        }
    }

    /// Abre um arquivo de imagem, reduzido quando e bem mais largo que o pedido.
    pub fn file(path: &str, width: u32) -> Option<Pic> {
        unsafe {
            let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
            let frame = wic.CreateDecoderFromFilename(&HSTRING::from(path), None, windows::Win32::Foundation::GENERIC_READ, WICDecodeMetadataCacheOnDemand).ok()?.GetFrame(0).ok()?;
            let (mut w, mut h) = (0, 0);
            frame.GetSize(&mut w, &mut h).ok()?;
            let to = (width as f64 * 1.1) as u32;
            let (tw, th) = if w > to { (to, ((h as u64 * to as u64 / w as u64) as u32).max(1)) } else { (w, h) };
            let small = wic.CreateBitmapScaler().ok()?;
            small.Initialize(&frame, tw, th, WICBitmapInterpolationModeFant).ok()?;
            let c = wic.CreateFormatConverter().ok()?;
            c.Initialize(&small, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom).ok()?;
            let mut px = vec![0; (tw * th * 4) as usize];
            c.CopyPixels(std::ptr::null(), tw * 4, &mut px).ok()?;
            Some(Pic { w: tw as usize, h: th as usize, px })
        }
    }

    /// Reduz para uma largura, pela media dos pixels.
    pub fn wide(&self, to: usize) -> Pic {
        let w = to.clamp(1, self.w);
        let h = (self.h * w / self.w).max(1);
        let mut px = vec![255; w * h * 4];
        for y in 0..h { for x in 0..w {
            let (x0, x1, y0, y1) = (x * self.w / w, (x + 1) * self.w / w, y * self.h / h, (y + 1) * self.h / h);
            for c in 0..4 {
                let mut sum = 0usize;
                for v in y0..y1 { for u in x0..x1 { sum += self.px[(v * self.w + u) * 4 + c] as usize } }
                px[(y * w + x) * 4 + c] = (sum / ((x1 - x0) * (y1 - y0))) as u8;
            }
        } }
        Pic { w, h, px }
    }

    /// Desfoca bastante. Soma que desliza: entra um pixel e sai outro, em vez de somar os 15 de novo.
    pub fn blur(self) -> Pic {
        let (w, h, r) = (self.w, self.h, 7isize);
        let (mut a, mut b) = (self.px.clone(), self.px);
        for pass in 0..6 {
            let (n, step, lines, next) = if pass % 2 == 0 { (w, 4, h, w * 4) } else { (h, w * 4, w, 4) };
            for l in 0..lines { for c in 0..4 {
                let at = |i: isize| a[l * next + c + i.clamp(0, n as isize - 1) as usize * step] as i32;
                let mut sum: i32 = (-r..=r).map(at).sum();
                for i in 0..n as isize {
                    b[l * next + c + i as usize * step] = (sum / (2 * r as i32 + 1)) as u8;
                    sum += at(i + r + 1) - at(i - r);
                }
            } }
            std::mem::swap(&mut a, &mut b);
        }
        Pic { w, h, px: a }
    }

    /// Reduz pela media dos pixels, cortando o centro quando nao e quadrada: sem isso, desenhos finos ficam serrilhados.
    pub fn small(&self, size: usize) -> Pic {
        let side = self.w.min(self.h);
        let size = size.clamp(1, side);
        let (left, top) = ((self.w - side) / 2, (self.h - side) / 2);
        let mut px = vec![255; size * size * 4];
        for y in 0..size { for x in 0..size {
            let (x0, x1, y0, y1) = (x * side / size, (x + 1) * side / size, y * side / size, (y + 1) * side / size);
            for c in 0..3 {
                let mut sum = 0usize;
                for v in y0..y1 { for u in x0..x1 { sum += self.px[((top + v) * self.w + left + u) * 4 + c] as usize } }
                px[(y * size + x) * 4 + c] = (sum / ((x1 - x0) * (y1 - y0))) as u8;
            }
        } }
        Pic { w: size, h: size, px }
    }

    /// Cor mais viva da capa; None quando ela e cinza, preta ou branca: ai vale a cor da barra.
    pub fn vivid(&self) -> Option<Rgb> {
        let s = self.small(40);
        let mut bins = [[0f64; 4]; 24]; // por matiz: peso, r, g, b
        for p in s.px.chunks_exact(4) {
            let (b, g, r) = (p[0] as f64, p[1] as f64, p[2] as f64);
            let (max, min) = (r.max(g).max(b), r.min(g).min(b));
            let d = max - min;
            if max < 40.0 || d / max < 0.25 { continue }
            let hue = if max == r { ((g - b) / d + 6.0) % 6.0 } else if max == g { (b - r) / d + 2.0 } else { (r - g) / d + 4.0 };
            let k = (hue * 4.0) as usize % 24;
            let weight = d / max * max / 255.0;
            for (i, v) in [1.0, r, g, b].into_iter().enumerate() { bins[k][i] += v * weight }
        }
        let b = bins.iter().fold(bins[0], |a, b| if b[0] > a[0] { *b } else { a });
        (b[0] >= (s.w * s.h) as f64 * 0.02).then(|| Rgb((b[1] / b[0]).round() as u8, (b[2] / b[0]).round() as u8, (b[3] / b[0]).round() as u8))
    }
}

fn light(c: Rgb) -> f64 { (0.299 * c.0 as f64 + 0.587 * c.1 as f64 + 0.114 * c.2 as f64) / 255.0 }

/// Clareia ou escurece a cor para aparecer bem sobre a barra.
pub fn readable(mut c: Rgb, bg: Rgb) -> Rgb {
    let dark = light(bg) < 0.5;
    for _ in 0..12 {
        if if dark { light(c) >= 0.45 } else { light(c) <= 0.45 } { break }
        let step = |v: u8| if dark { (v as f64 + (255.0 - v as f64) * 0.12) as u8 } else { (v as f64 * 0.88) as u8 };
        c = Rgb(step(c.0), step(c.1), step(c.2));
    }
    c
}

/// Anel arco-iris do estilo Glass, pintado pixel a pixel.
pub fn ring(n: usize) -> Pic {
    let mut px = vec![0; n * n * 4];
    let c = (n - 1) as f64 / 2.0;
    let outer = n as f64 / 2.0 - 1.0;
    let inner = outer * 0.87;
    for y in 0..n { for x in 0..n {
        let (dx, dy) = (x as f64 - c, y as f64 - c);
        let d = dx.hypot(dy);
        let a = (outer - d + 0.5).clamp(0.0, 1.0) * (d - inner + 0.5).clamp(0.0, 1.0);
        if a <= 0.0 { continue }
        let h = (dy.atan2(dx) / std::f64::consts::TAU + 1.0) % 1.0 * 6.0;
        let ch = |k: f64| (((h + k) % 6.0 - 3.0).abs() - 1.0).clamp(0.0, 1.0) * 0.8 + 0.2;
        let i = (y * n + x) * 4;
        for (j, k) in [2.0, 4.0, 0.0].into_iter().enumerate() { px[i + j] = (255.0 * a * ch(k)) as u8 }
        px[i + 3] = (255.0 * a) as u8;
    } }
    Pic { w: n, h: n, px }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn flat(b: u8, g: u8, r: u8) -> Pic { Pic { w: 80, h: 60, px: [b, g, r, 255].repeat(80 * 60) } }
    #[test]
    fn colors() {
        assert_eq!(flat(20, 40, 200).vivid(), Some(Rgb(200, 40, 20)));
        assert_eq!(flat(120, 120, 120).vivid(), None);
        assert!(light(readable(Rgb(30, 0, 60), Rgb(0, 0, 0))) >= 0.45);
        let s = flat(1, 2, 3).small(24);
        assert_eq!((s.w, s.h, &s.px[..4]), (24, 24, &[1u8, 2, 3, 255][..]));
    }
}
