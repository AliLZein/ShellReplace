use super::playlist::{Repeat, Cue, Shown};
use windows_sys::Win32::Graphics::Gdi::InvalidateRect;
use crate::gui::*;
use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use windows::Win32::Media::MediaFoundation::IMFPMediaPlayer;

pub(super) const EXTS: [&str; 16] = ["mp3", "wav", "wma", "m4a", "aac", "flac", "ogg", "opus", "mp4", "m4v", "mkv", "avi", "wmv", "mov", "webm", "3gp"];
pub(super) const VIDEO: [&str; 8] = ["mp4", "m4v", "mkv", "avi", "wmv", "mov", "webm", "3gp"];
pub(super) const FILTER: &str = "Media|*.mp3;*.wav;*.wma;*.m4a;*.aac;*.flac;*.ogg;*.opus;*.mp4;*.m4v;*.mkv;*.avi;*.wmv;*.mov;*.webm;*.3gp|*.*|*.*|";
pub(super) const TICKS: i64 = 10_000_000; // MFPlay times are in 100 ns

/// Part of the painted window under the pointer.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Part {
    None,
    Menu(usize),
    Open,
    Prev,
    Play,
    Next,
    Seek,
    Volume,
    Speaker,
    Row(usize),
}

pub(super) const fn r(l: i32, t: i32, rr: i32, b: i32) -> RECT {
    RECT { left: l, top: t, right: rr, bottom: b }
}

/// Where everything sits, in client pixels, worked out in `layout`.
#[derive(Clone, Copy)]
pub(super) struct Geom {
    pub(super) bar: RECT,
    pub(super) menu: [RECT; 5],
    pub(super) screen: RECT,
    pub(super) subs: RECT,
    pub(super) seek: RECT,
    pub(super) open_btn: RECT,
    pub(super) prev_btn: RECT,
    pub(super) play_btn: RECT,
    pub(super) next_btn: RECT,
    pub(super) vol_icon: RECT,
    pub(super) vol: RECT,
    pub(super) time: RECT,
    pub(super) playlist: RECT,
    pub(super) list_shown: bool,
    pub(super) full: bool,
    pub(super) visible: usize, // playlist rows in view
}

pub(super) const EMPTY_GEOM: Geom = Geom {
    bar: r(0, 0, 0, 0),
    menu: [r(0, 0, 0, 0); 5],
    screen: r(0, 0, 0, 0),
    subs: r(0, 0, 0, 0),
    seek: r(0, 0, 0, 0),
    open_btn: r(0, 0, 0, 0),
    prev_btn: r(0, 0, 0, 0),
    play_btn: r(0, 0, 0, 0),
    next_btn: r(0, 0, 0, 0),
    vol_icon: r(0, 0, 0, 0),
    vol: r(0, 0, 0, 0),
    time: r(0, 0, 0, 0),
    playlist: r(0, 0, 0, 0),
    list_shown: false,
    full: false,
    visible: 0,
};

pub(super) struct UiState {
    pub(super) hot: Part,
    pub(super) open: Option<usize>,
    pub(super) pressed: Option<Part>,
    pub(super) drag: Option<Part>,
    pub(super) tracking: bool,
    pub(super) scroll: usize,
}

/// What the video surface shows while no video frame is there.
#[derive(Clone, PartialEq)]
pub(super) enum ScreenKind {
    Empty,
    Audio(String, String), // title, second line
    Video,
}

thread_local! {
    pub(super) static PLAYER: RefCell<Option<IMFPMediaPlayer>> = const { RefCell::new(None) };
    pub(super) static CURRENT: Cell<Option<usize>> = const { Cell::new(None) };
    static FILE: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
    pub(super) static SCREEN: RefCell<ScreenKind> = const { RefCell::new(ScreenKind::Empty) };
    pub(super) static GEOM: RefCell<Geom> = const { RefCell::new(EMPTY_GEOM) };
    pub(super) static UI: RefCell<UiState> = const { RefCell::new(UiState { hot: Part::None, open: None, pressed: None, drag: None, tracking: false, scroll: 0 }) };
    pub(super) static SCREEN_HWND: Cell<isize> = const { Cell::new(0) };
    pub(super) static PROG: Cell<f32> = const { Cell::new(0.0) }; // 0..1 of the track
    pub(super) static POS: Cell<i64> = const { Cell::new(0) };
    pub(super) static DUR: Cell<i64> = const { Cell::new(0) };
    pub(super) static PLAYING: Cell<bool> = const { Cell::new(false) };
    pub(super) static PLAYED: Cell<bool> = const { Cell::new(false) }; // this file was seen playing and did not end yet
    pub(super) static SHOWN: Cell<Option<Shown>> = const { Cell::new(None) }; // what the last full repaint of the main window showed
    pub(super) static PENDING: Cell<u32> = const { Cell::new(0) }; // timer ticks left in which the play button keeps the state its click asked for
    pub(super) static REST: Cell<((i32, i32), u32)> = const { Cell::new(((0, 0), 0)) }; // where the pointer is and for how many timer ticks
    pub(super) static AWAKE: Cell<bool> = const { Cell::new(false) }; // the screen is kept on for a film
    pub(super) static VOL: Cell<f32> = const { Cell::new(START_VOLUME) };
    static BEFORE_MUTE: Cell<f32> = const { Cell::new(START_VOLUME) }; // what a second mute comes back to
    pub(super) static WAIT: Cell<u32> = const { Cell::new(0) }; // timer ticks since open with nothing loaded
    pub(super) static LIST: RefCell<Vec<PathBuf>> = const { RefCell::new(Vec::new()) };
    pub(super) static SUBS: RefCell<Vec<Cue>> = const { RefCell::new(Vec::new()) };
    pub(super) static SUB_LINE: RefCell<String> = const { RefCell::new(String::new()) };
    pub(super) static REPEAT: Cell<Repeat> = const { Cell::new(Repeat::List) };
    pub(super) static RATE: Cell<f32> = const { Cell::new(1.0) };
    pub(super) static LIST_SHOWN: Cell<bool> = const { Cell::new(false) };
    pub(super) static FULL: Cell<Option<RECT>> = const { Cell::new(None) }; // window rect to come back to
    pub(super) static MENUS: RefCell<Vec<isize>> = const { RefCell::new(Vec::new()) }; // the drop-downs of the painted top bar
    pub(super) static TITLES: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) }; // their labels
}

