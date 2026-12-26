use super::*;
use super::layout::{TextKind, build_layout, current_selection, geo_for, layout_at, line_h, measure_chars};
use super::snapshot::{paint_icon, paint_image, snapshot};
use crate::ui::{pal, sc};

pub(super) unsafe fn copy_selection(h: HWND) -> bool {
    let text = SELECTION.with_borrow(|s| s.as_ref().and_then(|s| {
        let (a, b) = sel_range(s);
        let (a, b) = (a.min(s.text.len()), b.min(s.text.len()));
        (a < b).then(|| s.text[a..b].iter().collect::<String>())
    }));
    if let Some(t) = text {
        if !t.is_empty() {
            let _ = sh::clip_text(h as _, &t);
            return true;
        }
    }
    false
}

pub(super) unsafe fn select_all(h: HWND) -> bool {
    let mut cr: RECT = std::mem::zeroed();
    GetClientRect(h, &mut cr);
    let dc = GetDC(h);
    let res = {
        let l = layout_at(h, dc, cr);
        if l.flat.is_empty() { false } else {
            SELECTION.with_borrow_mut(|s| *s = Some(Selection { anchor: 0, focus: l.flat.len(), text: l.flat.clone() }));
            true
        }
    };
    ReleaseDC(h, dc);
    res
}

/// Text colour on the accent selection highlight: white on a dark accent, black on a light one.
fn sel_fg() -> u32 {
    let a = pal().accent;
    let lum = ((a & 0xFF) * 299 + ((a >> 8) & 0xFF) * 587 + ((a >> 16) & 0xFF) * 114) / 1000;
    if lum > 150 { 0x0000_0000 } else { 0x00FF_FFFF }
}

unsafe fn draw_chars(dc: HDC, font: HFONT, chars: &[char], x: i32, y: i32, lh: i32, color: u32) {
    if chars.is_empty() { return; }
    let s: String = chars.iter().collect();
    let wide = w(&s);
    let mut r = RECT { left: x, top: y, right: x + sc(4000), bottom: y + lh };
    SelectObject(dc, font);
    SetTextColor(dc, color);
    DrawTextW(dc, wide.as_ptr(), -1, &mut r, DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_NOPREFIX);
}

