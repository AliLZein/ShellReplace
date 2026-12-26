//! The picture behind everything: the aurora or the style's own background, the sidebar and the header line. Drawn once per
//! size and style, then only copied; what is drawn on it can fade back into it.

use super::*;
use std::{
    io,
    path::{Path, PathBuf},
    result::Result::Ok,
    sync::atomic::{AtomicU8, Ordering::Relaxed},
};

const NO_AURORA_FILE: &str = "settings-no-aurora.txt";
static AURORA_CACHE: AtomicU8 = AtomicU8::new(u8::MAX); // 0 = off, 1 = on, MAX = unread

fn settings_dir() -> Option<PathBuf> {
    std::env::var_os("APPDATA").map(|a| PathBuf::from(a).join("WinRust"))
}

/// Parses `settings-no-aurora.txt`: `"1"` disables Aurora; absent or any other content keeps it enabled.
pub(super) fn parse_aurora_enabled(text: Option<&str>) -> bool {
    text.map(str::trim) != Some("1")
}

/// Reads the Aurora preference from `dir` without touching the in-process cache or `%APPDATA%`.
pub(super) fn aurora_enabled_in(dir: Option<&Path>) -> bool {
    let text = dir.and_then(|d| std::fs::read_to_string(d.join(NO_AURORA_FILE)).ok());
    parse_aurora_enabled(text.as_deref())
}

/// Persists the Aurora preference in `dir` atomically (removing the flag file when re-enabled).
pub(super) fn set_aurora_enabled_in(dir: Option<&Path>, on: bool) -> io::Result<()> {
    let dir = dir.ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "APPDATA"))?;
    let path = dir.join(NO_AURORA_FILE);
    if on {
        match std::fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(e),
        }
    } else {
        style::write_atomic_bytes(&path, b"1")
    }
}

/// Whether the Aurora gradient backdrop is enabled in Settings (default: `true`).
pub(crate) fn aurora_enabled() -> bool {
    match AURORA_CACHE.load(Relaxed) {
        0 => false,
        1 => true,
        _ => {
            let on = aurora_enabled_in(settings_dir().as_deref());
            AURORA_CACHE.store(on as u8, Relaxed);
            on
        }
    }
}

/// Updates the persisted Aurora backdrop preference and refreshes the in-process cache.
pub(crate) fn set_aurora_enabled(on: bool) -> io::Result<()> {
    set_aurora_enabled_in(settings_dir().as_deref(), on)?;
    AURORA_CACHE.store(on as u8, Relaxed);
    Ok(())
}

/// Drops the cached Aurora preference so the next paint re-reads it from disk.
pub(crate) fn reload_aurora() {
    AURORA_CACHE.store(u8::MAX, Relaxed);
}

/// Whether `style` supports the Aurora backdrop at all: White road, Ruby, Terminal and Windows 98 keep their own.
pub(crate) fn aurora_style_for(style: Style) -> bool {
    !matches!(style, Style::Road | Style::Ruby | Style::Terminal | Style::Win98)
}

/// Whether `style` renders the Aurora gradient given the user's `aurora_on` toggle.
pub(crate) fn use_aurora(style: Style, aurora_on: bool) -> bool {
    aurora_on && aurora_style_for(style)
}

/// Solid backdrop colour when Aurora is off: the user's custom background swatch if set, else the active style's base.
pub(crate) fn solid_base_color(style_bg: u32, custom_bg: Option<u32>) -> u32 {
    custom_bg.filter(|&c| c != u32::MAX).unwrap_or(style_bg)
}

/// Converts a GDI COLORREF (0x00BBGGRR) to a 32-bit DIB pixel (0x00RRGGBB).
fn colorref_to_rgb(c: u32) -> u32 {
    (c & 255) << 16 | (c & 0xFF00) | (c >> 16 & 255)
}

/// A soft spot of light: centre and radii as a share of the window, its tilt in radians, colour and strength.
struct Glow {
    at: (f32, f32),
    r: (f32, f32),
    tilt: f32,
    color: u32,
    a: f32,
}