pub(super) struct Track {
    pub(super) path: PathBuf,
    row: Option<usize>,
}

impl Track {
    fn new(path: PathBuf, row: Option<usize>) -> Option<Self> {
        Some(Self { path: std::path::absolute(path).ok()?, row })
    }

    pub(super) fn file(path: PathBuf) -> Option<Self> {
        Self::new(path, None)
    }

    pub(super) fn row(i: usize) -> Option<Self> {
        let path = LIST.with_borrow(|files| files.get(i).cloned())?;
        Self::new(path, Some(i))
    }
}

// An explicit row matters for repeated tracks. Opening by path or replacing the list uses the first match.
fn refresh_current(row: Option<usize>) {
    CURRENT.set(FILE.with_borrow(|file| {
        file.as_ref().and_then(|p| LIST.with_borrow(|files| {
            row.filter(|&i| files.get(i) == Some(p)).or_else(|| files.iter().position(|f| f == p))
        }))
    }));
}

pub(super) fn set_current(track: &Track) {
    FILE.set(Some(track.path.clone()));
    refresh_current(track.row);
}

pub(super) fn set_list(files: Vec<PathBuf>) {
    LIST.set(files);
    refresh_current(None);
    UI.with_borrow_mut(|u| u.scroll = 0);
}

const START_VOLUME: f32 = 0.8;
pub(super) const REPEATS: [(usize, Repeat); 3] = [(50, Repeat::Off), (51, Repeat::File), (52, Repeat::List)]; // their commands
pub(super) const RATES: [f32; 6] = [0.5, 0.75, 1.0, 1.25, 1.5, 2.0];


pub(super) fn player() -> Option<IMFPMediaPlayer> {
    PLAYER.with_borrow(Clone::clone) // COM calls may pump messages: never call under the borrow
}


pub(super) fn volume() -> f32 {
    VOL.get().clamp(0.0, 1.0)
}

pub(super) fn set_vol(v: f32) {
    let v = v.clamp(0.0, 1.0);
    VOL.set(v);
    if let Some(p) = player() {
        unsafe {
            let _ = p.SetVolume(v);
        }
    }
}

fn volume_file() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join(r"WinRust\player-volume.txt"))
}

/// The volume of the last time, in percent; a missing or damaged file leaves the usual one.
pub(super) fn load_vol() {
    let kept = volume_file().and_then(|p| std::fs::read_to_string(p).ok()).and_then(|s| kept_volume(&s));
    if let Some(v) = kept {
        VOL.set(v);
    }
}

pub(super) fn kept_volume(s: &str) -> Option<f32> {
    s.trim().parse::<u8>().ok().filter(|v| (1..=100).contains(v)).map(|v| f32::from(v) / 100.0)
}

/// A silent player is not kept: the next start would look broken.
pub(super) fn save_vol() {
    let v = (volume() * 100.0).round() as u8;
    if let Some(p) = volume_file().filter(|_| v > 0) {
        if let Some(dir) = p.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = crate::notepad::write_atomic(&p, v.to_string().as_bytes());
    }
}

/// Silence, or the volume from before it.
pub(super) fn mute() {
    let v = volume();
    if v > 0.0 {
        BEFORE_MUTE.set(v);
    }
    set_vol(if v > 0.0 { 0.0 } else { BEFORE_MUTE.get() });
}

pub(super) fn shown() -> Shown {
    Shown::new(POS.get(), DUR.get(), PROG.get(), PLAYING.get())
}

/// Every change to what `shown` reads ends here, so `tick` knows what the window shows.
pub(super) fn redraw(h: HWND) {
    if h as isize != SCREEN_HWND.get() {
        SHOWN.set(Some(shown()));
    }
    unsafe { InvalidateRect(h, std::ptr::null(), 0) };
}

pub(super) fn geom() -> Geom {
    GEOM.with_borrow(|g| *g)
}
