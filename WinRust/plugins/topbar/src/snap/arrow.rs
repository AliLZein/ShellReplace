use super::*;

fn arr(r: RECT) -> [i32; 4] {
    [r.left, r.top, r.right, r.bottom]
}

/// The windows that have a button on the bars (the bar's own filter), front first; never the desktop.
unsafe fn app_windows() -> Vec<HWND> {
    let mut v: Vec<HWND> = Vec::new();
    EnumWindows(Some(collect), &mut v as *mut _ as LPARAM);
    v.retain(|&w| {
        let mut cls = [0u16; 32];
        let n = GetClassNameW(w, cls.as_mut_ptr(), cls.len() as i32) as usize;
        !matches!(String::from_utf16_lossy(&cls[..n]).as_str(), "Progman" | "WorkerW")
    });
    v
}

/// The work area and monitor bounds of all monitors and the one `w` is on.
unsafe fn work_areas_of(w: HWND) -> Option<([i32; 4], [i32; 4], Vec<([i32; 4], [i32; 4])>)> {
    unsafe extern "system" fn each(m: HMONITOR, _: HDC, _: *mut RECT, lp: LPARAM) -> i32 {
        let mut mi: MONITORINFO = zeroed();
        mi.cbSize = size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(m, &mut mi) != 0 {
            (*(lp as *mut Vec<([i32; 4], [i32; 4])>)).push((arr(mi.rcWork), arr(mi.rcMonitor)));
        }
        1
    }
    let mut mi: MONITORINFO = zeroed();
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(MonitorFromWindow(w, MONITOR_DEFAULTTONEAREST), &mut mi) == 0 {
        return None;
    }
    let mut all: Vec<([i32; 4], [i32; 4])> = Vec::new();
    EnumDisplayMonitors(null_mut(), null(), Some(each), &mut all as *mut _ as LPARAM);
    Some((arr(mi.rcWork), arr(mi.rcMonitor), all))
}

/// Puts the visible frame of `w` at `target`. Twice: a move onto a monitor with another DPI makes the app resize itself
/// (WM_DPICHANGED) and changes its invisible border, the second pass corrects for both.
unsafe fn place_frame(w: HWND, target: [i32; 4]) {
    if IsZoomed(w) != 0 || IsIconic(w) != 0 {
        ShowWindow(w, SW_RESTORE);
    }
    for _ in 0..2 {
        let mut wr: RECT = zeroed();
        GetWindowRect(w, &mut wr);
        let [l, t, r, b] = crate::winkeys::with_border(target, arr(wr), arr(frame(w)));
        SetWindowPos(w, null_mut(), l, t, r - l, b - t, SWP_NOZORDER | SWP_NOACTIVATE);
        // let the app finish what the move started (its own resize for the new DPI) before the next pass measures it.
        SendMessageTimeoutW(w, WM_NULL, 0, 0, SMTO_ABORTIFHUNG, 200, null_mut());
    }
}

/// The whole rectangle and the DPI of the monitor a work area belongs to.
unsafe fn monitor_of_area(area: [i32; 4]) -> Option<([i32; 4], i32)> {
    let r = RECT { left: area[0], top: area[1], right: area[2], bottom: area[3] };
    let m = MonitorFromRect(&r, MONITOR_DEFAULTTONEAREST);
    let mut mi: MONITORINFO = zeroed();
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(m, &mut mi) == 0 {
        return None;
    }
    let (mut dx, mut dy) = (96u32, 96u32);
    windows_sys::Win32::UI::HiDpi::GetDpiForMonitor(m, 0, &mut dx, &mut dy); // 0: MDT_EFFECTIVE_DPI
    Some((arr(mi.rcMonitor), dx.max(96) as i32))
}

