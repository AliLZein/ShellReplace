//! The two lines on the bar, or only the current one, and the frame around them while the mouse is there.
use crate::anim::{Anim, ms};
use crate::bar::{Area, Spot};
use crate::draw::{Canvas, Font, Mask};
use crate::lyrics::NOTE;
use std::time::{Duration, Instant, SystemTime};
use windows_sys::Win32::Foundation::HWND;
use winrust_common::motion;

pub const ROLL: Duration = ms(400); // the text changes
const SLIDE: Duration = ms(800); // it appears or disappears
const SWAY_SECS: f64 = 2.4; // a note goes to the side and back
const NEXT_LINE: f32 = 0.55; // how much of the next line shows
// logical pixels, scaled with the bar
const SWAY: i32 = 8;
const FONT: i32 = 13; // these two also with the size the user chose
const ROW: i32 = 18;
const ROUND: i32 = 8;

pub struct Strip {
    pub hwnd: HWND,
    canvas: Option<Canvas>,
    text: [String; 2],
    lines: Vec<(bool, Mask)>, // whether it is the note; while the text rolls, the old lines are still there
    roll: Anim, // rows
    wide: Anim, // the longer one of the two lines
    gone: Anim, // 0 at rest, 1 when the text has disappeared
    aside: Anim, // how far it still has to go to its place
    shown: Anim, // the frame
    due: bool,
    painted: Instant,
}

impl Strip {
    pub fn new(hwnd: HWND) -> Strip {
        Strip { hwnd, canvas: None, text: Default::default(), lines: vec![], roll: Anim::at(0.0), wide: Anim::at(0.0), gone: Anim::at(1.0), aside: Anim::at(0.0), shown: Anim::at(0.0), due: false, painted: Instant::now() }
    }

    /// The text comes out of the tray or the screen's edge.
    pub fn appear(&mut self, spot: &Spot, text: [String; 2]) {
        self.text = text;
        self.moved(spot);
        (self.gone, self.shown) = (Anim::at(1.0), Anim::at(0.0));
        self.stay();
    }

    /// The bar moved or looks different now: the same text once more.
    pub fn moved(&mut self, spot: &Spot) {
        (self.roll, self.aside) = (Anim::at(0.0), Anim::at(0.0));
        self.lines = masks(spot, &self.text);
        self.wide = Anim::at(self.longer(spot));
        self.due = true;
    }

    /// Only the place along the bar is new: the text glides there from this far away, whatever else it is doing.
    pub fn glide(&mut self, from: i32) {
        self.aside = Anim::at(self.aside.soft() + from as f32);
        self.aside.go(0.0, ROLL);
        self.due = true;
    }

    /// The same, but it is there at once.
    pub fn carry(&mut self, spot: &Spot) {
        self.due = true;
        self.draw(spot);
    }

    pub fn set(&mut self, spot: &Spot, text: [String; 2]) {
        if text == self.text { return; }
        let all = rolling(&self.text, &text);
        self.roll = Anim::at(0.0);
        self.roll.go(all.len() as f32 - 2.0, ROLL);
        self.lines = masks(spot, &all);
        self.wide = Anim::at(self.wide.soft()); // where it is drawn, if it was still on its way
        self.wide.go(self.longer(spot), ROLL);
        (self.text, self.due) = (text, true);
    }

    /// The width of the longer one of the last two lines, with the way a note sways. Of the first of them if only that shows.
    fn longer(&self, spot: &Spot) -> f32 {
        let of = |(note, m): &(bool, Mask)| m.w + if *note { spot.px(SWAY) } else { 0 };
        self.lines.iter().rev().take(2).skip(usize::from(spot.one)).map(of).max().unwrap_or(0).min(spot.room()) as f32
    }

    /// The frame, as wide as the text is now.
    pub fn frame(&self, spot: &Spot) -> Area {
        spot.frame(self.wide.soft().round() as i32)
    }

    pub fn stay(&mut self) {
        self.gone.go(0.0, SLIDE);
    }

    pub fn leave(&mut self) {
        self.gone.go(1.0, SLIDE);
    }

    pub fn leaving(&self) -> bool {
        self.gone.to() == 1.0
    }

    pub fn is_gone(&self) -> bool {
        self.leaving() && !self.gone.moving()
    }

    pub fn point(&mut self, on: bool) {
        if on { self.shown.go(1.0, ms(120)) } else { self.shown.go(0.0, ms(180)) }
    }

    fn moving(&self) -> bool {
        [&self.roll, &self.wide, &self.gone, &self.aside, &self.shown].iter().any(|a| a.moving())
    }

    /// Whether the next picture on the screen needs a new one of ours.
    pub fn busy(&self) -> bool {
        self.moving() || self.text[0] == NOTE && !self.leaving() && motion::enabled()
    }

