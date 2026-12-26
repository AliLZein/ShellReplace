//! Single-line editing shared by settings search, look names, import codes and screenshot prefixes.
use super::*;
use std::{collections::VecDeque, ops::Range};

#[derive(Default)]
pub(super) struct Line {
    pub(super) text: String,
    caret: usize,
    anchor: usize,
    undo: VecDeque<(String, usize, usize)>,
    high: Option<u16>,
    offset: i32,
    stops: Vec<(usize, i32)>, // UTF-8 boundary and client x at the last paint
}

impl Line {
    pub(super) fn selected(text: String) -> Self {
        Self { caret: text.len(), text, ..Self::default() }
    }

    fn range(&self) -> Range<usize> {
        self.anchor.min(self.caret)..self.anchor.max(self.caret)
    }

    pub(super) fn collapse(&mut self) {
        self.anchor = self.caret;
    }

    fn position(&mut self, to: usize, extend: bool) {
        self.caret = to;
        if !extend {
            self.collapse();
        }
    }

    fn step(&self, right: bool) -> usize {
        if right {
            self.text[self.caret..].chars().next().map_or(self.caret, |c| self.caret + c.len_utf8())
        } else {
            self.text[..self.caret].char_indices().next_back().map_or(0, |(i, _)| i)
        }
    }

    fn replace(&mut self, range: Range<usize>, value: &str, limit: usize) {
        let used = self.text[..range.start].chars().count() + self.text[range.end..].chars().count();
        let add: String = value.chars().filter(|c| !c.is_control()).take(limit.saturating_sub(used)).collect();
        if range.is_empty() && add.is_empty() {
            return;
        }
        if self.undo.len() == 64 {
            self.undo.pop_front();
        }
        self.undo.push_back((self.text.clone(), self.caret, self.anchor));
        self.text.replace_range(range.clone(), &add);
        self.position(range.start + add.len(), false);
        self.stops.clear();
    }

    fn undo(&mut self) {
        if let Some((text, caret, anchor)) = self.undo.pop_back() {
            (self.text, self.caret, self.anchor) = (text, caret, anchor);
            self.stops.clear();
        }
    }

    pub(super) fn character(&mut self, unit: u16, limit: usize) {
        if (0xd800..=0xdbff).contains(&unit) {
            self.high = Some(unit);
            return;
        }
        let units = self.high.take().filter(|_| (0xdc00..=0xdfff).contains(&unit)).into_iter().chain([unit]);
        let Some(Ok(c)) = char::decode_utf16(units).next() else { return };
        if !c.is_control() {
            self.replace(self.range(), c.encode_utf8(&mut [0; 4]), limit);
        }
    }

    fn paste(&mut self, pasted: &str, mode: Option<FieldMode>, limit: usize) {
        let add = match mode {
            Some(FieldMode::Import) => pasted.chars().filter(|c| !c.is_whitespace() && !c.is_control()).collect(),
            _ => pasted.replace(['\t', '\r', '\n'], " "),
        };
        if add.chars().any(|c| !c.is_control()) {
            self.replace(self.range(), &add, limit);
        }
    }

    fn copy(&mut self, cut: bool, write: impl FnOnce(&str) -> bool) {
        let range = self.range();
        if !range.is_empty() && write(&self.text[range.clone()]) && cut {
            self.replace(range, "", 0);
        }
    }

    pub(super) unsafe fn key(&mut self, h: HWND, vk: u16, mode: Option<FieldMode>, limit: usize) -> bool {
        let ctrl = GetKeyState(VK_CONTROL as i32) < 0 && GetKeyState(VK_MENU as i32) >= 0;
        let shift = GetKeyState(VK_SHIFT as i32) < 0;
        let mut range = self.range();
        match vk {
            VK_LEFT | VK_RIGHT | VK_HOME | VK_END => {
                let to = match vk {
                    VK_HOME => 0,
                    VK_END => self.text.len(),
                    VK_LEFT if !shift && !range.is_empty() => range.start,
                    VK_RIGHT if !shift && !range.is_empty() => range.end,
                    _ => self.step(vk == VK_RIGHT),
                };
                self.position(to, shift);
            }
            VK_BACK | VK_DELETE => {
                if range.is_empty() {
                    if vk == VK_BACK {
                        range.start = self.step(false);
                    } else {
                        range.end = self.step(true);
                    }
                }
                self.replace(range, "", limit);
            }
            VK_A if ctrl => {
                self.anchor = 0;
                self.caret = self.text.len();
            }
            VK_C | VK_X if ctrl => self.copy(vk == VK_X, |s| hist::set_text(h, s)),
            VK_V if ctrl => {
                if let Some(pasted) = hist::get_text_capped(h, 2048) {
                    self.paste(&pasted, mode, limit);
                }
            }
            VK_Z if ctrl => self.undo(),
            _ => return false,
        }
        true
    }

