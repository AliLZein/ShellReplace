//! topbar: a click outside the open Alt+Tab grid closes it.
//!
//! The `WH_MOUSE_LL` hook runs on its own background thread so a busy bar paint can never stall the
//! hardware mouse pointer while Alt+Tab is open (#3022).

use super::*;
use std::sync::{atomic::{AtomicU32, AtomicU64, Ordering::{AcqRel, Acquire, Release}}, mpsc};
use windows_sys::Win32::System::Threading::{GetCurrentThread, GetCurrentThreadId, SetThreadPriority};

/// Grace window for a swallowed button-down waiting for its matching button-up after the grid closes.
/// If the release is lost (UAC desktop switch, RDP transition, hook interruption), the hook expires
/// instead of staying installed permanently.
const EATEN_TTL_MS: u64 = 2_000;
const SWEEP_MS: u32 = 500;
const THREAD_PRIORITY_HIGHEST: i32 = 2;
const MSG_SYNC: u32 = WM_APP + 1;
const MSG_SWEEP: u32 = WM_APP + 2;
const MSG_QUIT: u32 = WM_APP + 3;

#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
struct State {
    eaten: u8,     // buttons whose press it took: their release must not get through alone
    eaten_at: u64, // GetTickCount64() of the latest swallowed press
    epoch: u64,    // latest watch generation observed by the hook thread
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum HookAction { Pass, Swallow, CloseAndSwallow }

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct HookStep { action: HookAction, unhook: bool }

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum SyncAction { Keep, Install, Uninstall }

impl State {
    const EMPTY: Self = Self { eaten: 0, eaten_at: 0, epoch: 0 };

    fn expired(self, now: u64) -> bool { self.eaten != 0 && now.saturating_sub(self.eaten_at) >= EATEN_TTL_MS }
    fn clear(&mut self) { self.eaten = 0; self.eaten_at = 0; }
    fn clear_bit(&mut self, bit: u8) { self.eaten &= !bit; if self.eaten == 0 { self.eaten_at = 0; } }
    fn expire(&mut self, now: u64) { if self.expired(now) { self.clear(); } }

    /// Reconciles the hook thread with the UI thread's latest `watch()`/`unwatch()` request.
    fn on_sync(&mut self, wanted: bool, watch_gen: u64, hooked: bool, now: u64) -> SyncAction {
        if wanted {
            if watch_gen != self.epoch {
                self.epoch = watch_gen;
                if !hooked || self.expired(now) { self.clear(); }
            }
            if hooked { SyncAction::Keep } else { SyncAction::Install }
        } else {
            self.epoch = watch_gen;
            self.expire(now);
            if hooked && self.eaten == 0 { SyncAction::Uninstall } else { SyncAction::Keep }
        }
    }

    /// Periodic sweep: clears expired swallowed presses and reports whether a lingering hook can go.
    fn on_sweep(&mut self, wanted: bool, sw_visible: bool, hooked: bool, now: u64) -> SyncAction {
        if !hooked { return SyncAction::Keep; }
        self.expire(now);
        if (!wanted || !sw_visible) && self.eaten == 0 { SyncAction::Uninstall } else { SyncAction::Keep }
    }

