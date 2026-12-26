//! Automatic tiling in the manner of Hyprland: while it is on, the open windows fill each monitor without overlapping, and
//! rearrange when one opens, closes or is minimized. No polling: `refresh_buttons` calls `sync` after window events.
//! Everything here runs on the bar's thread; the keyboard hook only reads `on` and posts a `Command`.
use super::*;

mod actions;
mod anim;
mod layout;
mod places;
mod ring;
mod store;
mod windows;
use layout::{Dir, Mode, RATIO, Rect, holds, neighbor, refused, resized};
use windows::*;
use windows::give_back; // the taskbar has one of the same name
use places::*;
use actions::*;
pub(crate) use actions::{adopt, dropped, follow, released, settle, under_pointer};
pub(crate) use anim::{cancel, glide};
pub(crate) use windows::{Aware, put};

static ON: AtomicBool = AtomicBool::new(false);
static RING: AtomicBool = AtomicBool::new(true);
/// One look, shortly after a window was first placed: some programs move themselves once more while starting.
pub(crate) const SETTLE_TIMER: usize = 61;

#[derive(Clone, Copy)]
pub(crate) enum Command {
    Toggle, Layout, Float, FocusLeft, FocusRight, FocusUp, FocusDown, MoveLeft, MoveRight, MoveUp, MoveDown,
    GapMore, GapLess, Promote, Wider, Narrower,
}

/// `Command` by its number, as the keyboard hook posts it.
const COMMANDS: [Command; 16] = [
    Command::Toggle, Command::Layout, Command::Float, Command::FocusLeft, Command::FocusRight, Command::FocusUp,
    Command::FocusDown, Command::MoveLeft, Command::MoveRight, Command::MoveUp, Command::MoveDown, Command::GapMore,
    Command::GapLess, Command::Promote, Command::Wider, Command::Narrower,
];

struct Win {
    w: HWND,
    pid: u32,
    /// What it was before the tiler first moved it.
    before: WINDOWPLACEMENT,
    /// The place it was last sent to: it is moved again only when that changes, so a window that refuses a size is not fought.
    sent: Option<Rect>,
    /// Maximized at the last look: it takes no tile until it is restored.
    zoomed: bool,
    /// The smallest size it has shown it takes (zeros: not found out).
    min: [i32; 2],
}

struct State {
    mode: Mode,
    gap: i32,   // at 96 DPI
    ratio: i32, // the first window's share, percent
    /// Inner splits dragged by hand; gone after a restart.
    shares: layout::Shares,
    /// The order of the tiles; windows on other virtual desktops or minimized keep their turn.
    order: Vec<Win>,
    /// Out of the grid. With a `Win`: it did not fit its tile, and goes back when dragged onto one that holds it.
    floating: Vec<(HWND, Option<Win>)>,
    /// The tile with the ring: the one last in front.
    framed: HWND,
}

thread_local! {
    static STATE: RefCell<State> = const { RefCell::new(State { mode: Mode::Dwindle, gap: 10, ratio: 50, order: Vec::new(), floating: Vec::new(), framed: null_mut(), shares: [0; 16] }) };
}

pub(crate) fn on() -> bool {
    ON.load(Relaxed)
}

fn file() -> PathBuf {
    appdata_file("topbar-tiler.txt")
}

fn save() {
    let saved = STATE.with_borrow(|s| store::Saved {
        on: on(),
        mode: s.mode,
        gap: s.gap,
        ratio: s.ratio,
        ring: ringed(),
        wins: s.order.iter().chain(s.floating.iter().filter_map(|f| f.1.as_ref())).map(|o| {
            let r = o.before.rcNormalPosition;
            (o.w as isize, o.pid, o.before.showCmd, [r.left, r.top, r.right, r.bottom])
        }).collect(),
    });
    let _ = std::fs::write(file(), store::format(&saved));
}

