//! The card above the bar while the mouse stays on the text: the song, and the lyrics around the current line.
use crate::anim::{Anim, ease, ms};
use crate::bar::{Area, Spot};
use crate::draw::{Canvas, Font, Mask};
use crate::lyrics::Track;
use crate::strip::ROLL;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use winrust_common::style::mix;

// logical pixels, scaled with the bar
const PAD: i32 = 16;
const TITLE: i32 = 21; // the height of the title's row, and of the artist's
const ARTIST: i32 = 18;
const HEAD: i32 = 14 + TITLE + ARTIST + 12; // down to the line under them
const VIEW: i32 = 200; // the lyrics: about three lines before the current one and three after it
const BELOW: i32 = 8;
const BETWEEN: i32 = 9; // two lines of the lyrics, and before the first and after the last one
const FADE: i32 = 36; // the lyrics fade out where they go on
const GAP: i32 = 6; // from the card to the text's frame
const RISE: i32 = 8;
const ROUND: i32 = 10;

pub struct Card {
    hwnd: HWND,
    canvas: Option<Canvas>,
    spot: Option<Spot>, // what the masks were made for, with the song and its lines
    track: Track,
    verses: Vec<String>,
    head: Vec<Mask>,
    lines: Vec<(f32, Mask)>, // where it begins; the first one after some air
    seen: Anim,
    now: Anim, // the current line
    paper: Vec<u32>, // the picture without the lyrics
    due: bool,
}

impl Card {
    pub fn new(hwnd: HWND) -> Card {
        Card { hwnd, canvas: None, spot: None, track: Track::default(), verses: vec![], head: vec![], lines: vec![], seen: Anim::at(0.0), now: Anim::at(0.0), paper: vec![], due: false }
    }

    /// Opens the card, or shows an open one where the song is now.
    pub fn show(&mut self, spot: &Spot, track: &Track, (verses, now): (Vec<String>, i32)) {
        let now = now as f32;
        if self.spot != Some(*spot) || self.track != *track || self.verses != verses {
            (self.spot, self.track, self.verses, self.now, self.due) = (Some(*spot), track.clone(), verses, Anim::at(now), true);
            self.write(spot);
        }
        self.now.go(now, ROLL);
        self.seen.go(1.0, ms(150));
    }

    pub fn hide(&mut self) {
        self.seen.go(0.0, ms(120));
    }

    pub fn busy(&self) -> bool {
        self.seen.moving() || self.now.moving()
    }

    // shortcut: draws the text of the whole song at once (a few ms). Only the lines in view, if opening ever stutters.
    fn write(&mut self, spot: &Spot) {
        self.paper.clear();
        let width = spot.frame(spot.room()).w - 2 * spot.px(PAD);
        let font = |px, weight| Font { face: spot.look.face, px: spot.px(px), weight };
        self.head = vec![Mask::line(&self.track.title, &font(15, 600), width, spot.px(TITLE)), Mask::line(&self.track.artist, &font(12, 400), width, spot.px(ARTIST))];
        let mut top = spot.px(BETWEEN) as f32;
        self.lines = self.verses.iter().map(|v| {
            let m = Mask::block(v, &font(14, 600), width);
            let at = top;
            top += (m.h + spot.px(BETWEEN)) as f32;
            (at, m)
        }).collect();
    }

