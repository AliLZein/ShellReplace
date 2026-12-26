use super::*;
use super::snapshot::{Info, btn_rect, location_label, snapshot};
use crate::ui::{sc, ui_face};

// ---------- text layout, selection and painting ----------

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum TextKind { Name, Caption, Value }

pub(super) fn line_h(kind: TextKind) -> i32 {
    match kind {
        TextKind::Name => sc(NAME_LINE_DIP),
        TextKind::Caption => sc(CAPTION_DIP),
        TextKind::Value => sc(VALUE_LINE_DIP),
    }
}

/// One drawn line of a text block: the character range (within the block) and where it sits.
pub(super) struct TLine { pub(super) start: usize, pub(super) end: usize, pub(super) y: i32, pub(super) w: i32, pub(super) ellipsis: bool }

pub(super) struct TextBlock {
    pub(super) kind: TextKind,
    pub(super) chars: Vec<char>,
    pub(super) selectable: bool,
    pub(super) flat_start: usize, // offset in PaneLayout::flat (selectable blocks only)
    pub(super) x: i32,
    pub(super) lines: Vec<TLine>,
}

/// What the pane paints and hit-tests: the fonts, the text blocks in top-to-bottom order and the flattened selectable
/// text the selection offsets point into.
pub(super) struct PaneLayout {
    pub(super) fonts: [HFONT; 3], // Name, Caption, Value
    pub(super) blocks: Vec<TextBlock>,
    pub(super) flat: Vec<char>,
    pub(super) right: i32,
    pub(super) clip_top: i32, // the text area between the preview / icon and the Properties button
    pub(super) clip_bottom: i32,
    pub(super) total_h: i32, // height of all text content (for scrolling)
    pub(super) scroll: i32,
}

pub(super) struct Geo { pub(super) pad: i32, pub(super) right: i32, pub(super) btn: RECT, pub(super) content_top: i32, pub(super) content_bottom: i32, pub(super) icon_px: i32, pub(super) pic_w: i32, pub(super) pic_h: i32, pub(super) shown: Shown, pub(super) scroll: i32 }

fn content_key(info: &Info) -> String {
    let mut k = info.path.to_string_lossy().into_owned();
    k.push('\0');
    k.push_str(&info.name);
    for f in &info.fields {
        k.push('\0');
        k.push_str(f.cap);
        k.push('\0');
        k.push_str(&f.val);
    }
    k
}

/// Resets the scroll when the pane shows another item; the same item keeps its scroll position across repaints.
fn sync_scroll(info: &Info) {
    let key = content_key(info);
    let changed = CONTENT_KEY.with_borrow_mut(|k| {
        if k.as_deref() == Some(key.as_str()) { false } else { *k = Some(key); true }
    });
    if changed { SCROLL.set(0); }
}

pub(super) unsafe fn geo_for(h: HWND, cr: RECT, info: &Info) -> Geo {
    sync_scroll(info);
    let pad = sc(16);
    let right = (cr.right - pad).max(pad + 1);
    let btn = btn_rect(cr);
    let icon_px = sc(ICON_DIP);
    let avail = (cr.right - pad * 2).max(1);
    let step = sc(PIC_STEP_DIP).max(1);
    let pic_w = ((avail / step).max(1) * step).min(avail);
    let pic_h = (pic_w * 3 / 4).min(sc(PIC_H_DIP));
    let shown = if info.pic { shown_preview(h, &info.path, pic_w.max(pic_h), info.stamp) } else { Shown::Failed };
    let area_h = if info.pic { match shown { Shown::Failed => icon_px, _ => pic_h } } else { icon_px };
    let content_top = pad + area_h + sc(10);
    let content_bottom = btn.top - sc(8);
    Geo { pad, right, btn, content_top, content_bottom, icon_px, pic_w, pic_h, shown, scroll: SCROLL.get() }
}

/// Width in pixels of `chars` in `font` (the DC font is restored afterwards).
pub(super) unsafe fn measure_chars(dc: HDC, font: HFONT, chars: &[char]) -> i32 {
    if chars.is_empty() { return 0; }
    let s: String = chars.iter().collect();
    let wide = w(&s);
    let mut sz: SIZE = std::mem::zeroed();
    let old = SelectObject(dc, font);
    GetTextExtentPoint32W(dc, wide.as_ptr(), wide.len() as i32 - 1, &mut sz);
    SelectObject(dc, old);
    sz.cx
}