const GLOWS: [Glow; 6] = [
    Glow { at: (0.90, 0.16), r: (0.34, 0.26), tilt: -0.5, color: rgb(86, 186, 172), a: 0.50 },
    Glow { at: (0.72, 0.84), r: (0.42, 0.16), tilt: -0.45, color: rgb(66, 158, 168), a: 0.42 },
    Glow { at: (0.40, 0.56), r: (0.30, 0.22), tilt: -0.6, color: rgb(98, 140, 226), a: 0.46 },
    Glow { at: (0.10, 0.82), r: (0.26, 0.24), tilt: 0.0, color: rgb(128, 96, 196), a: 0.34 },
    Glow { at: (0.14, 0.12), r: (0.26, 0.26), tilt: 0.0, color: rgb(122, 124, 190), a: 0.30 },
    Glow { at: (1.02, 0.98), r: (0.30, 0.30), tilt: 0.0, color: rgb(64, 96, 176), a: 0.28 },
];

const CELL: usize = 16;

/// The aurora as 0x00RRGGBB pixels. The glows are computed on a coarse grid and blended between its points, with a dither
/// of under one step so that the long dark gradients show no bands.
fn aurora(w: usize, h: usize, base: u32, strength: f32, style: Style) -> Vec<u32> {
    let ch = |c: u32| [(c & 255) as f32, (c >> 8 & 255) as f32, (c >> 16 & 255) as f32];
    let (gw, gh) = (w / CELL + 2, h / CELL + 2);
    let mut grid = vec![[0f32; 3]; gw * gh];
    let tint = style.glows();
    for gy in 0..gh {
        for gx in 0..gw {
            let (x, y) = ((gx * CELL) as f32 / w as f32, (gy * CELL) as f32 / h as f32);
            let mut c = ch(base);
            for (i, g) in GLOWS.iter().enumerate() {
                let color = tint.map_or(g.color, |t| t[i % 3]);
                let (dx, dy) = (x - g.at.0, y - g.at.1);
                let (s, k) = g.tilt.sin_cos();
                let (u, v) = ((dx * k + dy * s) / g.r.0, (dy * k - dx * s) / g.r.1);
                let a = g.a * strength * (-(u * u + v * v)).exp();
                for (c, t) in c.iter_mut().zip(ch(color)) {
                    *c += (t - *c) * a;
                }
            }
            grid[gy * gw + gx] = c;
        }
    }
    const BAYER: [f32; 16] = [0.0, 8.0, 2.0, 10.0, 12.0, 4.0, 14.0, 6.0, 3.0, 11.0, 1.0, 9.0, 15.0, 7.0, 13.0, 5.0];
    let mut out = Vec::with_capacity(w * h);
    let mut line = vec![[0f32; 3]; gw];
    for y in 0..h {
        let (gy, fy) = (y / CELL, (y % CELL) as f32 / CELL as f32);
        for (gx, l) in line.iter_mut().enumerate() {
            let (a, b) = (grid[gy * gw + gx], grid[(gy + 1) * gw + gx]);
            *l = std::array::from_fn(|i| a[i] + (b[i] - a[i]) * fy);
        }
        for x in 0..w {
            let (a, b, fx) = (line[x / CELL], line[x / CELL + 1], (x % CELL) as f32 / CELL as f32);
            let d = BAYER[(y & 3) * 4 + (x & 3)] / 16.0;
            let c = |i: usize| (a[i] + (b[i] - a[i]) * fx + d) as u32;
            out.push(c(0) << 16 | c(1) << 8 | c(2));
        }
    }
    out
}

/// Fills `dst` (0x00RRGGBB pixels) with Aurora glows when active, or a clean uniform fill of `base` (COLORREF).
fn write_backdrop_pixels(dst: &mut [u32], w: usize, h: usize, base: u32, strength: f32, style: Style, aurora_on: bool) {
    if use_aurora(style, aurora_on) {
        let px = aurora(w, h, base, strength, style);
        dst.copy_from_slice(&px);
    } else {
        dst.fill(colorref_to_rgb(base));
    }
}

type Key = (i32, i32, i32, u32, u32, Style, bool);

fn back_key(cw: i32, ch: i32, dpi: i32, t: &Theme, style: Style, aurora_on: bool) -> Key {
    (cw, ch, dpi, t.bg, t.fg, style, aurora_on)
}

struct Back {
    dc: HDC,
    bmp: HBITMAP,
    old: HGDIOBJ,
    key: Key,
}

