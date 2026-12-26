//! Inline text annotation state, character input, and GDI rendering for the snip overlay.

use super::*;

pub(super) fn active(s: &St) -> bool {
    matches!(s.active_stroke.as_ref().map(|m| &m.stroke), Some(Stroke::Text(..)))
}

pub(super) fn commit(s: &mut St) -> bool {
    if !active(s) {
        return false;
    }
    if let Some(mark) = s.active_stroke.take()
        && let Stroke::Text(_, ref text) = mark.stroke
        && !text.trim().is_empty()
    {
        s.undone.clear();
        s.strokes.push(mark);
    }
    true
}

pub(super) fn cancel(s: &mut St) -> bool {
    if !active(s) {
        return false;
    }
    s.active_stroke = None;
    true
}

// shortcut: BMP chars only from WM_CHAR; decode UTF-16 surrogate pairs if emoji input is needed.
pub(super) fn push_char(text: &mut String, code: u32) -> bool {
    if code == 0x08 {
        return text.pop().is_some();
    }
    let Some(ch) = char::from_u32(code).filter(|c| !c.is_control()) else {
        return false;
    };
    text.push(ch);
    true
}

pub(super) unsafe fn on_char(hw: HWND, wp: WPARAM) -> bool {
    let mut consumed = false;
    let mut changed = false;
    ST.with_borrow_mut(|slot| {
        if let Some(s) = slot.as_mut()
            && let Some(mark) = s.active_stroke.as_mut()
            && let Stroke::Text(_, text) = &mut mark.stroke
        {
            consumed = true;
            changed = push_char(text, wp as u32);
        }
    });
    if changed {
        InvalidateRect(hw, null(), 0);
    }
    consumed
}

pub(super) fn font_height(width: f32, scale: f32) -> i32 {
    let base = if width <= 1.8 {
        16.0
    } else if width <= 3.5 {
        22.0
    } else {
        32.0
    };
    (base * scale.max(1.0)).round().max(12.0) as i32
}

pub(super) unsafe fn draw(
    dc: HDC, pos: (i32, i32), text: &str, ox: i32, oy: i32, scale: f32, ink: ink::Ink, editing: bool,
) {
    if !editing && text.is_empty() {
        return;
    }
    let h = font_height(ink.width, scale);
    let font = CreateFontW(-h, 0, 0, 0, 600, 0, 0, 0, 1, 0, 0, 5, 0, crate::wide(ui_face()).as_ptr());
    if font.is_null() {
        return;
    }
    let old = SelectObject(dc, font);
    let prev_bk = SetBkMode(dc, TRANSPARENT as i32);
    let prev_col = SetTextColor(dc, ink.color);
    let (x, y) = (pos.0 - ox, pos.1 - oy - h / 2);
    let mut caret_x = x;
    if !text.is_empty() {
        let w = crate::wide(text);
        let len = w.len().saturating_sub(1) as i32;
        let mut tr = RECT { left: x, top: y, right: x, bottom: y + h };
        DrawTextW(dc, w.as_ptr(), len, &mut tr, DT_LEFT | DT_TOP | DT_SINGLELINE | DT_NOPREFIX | DT_NOCLIP);
        if editing {
            let mut sz: SIZE = zeroed();
            if GetTextExtentPoint32W(dc, w.as_ptr(), len, &mut sz) != 0 {
                caret_x = x + sz.cx;
            }
        }
    }
    if editing {
        let cw = (2.0 * scale).round().max(1.0) as i32;
        let br = CreateSolidBrush(ink.color);
        if !br.is_null() {
            let cr = RECT { left: caret_x, top: y, right: caret_x + cw, bottom: y + h };
            FillRect(dc, &cr, br);
            DeleteObject(br);
        }
    }
    SetTextColor(dc, prev_col);
    SetBkMode(dc, prev_bk);
    SelectObject(dc, old);
    DeleteObject(font);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn push_char_edits_printable_text_and_ignores_control_and_surrogates() {
        let mut s = String::new();
        assert!(!push_char(&mut s, 0x08));
        assert!(push_char(&mut s, 'H' as u32));
        assert!(push_char(&mut s, 'i' as u32));
        assert!(push_char(&mut s, '!' as u32));
        assert!(!push_char(&mut s, '\r' as u32));
        assert!(!push_char(&mut s, '\n' as u32));
        assert!(!push_char(&mut s, 0x1B));
        assert!(!push_char(&mut s, 0xD800));
        assert_eq!(s, "Hi!");
        assert!(push_char(&mut s, 0x08));
        assert_eq!(s, "Hi");
    }

    #[test]
    fn font_height_scales_with_ink_width_and_dpi() {
        assert!(font_height(1.5, 1.0) < font_height(2.5, 1.0));
        assert!(font_height(2.5, 1.0) < font_height(5.0, 1.0));
        assert_eq!(font_height(2.5, 2.0), font_height(2.5, 1.0) * 2);
    }
}
