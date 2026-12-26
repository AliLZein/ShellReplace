//! Drag session lifecycle, cached monitor queries, and fast-path tick handling for `snapview`.

use super::*;
use super::cache::{MonitorSnap, PreviewAction, drop_edges, hover_edge, preview_transition};
use super::overlay::{PREVIEW, Pmv2, SHOWN, hide, refresh_accent, show_at, window};
use windows_sys::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};

/// Captures every monitor's physical rectangle, work area, and effective DPI once in PMv2.
unsafe fn snapshot_monitors() -> Vec<MonitorSnap> {
    unsafe extern "system" fn collect(mon: HMONITOR, _: HDC, _: *mut RECT, lp: LPARAM) -> windows_sys::core::BOOL {
        let mut mi: MONITORINFO = zeroed();
        mi.cbSize = size_of::<MONITORINFO>() as u32;
        if GetMonitorInfoW(mon, &mut mi) != 0 {
            let (mut dpi, mut dy) = (96u32, 0u32);
            GetDpiForMonitor(mon, MDT_EFFECTIVE_DPI, &mut dpi, &mut dy);
            (*(lp as *mut Vec<MonitorSnap>)).push(MonitorSnap::new(mi.rcMonitor, mi.rcWork, dpi as i32));
        }
        1
    }
    let _pm = Pmv2::enter();
    let mut mons = Vec::with_capacity(4);
    EnumDisplayMonitors(null_mut(), null(), Some(collect), &mut mons as *mut _ as LPARAM);
    mons
}

/// Runs `f` with the cached monitor snapshot, populating it once on demand if empty.
unsafe fn with_monitors<R>(f: impl FnOnce(&[MonitorSnap]) -> R) -> R {
    let empty = MONITORS.with_borrow(|m| m.is_empty());
    if empty {
        MONITORS.set(snapshot_monitors());
    }
    MONITORS.with_borrow(|m| f(m))
}

/// Drops the cached monitor geometry (called on `WM_DISPLAYCHANGE`).
pub(crate) fn invalidate_monitors() {
    MONITORS.with_borrow_mut(Vec::clear);
}

unsafe fn window_can_snap_now(w: HWND, resizable: bool) -> bool {
    if !resizable || IsWindowVisible(w) == 0 || IsZoomed(w) != 0 {
        return false;
    }
    let mut now: RECT = zeroed();
    GetWindowRect(w, &mut now) != 0 && !resized(FROM.get(), t(now))
}

/// Fast-path preview target on a timer tick: checks cached monitor margins in memory first and only
/// queries `w`'s geometry/state when the cursor actually lies in an active snap edge band.
unsafe fn hover_target(w: HWND) -> Option<(Edge, RECT)> {
    if crate::opt(crate::Opt::NoDragSnap) != 0 || !RESIZABLE.get() {
        return None;
    }
    let _pm = Pmv2::enter();
    let mut pt: POINT = zeroed();
    if GetCursorPos(&mut pt) == 0 {
        return None;
    }
    let candidate = with_monitors(|mons| hover_edge(pt, mons))?;
    window_can_snap_now(w, true).then_some(candidate)
}

/// Where a drop of window `w` now would put it, in physical pixels (None: no snap).
pub(crate) unsafe fn edge_target(w: HWND) -> Option<(Edge, RECT)> {
    if crate::opt(crate::Opt::NoDragSnap) != 0 {
        return None;
    }
    let _pm = Pmv2::enter();
    let mut pt: POINT = zeroed();
    if GetCursorPos(&mut pt) == 0 {
        return None;
    }
    let [rested, plain] = with_monitors(|mons| drop_edges(pt, mons));
    if rested.is_none() && plain.is_none() {
        return None;
    }
    let resizable = GetWindowLongW(w, GWL_STYLE) as u32 & WS_THICKFRAME != 0;
    if !window_can_snap_now(w, resizable) {
        return None;
    }
    drop_target(&DWELL.get(), rested, plain, GetTickCount64())
}