    pub(super) fn point(&mut self, x: i32, extend: bool) {
        if let Some(&(to, _)) = self.stops.iter().min_by_key(|&&(_, px)| (px - x).abs()) {
            self.position(to, extend);
        }
    }

    // Measure and draw with the same selected GDI font. Advances are per UTF-16 code unit,
    // but a mouse press must land on a whole character, including a surrogate pair.
    pub(super) unsafe fn draw(&mut self, dc: HDC, rect: RECT) {
        let p = pal();
        let units: Vec<u16> = self.text.encode_utf16().collect();
        let mut dx = vec![0; units.len() + 1];
        if !units.is_empty() {
            GetTextExtentExPointW(dc, units.as_ptr(), units.len() as i32, i32::MAX, null_mut(), dx[1..].as_mut_ptr(), &mut SIZE::default());
        }
        self.stops.clear();
        let mut n = 0;
        for (i, c) in self.text.char_indices() {
            self.stops.push((i, dx[n]));
            n += c.len_utf16();
        }
        self.stops.push((self.text.len(), dx[n]));
        let at = |i| self.stops.iter().find(|(b, _)| *b == i).map_or(0, |&(_, x)| x);
        let (a, b) = (at(self.anchor), at(self.caret));
        let room = (rect.right - rect.left - sc(2)).max(1);
        self.offset = self.offset.min(b).max(b - room).min((dx[n] - room).max(0));
        let x = rect.left - self.offset;
        for (_, px) in &mut self.stops {
            *px += x;
        }
        let saved = SaveDC(dc);
        IntersectClipRect(dc, rect.left, rect.top, rect.right, rect.bottom);
        let mid = (rect.top + rect.bottom) / 2;
        if a != b {
            fill(dc, RECT { left: x + a.min(b), right: x + a.max(b), top: mid - sc(11), bottom: mid + sc(11) }, mix(p.bg, p.accent, 0.45), sc(4));
        }
        if n > 0 {
            SetTextColor(dc, p.text);
            DrawTextW(dc, units.as_ptr(), n as i32, &mut RECT { left: x, right: x + dx[n] + sc(5), ..rect }, DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX);
        }
        fill(dc, RECT { left: x + b, right: x + b + sc(2), top: mid - sc(9), bottom: mid + sc(9) }, p.accent, 0);
        RestoreDC(dc, saved);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reversed_drag_copy_cut_and_undo_preserve_utf8_boundaries() {
        let mut line = Line::selected("A中🙂B".into());
        line.stops = vec![(0, 10), (1, 20), (4, 35), (8, 50), (9, 60)];
        line.point(51, false);
        line.point(19, true);
        assert_eq!(&line.text[line.range()], "中🙂");
        let mut copied = String::new();
        line.copy(false, |s| { copied = s.into(); true });
        assert_eq!(copied, "中🙂");
        line.copy(true, |_| false);
        assert_eq!(line.text, "A中🙂B"); // clipboard busy
        line.copy(true, |_| true);
        assert_eq!(line.text, "AB");
        line.undo();
        assert_eq!((line.anchor, line.caret), (8, 1));
        line.character('文' as u16, 60);
        assert_eq!(line.text, "A文B");
    }

    #[test]
    fn pastes_keep_field_rules_and_count_characters_after_replacement() {
        let mut line = Line::selected("old".into());
        line.paste(" 外\t观\n名 ", Some(FieldMode::Rename(0)), 60);
        assert_eq!(line.text, " 外 观 名 ");
        line.undo();
        line.paste("雨\t100%\n", Some(FieldMode::ShotPrefix), 60);
        assert_eq!(line.text, "雨 100% ");
        line.undo();
        line.paste(" A\tB\r\nC ", Some(FieldMode::Import), 1024);
        assert_eq!(line.text, "ABC");
        line.paste(&"ü".repeat(1024), Some(FieldMode::Import), 1024);
        assert_eq!(line.text.chars().count(), 1024);
        let mut name = Line::selected("中".repeat(60));
        name.position(3, false);
        name.position(6, true);
        name.paste("XY", Some(FieldMode::Rename(0)), 60);
        assert_eq!(name.text, format!("中X{}", "中".repeat(58)));
    }

    #[test]
    fn search_accepts_surrogate_pairs_and_clears_undo_with_the_query() {
        let mut line = Line::default();
        for unit in format!("{}🙂X", "中".repeat(63)).encode_utf16() {
            line.character(unit, 64);
        }
        assert!(line.text.ends_with('🙂'));
        assert_eq!(line.text.chars().count(), 64);
        line.undo();
        assert_eq!(line.text, "中".repeat(63));
        Q.set(line);
        Q.take();
        Q.with_borrow_mut(|q| {
            q.undo();
            assert!(q.text.is_empty());
        });
    }
}
