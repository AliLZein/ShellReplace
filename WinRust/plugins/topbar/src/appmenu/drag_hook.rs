//! Dedicated low-level mouse hook thread for middle-click monitor hopping during window drags (#314).
//! Keeping `WH_MOUSE_LL` off the main bar UI thread prevents bar timers, window events, and preview
//! repaints from stalling Windows' Raw Input Thread and lagging dragged windows (#3135).

use super::monitor::{monitors, next_spot};
use super::*;
use std::sync::{
    Mutex,
    atomic::{AtomicBool, Ordering},
};
use windows_sys::Win32::{
    System::Threading::{GetCurrentThread, GetCurrentThreadId, SetThreadPriority},
    UI::HiDpi::{DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext},
};

const WM_SYNC_DRAG_HOOK: u32 = WM_APP + 1;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum StartEffect {
    Spawn,
    Wake(u32),
    PendingStart,
    StopWake(u32),
    Noop,
}

#[derive(Clone, PartialEq, Eq, Debug)]
enum WorkerAction {
    Install(Vec<[i32; 4]>),
    Refresh(Vec<[i32; 4]>),
    Uninstall,
    Noop,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum HookOutcome {
    Pass,
    Swallow,
    WarpAndSwallow(i32, i32),
}

struct DragHookCtrl {
    want: bool,
    monitors: Vec<[i32; 4]>,
    thread_id: u32,
    started: bool,
}

impl DragHookCtrl {
    const fn new() -> Self {
        Self { want: false, monitors: Vec::new(), thread_id: 0, started: false }
    }

    fn request_start(&mut self, mons: Vec<[i32; 4]>) -> StartEffect {
        if mons.len() <= 1 {
            return self.request_stop().map_or(StartEffect::Noop, StartEffect::StopWake);
        }
        self.want = true;
        self.monitors = mons;
        if !self.started {
            self.started = true;
            StartEffect::Spawn
        } else if self.thread_id != 0 {
            StartEffect::Wake(self.thread_id)
        } else {
            StartEffect::PendingStart
        }
    }

    fn mark_spawn_failed(&mut self) {
        self.started = false;
        self.want = false;
        self.monitors.clear();
    }

    fn request_stop(&mut self) -> Option<u32> {
        let was = self.want;
        self.want = false;
        self.monitors.clear();
        (was && self.thread_id != 0).then_some(self.thread_id)
    }