impl Drop for Back {
    fn drop(&mut self) {
        unsafe {
            SelectObject(self.dc, self.old);
            DeleteObject(self.bmp as _);
            DeleteDC(self.dc);
        }
    }
}

thread_local! { static BACK: RefCell<Option<Back>> = const { RefCell::new(None) } }

/// Copies the picture behind everything (background, sidebar, header line) to `mem`, drawing it first when the window's
/// size, colours, style or Aurora setting changed.
pub(crate) unsafe fn backdrop(mem: HDC, cw: i32, ch: i32, t: &Theme, dpi: i32) {
    let key = back_key(cw, ch, dpi, t, style::style(), aurora_enabled());
    BACK.with_borrow_mut(|b| unsafe {
        if b.as_ref().is_none_or(|b| b.key != key) {
            *b = None;
            *b = draw_back(mem, key, t);
        }
        match b {
            Some(b) => _ = BitBlt(mem, 0, 0, cw, ch, b.dc, 0, 0, SRCCOPY),
            None => shape(mem, RECT { left: 0, top: 0, right: cw, bottom: ch }, t.bg, 0),
        }
    });
}

unsafe fn draw_back(like: HDC, key: Key, t: &Theme) -> Option<Back> {
    let (cw, ch, dpi, _, _, style, aurora_on) = key;
    if cw <= 0 || ch <= 0 {
        return None;
    }
    let p = |v: i32| v * dpi / 96;
    unsafe {
        let (bmp, bits) = dib(like, cw, ch)?;
        let dc = CreateCompatibleDC(like);
        let back = Back { dc, bmp, old: SelectObject(dc, bmp as _), key };
        let all = RECT { left: 0, top: 0, right: cw, bottom: ch };
        let dst = std::slice::from_raw_parts_mut(bits, cw as usize * ch as usize);
        write_backdrop_pixels(dst, cw as usize, ch as usize, t.bg, if t.light { 0.45 } else { 1.0 }, style, aurora_on);
        if !aurora_style_for(style) {
            let saved = SaveDC(dc);
            IntersectClipRect(dc, p(SIDE), 0, cw, ch);
            style::backdrop(dc, RECT { left: p(SIDE), ..all }, dpi as f32 / 96.0); // the names in the sidebar stay on a plain colour
            RestoreDC(dc, saved);
        }
        let side = p(SIDE);
        with_canvas(dc, |g| {
            let line = if t.light { 0.10 } else { 0.13 };
            fill_rounded_on(g, RECT { right: side, ..all }, if t.light { WHITE } else { t.fg }, if t.light { 0.30 } else { 0.055 }, 0);
            fill_rounded_on(g, RECT { left: side, right: side + 1, ..all }, t.fg, line, 0);
            fill_rounded_on(g, RECT { left: side + 1, top: p(HEAD) - 1, right: cw, bottom: p(HEAD) }, t.fg, line, 0);
        });
        GdiFlush(); // the pixels are read back by the copies below
        Some(back)
    }
}

/// Fades what is drawn in `r` back into the picture behind it: `a` 0 leaves it alone, 1 hides it.
pub(crate) unsafe fn fade(mem: HDC, r: RECT, a: f32) {
    let alpha = (a.clamp(0.0, 1.0) * 255.0) as u8;
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    if alpha == 0 || w <= 0 || h <= 0 {
        return;
    }
    BACK.with_borrow(|b| {
        if let Some(b) = b {
            let f = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: alpha, AlphaFormat: 0 };
            unsafe { GdiAlphaBlend(mem, r.left, r.top, w, h, b.dc, r.left, r.top, w, h, f) };
        }
    });
}

