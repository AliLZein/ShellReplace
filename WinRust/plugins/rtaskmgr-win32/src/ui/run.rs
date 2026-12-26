//! Lines of text worked out once. DrawTextW finds the glyphs of a line and the gaps between them anew every time, which costs
//! many times more than drawing them; in a table that refreshes every second most lines have been there before.
use super::{Font, Fonts};
use std::{collections::HashMap, ffi::c_void, ptr::{null, null_mut}};
use winapi::{shared::windef::{HDC, SIZE}, um::wingdi::{ABC, GetTextExtentPoint32W, GetTextMetricsW, TMPF_TRUETYPE}};

#[link(name = "usp10")]
unsafe extern "system" {
    fn ScriptItemize(text: *const u16, len: i32, max: i32, control: *const c_void, state: *const c_void, items: *mut Item, n: *mut i32) -> i32;
    fn ScriptShape(dc: HDC, cache: *mut *mut c_void, text: *const u16, len: i32, max: i32, a: *mut [u16; 2], glyphs: *mut u16, clusters: *mut u16, attrs: *mut u16, n: *mut i32) -> i32;
    fn ScriptPlace(dc: HDC, cache: *mut *mut c_void, glyphs: *const u16, n: i32, attrs: *const u16, a: *mut [u16; 2], steps: *mut i32, offsets: *mut [i32; 2], abc: *mut ABC) -> i32;
    fn ScriptFreeCache(cache: *mut *mut c_void) -> i32;
}

/// SCRIPT_ITEM: where a piece of one script begins, and its SCRIPT_ANALYSIS.
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Item {
    at: i32,
    analysis: [u16; 2],
}

/// A line as it is drawn: the glyphs, and how far it is from each to the next.
pub struct Run {
    pub glyphs: Vec<u16>,
    pub steps: Vec<i32>,
    pub width: i32,
    pub height: i32,
}

/// The lines of one font. None: only DrawTextW can show it.
pub(super) struct Runs {
    known: HashMap<Vec<u16>, Option<Run>>,
    cache: *mut c_void,
}

impl Default for Runs {
    fn default() -> Runs {
        Runs { known: HashMap::new(), cache: null_mut() }
    }
}

impl Drop for Runs {
    fn drop(&mut self) {
        unsafe { ScriptFreeCache(&mut self.cache) };
    }
}

/// Does Windows show the digits as they are written? It can put those of the user's language in their place.
fn plain_digits() -> bool {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetLocaleInfoW(locale: u32, what: u32, out: *mut u16, len: i32) -> i32;
    }
    const LOCALE_IDIGITSUBSTITUTION: u32 = 0x1014;
    const LOCALE_RETURN_NUMBER: u32 = 0x2000_0000;
    let mut how = 0u32;
    unsafe { GetLocaleInfoW(0x400, LOCALE_IDIGITSUBSTITUTION | LOCALE_RETURN_NUMBER, (&raw mut how).cast(), 2) == 2 && how == 1 }
}

impl Runs {
    /// `dc` has the font already.
    fn work_out(&mut self, dc: HDC, w: &[u16]) -> Option<Run> {
        const MAX: usize = 100;
        if w.is_empty() || w.len() > MAX || w.iter().any(|&c| c < 32) {
            return None;
        }
        let mut items = [Item::default(); MAX + 2]; // there is one more at the end
        let (mut n, mut run) = (0, Run { glyphs: vec![], steps: vec![], width: 0, height: 0 });
        if w.iter().any(|c| (48..58).contains(c)) && !plain_digits() {
            return None;
        }
        unsafe {
            let mut font = std::mem::zeroed();
            if GetTextMetricsW(dc, &mut font) == 0 || font.tmPitchAndFamily & TMPF_TRUETYPE == 0 {
                return None; // a bitmap font does not say which characters it lacks
            }
            if ScriptItemize(w.as_ptr(), w.len() as i32, MAX as i32 + 1, null(), null(), items.as_mut_ptr(), &mut n) < 0 {
                return None;
            }
            for i in 0..n as usize {
                let (from, to, mut a) = (items[i].at, items[i + 1].at, items[i].analysis);
                if a[0] & 1 << 10 != 0 || a[1] & 31 != 0 {
                    return None; // right to left
                }
                let (mut glyphs, mut clusters, mut attrs) = ([0u16; MAX * 2], [0u16; MAX], [0u16; MAX * 2]);
                let (mut steps, mut offsets, mut abc, mut got) = ([0i32; MAX * 2], [[0i32; 2]; MAX * 2], std::mem::zeroed(), 0);
                if ScriptShape(dc, &mut self.cache, w.as_ptr().add(from as usize), to - from, glyphs.len() as i32, &mut a, glyphs.as_mut_ptr(), clusters.as_mut_ptr(), attrs.as_mut_ptr(), &mut got) != 0
                    || ScriptPlace(dc, &mut self.cache, glyphs.as_ptr(), got, attrs.as_ptr(), &mut a, steps.as_mut_ptr(), offsets.as_mut_ptr(), &mut abc) != 0
                {
                    return None;
                }
                let got = got as usize;
                // glyph 0: the font does not have it, and another one steps in
                if glyphs[..got].contains(&0) || offsets[..got].iter().any(|o| *o != [0, 0]) {
                    return None;
                }
                run.glyphs.extend(&glyphs[..got]);
                run.steps.extend(&steps[..got]);
            }
            let mut size: SIZE = std::mem::zeroed();
            if GetTextExtentPoint32W(dc, w.as_ptr(), 1, &mut size) == 0 {
                return None;
            }
            (run.width, run.height) = (run.steps.iter().sum(), size.cy);
        }
        Some(run)
    }
}

