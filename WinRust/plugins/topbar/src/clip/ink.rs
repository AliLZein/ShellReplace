//! The palette stays with the selection, outside the captured bitmap.
use super::*;

const COLORS: [u32; 8] = [
    STROKE_COLOR, rgb(255, 144, 27), rgb(255, 213, 40), rgb(18, 174, 91),
    rgb(22, 126, 247), rgb(164, 83, 234), rgb(25, 25, 25), rgb(255, 255, 255),
];
const WIDTHS: [f32; 3] = [1.5, 2.5, 5.0];
const FILE: &str = "topbar-snip-ink.txt";

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Ink {
    pub color: u32,
    pub width: f32,
}

impl Default for Ink {
    fn default() -> Self {
        Self { color: STROKE_COLOR, width: WIDTHS[1] }
    }
}

impl Ink {
    pub(super) fn choose(&mut self, index: usize) {
        if let Some(&color) = COLORS.get(index) { self.color = color; }
        else { self.width = WIDTHS[index - COLORS.len()]; }
    }

    /// The palette's indexes of the color and the width, as `choose` takes them.
    fn encode(self) -> String {
        let index = |found: Option<usize>| found.unwrap_or(0);
        format!("{} {}", index(COLORS.iter().position(|c| *c == self.color)), COLORS.len() + index(WIDTHS.iter().position(|w| *w == self.width)))
    }

    fn decode(text: &str) -> Self {
        let mut ink = Self::default();
        for index in text.split_whitespace().filter_map(|n| n.parse().ok()).filter(|i| *i < COLORS.len() + WIDTHS.len()) { ink.choose(index); }
        ink
    }

    /// The ink of the last screenshot.
    pub(super) fn load() -> Self {
        Self::decode(&std::fs::read_to_string(crate::appdata_file(FILE)).unwrap_or_default())
    }

    pub(super) fn save(self) {
        let _ = winrust_common::style::write_atomic_bytes(&crate::appdata_file(FILE), self.encode().as_bytes());
    }
}

// A mark carries the ink chosen at pointer-down through the whole undo/redo cycle.
pub(super) struct Mark {
    pub stroke: Stroke,
    pub ink: Ink,
}

impl std::ops::Deref for Mark {
    type Target = Stroke;

    fn deref(&self) -> &Stroke { &self.stroke }
}

pub(super) struct Palette { bar: Rect, cell: i32 }

pub(super) fn palette(s: &St) -> Option<Palette> {
    if s.video || !matches!(s.tool, Some(Tool::Pen | Tool::Rect | Tool::Ellipse | Tool::Arrow | Tool::Text)) { return None; }
    let sb = current_sel_bar(s)?;
    Some(Palette::at(sb.bar, sb.above, s.w, s.h, s.scale))
}

impl Palette {
    fn at(anchor: Rect, above: bool, w: i32, h: i32, scale: f32) -> Self {
        let count = (COLORS.len() + WIDTHS.len()) as i32;
        let cell = ((28.0 * scale).round() as i32).min(w / count).max(1);
        let width = count * cell;
        let gap = cell / 6;
        let left = anchor.left.clamp(0, (w - width).max(0));
        let y = if (above || anchor.bottom + gap + cell > h) && anchor.top >= gap + cell {
            anchor.top - gap - cell
        } else {
            anchor.bottom + gap
        };
        let top = y.clamp(0, (h - cell).max(0));
        Self { bar: Rect { left, top, right: left + width, bottom: top + cell }, cell }
    }

    pub(super) fn hit(&self, pt: (i32, i32)) -> Option<usize> {
        self.bar.contains(pt).then(|| ((pt.0 - self.bar.left) / self.cell) as usize)
    }

    pub(super) unsafe fn paint(&self, dc: HDC, ink: Ink) {
        let p = pal();
        let cell = self.cell;
        let unit = cell as f32 / 28.0;
        let y = self.bar.top + cell / 2;
        let rect = |x, a, b| Rect { left: x-a, right: x+a, top: y-b, bottom: y+b };
        draw_rrect(dc, self.bar, p.bg, Some(p.line), cell / 2);
        for i in 0..COLORS.len() + WIDTHS.len() {
            let x = self.bar.left + i as i32 * cell + cell / 2;
            let color = COLORS.get(i);
            let selected = match color {
                Some(&c) => ink.color == c,
                None => ink.width == WIDTHS[i - COLORS.len()],
            };
            if selected {
                let d = cell * 2 / 5;
                draw_rrect(dc, rect(x, d, d), p.active, Some(p.accent), d);
            }
            if let Some(&c) = color {
                draw_rrect(dc, rect(x, cell/4, cell/4), c, Some(p.line), cell/2);
            } else {
                let height = (WIDTHS[i - COLORS.len()] * unit).round().max(1.0) as i32;
                let mut line = rect(x, cell/4, height/2);
                line.bottom = line.top + height;
                draw_rrect(dc, line, p.text, None, height);
            }
        }
    }
}

#[test]
fn palette_keeps_previous_ink_and_maps_both_placements() {
    let mut ink = Ink::default();
    let first = ink;
    ink.choose(4);
    ink.choose(COLORS.len() + 2);
    assert_eq!(first, Ink { color: STROKE_COLOR, width: 2.5 });
    assert_eq!(ink, Ink { color: COLORS[4], width: 5.0 });
    let anchor = Rect { left: 420, top: 80, right: 510, bottom: 124 };
    for above in [true, false] {
        let bar = Palette::at(anchor, above, 512, 200, 1.5);
        assert_eq!(bar.bar.bottom <= anchor.top, above);
        assert_eq!(bar.hit((bar.bar.left, bar.bar.top)), Some(0));
        assert_eq!(bar.hit((bar.bar.right - 1, bar.bar.top)), Some(10));
        assert_eq!(bar.hit((bar.bar.right, bar.bar.top)), None);
    }
}

#[test]
fn every_choice_comes_back_from_the_file() {
    for color in 0..COLORS.len() {
        for width in COLORS.len()..COLORS.len() + WIDTHS.len() {
            let mut ink = Ink::default();
            ink.choose(color);
            ink.choose(width);
            assert_eq!(Ink::decode(&ink.encode()), ink);
        }
    }
    for text in ["", "99 -1", "blue wide"] { assert_eq!(Ink::decode(text), Ink::default()); }
    assert_eq!(Ink::decode("4"), Ink { color: COLORS[4], ..Ink::default() });
}