/// Moves `w` from the work area `from` to `to` with as few size changes as possible, each of them is a visible flicker:
/// - maximized or full screen: straight across, never restored on the way (that showed it small, then big again);
/// - else moved without a size: on a monitor with another scale the app resizes itself once, and forcing the old size
///   back made it lay itself out two more times.
unsafe fn to_monitor(w: HWND, state: crate::winkeys::State, from: [i32; 4], to: [i32; 4], sizable: bool) {
    use crate::winkeys::{State, move_to, slot_rect, with_border};
    let (Some((from_mon, from_dpi)), Some((to_mon, to_dpi))) = (monitor_of_area(from), monitor_of_area(to)) else { return };
    let window = || {
        let mut r: RECT = zeroed();
        GetWindowRect(w, &mut r);
        arr(r)
    };
    let put = |r: [i32; 4], flags: u32| {
        SetWindowPos(w, null_mut(), r[0], r[1], r[2] - r[0], r[3] - r[1], SWP_NOZORDER | SWP_NOACTIVATE | flags);
        // let the app finish what the move started (its own resize for the new DPI) before it is measured again
        SendMessageTimeoutW(w, WM_NULL, 0, 0, SMTO_ABORTIFHUNG, 200, null_mut());
    };
    let scaled = |v: i32| (v as i64 * to_dpi as i64 / from_dpi as i64) as i32; // the size the app will give itself there
    let unscaled = |v: i32| (v as i64 * from_dpi as i64 / to_dpi as i64) as i32;
    let r = window();
    let full = GetWindowLongW(w, GWL_STYLE) as u32 & WS_CAPTION != WS_CAPTION
        && r[0] <= from_mon[0] && r[1] <= from_mon[1] && r[2] >= from_mon[2] && r[3] >= from_mon[3];
    if full || state == State::Maximized {
        // the same overhang past the edges; Windows itself corrects a maximized window's borders for the new scale
        let (a, b) = if full { (from_mon, to_mon) } else { (from, to) };
        let target = [b[0] + r[0] - a[0], b[1] + r[1] - a[1], b[2] + r[2] - a[2], b[3] + r[3] - a[3]];
        put(target, 0);
        if full && window() != target {
            put(target, 0);
        }
        return;
    }
    if let State::Snapped(s) = state {
        // sent smaller by the scale, so that the app's own resize lands on the slot
        let t = slot_rect(crate::winkeys::slot_for_monitor(s, crate::winkeys::is_portrait(to)), to);
        put(with_border([t[0], t[1], t[0] + unscaled(t[2] - t[0]), t[1] + unscaled(t[3] - t[1])], r, arr(frame(w))), 0);
        if arr(frame(w)) != t {
            put(with_border(t, window(), arr(frame(w))), 0);
        }
        return;
    }
    let f = arr(frame(w));
    let (fw, fh) = (f[2] - f[0], f[3] - f[1]);
    // the same relative place, held inside the work area with the size it will have there
    let t = move_to([f[0], f[1], f[0] + scaled(fw), f[1] + scaled(fh)], from, to);
    let (nw, nh) = (t[2] - t[0], t[3] - t[1]);
    let fits = nw == scaled(fw) && nh == scaled(fh);
    let size = if fits { (fw, fh) } else { (unscaled(nw).min(fw), unscaled(nh).min(fh)) };
    put(with_border([t[0], t[1], t[0] + size.0, t[1] + size.1], r, f), if fits || !sizable { SWP_NOSIZE } else { 0 });
    // an app that chose another size and now sticks out of the screen: pulled back in
    let f = arr(frame(w));
    let (cw, ch) = ((f[2] - f[0]).min(to[2] - to[0]), (f[3] - f[1]).min(to[3] - to[1]));
    if sizable && (f[2] > to[2] || f[3] > to[3] || f[0] < to[0] || f[1] < to[1]) {
        let (x, y) = (f[0].clamp(to[0], to[2] - cw), f[1].clamp(to[1], to[3] - ch));
        put(with_border([x, y, x + cw, y + ch], window(), f), if (cw, ch) == (f[2] - f[0], f[3] - f[1]) { SWP_NOSIZE } else { 0 });
    }
}

/// Keeps the rectangle a window had before the first Win+arrow snap or maximize, for the way back.
unsafe fn remember(w: HWND) {
    let mut r: RECT = zeroed();
    GetWindowRect(w, &mut r);
    remember_rect(w, r);
}

/// The same for a window the mouse snaps: its place before the drag. A maximized one took its normal size back when the
/// drag began: that one. One dragged from a slot to another keeps the way back it has.
pub(super) unsafe fn remember_drag(w: HWND) {
    use crate::winkeys::{State, state_of};
    let Some((_, _, all)) = work_areas_of(w) else { return };
    let mut r: RECT = zeroed();
    GetWindowRect(w, &mut r);
    let from = snapview::from();
    let tol = 16 * windows_sys::Win32::UI::HiDpi::GetDpiForWindow(w).max(96) as i32 / 96;
    if !all.iter().any(|&(work, _)| crate::winkeys::covers(from, work)) {
        if all.iter().any(|&(work, _)| state_of(false, from, work, tol) != State::Normal) {
            return;
        }
        r = RECT { left: from[0], top: from[1], right: from[2], bottom: from[3] };
    }
    remember_rect(w, r);
}

unsafe fn remember_rect(w: HWND, r: RECT) {
    BEFORE_SNAP.with_borrow_mut(|v| {
        v.retain(|&(x, _)| IsWindow(x) != 0 && x != w);
        v.push((w, r));
    });
}

/// The mouse can pull the window off again: it then gets the size from before the first snap back.
unsafe fn tell_drag(w: HWND) {
    if let Some(r) = BEFORE_SNAP.with_borrow(|v| v.iter().find(|&&(x, _)| x == w).map(|&(_, r)| r)) {
        unsnap::snapped(w, r);
    }
}

/// Win+Left/Right/Up/Down (`key` 0..3), with Shift: Left/Right move the window to the next monitor.
/// Only the window in front, and only one that has a button on a bar.
pub(crate) unsafe fn win_arrow(key: usize, shift: bool) {
    // real pixels of every monitor: the bar runs system-DPI-aware, and in that mode a window on a monitor with another scale
    // (the side monitor at 175 %) is read and placed in scaled coordinates: it came out the wrong size
    let ctx = windows_sys::Win32::UI::HiDpi::SetThreadDpiAwarenessContext(-4isize as _); // PER_MONITOR_AWARE_V2
    arrow(key, shift);
    windows_sys::Win32::UI::HiDpi::SetThreadDpiAwarenessContext(ctx);
    snap_group::refresh();
}

