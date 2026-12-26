//! Search card input uses UTF-16 positions to match WM_CHAR and IME composition.
use super::*;
pub(super) const HISTORY_H: i32 = 36;
#[derive(Clone, Default)]
pub(super) struct Edit {
    pub(super) cursor: Option<usize>,
    pub(super) anchor: Option<usize>,
    pub(super) drag: bool,
    pub(super) offset: i32,
    pub(super) history: Vec<String>,
    pub(super) composing: Option<Composing>,
}
/// The input method's unfinished text stands in the field like typed text, so the caret, the scrolling and the results
/// follow it. This is the field without it, for the next step of the composition or its cancellation (#3236).
#[derive(Clone, Default)]
pub(super) struct Composing {
    text: Vec<u16>,
    cursor: Option<usize>,
    anchor: Option<usize>,
    all: bool,
    pub(super) shown: std::ops::Range<usize>, // where the unfinished text stands
}
pub(super) fn history_h(s: &St) -> i32 {
    if s.run || s.edit.history.is_empty() { 0 } else { HISTORY_H }
}
pub(super) fn chip(i: usize, n: usize, scale: f32) -> RECT {
    let p = |v: i32| (v as f32 * scale).round() as i32;
    let w = ((W - 28) / n as i32).min(192);
    RECT { left: p(14 + i as i32 * w), right: p(14 + (i as i32 + 1) * w - 5), top: p(9), bottom: p(35) }
}
impl St {
    pub(super) fn cursor(&self) -> usize {
        self.edit.cursor.unwrap_or(self.text.len()).min(self.text.len())
    }
    pub(super) fn range(&self) -> std::ops::Range<usize> {
        if self.all {
            return 0..self.text.len();
        }
        let x = self.cursor();
        let a = self.edit.anchor.unwrap_or(x).min(self.text.len());
        a.min(x)..a.max(x)
    }
    pub(super) fn selected(&self) -> String {
        String::from_utf16_lossy(&self.text[self.range()])
    }
    pub(super) fn position(&mut self, i: usize, shift: bool) {
        let old = self.cursor();
        if !shift {
            self.edit.anchor = None;
        } else if self.all {
            self.edit.anchor = Some(0);
        } else {
            self.edit.anchor.get_or_insert(old);
        }
        self.edit.cursor = Some(i.min(self.text.len()));
        self.all = false;
        self.caret = true;
        self.pending_input = None;
        self.edit.composing = None; // any other edit keeps the unfinished text as it stands
    }
    pub(super) fn reset_edit(&mut self, all: bool) {
        self.position(self.text.len(), false);
        self.edit.drag = false;
        self.edit.offset = 0;
        self.all = all && !self.text.is_empty();
    }
    /// How many units may take the place of the selection.
    fn room(&self) -> usize {
        (if self.run { 2048usize } else { 200 }).saturating_sub(self.text.len() - self.range().len())
    }
    /// The first line with something on it, cut to what the field takes; a tab (cells of a table) becomes a space.
    pub(super) fn paste(&mut self, text: &str) -> bool {
        let Some(line) = text.lines().find(|l| !l.trim().is_empty()) else { return false };
        self.insert(line.encode_utf16().map(|u| if u < 0x20 { 0x20 } else { u }))
    }
    /// Puts in as much as the field takes.
    fn insert(&mut self, units: impl Iterator<Item = u16>) -> bool {
        let mut units: Vec<u16> = units.take(self.room()).collect();
        if units.last().is_some_and(|u| (0xd800..0xdc00).contains(u)) {
            units.pop(); // not half of a character
        }
        !units.is_empty() && self.replace_edit(&units)
    }
    /// A step of the input method: `result` is confirmed, `unfinished` with its caret takes the place of the unfinished text
    /// before it. True when the text in the field changed.
    pub(super) fn compose(&mut self, result: &[u16], unfinished: &[u16], caret: usize) -> bool {
        let before = self.text.clone();
        if let Some(c) = self.edit.composing.take() {
            (self.text, self.edit.cursor, self.edit.anchor, self.all) = (c.text, c.cursor, c.anchor, c.all);
        }
        self.insert(result.iter().copied());
        let base = Composing { text: self.text.clone(), cursor: self.edit.cursor, anchor: self.edit.anchor, all: self.all, shown: 0..0 };
        let start = self.range().start;
        if self.insert(unfinished.iter().copied()) {
            let end = self.cursor();
            self.edit.cursor = Some(start.saturating_add(caret).min(end));
            self.edit.composing = Some(Composing { shown: start..end, ..base });
        }
        self.text != before
    }
    pub(super) fn replace_edit(&mut self, v: &[u16]) -> bool {
        let r = self.range();
        if v.len() > self.room() && !v.is_empty() {
            return false;
        }
        let end = r.start + v.len();
        self.text.splice(r, v.iter().copied());
        self.position(end, false);
        true
    }
    fn advance(&self, forward: bool, word: bool) -> usize {
        let end = self.text.len();
        let mut i = self.cursor();
        if forward {
            if i == end {
                return end;
            }
            i += 1;
            if i < end && (0xdc00..0xe000).contains(&self.text[i]) {
                i += 1;
            }
            if word {
                while i < end && self.text[i] != 32 {
                    i += 1;
                }
            }
        } else if i != 0 {
            i -= 1;
            if i > 0 && (0xdc00..0xe000).contains(&self.text[i]) {
                i -= 1;
            }
            if word {
                while i > 0 && self.text[i - 1] != 32 {
                    i -= 1;
                }
            }
        }
        i
    }
    pub(super) fn navigate(&mut self, key: u16, shift: bool, ctrl: bool) {
        let range = self.range();
        let next = match key {
            VK_HOME => 0,
            VK_END => self.text.len(),
            VK_RIGHT if !shift && !range.is_empty() => range.end,
            VK_LEFT if !shift && !range.is_empty() => range.start,
            _ => self.advance(key == VK_RIGHT, ctrl),
        };
        self.position(next, shift);
    }
    /// A double click: the word at the caret, or the run of spaces or signs there.
    pub(super) fn select_word(&mut self) {
        let kind = |i: usize| match char::from_u32(self.text[i].into()) {
            Some(c) if c.is_whitespace() => 0,
            Some(c) if !c.is_alphanumeric() && c != '_' => 1,
            _ => 2, // a letter, or half of a character outside the BMP
        };
        let len = self.text.len();
        let Some(mut i) = len.checked_sub(1).map(|last| self.cursor().min(last)) else { return };
        if i > 0 && kind(i) != 2 && kind(i - 1) == 2 {
            i -= 1; // the right half of the last letter puts the caret after the word
        }
        let start = (0..i).rev().take_while(|&j| kind(j) == kind(i)).last().unwrap_or(i);
        let end = (i..len).take_while(|&j| kind(j) == kind(i)).count() + i;
        self.position(end, false);
        self.edit.anchor = Some(start);
    }
    pub(super) fn erase(&mut self, forward: bool, word: bool) {
        if self.range().is_empty() {
            self.position(self.advance(forward, word), true);
        }
        self.replace_edit(&[]);
    }
    pub(super) fn remember(&mut self) {
        if self.run {
            return;
        }
        let v = String::from_utf16_lossy(if self.rename.is_some() { &self.saved } else { &self.text });
        if v.trim().is_empty() {
            return;
        }
        self.edit.history.retain(|item| item != &v);
        self.edit.history.insert(0, v);
        self.edit.history.truncate(6);
    }
    pub(super) fn restore_query(&mut self) {
        self.text = if self.run { vec![] } else { self.edit.history.first().map(|q| q.encode_utf16().collect()).unwrap_or_default() };
        self.reset_edit(true);
    }
}
pub(super) unsafe fn positions(dc: HDC, font: isize, text: &[u16]) -> Vec<i32> {
    let old = SelectObject(dc, font as _);
    let mut widths = vec![0; text.len() + 1];
    let mut size = SIZE::default();
    if !text.is_empty() {
        GetTextExtentExPointW(dc, text.as_ptr(), text.len() as i32, i32::MAX, null_mut(), widths[1..].as_mut_ptr(), &mut size);
    }
    SelectObject(dc, old);
    widths
}
pub(super) fn scroll(offset: i32, caret: i32, total: i32, width: i32) -> i32 {
    let width = width.max(1);
    offset.min(caret).max(caret - width).min((total - width).max(0))
}
pub(super) unsafe fn press(h: HWND, x: i32, y: i32, drag: bool) -> bool {
    if st(|s| s.menu.is_some() || s.purge.is_some()) {
        return false;
    }
    if !drag {
        finish_ime(h);
    }
    let dc = GetDC(h);
    let mut changed = false;
    let ok = st(|s| {
        let p = |v: i32| (v as f32 * s.scale).round() as i32;
        let top = p(history_h(s));
        if !drag && y < top {
            if s.rename.is_none() {
                for (i, query) in s.edit.history.iter().enumerate() {
                    if PtInRect(&chip(i, s.edit.history.len(), s.scale), POINT { x, y }) != 0 {
                        s.text = query.encode_utf16().collect();
                        s.reset_edit(true);
                        changed = true;
                        break;
                    }
                }
            }
            return true;
        }
        if !drag && y >= top + p(INPUT_H) {
            return false;
        }
        let widths = positions(dc, s.fonts[F_INPUT], &s.text);
        let x = x - p(58) + s.edit.offset;
        let i = (0..widths.len())
            .filter(|&j| j == s.text.len() || !(0xdc00..0xe000).contains(&s.text[j]))
            .min_by_key(|&j| (x - widths[j]).abs())
            .unwrap();
        s.position(i, drag || GetKeyState(VK_SHIFT as i32) < 0);
        s.edit.drag = true;
        true
    });
    ReleaseDC(h, dc);
    if changed {
        text_changed(h);
    }
    if ok {
        if !drag && st(|s| s.edit.drag) {
            SetCapture(h);
        }
        ime_follow(h);
        InvalidateRect(h, null(), 0);
    }
    ok
}
/// The second press of a double click. Outside the text it is one more press.
pub(super) unsafe fn press_word(h: HWND, x: i32, y: i32) {
    if press(h, x, y, false) && st(|s| s.edit.drag) {
        ReleaseCapture(); // a hand that shakes must not drag the selection away from the word
        st(|s| s.select_word());
        ime_follow(h);
        InvalidateRect(h, null(), 0);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_paste_takes_the_first_line_and_what_fits() {
        let pasted = |s: &mut St, text: &str| (s.paste(text), String::from_utf16_lossy(&s.text));
        let mut s = St::default();
        assert_eq!(pasted(&mut s, "\r\n  \r\nreport\t2024\r\nmore"), (true, "report 2024".into()));
        assert_eq!(pasted(&mut s, " \n"), (false, "report 2024".into()));
        s.reset_edit(true);
        assert_eq!(pasted(&mut s, &"x".repeat(300)), (true, "x".repeat(200)));
        assert!(!s.paste("y"), "full");
        s.reset_edit(true);
        assert_eq!(pasted(&mut s, &format!("{}😀", "x".repeat(199))), (true, "x".repeat(199)));
        s.run = true;
        assert_eq!(pasted(&mut s, &"y".repeat(300)).1.len(), 499);
    }

    #[test]
    fn an_unfinished_word_stands_in_the_field_until_confirmed_or_cancelled() {
        let u = |t: &str| t.encode_utf16().collect::<Vec<_>>();
        let text = |s: &St| String::from_utf16_lossy(&s.text);
        let mut s = St { text: u("a old b"), ..St::default() };
        s.position(2, false);
        s.position(5, true); // "old" is selected
        assert!(s.compose(&[], &u("tie"), 3) && s.compose(&[], &u("tiếng"), 5));
        assert_eq!((text(&s).as_str(), s.cursor(), s.edit.composing.as_ref().unwrap().shown.clone()), ("a tiếng b", 7, 2..7));
        assert!(!s.compose(&[], &u("tiếng"), 1), "only the caret moved");
        assert_eq!(s.cursor(), 3);
        assert!(s.compose(&[], &[], 0)); // cancelled
        assert_eq!((text(&s).as_str(), s.selected().as_str()), ("a old b", "old"));
        assert!(!s.compose(&[], &[], 0), "the end of a composition that is over");

        s.compose(&[], &u("한"), 1);
        assert!(s.compose(&u("한"), &u("그"), 1)); // Korean: one syllable confirmed, the next begun
        assert!(s.compose(&u("글"), &[], 0));
        assert_eq!((text(&s).as_str(), s.cursor(), s.edit.composing.is_none()), ("a 한글 b", 4, true));

        s.compose(&[], &u("x"), 1);
        s.position(0, false); // a click elsewhere keeps the text
        assert!(!s.compose(&[], &[], 0));
        assert_eq!(text(&s), "a 한글x b");
        s.reset_edit(true);
        s.compose(&[], &u(&"y".repeat(300)), 300);
        assert_eq!((s.text.len(), s.cursor()), (200, 200));
    }

    #[test]
    fn a_double_click_selects_the_word_under_it() {
        let mut s = St { text: "my report_2.pdf 😀中 ".encode_utf16().collect(), ..St::default() };
        for (caret, word) in [(0, "my"), (1, "my"), (2, "my"), (3, "report_2"), (11, "report_2"), (12, "pdf"), (16, "😀中"), (19, "😀中"), (20, "😀中")] {
            s.position(caret, false);
            s.select_word();
            assert_eq!(s.selected(), word, "{caret}");
        }
        s.text.clear();
        s.select_word();
        assert!(s.range().is_empty());
    }
    #[test]
    fn selected_text_and_reopened_history_use_utf16_boundaries() {
        let mut s = St::default();
        for q in ["100", "20", "100"] {
            s.text = q.encode_utf16().collect();
            s.remember();
        }
        assert_eq!(s.edit.history, ["100", "20"]);
        s.restore_query();
        assert_eq!(s.selected(), "100");
        s.replace_edit(&"中😀文".encode_utf16().collect::<Vec<_>>());
        s.navigate(VK_LEFT, false, false);
        s.navigate(VK_LEFT, true, false);
        assert_eq!(s.selected(), "😀");
        s.erase(false, false);
        assert_eq!(String::from_utf16_lossy(&s.text), "中文");
        s.run = true;
        s.restore_query();
        assert!(s.text.is_empty());
        s.text = "private run command".encode_utf16().collect();
        s.remember();
        assert_eq!(s.edit.history, ["100", "20"]);
    }
}