impl Fonts {
    /// `draw` with the line `w` worked out for the font `f`, which `dc` has. false when it cannot be.
    pub(super) fn with_run(&self, dc: HDC, f: Font, w: &[u16], draw: impl FnOnce(&Run) -> bool) -> bool {
        const KEPT: usize = 512;
        let mut runs = self.runs[f as usize].borrow_mut();
        if let Some(run) = runs.known.get(w) {
            return run.as_ref().is_some_and(draw);
        }
        if runs.known.len() >= KEPT {
            runs.known.clear();
        }
        let run = runs.work_out(dc, w);
        runs.known.entry(w.to_vec()).or_insert(run).as_ref().is_some_and(draw)
    }
}

#[cfg(test)]
mod tests {
    use super::super::{G, R, theme};
    use super::*;
    use winapi::{shared::windef::HGDIOBJ, um::{wingdi::*, winuser::*}};

    /// The pixels of `s` in `r`, drawn by `text_in`, or by DrawTextW alone.
    fn pixels(fonts: &Fonts, r: R, s: &str, f: Font, flags: u32, plain: bool) -> Vec<u32> {
        let mut out = vec![0u32; 300 * 60];
        unsafe {
            let screen = GetDC(null_mut());
            let dc = CreateCompatibleDC(screen);
            let bmp = CreateCompatibleBitmap(screen, 300, 60);
            let old = SelectObject(dc, bmp as HGDIOBJ);
            let g = G { dc, seen: std::ptr::null_mut(), s: 1.0, th: theme(true), fonts };
            g.fill(R::new(0, 0, 300, 60), g.th.bg);
            if plain {
                let w: Vec<u16> = s.encode_utf16().collect();
                let font = SelectObject(dc, fonts.get(f) as HGDIOBJ);
                SetBkMode(dc, TRANSPARENT as i32);
                SetTextColor(dc, g.th.text.c());
                DrawTextW(dc, w.as_ptr(), w.len() as i32, &mut r.rc(), flags | DT_NOPREFIX);
                SelectObject(dc, font);
            } else {
                g.text_in(r, s, f, g.th.text, flags);
            }
            let mut info: BITMAPINFO = std::mem::zeroed();
            info.bmiHeader = BITMAPINFOHEADER { biSize: 40, biWidth: 300, biHeight: -60, biPlanes: 1, biBitCount: 32, ..info.bmiHeader };
            SelectObject(dc, old);
            GetDIBits(dc, bmp, 0, 60, out.as_mut_ptr().cast(), &mut info, DIB_RGB_COLORS);
            DeleteObject(bmp as HGDIOBJ);
            DeleteDC(dc);
            ReleaseDC(null_mut(), screen);
        }
        out
    }

    #[test]
    fn a_bitmap_font_is_left_to_drawtext() {
        for (face, short) in [("Segoe UI", true), ("MS Sans Serif", false)] {
            let name: Vec<u16> = face.encode_utf16().chain([0]).collect();
            unsafe {
                let dc = CreateCompatibleDC(null_mut());
                let font = CreateFontW(-13, 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET, 0, 0, 0, 0, name.as_ptr());
                let old = SelectObject(dc, font as HGDIOBJ);
                let text: Vec<u16> = "12,4".encode_utf16().collect();
                assert_eq!(Runs::default().work_out(dc, &text).is_some(), short && plain_digits(), "{face}");
                SelectObject(dc, old);
                DeleteObject(font as HGDIOBJ);
                DeleteDC(dc);
            }
        }
    }

    #[test]
    fn the_short_way_draws_what_drawtext_draws() {
        let line = DT_VCENTER | DT_SINGLELINE | DT_END_ELLIPSIS;
        let texts = ["0%", "12,4 МБ", "svchost.exe (24)", "日本語 タスク", "עברית abc", "ไทย é ẅ", "a & b", "tab\there", "AVATo Tу", "1,5 MB", "f", " ", "🎵 x", "a name that is much too long for the place it has in this column"];
        for scale in [1.0, 1.25, 1.5] {
            let fonts = Fonts::new(scale);
            for f in [Font::Ui, Font::Small, Font::Semibold, Font::Title] {
                for s in texts {
                    for (flags, r) in [DT_LEFT, DT_RIGHT, DT_CENTER].into_iter().flat_map(|a| [(a | line, R::new(20, 7, 221, 52)), (a | line, R::new(20, 10, 50, 41)), (a | line, R::new(5, 5, 290, 17))]) {
                        let (got, want) = (pixels(&fonts, r, s, f, flags, false), pixels(&fonts, r, s, f, flags, true));
                        assert!(got == want, "{s:?} at {scale}, flags {flags:#x}, {:?}", (r.l, r.t, r.r, r.b));
                        assert!(s.trim().is_empty() || want.iter().any(|p| *p != want[0]), "{s:?}: nothing drawn");
                    }
                }
            }
        }
    }
}