/// A 32-bit picture in memory (top row first) and its pixels.
pub(crate) unsafe fn dib(like: HDC, w: i32, h: i32) -> Option<(HBITMAP, *mut u32)> {
    unsafe {
        let mut bi: BITMAPINFO = std::mem::zeroed();
        bi.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..std::mem::zeroed() };
        let mut bits = null_mut();
        let bmp = CreateDIBSection(like, &bi, DIB_RGB_COLORS, &mut bits, null_mut(), 0);
        (!bmp.is_null()).then_some((bmp, bits as *mut u32))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_aurora_fills_the_window_smoothly() {
        for (w, h) in [(1, 1), (16, 16), (333, 17), (1020, 700), (1515, 1080)] {
            let px = aurora(w, h, rgb(40, 48, 68), 1.0, Style::Normal);
            assert_eq!(px.len(), w * h);
            if w < 1000 {
                continue; // squeezed into a few pixels the light itself is steep
            }
            // neighbours differ by the dither and one step at most: no seams at the grid's cells
            for row in px.chunks(w) {
                for c in row.windows(2) {
                    for s in [0, 8, 16] {
                        assert!((c[0] >> s & 255).abs_diff(c[1] >> s & 255) <= 2);
                    }
                }
            }
        }
    }

    #[test]
    fn use_aurora_respects_style_and_toggle() {
        for s in style::ALL {
            assert!(!use_aurora(s, false), "aurora disabled must turn off {s:?}");
            let expected_on = !matches!(s, Style::Road | Style::Ruby | Style::Terminal | Style::Win98);
            assert_eq!(use_aurora(s, true), expected_on, "aurora enabled for {s:?}");
        }
    }

    #[test]
    fn solid_base_color_prefers_custom_and_falls_back_to_style() {
        let graphite = rgb(22, 22, 24);
        let custom = rgb(18, 42, 64);
        assert_eq!(solid_base_color(graphite, None), graphite);
        assert_eq!(solid_base_color(graphite, Some(u32::MAX)), graphite);
        assert_eq!(solid_base_color(graphite, Some(custom)), custom);
    }

    #[test]
    fn aurora_preference_round_trips_in_temp_dir() {
        let dir = std::env::temp_dir().join(format!("winrust-settings-aurora-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        assert!(aurora_enabled_in(Some(&dir)), "missing file defaults to aurora ON");
        assert!(aurora_enabled_in(None));
        assert!(set_aurora_enabled_in(None, false).is_err());

        set_aurora_enabled_in(Some(&dir), false).unwrap();
        assert!(!aurora_enabled_in(Some(&dir)));
        assert_eq!(std::fs::read_to_string(dir.join(NO_AURORA_FILE)).unwrap(), "1");

        set_aurora_enabled_in(Some(&dir), true).unwrap();
        assert!(aurora_enabled_in(Some(&dir)));
        assert!(!dir.join(NO_AURORA_FILE).exists());
        // Calling set(true) again when already absent stays idempotent.
        set_aurora_enabled_in(Some(&dir), true).unwrap();

        assert!(parse_aurora_enabled(None));
        assert!(parse_aurora_enabled(Some("0")));
        assert!(parse_aurora_enabled(Some("")));
        assert!(!parse_aurora_enabled(Some("1")));
        assert!(!parse_aurora_enabled(Some(" 1\r\n")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn back_key_invalidates_when_aurora_toggles_even_with_same_bg() {
        let t = Theme { bg: rgb(22, 22, 24), card: rgb(36, 36, 40), sep: rgb(46, 46, 50), hover: rgb(44, 44, 49), accent: rgb(10, 132, 255), fg: rgb(245, 245, 247), dim: rgb(142, 142, 147), off: rgb(60, 60, 65), square: false, glass: false, light: false };
        let k_on = back_key(1010, 740, 96, &t, Style::Normal, true);
        let k_off = back_key(1010, 740, 96, &t, Style::Normal, false);
        assert_ne!(k_on, k_off);
    }

    #[test]
    fn solid_backdrop_fills_uniform_base_color_without_glow_wash() {
        let (w, h) = (64, 48);
        let base = rgb(22, 22, 24);
        let want = colorref_to_rgb(base);
        for style in [Style::Normal, Style::Sakura, Style::Lagoon, Style::Win11Light, Style::Mac] {
            let mut buf = vec![0xFFFF_FFFF; w * h];
            write_backdrop_pixels(&mut buf, w, h, base, 1.0, style, false);
            assert!(buf.iter().all(|&px| px == want), "solid mode must fill uniformly for {style:?}");
        }
        let mut glow = vec![0u32; w * h];
        write_backdrop_pixels(&mut glow, w, h, base, 1.0, Style::Normal, true);
        assert!(glow.iter().any(|&px| px != want), "aurora mode must apply glow gradient");
    }
}