/// At the bar's start: the choice from last time, and the places of windows a killed bar left tiled.
pub(crate) fn load() {
    let Ok(text) = std::fs::read_to_string(file()) else { return };
    let saved = store::parse(&text);
    STATE.with_borrow_mut(|s| {
        (s.mode, s.gap, s.ratio) = (saved.mode, saved.gap, saved.ratio.clamp(RATIO.0, RATIO.1));
        s.order = saved.wins.into_iter().map(|(w, pid, show, [left, top, right, bottom])| {
            let mut before: WINDOWPLACEMENT = unsafe { zeroed() };
            before.length = size_of::<WINDOWPLACEMENT>() as u32;
            before.showCmd = show;
            before.rcNormalPosition = RECT { left, top, right, bottom };
            unsafe { plain_border(w as HWND) }; // an earlier version coloured it and may have been stopped before undoing that
            Win { w: w as HWND, pid, before, sent: None, zoomed: false, min: [0, 0] }
        }).collect();
    });
    ON.store(saved.on, Relaxed);
    RING.store(saved.ring, Relaxed);
}

/// WinRust Settings writes the choice into the file and asks the bar to read its options again.
pub(crate) unsafe fn reload() {
    let want = std::fs::read_to_string(file()).is_ok_and(|t| store::parse(&t).on);
    if want != on() {
        command(Command::Toggle as usize);
    }
}

/// Is the ring around the tile in front wanted?
pub(crate) fn ringed() -> bool {
    RING.load(Relaxed)
}

pub(crate) unsafe fn set_ring(on: bool) {
    RING.store(on, Relaxed);
    save();
    if !on {
        anim::ring(None);
    } else if self::on() {
        relay();
    }
}

/// Brings the tiles in line with the windows that are open (`open`, front first, as the bar lists them).
pub(crate) unsafe fn sync(open: &[HWND]) {
    if !on() {
        return;
    }
    let _aware = Aware::new();
    // no borrow is held across a call that moves a window: that can run a window event, which lands here again
    STATE.with_borrow_mut(|s| {
        s.order.retain(|o| pid_of(o.w) == o.pid);
        s.floating.retain(|f| IsWindow(f.0) != 0);
        for o in &mut s.order {
            o.zoomed = IsZoomed(o.w) != 0;
            if o.zoomed {
                o.sent = None; // placed anew when restored
            }
        }
    });
    let new: Vec<Win> = STATE.with_borrow(|s| {
        let fresh = |w: HWND| !s.floating.iter().any(|f| f.0 == w) && !s.order.iter().any(|o| o.w == w) && tileable(w);
        let mut v: Vec<Win> = open.iter().filter(|&&w| fresh(w)).filter_map(|&w| {
            let mut before = WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..zeroed() };
            (GetWindowPlacement(w, &mut before) != 0).then_some(Win { w, pid: pid_of(w), before, sent: None, zoomed: false, min: [0, 0] })
        }).collect();
        // at the start the window in front leads; later ones go oldest first
        if !s.order.is_empty() {
            v.reverse();
        }
        v
    });
    let added = !new.is_empty();
    // a window that has just opened goes straight to its tile: Windows is still animating it in
    let opened = (new.len() == 1).then(|| new[0].w);
    let front = GetForegroundWindow();
    let (moves, framed) = STATE.with_borrow_mut(|s| {
        // a new window opens next to the one that was in front
        let at = s.order.iter().position(|o| o.w == s.framed).map_or(s.order.len(), |i| i + 1);
        s.order.splice(at..at, new);
        let places = targets(s, open);
        let moves: Vec<(HWND, Rect)> = places.into_iter().filter(|&(w, to)| {
            let Some(win) = s.order.iter_mut().find(|o| o.w == w) else { return false };
            // the one in the user's hand (a maximized window pulled off the top is restored mid-drag) waits for `dropped`
            if w == held() || win.sent == Some(to) {
                return false;
            }
            win.sent = Some(to);
            true
        }).collect();
        if s.order.iter().any(|o| o.w == front) {
            s.framed = front;
        }
        (moves, s.order.iter().any(|o| o.w == s.framed).then_some(s.framed))
    });
    let moved = !moves.is_empty();
    for (w, to) in moves {
        if Some(w) == opened { put_now(w, to) } else { put(w, to) }
    }
    anim::ring(framed.filter(|&w| ringed() && w != held()).map(|w| (w, pal().accent)));
    if added {
        save();
    }
    if moved {
        let bar = BAR.load(Relaxed) as HWND; // not there yet on the very first look
        if !bar.is_null() {
            SetTimer(bar, SETTLE_TIMER, 500, None);
        }
    }
}

