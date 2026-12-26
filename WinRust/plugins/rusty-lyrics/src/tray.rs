//! Where the tray of a bar on another monitor begins. The bar does not say it, so it is found on a picture of the bar.
use crate::bar::{Area, DIVIDER, GAP, mouse, shown, view_bars};
use crate::draw::Canvas;
use crate::view::CLASS;
use std::ptr::null;
use std::time::{Duration, Instant};

#[derive(Default)]
pub struct Tray {
    on: Option<Area>, // the bar
    begin: Option<i32>,
    next: Option<i32>, // the same at the last look: it counts when two looks agree
    beside: bool, // View Bar Spotify was on the bar
    at: Option<Instant>,
}

impl Tray {
    /// Looks at the screen about once a second and otherwise says what it knows.
    pub fn look(&mut self, bar: Area, dpi: i32) -> Option<i32> {
        if self.on != Some(bar) { *self = Tray { on: Some(bar), ..Tray::default() }; }
        let widget = view_bars().map(|w| w.1).find(|v| v.meets(bar));
        // the widget can stand on the clock: until it has gone the place from before counts, and then this looks at once
        if self.beside && widget.is_none() { self.at = None; }
        self.beside = widget.is_some();
        let covered = self.begin.is_some_and(|t| widget.is_some_and(|v| v.x < t && v.x + v.w > t));
        let texts: Vec<Area> = shown(CLASS, null()).map(|w| w.1).filter(|w| w.meets(bar)).collect();
        let m = mouse();
        let framed = texts.iter().any(|t| t.has(m.x, m.y));
        let wait = if self.begin.is_some() && self.next == self.begin { 1000 } else { 150 };
        if !covered && !framed && self.at.is_none_or(|at| at.elapsed() >= Duration::from_millis(wait)) {
            self.at = Some(Instant::now());
            let found = find(bar, dpi, &texts, widget);
            if found.is_some() && found == self.next { self.begin = found; }
            self.next = found;
        }
        self.begin
    }
}

/// One look, at the right half of the bar.
fn find(bar: Area, dpi: i32, texts: &[Area], widget: Option<Area>) -> Option<i32> {
    let px = |v: i32| v * dpi / 96;
    let half = Area { x: bar.x + bar.w / 2, w: bar.w - bar.w / 2, ..bar };
    // not our text, but the air behind it: something new in the tray shows there first
    let ours = |x: i32| texts.iter().any(|t| (t.x..t.x + t.w - px(GAP - DIVIDER)).contains(&x)) || widget.is_some_and(|v| (v.x..v.x + v.w).contains(&x));
    let mut c = Canvas::of_screen(half)?;
    // a bar that lets the wallpaper through has a little of something everywhere
    let begin = [36, 12, 5].into_iter().find_map(|fine| group(c.px(), half.w as usize, px(40) as usize, fine, |x| ours(half.x + x as i32)))?;
    Some(half.x + begin as i32 - px(6))
}

/// Where the group at the right end begins (the clock, the tray and the widgets) in a picture of a bar that is `w` wide: left of
/// it there are more than `gap` columns with nothing in them. In something, more than one row in `fine` has another colour than
/// most of its row has, and not all of them: that is only the light under the mouse. None: there is no such gap.
fn group(px: &[u32], w: usize, gap: usize, fine: usize, ours: impl Fn(usize) -> bool) -> Option<usize> {
    let light = |p: u32| ((p & 255) * 29 + (p >> 8 & 255) * 150 + (p >> 16 & 255) * 77) as i32 >> 8;
    let h = px.len() / w;
    // not the outer rows: the bar has a line there
    let rows: Vec<(Vec<i32>, i32)> = px.chunks_exact(w).skip(h / 6).take(h - 2 * (h / 6)).map(|row| {
        let row: Vec<i32> = row.iter().map(|&p| light(p)).collect();
        let most = *row.clone().select_nth_unstable(w / 2).1;
        (row, most)
    }).collect();
    let used = |x: usize| {
        let column = || rows.iter().map(|r| r.0[x]);
        !ours(x) && column().max() > column().min().map(|v| v + 30) && rows.iter().filter(|(row, most)| (row[x] - most).abs() > 30).count() > h / fine
    };
    let (mut begin, mut empty) = (w, 0);
    for x in (0..w).rev() {
        (begin, empty) = if used(x) { (x, 0) } else { (begin, empty + 1) };
        if empty > gap { return Some(begin); }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_tray_on_a_picture_of_the_bar() {
        let (w, h) = (400, 48);
        // a bar that gets lighter towards the bottom, with a line at its top edge
        let mut px: Vec<u32> = (0..w * h).map(|i| if i < w { 0xFF_FFFF } else { (i / w / 2) as u32 * 0x01_0101 }).collect();
        assert_eq!(group(&px, w, 40, 36, |_| false), Some(w)); // nothing on it
        let mut draw = |from: usize, to: usize| for y in 16..32 { for x in (from..to).step_by(3) { px[y * w + x] = 0xE0_E0E0; } };
        draw(340, 390); // the clock
        draw(310, 325); // an icon beside it
        draw(200, 240); // the text, or an app
        assert_eq!(group(&px, w, 40, 36, |_| false), Some(310));
        assert_eq!(group(&px, w, 80, 36, |_| false), Some(200));
        assert_eq!(group(&px, w, 80, 36, |x| x < 280), Some(310)); // our own window there does not count
        for y in 0..h { for x in 296..310 { px[y * w + x] += 0x40_4040; } } // the light under the mouse on that icon
        assert_eq!(group(&px, w, 40, 36, |_| false), Some(310));
        for y in 0..h { for x in 296..310 { px[y * w + x] -= 0x40_4040; } }
        for y in 20..22 { px[y * w + 290] = 0x90_9090; } // a thin arrow
        assert_eq!([36, 12].map(|fine| group(&px, w, 40, fine, |_| false)), [Some(290), Some(310)]);
        for x in (0..w).step_by(20) { for y in 20..23 { px[y * w + x] = 0xE0_E0E0; } } // a wallpaper that shows through
        assert_eq!([36, 12].map(|fine| group(&px, w, 40, fine, |_| false)), [None, Some(310)]);
    }
}