    pub fn draw(&mut self, spot: &Spot) {
        let moving = self.moving();
        // a note alone sways slowly: about 60 pictures a second are enough for it on any screen
        if !(moving || self.due || self.busy() && self.painted.elapsed() >= ms(14)) { return; }
        (self.due, self.painted) = (moving, Instant::now()); // when it stops, once more in its last place
        let (w, h, frame) = (spot.area.w, spot.area.h, self.frame(spot));
        if self.canvas.as_ref().is_none_or(|c| (c.w, c.h) != (w, h)) { self.canvas = Canvas::new(w, h); }
        let Some(canvas) = self.canvas.as_mut() else { return };
        canvas.px().fill(0);
        let gone = self.gone.now();
        let (look, shown) = (spot.look, self.shown.now() * (1.0 - gone));
        // Windows gives a click to what is below where nothing is drawn. So faint nobody sees it, but the gaps in the text are ours,
        // and the edge of the screen below it
        canvas.round(Area { y: 0, h, ..frame }, 0.0, 0, 1.0 / 255.0);
        if shown > 0.0 { canvas.frame(frame, spot.radius(ROUND), look.line, look.hover, shown); }
        let secs = if motion::enabled() { SystemTime::UNIX_EPOCH.elapsed().map_or(0.0, |d| d.as_secs_f64()) } else { 0.0 };
        let (air, scroll) = (spot.air(), self.roll.soft());
        let way = self.lines.iter().map(|l| l.1.w).max().unwrap_or(0) + air; // until the longer line is gone
        for (i, (note, m)) in self.lines.iter().enumerate() {
            let at = i as f32 - scroll;
            let (light, y) = (light(at, spot.one), (h / 2) as f32 + (at - if spot.one { 0.5 } else { 1.0 }) * spot.text_px(ROW) as f32);
            if light == 0.0 { continue; }
            let out = way as f32 * pull(gone, i) - if *note { spot.px(SWAY) as f32 * sway(secs, at) } else { 0.0 };
            let x = if spot.left { air as f32 - out } else { (w - air - m.w) as f32 + out };
            canvas.put(m, x, y, look.text, |x, y| {
                let end = if spot.left { x } else { w - 1 - x }.min(air) as f32 / air as f32; // it dissolves on its last bit of the way
                let inside = (frame.x..frame.x + frame.w).contains(&x) && (frame.y..frame.y + frame.h).contains(&y);
                light * end * if inside { 1.0 } else { 1.0 - shown }
            });
        }
        canvas.show(self.hwnd, spot.area.x + self.aside.soft() as i32, spot.area.y, 1.0);
    }
}

fn masks(spot: &Spot, text: &[String]) -> Vec<(bool, Mask)> {
    let font = Font { face: spot.look.face, px: spot.text_px(FONT), weight: 400 };
    text.iter().map(|s| (s == NOTE, Mask::line(s, &font, spot.room(), spot.text_px(ROW)))).collect()
}

/// The lines that pass by when the text changes, from the old two at the top to the new two at the bottom.
fn rolling(old: &[String; 2], new: &[String; 2]) -> Vec<String> {
    let known = usize::from(old[1] == new[0]); // the next line became the current one
    old.iter().chain(&new[known..]).cloned().collect()
}

/// How far a line is on its way out (0 at rest, 1 gone) when the whole movement is at `p`. It draws back a little before it
/// goes, and the second line follows the first.
fn pull(p: f32, line: usize) -> f32 {
    let p = (p * 1.15 - 0.15 * line as f32).clamp(0.0, 1.0);
    2.0 * p * p * p - p * p
}

/// How much of a line shows in this row: 0 is the current line's, 1 the next one's. Beyond them, or beyond the only `one`,
/// it fades.
fn light(row: f32, one: bool) -> f32 {
    let v = if row < 0.0 { 1.0 + row } else if one { 1.0 - row } else if row < 1.0 { 1.0 + (NEXT_LINE - 1.0) * row } else { NEXT_LINE * (2.0 - row) };
    v.max(0.0)
}

/// How far a note sways towards the middle of the bar (0 to 1): fully as the current line, not at all as the next one.
fn sway(secs: f64, row: f32) -> f32 {
    let swing = 0.5 - 0.5 * (secs / SWAY_SECS * std::f64::consts::TAU).cos();
    swing as f32 * (1.0 - row).clamp(0.0, 1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lines_draw_back_and_then_leave_one_after_the_other() {
        for line in [0, 1] {
            assert_eq!((pull(0.0, line), pull(1.0, line)), (0.0, 1.0));
        }
        assert!(pull(0.3, 0) < 0.0 && pull(0.3, 0) > -0.05);
        assert!(pull(0.8, 0) > pull(0.8, 1));
    }

    #[test]
    fn new_lines_scroll_in_below_the_old_ones() {
        let two = |a: &str, b: &str| [a.to_string(), b.to_string()];
        // the next line becomes the current one: one row
        assert_eq!(rolling(&two("a", "b"), &two("b", "c")), ["a", "b", "c"]);
        // anything else, like a new song: both rows
        assert_eq!(rolling(&two("a", "b"), &two("x", "y")), ["a", "b", "x", "y"]);
    }

    #[test]
    fn a_line_brightens_on_its_way_up_and_fades_beyond_both_rows() {
        assert_eq!([-1.0, 0.0, 0.5, 1.0, 2.0].map(|row| super::light(row, true)), [0.0, 1.0, 0.5, 0.0, 0.0]);
        let light = |row| super::light(row, false);
        assert_eq!([-1.0, 0.0, 1.0, 2.0].map(light), [0.0, 1.0, NEXT_LINE, 0.0]);
        assert!(light(1.5) < light(1.0) && light(1.0) < light(0.5) && light(0.5) < light(0.0));
        assert!(light(-0.5) > 0.0 && light(-0.5) < light(0.0));
        assert_eq!((light(-3.0), light(3.0)), (0.0, 0.0));
    }

    #[test]
    fn a_note_sways_as_the_current_line_only() {
        let swing: Vec<f32> = (0..=24).map(|i| sway(f64::from(i) / 24.0 * SWAY_SECS, 0.0)).collect();
        assert!(swing[0].abs() < 1e-3 && (swing[12] - 1.0).abs() < 1e-3 && swing[24].abs() < 1e-3);
        assert!(swing.windows(2).all(|w| (w[0] - w[1]).abs() < 0.14)); // no jumps
        assert_eq!(sway(SWAY_SECS / 2.0, 1.0), 0.0);
        assert!((sway(SWAY_SECS / 2.0, 0.5) - 0.5).abs() < 1e-3); // begins while it moves up
    }
}