    fn reconcile(&mut self, tid: u32, hook_installed: bool) -> WorkerAction {
        self.thread_id = tid;
        match (self.want, hook_installed) {
            (true, false) => WorkerAction::Install(self.monitors.clone()),
            (true, true) => WorkerAction::Refresh(self.monitors.clone()),
            (false, true) => WorkerAction::Uninstall,
            (false, false) => WorkerAction::Noop,
        }
    }
}

fn handle_mouse_event(msg: usize, active: bool, pt: (i32, i32), mons: &[[i32; 4]]) -> HookOutcome {
    if msg != WM_MBUTTONDOWN as usize && msg != WM_MBUTTONUP as usize {
        return HookOutcome::Pass;
    }
    if !active {
        return HookOutcome::Pass;
    }
    match next_spot(pt, mons) {
        Some((x, y)) if msg == WM_MBUTTONDOWN as usize => HookOutcome::WarpAndSwallow(x, y),
        Some(_) => HookOutcome::Swallow,
        None => HookOutcome::Pass,
    }
}

static DRAG_ACTIVE: AtomicBool = AtomicBool::new(false);
static DRAG_CTRL: Mutex<DragHookCtrl> = Mutex::new(DragHookCtrl::new());

thread_local! {
    static HOOK_MONITORS: RefCell<Vec<[i32; 4]>> = const { RefCell::new(Vec::new()) };
}

/// Low-level mouse hook running on the dedicated `drag-hook` thread.
/// `WM_MOUSEMOVE` returns immediately via `CallNextHookEx` with zero locking and zero UI-thread involvement.
unsafe extern "system" fn drag_hook(n: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if n >= 0
        && (w == WM_MBUTTONDOWN as usize || w == WM_MBUTTONUP as usize)
        && DRAG_ACTIVE.load(Ordering::Acquire)
    {
        let p = (*(l as *const MSLLHOOKSTRUCT)).pt;
        let outcome = HOOK_MONITORS.with_borrow(|mons| handle_mouse_event(w, true, (p.x, p.y), mons));
        match outcome {
            HookOutcome::WarpAndSwallow(x, y) => {
                SetCursorPos(x, y);
                return 1; // the window under the pointer never sees the click
            }
            HookOutcome::Swallow => return 1,
            HookOutcome::Pass => {}
        }
    }
    CallNextHookEx(null_mut(), n, w, l)
}

unsafe fn sync_worker(tid: u32, hook: &mut HHOOK) {
    let action = DRAG_CTRL.lock().unwrap().reconcile(tid, !hook.is_null());
    match action {
        WorkerAction::Install(mons) => {
            HOOK_MONITORS.with_borrow_mut(|m| *m = mons);
            *hook = SetWindowsHookExW(WH_MOUSE_LL, Some(drag_hook), GetModuleHandleW(null()), 0);
        }
        WorkerAction::Refresh(mons) => {
            HOOK_MONITORS.with_borrow_mut(|m| *m = mons);
        }
        WorkerAction::Uninstall => {
            HOOK_MONITORS.with_borrow_mut(Vec::clear);
            if !hook.is_null() {
                UnhookWindowsHookEx(*hook);
                *hook = null_mut();
            }
        }
        WorkerAction::Noop => {}
    }
}

unsafe fn drag_hook_thread() {
    // Same priority as `kb_hook`: mouse input must never stall behind background work.
    SetThreadPriority(GetCurrentThread(), 15); // THREAD_PRIORITY_TIME_CRITICAL
    SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    let mut msg: MSG = zeroed();
    PeekMessageW(&mut msg, null_mut(), 0, 0, PM_NOREMOVE); // create message queue before publishing tid
    let tid = GetCurrentThreadId();
    let mut hook: HHOOK = null_mut();
    sync_worker(tid, &mut hook);
    while winrust_common::msg::next(&mut msg) {
        if msg.message == WM_SYNC_DRAG_HOOK {
            sync_worker(tid, &mut hook);
        }
    }
    if !hook.is_null() {
        UnhookWindowsHookEx(hook);
    }
}

/// Enables or disables the multi-monitor drag middle-click watch on the dedicated hook thread.
pub(crate) unsafe fn drag_watch(on: bool) {
    if !on || GetSystemMetrics(SM_CMONITORS) <= 1 {
        DRAG_ACTIVE.store(false, Ordering::Release);
        let wake = DRAG_CTRL.lock().unwrap().request_stop();
        if let Some(tid) = wake {
            PostThreadMessageW(tid, WM_SYNC_DRAG_HOOK, 0, 0);
        }
        return;
    }
    let mons = monitors();
    if mons.len() <= 1 {
        DRAG_ACTIVE.store(false, Ordering::Release);
        let wake = DRAG_CTRL.lock().unwrap().request_stop();
        if let Some(tid) = wake {
            PostThreadMessageW(tid, WM_SYNC_DRAG_HOOK, 0, 0);
        }
        return;
    }
    DRAG_ACTIVE.store(true, Ordering::Release);
    let effect = DRAG_CTRL.lock().unwrap().request_start(mons);
    match effect {
        StartEffect::Spawn => {
            if std::thread::Builder::new().name("drag-hook".into()).spawn(|| unsafe { drag_hook_thread() }).is_err() {
                DRAG_ACTIVE.store(false, Ordering::Release);
                DRAG_CTRL.lock().unwrap().mark_spawn_failed();
            }
        }
        StartEffect::Wake(tid) | StartEffect::StopWake(tid) => {
            PostThreadMessageW(tid, WM_SYNC_DRAG_HOOK, 0, 0);
        }
        StartEffect::PendingStart | StartEffect::Noop => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TWO_MONS: [[i32; 4]; 2] = [[0, 0, 1920, 1080], [1920, 0, 3840, 1080]];
    const THREE_MONS: [[i32; 4]; 3] = [
        [0, 0, 1920, 1080],
        [1920, 0, 3840, 1080],
        [3840, -420, 4920, 1500],
    ];

    #[test]
    fn single_monitor_never_spawns_or_installs_drag_hook() {
        let mut ctrl = DragHookCtrl::new();
        assert_eq!(ctrl.request_start(vec![[0, 0, 1920, 1080]]), StartEffect::Noop);
        assert_eq!(ctrl.reconcile(42, false), WorkerAction::Noop);
        assert_eq!(ctrl.request_stop(), None);
    }

    #[test]
    fn start_refresh_and_stop_lifecycle_cleanly_manages_worker_hook() {
        let mut ctrl = DragHookCtrl::new();
        // First drag spawns the dedicated thread and installs the hook on reconcile.
        assert_eq!(ctrl.request_start(TWO_MONS.to_vec()), StartEffect::Spawn);
        assert_eq!(ctrl.reconcile(77, false), WorkerAction::Install(TWO_MONS.to_vec()));

        // A second start while installed refreshes cached monitors without tearing down the hook.
        assert_eq!(ctrl.request_start(THREE_MONS.to_vec()), StartEffect::Wake(77));
        assert_eq!(ctrl.reconcile(77, true), WorkerAction::Refresh(THREE_MONS.to_vec()));

        // Normal or aborted drag stop wakes the worker once and uninstalls the hook.
        assert_eq!(ctrl.request_stop(), Some(77));
        assert_eq!(ctrl.request_stop(), None); // idempotent: no redundant wake
        assert_eq!(ctrl.reconcile(77, true), WorkerAction::Uninstall);
        assert_eq!(ctrl.reconcile(77, false), WorkerAction::Noop);
    }

    #[test]
    fn stop_before_worker_ready_cancels_install_without_leaking_hook() {
        let mut ctrl = DragHookCtrl::new();
        assert_eq!(ctrl.request_start(TWO_MONS.to_vec()), StartEffect::Spawn);
        // Drag ends or aborts before the new thread publishes its thread_id.
        assert_eq!(ctrl.request_stop(), None);
        // When the worker thread initializes and reconciles, it sees want == false and never installs.
        assert_eq!(ctrl.reconcile(99, false), WorkerAction::Noop);

        // Next drag reuses the already-started thread cleanly.
        assert_eq!(ctrl.request_start(THREE_MONS.to_vec()), StartEffect::Wake(99));
        assert_eq!(ctrl.reconcile(99, false), WorkerAction::Install(THREE_MONS.to_vec()));
    }

    #[test]
    fn spawn_failure_resets_state_so_later_drag_can_retry() {
        let mut ctrl = DragHookCtrl::new();
        assert_eq!(ctrl.request_start(TWO_MONS.to_vec()), StartEffect::Spawn);
        ctrl.mark_spawn_failed();
        assert_eq!(ctrl.request_start(TWO_MONS.to_vec()), StartEffect::Spawn);
    }

    #[test]
    fn mouse_move_always_passes_and_inactive_hook_never_swallows_clicks() {
        // Mouse movement is never intercepted even while active.
        assert_eq!(handle_mouse_event(WM_MOUSEMOVE as usize, true, (500, 500), &THREE_MONS), HookOutcome::Pass);
        // Middle click while active warps to the next monitor and swallows both down & up.
        assert_eq!(
            handle_mouse_event(WM_MBUTTONDOWN as usize, true, (960, 540), &THREE_MONS),
            HookOutcome::WarpAndSwallow(2880, 540)
        );
        assert_eq!(handle_mouse_event(WM_MBUTTONUP as usize, true, (2880, 540), &THREE_MONS), HookOutcome::Swallow);
        // While an unhook message is in flight (`active == false`), clicks pass through untouched.
        assert_eq!(handle_mouse_event(WM_MBUTTONDOWN as usize, false, (960, 540), &THREE_MONS), HookOutcome::Pass);
        assert_eq!(handle_mouse_event(WM_MBUTTONUP as usize, false, (960, 540), &THREE_MONS), HookOutcome::Pass);
    }
}