unsafe fn arrow(key: usize, shift: bool) {
    use crate::winkeys::{Arrow, State, Step, is_portrait, neighbour, slot_for_monitor, slot_rect, state_of, step_for};
    let Some(key) = [Arrow::Left, Arrow::Right, Arrow::Up, Arrow::Down].get(key).copied() else { return };
    let w = GetForegroundWindow();
    if w.is_null() || IsIconic(w) != 0 || IsHungAppWindow(w) != 0 || !app_windows().contains(&w) {
        return;
    }
    let Some((work, mon, all)) = work_areas_of(w) else { return };
    let works: Vec<[i32; 4]> = all.iter().map(|&(wk, _)| wk).collect();
    let style = GetWindowLongW(w, GWL_STYLE) as u32;
    let sizable = style & WS_THICKFRAME != 0;
    let dpi = windows_sys::Win32::UI::HiDpi::GetDpiForWindow(w).max(96) as i32;
    let state = state_of(IsZoomed(w) != 0, arr(frame(w)), work, 16 * dpi / 96);
    if shift {
        // Win+Shift+Left/Right: the same window on the next monitor, maximized stays maximized, a half stays that half
        let Some(next) = crate::winkeys::cycle(work, &works, key).map(|i| works[i]) else { return };
        to_monitor(w, state, work, next, sizable);
        return;
    }
    match step_for(state, key, is_portrait(mon)) {
        Step::Snap(s) if sizable => {
            if state == State::Maximized {
                ShowWindow(w, SW_RESTORE); // its normal rectangle is the way back, unless an earlier snap left one
                if BEFORE_SNAP.with_borrow(|v| !v.iter().any(|&(x, _)| x == w)) {
                    remember(w);
                }
            } else if state == State::Normal {
                remember(w); // a window moved by hand since an earlier snap: its place now is the way back
            }
            place_frame(w, slot_rect(s, work));
            tell_drag(w);
        }
        Step::SnapNext(s) if sizable => {
            if let Some((next, next_mon)) = neighbour(work, &works, key).map(|i| all[i]) {
                place_frame(w, slot_rect(slot_for_monitor(s, is_portrait(next_mon)), next));
                tell_drag(w);
            }
        }
        Step::Maximize if style & WS_MAXIMIZEBOX != 0 => {
            if state == State::Normal {
                remember(w);
            }
            ShowWindow(w, SW_MAXIMIZE);
        }
        Step::Restore => {
            if state == State::Maximized {
                ShowWindow(w, SW_RESTORE);
            } else if let Some((_, r)) = BEFORE_SNAP.with_borrow_mut(|v| v.iter().position(|&(x, _)| x == w).map(|i| v.swap_remove(i))) {
                SetWindowPos(w, null_mut(), r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS);
            }
        }
        Step::Minimize if style & WS_MINIMIZEBOX != 0 => {
            note_minimize(w);
            ShowWindow(w, SW_MINIMIZE);
        }
        _ => {}
    }
}

/// `what` 0: Win+M minimizes every window with a button. 1: Win+Shift+M brings back what Win+M minimized.
/// 2: Win+Home minimizes all but the window in front; pressed again it brings them back.
pub(crate) unsafe fn min_windows(what: usize) {
    let restore = |list: Vec<HWND>| {
        // back to front, so the window that was in front ends up in front again
        for &w in list.iter().rev() {
            if IsWindow(w) != 0 && IsIconic(w) != 0 {
                if IsHungAppWindow(w) != 0 { ShowWindowAsync(w, SW_RESTORE) } else { ShowWindow(w, SW_RESTORE) }; // in turn, but never wait for a hung app
            }
        }
    };
    let minimize = |list: &[HWND]| {
        for &w in list {
            note_minimize(w);
            ShowWindowAsync(w, SW_SHOWMINNOACTIVE); // never wait for the app: a busy one held the bar
        }
    };
    match what {
        0 => {
            let v: Vec<HWND> = app_windows().into_iter().filter(|&w| IsIconic(w) == 0).collect();
            minimize(&v);
            if !v.is_empty() {
                MINIMIZED_ALL.set(v);
            }
        }
        1 => restore(MINIMIZED_ALL.take()),
        _ => {
            let front = GetForegroundWindow();
            let kept = MINIMIZED_OTHERS.take();
            if kept.iter().any(|&w| IsWindow(w) != 0 && IsIconic(w) != 0) {
                restore(kept); // each comes up in front: the window worked in stays there
                if app_windows().contains(&front) {
                    force_fg(front);
                }
                return;
            }
            let v: Vec<HWND> = app_windows().into_iter().filter(|&w| w != front && IsIconic(w) == 0).collect();
            minimize(&v);
            MINIMIZED_OTHERS.set(v);
        }
    }
}