thread_local! {
    /// the dragged window and when its drag started (GetTickCount64)
    pub(super) static DRAG: Cell<Option<(isize, u64)>> = const { Cell::new(None) };
    /// `start` resets it, not `stop`: the drop still asks it after the watch has ended
    static DWELL: Cell<Dwell> = const { Cell::new(Dwell { on: None }) };
    /// the dragged window's rectangle when its drag started (physical pixels)
    static FROM: Cell<Rt> = const { Cell::new((0, 0, 0, 0)) };
    /// whether the dragged window has `WS_THICKFRAME`, read once on `start`
    static RESIZABLE: Cell<bool> = const { Cell::new(false) };
    /// monitors cached once at `MOVESIZESTART` (kept across `stop` so `edge_target` agrees with preview)
    static MONITORS: RefCell<Vec<MonitorSnap>> = const { RefCell::new(Vec::new()) };
}

/// A window starts moving or resizing (EVENT_SYSTEM_MOVESIZESTART): watch it.
pub(crate) unsafe fn start(w: HWND) {
    let p = window();
    if p.is_null() {
        return;
    }
    hide(p);
    DRAG.set(Some((w as isize, GetTickCount64())));
    DWELL.set(Dwell::default());
    let resizable = GetWindowLongW(w, GWL_STYLE) as u32 & WS_THICKFRAME != 0;
    RESIZABLE.set(resizable);
    let drag_snap = crate::opt(crate::Opt::NoDragSnap) == 0 && resizable;
    {
        let _pm = Pmv2::enter();
        let mut r: RECT = zeroed();
        GetWindowRect(w, &mut r);
        FROM.set(t(r));
    }
    if drag_snap {
        MONITORS.set(snapshot_monitors());
        refresh_accent();
    } else {
        MONITORS.with_borrow_mut(Vec::clear);
    }
    let interval = if drag_snap || crate::tiler::on() { TICK_MS } else { LIVENESS_TICK_MS };
    SetTimer(p, TIMER, interval, None);
}

/// The dragged window's rectangle when its drag started.
pub(crate) fn from() -> [i32; 4] {
    FROM.get().into()
}

unsafe fn clear_preview() {
    DRAG.set(None);
    let p = PREVIEW.get();
    if !p.is_null() {
        KillTimer(p, TIMER);
        hide(p);
    }
}

/// Reads the snap groups again when a window sent gliding has arrived.
pub(crate) unsafe fn refresh_later() {
    let p = window();
    if !p.is_null() {
        SetTimer(p, ARRIVED, 450, None);
    }
}

/// The drag ended (or must be given up): the preview goes away and the watch stops.
pub(crate) unsafe fn stop() {
    end_drag(|| clear_preview(), || crate::drag_watch(false));
}

/// Is `w`'s thread still in its move/size loop?
pub(crate) unsafe fn moving(w: HWND) -> bool {
    let tid = GetWindowThreadProcessId(w, null_mut());
    let mut gi: GUITHREADINFO = zeroed();
    gi.cbSize = size_of::<GUITHREADINFO>() as u32;
    tid != 0 && GetGUIThreadInfo(tid, &mut gi) != 0 && gi.flags & GUI_INMOVESIZE != 0
}

pub(super) unsafe fn on_tick() {
    let Some((w, t0)) = DRAG.get() else { return stop() };
    let w = w as HWND;
    let now = GetTickCount64();
    let exists = IsWindow(w) != 0;
    if !check_drag(
        Some(t0),
        now,
        exists,
        exists && moving(w),
        exists && IsHungAppWindow(w) != 0,
        || clear_preview(),
        || crate::drag_watch(false),
    ) {
        return;
    }
    // a tile resized by its border takes its neighbours along; it is not on its way to another place
    let target = if crate::tiler::on() {
        if IsWindowVisible(w) == 0 || crate::tiler::follow(w) {
            None
        } else {
            let edge = if crate::tiler::owns(w) { None } else { hover_target(w) };
            edge.or_else(|| crate::tiler::under_pointer(w).map(|r| (Edge::Max, r)))
        }
    } else {
        hover_target(w)
    };
    let mut d = DWELL.get();
    let r = tick(&mut d, target, now);
    DWELL.set(d);
    match preview_transition(SHOWN.get(), w as isize, r.map(t)) {
        PreviewAction::Noop => {}
        PreviewAction::Show(_) => show_at(w, r.unwrap()),
        PreviewAction::Hide => hide(PREVIEW.get()),
    }
}