    fn on_mouse(&mut self, bit: u8, down: bool, wanted: bool, sw_visible: bool, outside_ok: bool, now: u64) -> HookStep {
        self.expire(now);
        let active = wanted && sw_visible;
        if down && bit != 0 && active {
            if outside_ok {
                self.eaten |= bit;
                self.eaten_at = now;
                return HookStep { action: HookAction::CloseAndSwallow, unhook: false };
            }
            self.clear_bit(bit);
            return HookStep { action: HookAction::Pass, unhook: false };
        }
        if down && bit != 0 && !active && (self.eaten & bit) != 0 {
            // A fresh press of the same button while hidden proves its earlier release was lost.
            self.clear_bit(bit);
            return HookStep { action: HookAction::Pass, unhook: self.eaten == 0 };
        }
        if !down && bit != 0 && (self.eaten & bit) != 0 {
            self.clear_bit(bit);
            return HookStep { action: HookAction::Swallow, unhook: !active && self.eaten == 0 };
        }
        HookStep { action: HookAction::Pass, unhook: !active && self.eaten == 0 }
    }
}

struct Worker { tid: u32, handle: Option<thread::JoinHandle<()>> }

static WANTED: AtomicBool = AtomicBool::new(false);
static WATCH_GEN: AtomicU64 = AtomicU64::new(0);
static TARGET_SW: AtomicIsize = AtomicIsize::new(0);
static HOOKED: AtomicBool = AtomicBool::new(false);
static WORKER_TID: AtomicU32 = AtomicU32::new(0);
static WORKER: Mutex<Option<Worker>> = Mutex::new(None);

thread_local! {
    static WORKER_HOOK: Cell<HHOOK> = const { Cell::new(null_mut()) };
    static WORKER_TIMER: Cell<usize> = const { Cell::new(0) };
    static WORKER_STATE: Cell<State> = const { Cell::new(State::EMPTY) };
}

unsafe fn worker_install() {
    if !WORKER_HOOK.get().is_null() { return; }
    let h = SetWindowsHookExW(WH_MOUSE_LL, Some(outside_hook), GetModuleHandleW(null()), 0);
    WORKER_HOOK.set(h);
    HOOKED.store(!h.is_null(), Release);
    if !h.is_null() && WORKER_TIMER.get() == 0 { WORKER_TIMER.set(SetTimer(null_mut(), 0, SWEEP_MS, None)); }
}

unsafe fn worker_unhook() {
    let h = WORKER_HOOK.replace(null_mut());
    HOOKED.store(false, Release);
    if !h.is_null() { UnhookWindowsHookEx(h); }
    let t = WORKER_TIMER.replace(0);
    if t != 0 { KillTimer(null_mut(), t); }
}

/// Only while the grid is open: a click outside it closes it exactly as Esc does. The click is taken away, so it neither
/// presses anything nor moves the focus. Runs on the dedicated hook thread and never touches UI-thread state.
unsafe extern "system" fn outside_hook(n: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    if n >= 0 {
        let (bit, down) = match w as u32 {
            WM_LBUTTONDOWN => (1, true), WM_LBUTTONUP => (1, false),
            WM_RBUTTONDOWN => (2, true), WM_RBUTTONUP => (2, false),
            WM_MBUTTONDOWN => (4, true), WM_MBUTTONUP => (4, false),
            _ => (0, false),
        };
        let wanted = WANTED.load(Acquire);
        if bit == 0 && wanted && WORKER_STATE.with(|s| s.get().eaten == 0) {
            return CallNextHookEx(null_mut(), n, w, l);
        }
        let sw = TARGET_SW.load(Acquire) as HWND;
        let sw_visible = !sw.is_null() && IsWindowVisible(sw) != 0;
        let outside_ok = if down && bit != 0 && wanted && sw_visible {
            let (p, mut r) = ((*(l as *const MSLLHOOKSTRUCT)).pt, zeroed::<RECT>());
            GetWindowRect(sw, &mut r);
            let outside = p.x < r.left || p.x >= r.right || p.y < r.top || p.y >= r.bottom;
            // the Task View button closes it itself: closing here too would let its release open the grid again
            outside && !HOT_TASKVIEW.load(Relaxed)
        } else { false };
        let step = WORKER_STATE.with(|s| {
            let mut st = s.get();
            let step = st.on_mouse(bit, down, wanted, sw_visible, outside_ok, GetTickCount64());
            s.set(st);
            step
        });
        if step.unhook { worker_unhook(); }
        match step.action {
            HookAction::CloseAndSwallow => {
                SWITCHING.store(false, Relaxed);
                PostMessageW(BAR.load(Relaxed) as HWND, ALT_UP, 1, 0);
                return 1;
            }
            HookAction::Swallow => return 1,
            HookAction::Pass => {}
        }
    }
    CallNextHookEx(null_mut(), n, w, l)
}

#[allow(clippy::too_many_arguments)]
unsafe fn run_worker_loop(
    wanted: &AtomicBool, watch_gen: &AtomicU64,
    mut is_hooked: impl FnMut() -> bool, mut install: impl FnMut(), mut uninstall: impl FnMut(),
    mut is_visible: impl FnMut() -> bool, mut now: impl FnMut() -> u64,
    mut with_state: impl FnMut(&mut dyn FnMut(&mut State)),
) {
    let mut msg: MSG = zeroed();
    while winrust_common::msg::next(&mut msg) {
        match msg.message {
            MSG_SYNC => {
                let (w, g, h, t) = (wanted.load(Acquire), watch_gen.load(Acquire), is_hooked(), now());
                let mut action = SyncAction::Keep;
                with_state(&mut |st| action = st.on_sync(w, g, h, t));
                match action { SyncAction::Install => install(), SyncAction::Uninstall => uninstall(), SyncAction::Keep => {} }
            }
            MSG_SWEEP | WM_TIMER if is_hooked() => {
                let (w, v, t) = (wanted.load(Acquire), is_visible(), now());
                let mut action = SyncAction::Keep;
                with_state(&mut |st| action = st.on_sweep(w, v, true, t));
                if action == SyncAction::Uninstall { uninstall(); }
            }
            MSG_QUIT => break,
            _ => {}
        }
    }
    uninstall();
}

unsafe fn ensure_worker() -> Option<u32> {
    let tid = WORKER_TID.load(Acquire);
    if tid != 0 { return Some(tid); }
    let mut slot = WORKER.lock().unwrap();
    if let Some(w) = slot.as_ref() {
        if w.handle.as_ref().is_some_and(|h| !h.is_finished()) { return Some(w.tid); }
        if let Some(mut dead) = slot.take() { if let Some(h) = dead.handle.take() { let _ = h.join(); } }
    }
    let (tx, rx) = mpsc::sync_channel::<u32>(1);
    let handle = thread::Builder::new().name("topbar-outside-click".into()).spawn(move || {
        SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
        let mut msg: MSG = zeroed();
        PeekMessageW(&mut msg, null_mut(), 0, 0, PM_NOREMOVE);
        let tid = GetCurrentThreadId();
        let _ = tx.send(tid);
        run_worker_loop(
            &WANTED, &WATCH_GEN,
            || !WORKER_HOOK.get().is_null(), || worker_install(), || worker_unhook(),
            || { let sw = TARGET_SW.load(Acquire) as HWND; !sw.is_null() && IsWindowVisible(sw) != 0 },
            || GetTickCount64(),
            |f| WORKER_STATE.with(|s| { let mut st = s.get(); f(&mut st); s.set(st); }),
        );
        WORKER_STATE.set(State::EMPTY);
        let _ = WORKER_TID.compare_exchange(tid, 0, AcqRel, Relaxed);
    }).ok()?;
    let tid = rx.recv().ok()?;
    WORKER_TID.store(tid, Release);
    *slot = Some(Worker { tid, handle: Some(handle) });
    Some(tid)
}

/// Removes the hook, unless a recent swallowed press is still waiting for its release (the hook or sweep removes it).
pub(super) unsafe fn unwatch() {
    WANTED.store(false, Release);
    let tid = WORKER_TID.load(Acquire);
    if tid != 0 { PostThreadMessageW(tid, MSG_SYNC, 0, 0); }
}

/// Clears expired swallowed-press state on the bar timer and removes any lingering hook once the grid is hidden.
pub(super) unsafe fn sweep() {
    if !HOOKED.load(Acquire) { return; }
    let tid = WORKER_TID.load(Acquire);
    if tid != 0 { PostThreadMessageW(tid, MSG_SWEEP, 0, 0); }
}

pub(super) unsafe fn watch() {
    TARGET_SW.store(SWWND.get() as isize, Release);
    WATCH_GEN.fetch_add(1, AcqRel);
    WANTED.store(true, Release);
    if let Some(tid) = ensure_worker() { PostThreadMessageW(tid, MSG_SYNC, 0, 0); }
}

/// Cleanly stops the background mouse-hook thread when the bar exits.
pub(super) unsafe fn shutdown() {
    WANTED.store(false, Release);
    let worker = WORKER.lock().unwrap().take();
    WORKER_TID.store(0, Release);
    if let Some(mut w) = worker {
        PostThreadMessageW(w.tid, MSG_QUIT, 0, 0);
        if let Some(h) = w.handle.take() { let _ = h.join(); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, atomic::{AtomicIsize, AtomicUsize}};
    use std::time::{Duration, Instant};

    #[test]
    fn normal_outside_click_defers_unwatch_until_button_up() {
        let mut st = State::default();
        assert_eq!(st.on_sync(true, 1, false, 1_000), SyncAction::Install);
        // Click outside while switcher is visible: swallow down and request close, keep hook installed.
        let step = st.on_mouse(1, true, true, true, true, 1_050);
        assert_eq!(step, HookStep { action: HookAction::CloseAndSwallow, unhook: false });
        assert_eq!(st.eaten, 1);
        // alt_done calls unwatch() while button is still held within the grace window: defer unhook.
        assert_eq!(st.on_sync(false, 1, true, 1_060), SyncAction::Keep);
        // Intermediate mouse moves while hidden keep waiting for the release within TTL.
        assert_eq!(st.on_mouse(0, false, false, false, false, 1_100), HookStep { action: HookAction::Pass, unhook: false });
        assert_eq!(st.on_sweep(false, false, true, 1_500), SyncAction::Keep);
        // Matching button-up arrives while hidden: swallow it and unhook.
        assert_eq!(st.on_mouse(1, false, false, false, false, 1_550), HookStep { action: HookAction::Swallow, unhook: true });
        assert_eq!(st.eaten, 0);
    }

    #[test]
    fn lost_button_up_expires_on_sweep_and_subsequent_mouse_event() {
        // Case 1: no further mouse events arrive -> periodic sweep clears eaten state and unhooks after TTL.
        let mut st = State::default();
        assert_eq!(st.on_sync(true, 1, false, 100), SyncAction::Install);
        assert_eq!(st.on_mouse(1, true, true, true, true, 1_000).action, HookAction::CloseAndSwallow);
        assert_eq!(st.on_sync(false, 1, true, 1_010), SyncAction::Keep);
        assert_eq!(st.on_sweep(false, false, true, 1_000 + EATEN_TTL_MS - 1), SyncAction::Keep);
        assert_eq!(st.on_sweep(false, false, true, 1_000 + EATEN_TTL_MS), SyncAction::Uninstall);
        assert_eq!(st.eaten, 0);

        // Case 2: a subsequent mouse event (e.g. move) after TTL expires clears eaten state and unhooks.
        let mut st = State::default();
        assert_eq!(st.on_sync(true, 1, false, 100), SyncAction::Install);
        assert_eq!(st.on_mouse(2, true, true, true, true, 2_000).action, HookAction::CloseAndSwallow);
        assert_eq!(st.on_sync(false, 1, true, 2_010), SyncAction::Keep);
        let step = st.on_mouse(0, false, false, false, false, 2_000 + EATEN_TTL_MS);
        assert_eq!(step, HookStep { action: HookAction::Pass, unhook: true });
        assert_eq!(st.eaten, 0);
    }

    #[test]
    fn lost_button_up_clears_immediately_on_same_button_press_while_hidden() {
        let mut st = State::default();
        assert_eq!(st.on_sync(true, 1, false, 100), SyncAction::Install);
        assert_eq!(st.on_mouse(1, true, true, true, true, 1_000).action, HookAction::CloseAndSwallow);
        assert_eq!(st.on_sync(false, 1, true, 1_010), SyncAction::Keep);
        // Button-up was lost (e.g. UAC closed quickly); user presses the same button again while hidden.
        let step = st.on_mouse(1, true, false, false, false, 1_400);
        assert_eq!(step, HookStep { action: HookAction::Pass, unhook: true });
        assert_eq!(st.eaten, 0);
    }

    #[test]
    fn rapid_watch_unwatch_generations_never_leak_or_keep_stale_eaten_state() {
        // Watch followed immediately by unwatch before worker wakes: never installs a hook.
        let mut st = State::default();
        assert_eq!(st.on_sync(false, 1, false, 100), SyncAction::Keep);
        assert_eq!(st.epoch, 1);

        // Unwatch called after TTL expires does not defer.
        let mut st = State::default();
        assert_eq!(st.on_sync(true, 1, false, 100), SyncAction::Install);
        st.on_mouse(4, true, true, true, true, 500);
        assert_eq!(st.on_sync(false, 1, true, 500 + EATEN_TTL_MS), SyncAction::Uninstall);
        assert_eq!(st.eaten, 0);

        // New watch generation clears expired eaten state when hooked, and always clears when unhooked.
        let mut st = State { eaten: 1, eaten_at: 500, epoch: 1 };
        assert_eq!(st.on_sync(true, 2, true, 500 + EATEN_TTL_MS), SyncAction::Keep);
        assert_eq!(st.eaten, 0);
        let mut st = State { eaten: 2, eaten_at: 900, epoch: 1 };
        assert_eq!(st.on_sync(true, 2, false, 950), SyncAction::Install);
        assert_eq!(st.eaten, 0);
        // Unwatch right after opening (before ShowWindow hides sw) still uninstalls when nothing was eaten.
        assert_eq!(st.on_sync(false, 2, true, 960), SyncAction::Uninstall);
    }

    #[test]
    fn sweep_never_unhooks_while_switcher_is_wanted_and_visible() {
        let mut st = State { eaten: 1, eaten_at: 100, epoch: 1 };
        // Even after TTL expires, keep the hook installed while the switcher is still wanted and visible.
        assert_eq!(st.on_sweep(true, true, true, 100 + EATEN_TTL_MS), SyncAction::Keep);
        assert_eq!(st.eaten, 0);
        // Once hidden (or unwatched), sweep removes the hook.
        assert_eq!(st.on_sweep(true, false, true, 100 + EATEN_TTL_MS + 10), SyncAction::Uninstall);
        assert_eq!(st.on_sweep(false, true, true, 100 + EATEN_TTL_MS + 10), SyncAction::Uninstall);
    }

    #[test]
    fn worker_thread_handles_rapid_watch_unwatch_sweep_and_clean_shutdown() {
        unsafe {
            let wanted = Arc::new(AtomicBool::new(false));
            let watch_gen = Arc::new(AtomicU64::new(0));
            let visible = Arc::new(AtomicBool::new(true));
            let clock = Arc::new(AtomicU64::new(1_000));
            let active = Arc::new(AtomicIsize::new(0));
            let installs = Arc::new(AtomicUsize::new(0));
            let uninstalls = Arc::new(AtomicUsize::new(0));
            let (tx, rx) = mpsc::sync_channel::<u32>(1);

            let (w, g, v, clk, act, ins, unins) = (
                wanted.clone(), watch_gen.clone(), visible.clone(), clock.clone(),
                active.clone(), installs.clone(), uninstalls.clone(),
            );
            let handle = thread::spawn(move || {
                let mut msg: MSG = zeroed();
                PeekMessageW(&mut msg, null_mut(), 0, 0, PM_NOREMOVE);
                let _ = tx.send(GetCurrentThreadId());
                let hooked = Cell::new(false);
                let mut state = State::EMPTY;
                run_worker_loop(
                    &w,
                    &g,
                    || hooked.get(),
                    || {
                        assert!(!hooked.get(), "double hook install");
                        hooked.set(true);
                        act.fetch_add(1, AcqRel);
                        ins.fetch_add(1, AcqRel);
                    },
                    || {
                        if hooked.replace(false) {
                            act.fetch_sub(1, AcqRel);
                            unins.fetch_add(1, AcqRel);
                        }
                    },
                    || v.load(Acquire),
                    || clk.load(Acquire),
                    |f| f(&mut state),
                );
            });
            let tid = rx.recv_timeout(Duration::from_secs(2)).expect("worker thread id");
            let wait_for = |pred: &dyn Fn() -> bool| {
                let start = Instant::now();
                while !pred() && start.elapsed() < Duration::from_secs(2) {
                    thread::sleep(Duration::from_millis(5));
                }
                assert!(pred(), "timed out waiting for worker state");
            };

            // Watch installs hook on the background thread.
            watch_gen.fetch_add(1, AcqRel);
            wanted.store(true, Release);
            assert_ne!(PostThreadMessageW(tid, MSG_SYNC, 0, 0), 0);
            wait_for(&|| active.load(Acquire) == 1);

            // Rapid unwatch/watch/unwatch burst settles cleanly at 0 active hooks.
            for _ in 0..20 {
                wanted.store(false, Release);
                PostThreadMessageW(tid, MSG_SYNC, 0, 0);
                watch_gen.fetch_add(1, AcqRel);
                wanted.store(true, Release);
                PostThreadMessageW(tid, MSG_SYNC, 0, 0);
            }
            wanted.store(false, Release);
            PostThreadMessageW(tid, MSG_SYNC, 0, 0);
            wait_for(&|| active.load(Acquire) == 0);

            // Re-watch, then hide window without unwatch -> sweep uninstalls the hook.
            watch_gen.fetch_add(1, AcqRel);
            wanted.store(true, Release);
            PostThreadMessageW(tid, MSG_SYNC, 0, 0);
            wait_for(&|| active.load(Acquire) == 1);
            visible.store(false, Release);
            clock.fetch_add(EATEN_TTL_MS, AcqRel);
            PostThreadMessageW(tid, MSG_SWEEP, 0, 0);
            wait_for(&|| active.load(Acquire) == 0);

            // Re-watch, then shut down while hooked -> clean uninstall on exit, zero leaks.
            visible.store(true, Release);
            watch_gen.fetch_add(1, AcqRel);
            wanted.store(true, Release);
            PostThreadMessageW(tid, MSG_SYNC, 0, 0);
            wait_for(&|| active.load(Acquire) == 1);
            PostThreadMessageW(tid, MSG_QUIT, 0, 0);
            handle.join().expect("worker joined cleanly");

            assert_eq!(active.load(Acquire), 0);
            assert_eq!(installs.load(Acquire), uninstalls.load(Acquire));
            assert!(installs.load(Acquire) >= 3);
        }
    }
}
