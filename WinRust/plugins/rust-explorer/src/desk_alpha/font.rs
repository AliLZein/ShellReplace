use super::*;
use std::{cell::RefCell, mem::size_of};
use crate::ui;

// ---------- Native Icon Font & Per-Item Cached Shadowed Labels ----------

/// Writes `face` into `lf.lfFaceName`, truncated to LOGFONT's 32-unit limit.
fn set_logfont_face(lf: &mut LOGFONTW, face: &str) {
    lf.lfFaceName = [0; 32];
    let u: Vec<u16> = face.encode_utf16().take(lf.lfFaceName.len() - 1).collect();
    lf.lfFaceName[..u.len()].copy_from_slice(&u);
}

/// The shell's icon title LOGFONT (`SPI_GETICONTITLELOGFONT`): height (unless the user chose another label size) and
/// quality stay as the system reports them, so GDI hints the glyphs on the pixel grid and follows the ClearType
/// setting like Explorer's desktop labels. Forcing a quality or shrinking the height makes the
/// labels look loose and blurry.
pub(super) unsafe fn desktop_logfont() -> LOGFONTW {
    let (mut lf, base_face) = SYS_FONT.with_borrow_mut(|slot| {
        if let Some((face, _, lf)) = &*slot { return (*lf, face.clone()); }
        let mut lf: LOGFONTW = std::mem::zeroed();
        let got = SystemParametersInfoW(SPI_GETICONTITLELOGFONT, size_of::<LOGFONTW>() as u32, &mut lf as *mut _ as _, 0) != 0
            && lf.lfFaceName[0] != 0;
        let face = if got {
            let end = lf.lfFaceName.iter().position(|&c| c == 0).unwrap_or(lf.lfFaceName.len());
            let face = String::from_utf16_lossy(&lf.lfFaceName[..end]);
            if face.eq_ignore_ascii_case("Segoe UI") {
                winrust_common::style::system_font_substitute().map_or(face, str::to_string)
            } else {
                face
            }
        } else {
            String::new()
        };
        let face = if face.is_empty() {
            lf = std::mem::zeroed();
            lf.lfHeight = -ui::sc(12).max(11);
            ui::ui_face().to_string()
        } else {
            face
        };
        let h = lf.lfHeight.abs().clamp(11, 36);
        lf.lfHeight = -h; // negative = character height, the sign the shell uses for LOGFONT
        if lf.lfWeight == 0 { lf.lfWeight = 400; }
        set_logfont_face(&mut lf, &face);
        *slot = Some((face.clone(), h, lf));
        (lf, face)
    });
    let face = match winrust_common::style::custom_ui_font() {
        Some(custom) if custom != base_face => {
            set_logfont_face(&mut lf, &custom);
            custom
        }
        _ => base_face,
    };
    thread_local! {
        static LAST_FACE: RefCell<String> = const { RefCell::new(String::new()) };
    }
    let changed = LAST_FACE.with_borrow_mut(|prev| {
        if *prev == face {
            false
        } else {
            prev.clear();
            prev.push_str(&face);
            true
        }
    });
    if changed {
        LABELS.with_borrow_mut(|m| m.clear());
    }
    lf.lfHeight = -crate::desk_metrics::scaled_label_px(lf.lfHeight.abs(), crate::desktop_label_size());
    lf
}

unsafe fn desktop_icon_font() -> (String, i32) {
    let lf = desktop_logfont();
    let end = lf.lfFaceName.iter().position(|&c| c == 0).unwrap_or(lf.lfFaceName.len());
    (String::from_utf16_lossy(&lf.lfFaceName[..end]), lf.lfHeight.abs())
}

pub(crate) unsafe fn label_font_px() -> f32 {
    let (_, base_h) = desktop_icon_font();
    crate::desk_metrics::label_font_px(base_h, crate::desktop_scale())
}