/// Maximizing and restoring raise no window event the bar listens to, so its quarter-second tick asks.
pub(crate) unsafe fn watch() {
    if on() && STATE.with_borrow(|s| s.order.iter().any(|o| (IsZoomed(o.w) != 0) != o.zoomed)) {
        sync(&open_windows());
    }
}

/// Forgets where the windows were sent, so that all are put in place again.
unsafe fn relay() {
    STATE.with_borrow_mut(|s| s.order.iter_mut().for_each(|o| o.sent = None));
    sync(&open_windows());
}

unsafe fn give_all_back() {
    let _aware = Aware::new();
    anim::ring(None);
    let wins = STATE.with_borrow_mut(|s| {
        s.framed = null_mut();
        let too_big = std::mem::take(&mut s.floating).into_iter().filter_map(|f| f.1);
        std::mem::take(&mut s.order).into_iter().chain(too_big).collect::<Vec<_>>()
    });
    wins.iter().for_each(|o| give_back(o.w, o.pid, o.before));
}

/// Turns tiling off and returns every window it moved to where it was.
pub(crate) unsafe fn stop() {
    if ON.swap(false, Relaxed) {
        give_all_back();
        save();
    }
}

/// The bar is closing: the windows go back, the tiler stays switched on for the next start.
pub(crate) unsafe fn close() {
    if on() {
        give_all_back();
        save();
    }
}

/// Is this window one of the tiles? Its drags are handled by `dropped` instead of the edge snap.
pub(crate) fn owns(w: HWND) -> bool {
    on() && STATE.with_borrow(|s| s.order.iter().any(|o| o.w == w))
}

/// The user took hold of a window: it stops gliding, and a tile loses the ring, until `released`.
pub(crate) fn grabbed(w: HWND) {
    anim::cancel(w);
    unsafe { actions::taken(w) };
    if owns(w) {
        anim::ring(None);
    }
}

/// Changes a setting, keeps it and lays everything out again.
unsafe fn adjust(f: impl FnOnce(&mut State)) {
    STATE.with_borrow_mut(f);
    save();
    relay();
}

pub(crate) unsafe fn command(c: usize) {
    let Some(&c) = COMMANDS.get(c) else { return };
    let _aware = Aware::new();
    if !on() {
        if matches!(c, Command::Toggle) {
            ON.store(true, Relaxed);
            save();
            relay();
        }
        return;
    }
    match c {
        Command::Toggle => stop(),
        Command::Layout => adjust(|s| s.mode = if s.mode == Mode::Dwindle { Mode::Master } else { Mode::Dwindle }),
        Command::Float => toggle_float(),
        Command::FocusLeft => go(Dir::Left, false),
        Command::FocusRight => go(Dir::Right, false),
        Command::FocusUp => go(Dir::Up, false),
        Command::FocusDown => go(Dir::Down, false),
        Command::MoveLeft => go(Dir::Left, true),
        Command::MoveRight => go(Dir::Right, true),
        Command::MoveUp => go(Dir::Up, true),
        Command::MoveDown => go(Dir::Down, true),
        Command::GapMore => adjust(|s| s.gap = (s.gap + 4).min(64)),
        Command::GapLess => adjust(|s| s.gap = (s.gap - 4).max(0)),
        Command::Promote => promote(),
        Command::Wider => adjust(|s| s.ratio = (s.ratio + 5).min(RATIO.1)),
        Command::Narrower => adjust(|s| s.ratio = (s.ratio - 5).max(RATIO.0)),
    }
}
