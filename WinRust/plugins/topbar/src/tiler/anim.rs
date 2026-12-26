//! The tiler's own thread: glides the windows to their tiles, one step per screen refresh, and keeps the ring around the
//! one in front. It sleeps in GetMessageW while nothing moves. The bar only writes what it wants into `WORK`.
use super::*;
use super::layout::Rect;
use super::ring::Ring;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use windows_sys::Win32::Graphics::Dwm::DwmFlush;

const GLIDE: Duration = Duration::from_millis(320);

struct Move {
    w: isize,
    from: Rect,
    to: Rect,
    start: Instant,
}

struct Work {
    moves: Vec<Move>,
    /// The window to ring and the accent colour.
    ring: Option<(isize, u32)>,
    thread: u32,
    started: bool,
}

static WORK: Mutex<Work> = Mutex::new(Work { moves: Vec::new(), ring: None, thread: 0, started: false });

/// Hyprland's usual curve, bezier(0.05, 0.9, 0.1, 1.05): a fast start, a little past the mark, then back.
pub(super) fn ease(t: f32) -> f32 {
    let at = |a: f32, b: f32, u: f32| 3.0 * (1.0 - u) * (1.0 - u) * u * a + 3.0 * (1.0 - u) * u * u * b + u * u * u;
    if t >= 1.0 {
        return 1.0;
    }
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for _ in 0..20 {
        let u = (lo + hi) / 2.0;
        if at(0.05, 0.1, u) < t { lo = u } else { hi = u }
    }
    at(0.9, 1.05, lo)
}

fn between(from: Rect, to: Rect, k: f32) -> Rect {
    std::array::from_fn(|i| from[i] + ((to[i] - from[i]) as f32 * k).round() as i32)
}

fn wake(work: &mut Work) {
    if !work.started {
        work.started = std::thread::Builder::new().name("tiler".into()).spawn(|| unsafe { run() }).is_ok();
    } else if work.thread != 0 {
        unsafe { PostThreadMessageW(work.thread, WM_APP, 0, 0) };
    }
}

pub(super) unsafe fn place(w: HWND, [l, t, r, b]: Rect) {
    SetWindowPos(w, null_mut(), l, t, r - l, b - t, SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS);
}

/// Sends `w` (its outer rectangle) to `to`; at once when Windows' animation effects are off.
pub(crate) unsafe fn glide(w: HWND, to: Rect) {
    let mut r: RECT = zeroed();
    if GetWindowRect(w, &mut r) == 0 {
        return;
    }
    let mut work = WORK.lock().unwrap();
    work.moves.retain(|m| m.w != w as isize);
    let mut from = [r.left, r.top, r.right, r.bottom];
    let mut pid = 0;
    GetWindowThreadProcessId(w, &mut pid);
    // resizing another program on every frame makes it lay itself out sixty times a second: it gets the new size with the
    // first frame and only slides after that. The bar's own preview is cheap and keeps growing.
    if pid != windows_sys::Win32::System::Threading::GetCurrentProcessId() {
        from = [r.left, r.top, r.left + to[2] - to[0], r.top + to[3] - to[1]];
    }
    if !i18n::motion::enabled() {
        place(w, to);
    } else if from != to || (r.right - r.left, r.bottom - r.top) != (to[2] - to[0], to[3] - to[1]) {
        work.moves.push(Move { w: w as isize, from, to, start: Instant::now() });
    }
    wake(&mut work);
}

/// Where `w` is on its way to.
pub(super) fn heading(w: HWND) -> Option<Rect> {
    WORK.lock().unwrap().moves.iter().find(|m| m.w == w as isize).map(|m| m.to)
}

/// Stops moving `w`: the user took hold of it, or it is being given back.
pub(crate) fn cancel(w: HWND) {
    WORK.lock().unwrap().moves.retain(|m| m.w != w as isize);
}

/// Which window wears the ring; None takes it away. Also makes the ring look where its window is now.
pub(super) fn ring(target: Option<(HWND, u32)>) {
    let mut work = WORK.lock().unwrap();
    let new = target.map(|(w, c)| (w as isize, c));
    if new.is_some() || work.ring.is_some() {
        work.ring = new;
        wake(&mut work);
    }
}

/// One step of every glide; true while any is left. The lock is held: the calls only post to the windows.
fn step() -> bool {
    let mut work = WORK.lock().unwrap();
    work.moves.retain(|m| {
        let t = m.start.elapsed().as_secs_f32() / GLIDE.as_secs_f32();
        unsafe { place(m.w as HWND, between(m.from, m.to, ease(t))) };
        t < 1.0 && unsafe { IsWindow(m.w as HWND) } != 0
    });
    !work.moves.is_empty()
}

unsafe fn run() {
    windows_sys::Win32::UI::HiDpi::SetThreadDpiAwarenessContext(-4isize as _); // PER_MONITOR_AWARE_V2, as the tiler
    let mut msg: MSG = zeroed();
    PeekMessageW(&mut msg, null_mut(), 0, 0, PM_NOREMOVE); // makes the queue before anyone posts to it
    WORK.lock().unwrap().thread = windows_sys::Win32::System::Threading::GetCurrentThreadId();
    let mut ring = Ring::default();
    let mut until = Instant::now();
    loop {
        while PeekMessageW(&mut msg, null_mut(), 0, 0, PM_REMOVE) != 0 {
            DispatchMessageW(&msg);
            until = Instant::now() + Duration::from_millis(150); // the windows apply posted moves a little later
        }
        if step() {
            until = Instant::now() + Duration::from_millis(150);
        }
        let target = WORK.lock().unwrap().ring;
        let fading = ring.update(target);
        if fading || Instant::now() < until {
            if DwmFlush() < 0 {
                std::thread::sleep(Duration::from_millis(8));
            }
        } else if GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            DispatchMessageW(&msg);
            until = Instant::now() + Duration::from_millis(150);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_glide_starts_at_the_window_overshoots_a_little_and_lands_on_the_tile() {
        assert!(ease(0.0).abs() < 0.001);
        assert_eq!(ease(1.0), 1.0);
        assert!(ease(0.2) > 0.6);
        let top = (0..=100).map(|i| ease(i as f32 / 100.0)).fold(0.0, f32::max);
        assert!(top > 1.0 && top < 1.03, "{top}");
        assert_eq!(between([0, 0, 100, 100], [200, 0, 400, 100], 0.5), [100, 0, 250, 100]);
    }
}