/// Builds fallback family names for GDI+ when Windows' `ChooseFontW` returns a subfamily name
/// (e.g. `"Segoe UI Variable Text"` -> `["Segoe UI Variable Text", "Segoe UI Variable"]`).
#[cfg(test)]
pub(super) fn font_family_candidates(face: &str) -> Vec<String> {
    const SUFFIXES: [&str; 11] = [
        " ExtraLight", " ExtraBold", " SemiBold", " Semibold", " Variable",
        " Regular", " Display", " Medium", " Light", " Black", " Bold",
    ];
    let mut out = vec![face.trim().to_string()];
    for s in [" Text", " Thin"].into_iter().chain(SUFFIXES) {
        let current = out.clone();
        for item in current {
            if let Some(base) = item.strip_suffix(s).map(str::trim).filter(|b| !b.is_empty()) {
                if !out.iter().any(|x| x.eq_ignore_ascii_case(base)) {
                    out.push(base.to_string());
                }
            }
        }
    }
    out
}

/// Scripts that break between characters: CJK ideographs, kana, Hangul and full-width forms.
fn is_cjk(c: char) -> bool {
    matches!(c as u32, 0x2E80..=0x9FFF | 0xAC00..=0xD7AF | 0xF900..=0xFAFF | 0xFE30..=0xFE4F | 0xFF00..=0xFF60 | 0x20000..=0x3FFFF)
}

/// Splits a label into break units, like Explorer's icon view: each CJK character can be a line
/// on its own, runs of other characters stay together as one word, and whitespace only marks a
/// break between two units (it is not shown at the start of a line).
fn split_atoms(text: &str) -> Vec<(String, bool)> {
    let mut out: Vec<(String, bool)> = Vec::new();
    let mut cur = String::new();
    let mut spaced = false;
    for c in text.chars() {
        if c.is_whitespace() {
            if !cur.is_empty() { out.push((std::mem::take(&mut cur), spaced)); }
            spaced = true;
        } else if is_cjk(c) {
            if !cur.is_empty() { out.push((std::mem::take(&mut cur), spaced)); spaced = false; }
            out.push((c.to_string(), spaced));
            spaced = false;
        } else {
            cur.push(c);
        }
    }
    if !cur.is_empty() { out.push((cur, spaced)); }
    out
}

/// One line of a wrapped desktop label/rename text, with its UTF-16 range in the original string (the
/// whitespace dropped at a line break lies before `start` and belongs to no line).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct WrapLine { pub text: String, pub start: usize, pub end: usize }

struct Atom { s: String, spaced: bool, start: usize, end: usize }

fn split_atoms_utf16(text: &str) -> Vec<Atom> {
    let mut out: Vec<Atom> = Vec::new();
    let (mut cur, mut cur_start, mut spaced, mut pos) = (String::new(), 0usize, false, 0usize);
    for c in text.chars() {
        let l = c.len_utf16();
        if c.is_whitespace() {
            if !cur.is_empty() {
                let s = std::mem::take(&mut cur);
                out.push(Atom { s, spaced, start: cur_start, end: pos });
            }
            spaced = true;
        } else if is_cjk(c) {
            if !cur.is_empty() {
                let s = std::mem::take(&mut cur);
                out.push(Atom { s, spaced, start: cur_start, end: pos });
                spaced = false;
            }
            out.push(Atom { s: c.to_string(), spaced, start: pos, end: pos + l });
            spaced = false;
        } else {
            if cur.is_empty() { cur_start = pos; }
            cur.push(c);
        }
        pos += l;
    }
    if !cur.is_empty() { out.push(Atom { s: cur, spaced, start: cur_start, end: pos }); }
    out
}

