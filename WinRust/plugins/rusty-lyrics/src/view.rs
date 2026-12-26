//! The text on one of the bars, and its card: where they are now, and what the mouse does there.
use crate::anim::ms;
use crate::app::soon;
use crate::bar::{self, Area, Seen, Spot};
use crate::card::Card;
use crate::lyrics;
use crate::player::SONG;
use crate::settings::Settings;
use crate::strip::Strip;
use std::ptr::{null, null_mut};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::w;

pub const CLASS: *const u16 = w!("rusty-lyrics"); // View Bar Spotify looks for the text by this class and title
const OPEN: Duration = ms(450); // the mouse stays this long before the card opens

pub struct View {
    i: usize, // of the bar
    strip: Strip,
    card: Card,
    bar: HWND,
    spot: Option<Spot>, // None: the text is not there
    last: Option<Spot>, // at the last look
    seen: Seen,
    pointed: Option<Instant>,
}

/// A see-through window. With WS_EX_TRANSPARENT it also lets the mouse through to whatever is below.
fn window(title: *const u16, more: u32) -> HWND {
    let style = more | WS_EX_LAYERED | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW | WS_EX_TOPMOST;
    unsafe { CreateWindowExW(style, CLASS, title, WS_POPUP, 0, 0, 1, 1, null_mut(), null_mut(), GetModuleHandleW(null()), null()) }
}

impl View {
    pub fn new(i: usize) -> View {
        let (strip, card) = (Strip::new(window(w!("Rusty lyrics"), 0)), Card::new(window(w!("Rusty lyrics card"), WS_EX_TRANSPARENT)));
        View { i, strip, card, bar: null_mut(), spot: None, last: None, seen: Seen::default(), pointed: None }
    }

    pub fn hwnd(&self) -> HWND {
        self.strip.hwnd
    }

    pub fn spot(&self) -> Option<Spot> {
        self.spot
    }

    /// The text's frame on the screen, as high as the bar, and the scale there.
    pub fn place(&self) -> Option<(Area, i32)> {
        self.spot.map(|s| {
            let f = self.strip.frame(&s);
            (Area { x: s.area.x + f.x, w: f.w, ..s.area }, s.dpi)
        })
    }

    /// Whether the text is there to stay.
    pub fn stays(&self) -> bool {
        self.spot.is_some() && !self.strip.leaving()
    }

    /// Shows this text. None: there is none, or no place for it.
    pub fn update(&mut self, set: &Settings, text: Option<&[String; 2]>) -> Option<()> {
        let text = text?.clone();
        let (bar, mut spot) = bar::place(self.i, set, self.strip.hwnd, &mut self.seen)?;
        let still = self.last.replace(spot) == Some(spot);
        match self.spot {
            None if !still => return None, // the bar is still on its way
            None => self.strip.appear(&spot, text),
            Some(old) if old.left != spot.left => return None, // it leaves and comes back at the other end
            Some(old) => {
                if self.bar == bar && old.slid(&spot) {
                    spot = old; // `follow` takes it there
                } else if old != spot {
                    self.strip.moved(&spot);
                }
                self.strip.set(&spot, text);
                self.strip.stay();
            }
        }
        (self.bar, self.spot) = (bar, Some(spot));
        self.strip.draw(&spot);
        bar::raise(self.strip.hwnd, bar);
        Some(())
    }

    /// View Bar Spotify beside the text gets wider or narrower: the text goes along at once. True: it did.
    pub fn follow(&mut self, set: &Settings) -> bool {
        let Some(old) = self.spot else { return false };
        let Some((_, now)) = bar::place(self.i, set, self.strip.hwnd, &mut self.seen).filter(|(bar, now)| *bar == self.bar && old.slid(now)) else { return false };
        // too far for one step of the widget: it came, went, or was dragged past
        let far = old.area.x - now.area.x;
        if far.abs() > now.px(30) { self.strip.glide(far); }
        self.spot = Some(now);
        self.strip.carry(&now);
        true
    }

    /// The text disappears. When the bar itself is gone or on its way, it goes with the bar.
    pub fn leave(&mut self, set: &Settings) {
        let Some(spot) = self.spot else { return };
        let now = bar::place(self.i, &Settings { left: spot.left, ..*set }, self.strip.hwnd, &mut self.seen);
        if now.is_some_and(|(_, now)| now == spot || spot.slid(&now)) { self.strip.leave(); } else { self.hide(); }
    }

    fn hide(&mut self) {
        self.spot = None;
        unsafe { ShowWindow(self.strip.hwnd, SW_HIDE) };
    }

    /// The mouse on the text: at once a frame, and the card, if there is to be one, when it stays.
    pub fn point(&mut self, card: bool, offset: i64) {
        let spot = self.spot.filter(|s| {
            // the mouse has to come to the text, but then a shorter line does not end it
            let frame = if self.pointed.is_some() { s.frame(s.room()) } else { self.strip.frame(s) };
            !self.strip.leaving() && bar::pointed(self.strip.hwnd, self.bar, s, frame)
        });
        self.strip.point(spot.is_some());
        let Some(spot) = spot else {
            self.pointed = None;
            return self.card.hide();
        };
        let rests = self.pointed.get_or_insert_with(Instant::now).elapsed() >= OPEN;
        if !card { return self.card.hide(); }
        if rests && let Some(song) = SONG.lock().unwrap().as_ref() {
            self.card.show(&spot, &song.track, lyrics::all(&song.state, soon(song, offset)));
        }
    }

    /// One picture. True: something still moves.
    pub fn frame(&mut self) -> bool {
        if let Some(spot) = self.spot {
            self.strip.draw(&spot);
            if self.strip.is_gone() { self.hide(); }
        }
        self.card.draw();
        self.spot.is_some() && self.strip.busy() || self.card.busy()
    }
}