    pub fn draw(&mut self) {
        let (moving, seen, Some(spot)) = (self.busy(), ease(self.seen.now()), self.spot) else { return };
        if !moving && self.seen.to() == 0.0 {
            unsafe { ShowWindow(self.hwnd, SW_HIDE) };
            *self = Card::new(self.hwnd); // a closed card keeps no pictures
            return;
        }
        if !moving && !self.due { return; }
        self.due = moving; // when it stops, once more in its last place
        let (f, h) = (spot.frame(spot.room()), spot.px(HEAD + VIEW + BELOW));
        if self.canvas.as_ref().is_none_or(|c| (c.w, c.h) != (f.w, h)) { (self.canvas, self.paper) = (Canvas::new(f.w, h), vec![]); }
        let Some(mut canvas) = self.canvas.take() else { return };
        if self.paper.is_empty() { self.paper = self.blank(&mut canvas, &spot); } else { canvas.px().copy_from_slice(&self.paper); }
        self.paint(&mut canvas, &spot);
        let away = spot.px(GAP) + (spot.px(RISE) as f32 * (seen - 1.0)) as i32;
        let y = if spot.top { spot.area.y + f.y + f.h + away } else { spot.area.y + f.y - away - h };
        canvas.show(self.hwnd, spot.area.x + f.x, y, seen);
        self.canvas = Some(canvas);
        unsafe {
            if IsWindowVisible(self.hwnd) == 0 {
                SetWindowPos(self.hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
            }
        }
    }

    /// What stays the same for the whole song: the card, its title and its artist.
    fn blank(&self, c: &mut Canvas, spot: &Spot) -> Vec<u32> {
        let (look, pad, w, h) = (spot.look, spot.px(PAD), c.w, c.h);
        c.px().fill(0);
        c.frame(Area { x: 0, y: 0, w, h }, spot.radius(ROUND), look.line, look.bg, 1.0);
        c.put(&self.head[0], pad as f32, spot.px(14) as f32, look.text, |_, _| 1.0);
        c.put(&self.head[1], pad as f32, spot.px(14 + TITLE) as f32, look.dim, |_, _| 1.0);
        c.round(Area { x: pad, y: spot.px(HEAD) - 1, w: w - 2 * pad, h: 1 }, 0.0, look.line, 1.0);
        c.px().to_vec()
    }

    fn paint(&self, c: &mut Canvas, spot: &Spot) {
        let (look, pad) = (spot.look, spot.px(PAD));
        let (from, view, fade) = (spot.px(HEAD), spot.px(VIEW), spot.px(FADE) as f32);
        let now = self.now.now();
        let total = self.lines.last().map_or(0.0, |(top, m)| top + m.h as f32 + self.lines[0].0);
        let up = scrolled(self.middle(now), total, view as f32);
        let (above, below) = ((up / fade).clamp(0.0, 1.0), ((total - view as f32 - up) / fade).clamp(0.0, 1.0));
        for (i, (top, m)) in self.lines.iter().enumerate() {
            let y = from as f32 + top - up;
            if y + m.h as f32 <= from as f32 || y >= (from + view) as f32 { continue; }
            let color = mix(look.dim, look.text, 1.0 - (i as f32 - now).abs());
            c.put(m, pad as f32, y, color, |_, y| {
                let end = |far: i32, more: f32| 1.0 - more * (1.0 - far as f32 / fade).clamp(0.0, 1.0);
                if y < from || y >= from + view { 0.0 } else { end(y - from, above) * end(from + view - 1 - y, below) }
            });
        }
    }

    /// The middle of the current line, also on the way from one to the next.
    fn middle(&self, now: f32) -> f32 {
        let last = self.lines.len().saturating_sub(1);
        let of = |i: f32| self.lines.get((i.max(0.0) as usize).min(last)).map_or(0.0, |(top, m)| top + m.h as f32 / 2.0);
        let (a, b) = (of(now.floor()), of(now.floor() + 1.0));
        a + (b - a) * ease(now - now.floor())
    }
}

/// How far the lyrics are scrolled up: the current line in the middle, but no empty room before the first or after the last
/// one. A text shorter than the view stands in the middle of it.
fn scrolled(middle: f32, total: f32, view: f32) -> f32 {
    if total <= view { (total - view) / 2.0 } else { (middle - view / 2.0).clamp(0.0, total - view) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ptr::null_mut;

    #[test]
    fn the_current_line_is_in_the_middle_but_the_ends_leave_no_hole() {
        assert_eq!(scrolled(500.0, 1000.0, 200.0), 400.0);
        assert_eq!((scrolled(10.0, 1000.0, 200.0), scrolled(990.0, 1000.0, 200.0)), (0.0, 800.0));
        assert_eq!(scrolled(10.0, 60.0, 200.0), -70.0); // 70 above it and 70 below
    }

    #[test]
    fn it_scrolls_from_line_to_line_and_waits_at_both_ends() {
        let mut c = Card::new(null_mut());
        assert_eq!(c.middle(0.0), 0.0); // no lines at all
        let line = |top, h| (top, Mask::line("", &Font { face: "", px: 9, weight: 400 }, 9, h));
        c.lines = vec![line(0.0, 20), line(30.0, 40)];
        assert_eq!([-1.0, 0.0, 1.0, 5.0].map(|i| c.middle(i)), [10.0, 10.0, 50.0, 50.0]);
        assert_eq!(c.middle(0.5), 30.0);
    }
}