pub(super) unsafe fn paint(h: HWND) {
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let wdc = BeginPaint(h, &mut ps);
    let mut cr: RECT = std::mem::zeroed();
    GetClientRect(h, &mut cr);
    if cr.right <= 0 || cr.bottom <= 0 { EndPaint(h, &ps); return; }
    thread_local!(static FRAME: winrust_common::backbuf::BackBuffer = const { winrust_common::backbuf::BackBuffer::new() });
    let dc = FRAME.with(|f| f.get(wdc, cr.right, cr.bottom));
    if dc.is_null() { EndPaint(h, &ps); return; }
    ui::frame_begin();
    let bg = CreateSolidBrush(pal().bg);
    FillRect(dc, &cr, bg);
    DeleteObject(bg);
    winrust_common::style::backdrop(dc, cr, sc(100) as f32 / 100.0);
    SetBkMode(dc, TRANSPARENT as i32);
    // hairline between list and pane: thicker and lit in the accent while the grip is hovered or dragged (like the nav splitter)
    let grip = ui::hover_amt(GRIP_KEY, GRIP_HOT.get() || dragging());
    let gw = if grip > 0.05 { sc(2).max(2) } else { 1 };
    ui::fill(dc, RECT { left: 0, top: 0, right: gw, bottom: cr.bottom }, ui::mix(pal().line, pal().accent, grip), 0);

    let info = snapshot();
    let mut geo = geo_for(h, cr, &info);
    // pictures and .ico files fill a wide preview area: its width follows the pane in 32 DIP steps, its height is
    // capped and narrows with it; other files show their 48 DIP type icon
    if info.pic {
        match geo.shown {
            Shown::Image(b) => paint_image(dc, b as HBITMAP, geo.pad, geo.pad, geo.pic_w, geo.pic_h),
            Shown::Failed => paint_icon(dc, info.icon, geo.pad, geo.pad, geo.icon_px),
            Shown::Pending => {}
        }
    } else {
        paint_icon(dc, info.icon, geo.pad, geo.pad, geo.icon_px);
    }

    let mut layout = build_layout(dc, &info, &geo);
    let view_h = (layout.clip_bottom - layout.clip_top).max(1);
    let max_scroll = (layout.total_h - view_h).max(0);
    MAX_SCROLL.set(max_scroll);
    if layout.scroll > max_scroll {
        SCROLL.set(max_scroll);
        geo.scroll = max_scroll;
        drop(layout);
        layout = build_layout(dc, &info, &geo);
    }
    let sel = current_selection(&layout);
    let sel_fg = sel_fg();
    let save = SaveDC(dc);
    IntersectClipRect(dc, 0, layout.clip_top, cr.right, layout.clip_bottom);
    for b in &layout.blocks {
        match b.kind {
            TextKind::Caption => {
                if let Some(line) = b.lines.first() {
                    let text: String = b.chars.iter().collect();
                    SelectObject(dc, layout.fonts[b.kind as usize]);
                    ui::text(dc, &text, RECT { left: b.x, top: line.y, right: layout.right, bottom: line.y + line_h(TextKind::Caption) }, pal().dim, DT_LEFT);
                }
            }
            TextKind::Name | TextKind::Value => {
                let font = layout.fonts[b.kind as usize];
                let lh = line_h(b.kind);
                let local = sel.filter(|_| b.selectable)
                    .map(|(s, e)| (s.saturating_sub(b.flat_start).min(b.chars.len()), e.saturating_sub(b.flat_start).min(b.chars.len())))
                    .filter(|(s, e)| s < e);
                for line in &b.lines {
                    let (ls, le) = match local { Some((s, e)) => (s.max(line.start), e.min(line.end)), None => (line.end, line.end) };
                    let color = pal().text;
                    let mut cx = b.x;
                    if ls < le {
                        let pre_w = measure_chars(dc, font, &b.chars[line.start..ls]);
                        let sel_w = measure_chars(dc, font, &b.chars[ls..le]);
                        let hl = RECT { left: b.x + pre_w, top: line.y + sc(1), right: b.x + pre_w + sel_w, bottom: line.y + lh - sc(1) };
                        let br = CreateSolidBrush(pal().accent);
                        FillRect(dc, &hl, br);
                        DeleteObject(br);
                        for (seg, c) in [(&b.chars[line.start..ls], color), (&b.chars[ls..le], sel_fg), (&b.chars[le..line.end], color)] {
                            if seg.is_empty() { continue; }
                            draw_chars(dc, font, seg, cx, line.y, lh, c);
                            cx += measure_chars(dc, font, seg);
                        }
                    } else {
                        let seg = &b.chars[line.start..line.end];
                        if !seg.is_empty() {
                            draw_chars(dc, font, seg, cx, line.y, lh, color);
                            cx += measure_chars(dc, font, seg);
                        }
                    }
                    if line.ellipsis { draw_chars(dc, font, &['…'], cx, line.y, lh, color); }
                }
            }
        }
    }
    RestoreDC(dc, save);
    // a slim indicator on the right when the name and fields are taller than the pane
    if max_scroll > 0 && view_h > 0 {
        let track_h = view_h;
        let thumb_h = ((track_h as f32 * view_h as f32 / layout.total_h.max(1) as f32).round() as i32).clamp(sc(24).min(track_h), track_h);
        let thumb_y = layout.clip_top + (((track_h - thumb_h) as f32 * layout.scroll as f32 / max_scroll as f32).round() as i32);
        let r = RECT { left: cr.right - sc(7), top: thumb_y, right: cr.right - sc(3), bottom: thumb_y + thumb_h };
        ui::fill(dc, r, ui::mix(pal().line, pal().text, 0.3), sc(2));
    }

    // the Properties button at the bottom: a bordered button, filled on hover, lit in the accent on click
    let btn = geo.btn;
    SelectObject(dc, layout.fonts[2]);
    let on = HOVER.get() && info.can_props;
    let (t, p) = if info.can_props { (ui::hover_amt(PROP_KEY, on), ui::press_amt(PROP_KEY)) } else { (0.0, 0.0) };
    let edge = if info.can_props { pal().line } else { ui::mix(pal().line, pal().bg, 0.4) };
    ui::fill(dc, btn, ui::mix(edge, pal().text, 0.18 * t), sc(8));
    let inner = RECT { left: btn.left + 1, top: btn.top + 1, right: btn.right - 1, bottom: btn.bottom - 1 };
    let base = if info.can_props { ui::mix(ui::mix(ui::pill(), pal().hover, t), pal().accent, 0.35 * p) } else { ui::mix(ui::pill(), pal().bg, 0.3) };
    ui::fill(dc, inner, base, sc(7));
    ui::text(dc, properties_label(), btn, if info.can_props { pal().text } else { ui::off() }, DT_CENTER);
    drop(layout);

    FRAME.with(|f| f.show(wdc, &cr));
    ui::frame_end(h);
    EndPaint(h, &ps);
}

/// The width (DIP) a drag of the left edge to cursor `cur_x` asks for: it starts from the pane width `start_w` at the
/// press, grows as the pointer moves left, and stays inside the pane's limits and the file list's minimum width.
pub(super) unsafe fn dragged_width(h: HWND, start_w: i32, start_x: i32, cur_x: i32) -> i32 {
    let mut pr: RECT = std::mem::zeroed();
    GetClientRect(GetParent(h), &mut pr);
    let nav = ui::nav_window() as HWND;
    let mut nw = 0;
    if !nav.is_null() {
        let mut nr: RECT = std::mem::zeroed();
        GetWindowRect(nav, &mut nr);
        nw = (nr.right - nr.left).max(0);
    }
    let want_px = start_w + (start_x - cur_x);
    let avail = (pr.right - nw - ui::list_margin()).max(0);
    let px = clamp_pane_px(want_px, avail, sc(MIN_W_DIP), sc(MAX_W_DIP), sc(LIST_MIN_DIP));
    ((px as f32 / ui::scale().max(0.01)).round() as i32).clamp(MIN_W_DIP, MAX_W_DIP)
}