/// Wraps `text` into as many lines as it needs (no ellipsis), keeping each line's UTF-16 range so a
/// rename box can put its caret and selection on the same characters the labels are drawn with.
pub(super) fn wrap_lines_ranges(text: &str, max_w: i32, measure: &dyn Fn(&str) -> i32) -> Vec<WrapLine> {
    let atoms = split_atoms_utf16(text);
    let mut lines: Vec<WrapLine> = Vec::new();
    let (mut i, mut consumed) = (0usize, 0usize);
    while i < atoms.len() {
        let a = &atoms[i];
        let start = a.start + a.s[..consumed].encode_utf16().count();
        let (mut line, mut line_end) = (String::new(), start);
        while i < atoms.len() {
            let atom = &atoms[i];
            let word = &atom.s[consumed..];
            let sep = if line.is_empty() { "" } else if atom.spaced && consumed == 0 { " " } else { "" };
            let cand = format!("{line}{sep}{word}");
            if measure(&cand) <= max_w {
                line = cand;
                line_end = atom.end;
                i += 1;
                consumed = 0;
                continue;
            }
            if line.is_empty() {
                let mut piece = String::new();
                let mut used_u16 = 0usize;
                for ch in word.chars() {
                    let mut cand = piece.clone();
                    cand.push(ch);
                    if measure(&cand) > max_w && !piece.is_empty() { break; }
                    piece = cand;
                    used_u16 += ch.len_utf16();
                }
                let base = atom.start + atom.s[..consumed].encode_utf16().count();
                consumed += piece.len();
                line = piece;
                line_end = base + used_u16;
                if consumed == atom.s.len() { i += 1; consumed = 0; }
            }
            break;
        }
        if line.is_empty() && i < atoms.len() { // a single glyph wider than the box: take it anyway
            let atom = &atoms[i];
            let ch = atom.s[consumed..].chars().next().unwrap();
            consumed += ch.len_utf8();
            line_end = atom.start + atom.s[..consumed].encode_utf16().count();
            line.push(ch);
            if consumed == atom.s.len() { i += 1; consumed = 0; }
        }
        lines.push(WrapLine { text: line, start, end: line_end });
    }
    if lines.is_empty() { lines.push(WrapLine { text: String::new(), start: 0, end: 0 }); }
    lines
}

/// Wraps a label into at most `max_lines` lines no wider than `max_w` (measured with `measure`).
/// A word wider than the line is cut at a character; whenever the label does not fit, the last
/// line is shortened and ends with `…`, the way the desktop shows long names.
pub(crate) fn wrap_label(text: &str, max_w: i32, max_lines: usize, measure: &dyn Fn(&str) -> i32) -> Vec<String> {
    let atoms = split_atoms(text);
    let max_lines = max_lines.max(1);
    let mut lines: Vec<String> = Vec::new();
    let mut i = 0;
    let mut consumed = 0;
    while i < atoms.len() && lines.len() < max_lines {
        let mut line = String::new();
        while i < atoms.len() {
            let (ref atom, spaced) = atoms[i];
            let word = &atom[consumed..];
            let sep = if line.is_empty() { "" } else if spaced && consumed == 0 { " " } else { "" };
            let cand = format!("{line}{sep}{word}");
            let cw = measure(&cand);
            if cw <= max_w { line = cand; i += 1; consumed = 0; continue; }
            if line.is_empty() {
                let mut piece = String::new();
                for ch in word.chars() {
                    let mut cand = piece.clone();
                    cand.push(ch);
                    if measure(&cand) > max_w && !piece.is_empty() { break; }
                    piece = cand;
                }
                consumed += piece.len();
                line = piece;
                if consumed == atom.len() { i += 1; consumed = 0; }
            }
            break;
        }
        lines.push(line);
    }
    let clipped = i < atoms.len();
    if lines.is_empty() { lines.push(String::new()); }
    if clipped {
        if let Some(last) = lines.last_mut() {
            let ell = "\u{2026}";
            while !last.is_empty() && measure(&format!("{last}{ell}")) > max_w { last.pop(); }
            last.push_str(ell);
        }
    }
    lines
}

/// Usable label width inside the desktop's square-proportioned icon tile. Other icon surfaces (the fences on the
/// desktop) use this same rule so their wrapping breaks at the same words as the desktop labels.
pub(crate) fn label_max_width(icon_px: i32, cell_w: i32) -> i32 {
    let max_w = (icon_px + (icon_px * 11) / 10).max(icon_px + 34);
    let min_w = icon_px + 26;
    let tile_w = (cell_w - ui::sc(10)).min(max_w).max(min_w).min(cell_w.max(min_w));
    (tile_w - ui::sc(4) * 2).max(24)
}