/// A place where a wrapped line may break after the character: spaces, path separators and dashes.
fn break_after(c: char) -> bool { c.is_whitespace() || matches!(c, '\\' | '/' | '-') }

/// Greedy line wrapping for `chars` in `font` within `max_w` pixels: breaks at a space / path separator when possible,
/// otherwise anywhere (CJK names and long paths without spaces still wrap).
unsafe fn wrap_text(dc: HDC, font: HFONT, chars: &[char], max_w: i32) -> Vec<(usize, usize)> {
    let n = chars.len();
    let mut out = Vec::new();
    let mut start = 0;
    while start < n {
        if chars[start] == '\n' { out.push((start, start)); start += 1; continue; }
        let mut i = start + 1; // always at least one character per line
        let mut last_break = break_after(chars[start]).then_some(start + 1);
        while i < n && chars[i] != '\n' {
            if measure_chars(dc, font, &chars[start..=i]) > max_w { break; }
            i += 1;
            if break_after(chars[i - 1]) { last_break = Some(i); }
        }
        if i >= n || chars[i] == '\n' {
            out.push((start, i));
            start = if i < n { i + 1 } else { n };
        } else {
            let end = last_break.filter(|&b| b > start && b <= i).unwrap_or(i);
            out.push((start, end));
            start = end;
        }
    }
    out
}

/// Wraps `chars` into at most `max_lines` lines; when more text remains, the last line ends with an ellipsis.
unsafe fn wrap_limited(dc: HDC, font: HFONT, chars: &[char], max_w: i32, max_lines: usize) -> Vec<(usize, usize, bool)> {
    if max_lines == 0 { return vec![]; }
    let mut lines = wrap_text(dc, font, chars, max_w);
    if lines.len() <= max_lines { return lines.into_iter().map(|(s, e)| (s, e, false)).collect(); }
    lines.truncate(max_lines);
    let s = lines.last().map_or(0, |l| l.0);
    let ell_w = measure_chars(dc, font, &['…']);
    let mut end = s;
    while end < chars.len() {
        if measure_chars(dc, font, &chars[s..=end]) + ell_w > max_w { break; }
        end += 1;
    }
    lines[..max_lines - 1].iter().map(|&(a, b)| (a, b, false)).chain([(s, end, true)]).collect()
}

pub(super) unsafe fn build_layout(dc: HDC, info: &Info, geo: &Geo) -> PaneLayout {
    let fonts = [ui::kept_font(15, 600, ui_face()) as HFONT, ui::kept_font(11, 400, ui_face()) as HFONT, ui::kept_font(13, 400, ui_face()) as HFONT];
    let max_w = (geo.right - geo.pad).max(1);
    let mut blocks: Vec<TextBlock> = Vec::new();
    let mut flat: Vec<char> = Vec::new();
    let start_y = geo.content_top - geo.scroll;
    let mut y = start_y;
    // the name wraps to as many lines as it needs; the fields below move down with it
    let name_h = line_h(TextKind::Name);
    let name_chars: Vec<char> = info.name.chars().collect();
    let mut name_lines = Vec::new();
    for (s, e) in wrap_text(dc, fonts[0], &name_chars, max_w) {
        let w = measure_chars(dc, fonts[0], &name_chars[s..e]);
        name_lines.push(TLine { start: s, end: e, y, w, ellipsis: false });
        y += name_h;
    }
    if !name_lines.is_empty() {
        if !flat.is_empty() { flat.push('\n'); }
        let flat_start = flat.len();
        flat.extend_from_slice(&name_chars);
        blocks.push(TextBlock { kind: TextKind::Name, chars: name_chars, selectable: true, flat_start, x: geo.pad, lines: name_lines });
        y += sc(10);
    }
    let cap_h = line_h(TextKind::Caption);
    let val_h = line_h(TextKind::Value);
    for f in &info.fields {
        let cap_chars: Vec<char> = f.cap.chars().collect();
        let cap_w = measure_chars(dc, fonts[1], &cap_chars);
        blocks.push(TextBlock { kind: TextKind::Caption, chars: cap_chars.clone(), selectable: false, flat_start: 0, x: geo.pad, lines: vec![TLine { start: 0, end: cap_chars.len(), y, w: cap_w, ellipsis: false }] });
        y += cap_h;
        let val_chars: Vec<char> = f.val.chars().collect();
        // the location is a path: it wraps to as many lines as it needs so the whole path is shown; other values
        // stop after two lines with an ellipsis
        let wraps: Vec<(usize, usize, bool)> = if f.cap == location_label() {
            wrap_text(dc, fonts[2], &val_chars, max_w).into_iter().map(|(s, e)| (s, e, false)).collect()
        } else {
            wrap_limited(dc, fonts[2], &val_chars, max_w, MAX_VALUE_LINES)
        };
        if !flat.is_empty() { flat.push('\n'); }
        let flat_start = flat.len();
        flat.extend_from_slice(&val_chars);
        let mut lines = Vec::new();
        for (s, e, ell) in wraps {
            let mut w = measure_chars(dc, fonts[2], &val_chars[s..e]);
            if ell { w += measure_chars(dc, fonts[2], &['…']); }
            lines.push(TLine { start: s, end: e, y, w, ellipsis: ell });
            y += val_h;
        }
        blocks.push(TextBlock { kind: TextKind::Value, chars: val_chars, selectable: true, flat_start, x: geo.pad, lines });
        y += sc(6);
    }
    let total_h = (y - start_y - sc(6)).max(0);
    PaneLayout { fonts, blocks, flat, right: geo.right, clip_top: geo.content_top, clip_bottom: geo.content_bottom, total_h, scroll: geo.scroll }
}

/// Character boundary in `line` nearest to client `x`.
unsafe fn char_at_x(dc: HDC, font: HFONT, b: &TextBlock, line: &TLine, x: i32) -> usize {
    if x <= b.x { return line.start; }
    let dx = x - b.x;
    let chars = &b.chars[line.start..line.end];
    let mut prev = 0;
    for i in 1..=chars.len() {
        let w = measure_chars(dc, font, &chars[..i]);
        if w >= dx {
            return line.start + if dx - prev <= w - dx { i - 1 } else { i };
        }
        prev = w;
    }
    line.end
}

/// Selectable text offset under (x, y). `must_inside` requires the point to be on a text line (to start a selection);
/// otherwise the nearest line is used (dragging past the text clamps to its start / end).
unsafe fn hit_text(dc: HDC, l: &PaneLayout, x: i32, y: i32, must_inside: bool) -> Option<usize> {
    let mut best: Option<(i32, usize)> = None;
    for b in &l.blocks {
        if !b.selectable { continue; }
        let font = l.fonts[b.kind as usize];
        let lh = line_h(b.kind);
        for line in &b.lines {
            let (top, bottom) = (line.y, line.y + lh);
            if bottom <= l.clip_top || top >= l.clip_bottom { continue; }
            if must_inside {
                if y >= top && y < bottom && x >= b.x && x <= b.x + line.w {
                    return Some(b.flat_start + char_at_x(dc, font, b, line, x));
                }
            } else {
                let dy = (y - (top + bottom) / 2).abs();
                if best.is_none_or(|(bd, _)| dy < bd) {
                    best = Some((dy, b.flat_start + char_at_x(dc, font, b, line, x)));
                }
            }
        }
    }
    if must_inside { None } else { best.map(|(_, off)| off) }
}

pub(super) unsafe fn layout_at(h: HWND, dc: HDC, cr: RECT) -> PaneLayout {
    let info = snapshot();
    let geo = geo_for(h, cr, &info);
    build_layout(dc, &info, &geo)
}

/// Hit-tests the current pane content; also returns the flattened selectable text to snapshot into the selection.
pub(super) unsafe fn hit_at(h: HWND, cr: RECT, x: i32, y: i32, must_inside: bool) -> Option<(usize, Vec<char>)> {
    let dc = GetDC(h);
    let res = {
        let l = layout_at(h, dc, cr);
        hit_text(dc, &l, x, y, must_inside).map(|off| (off, l.flat.clone()))
    };
    ReleaseDC(h, dc);
    res
}

/// The active selection when it still belongs to this layout (text unchanged); a stale one is dropped.
pub(super) fn current_selection(l: &PaneLayout) -> Option<(usize, usize)> {
    let cur = SELECTION.with_borrow(|s| s.as_ref().map(|s| (s.text == l.flat, sel_range(s))));
    match cur {
        Some((true, (a, b))) => {
            let n = l.flat.len();
            let (a, b) = (a.min(n), b.min(n));
            (a < b).then_some((a, b))
        }
        Some((false, _)) => { SELECTION.with_borrow_mut(|s| *s = None); None }
        None => None,
    }
}

pub(super) fn clear_selection() -> bool { SELECTION.with_borrow_mut(|s| s.take().is_some()) }
