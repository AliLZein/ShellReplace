//! Desktop icons under a top bar: Explorer's desktop icon list (SysListView32) lays its grid out over the whole
//! monitor unless it is told the work area, so a new file on the Desktop (a download) is put in the first grid slot
//! at the screen's top-left corner — behind the bar when the bar sits on the top edge. Explorer's own taskbar sets
//! the list's work area (LVM_SETWORKAREAS); this does the same for the strip a top bar reserves, so Explorer itself
//! keeps new icons below the bar.
//!
//! Scope: only a fixed bar on the top edge needs this. The list is given the work area while such a bar is in place.
//! When the bar is moved to another edge or auto-hide is switched on, the whole monitor is given back — the area
//! Explorer's desktop icon list lays its grid out in when WinRust never touched it (undoing our top-bar work area);
//! a list we never changed is left alone. Every other layout decision stays Explorer's.
//!
//! The list lays its icons out again when the work area changes. Positions already inside the work area are put back
//! as they were; icons that were inside the bar's strip are left in the slots the list picked inside the work area.

use super::*;
use std::sync::Condvar;
use std::time::{Duration, Instant};
use windows_sys::Win32::System::{
    Diagnostics::Debug::{ReadProcessMemory, WriteProcessMemory},
    Memory::{MEM_COMMIT, MEM_RELEASE, MEM_RESERVE, PAGE_READWRITE, VirtualAllocEx, VirtualFreeEx},
};

const LVM_GETITEMCOUNT: u32 = 0x1004;
const LVM_SETITEMPOSITION: u32 = 0x100F;
const LVM_GETITEMPOSITION: u32 = 0x1010;
const LVM_SETWORKAREAS: u32 = 0x1041;
const SEND_TIMEOUT_MS: u32 = 100;
const SHUTDOWN_WAIT: Duration = Duration::from_millis(300);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Request {
    lv: isize,
    key: [i32; 4],
    whole_screen: bool,
}

impl Request {
    fn rect(self) -> RECT {
        RECT { left: self.key[0], top: self.key[1], right: self.key[2], bottom: self.key[3] }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SyncOutcome {
    Applied,
    Skipped,
    Failed(bool), // true if LVM_SETWORKAREAS already ran before a later message timed out
}

struct SyncState {
    done: Option<(isize, [i32; 4])>,
    modified_lv: Option<isize>,
    in_flight: Option<Request>,
    pending: Option<Request>,
    shutting_down: bool,
}

impl SyncState {
    const fn new() -> Self {
        Self { done: None, modified_lv: None, in_flight: None, pending: None, shutting_down: false }
    }

    fn needs_sync(&mut self, req: Request) -> bool {
        if self.done == Some((req.lv, req.key)) { return false; }
        // bar not on the top edge and this list was never changed by us: leave Explorer's own layout as it is
        if req.whole_screen && self.modified_lv != Some(req.lv) {
            self.done = Some((req.lv, req.key));
            return false;
        }
        true
    }

    fn enqueue(&mut self, req: Request) -> Option<Request> {
        if self.shutting_down { return None; }
        if let Some(cur) = self.in_flight {
            self.pending = (cur != req).then_some(req);
            return None;
        }
        if !self.needs_sync(req) { return None; }
        self.in_flight = Some(req);
        Some(req)
    }

    fn finish(&mut self, req: Request, outcome: SyncOutcome) -> Option<Request> {
        match outcome {
            SyncOutcome::Applied => {
                self.done = Some((req.lv, req.key));
                self.modified_lv = if req.whole_screen { self.modified_lv.filter(|&lv| lv != req.lv) } else { Some(req.lv) };
            }
            SyncOutcome::Skipped => self.done = Some((req.lv, req.key)),
            SyncOutcome::Failed(true) if !req.whole_screen => self.modified_lv = Some(req.lv),
            SyncOutcome::Failed(_) => {}
        }
        self.in_flight = None;
        if self.shutting_down { self.pending = None; return None; }
        let next = self.pending.take()?;
        if !self.needs_sync(next) { return None; }
        self.in_flight = Some(next);
        Some(next)
    }

    fn spawn_failed(&mut self) { self.in_flight = None; self.pending = None; }
    fn begin_shutdown(&mut self) { self.shutting_down = true; self.pending = None; }
    fn reset_target(&self) -> Option<isize> { self.in_flight.is_none().then_some(self.modified_lv).flatten() }

    fn finish_reset(&mut self, lv: isize, key: [i32; 4], outcome: SyncOutcome) {
        if matches!(outcome, SyncOutcome::Applied | SyncOutcome::Skipped) {
            self.done = Some((lv, key));
            if self.modified_lv == Some(lv) { self.modified_lv = None; }
        }
    }
}

static STATE: Mutex<SyncState> = Mutex::new(SyncState::new());
static IDLE: Condvar = Condvar::new();

thread_local! {
    static LIST: Cell<HWND> = const { Cell::new(null_mut()) }; // Explorer's desktop icon list
}

unsafe extern "system" fn find_view(top: HWND, _: LPARAM) -> i32 {
    let def = FindWindowExW(top, null_mut(), wide("SHELLDLL_DefView").as_ptr(), null());
    if !def.is_null() {
        let lv = FindWindowExW(def, null_mut(), wide("SysListView32").as_ptr(), null());
        if !lv.is_null() { LIST.set(lv); return 0; }
    }
    1
}

/// Explorer's desktop icon list: under Progman usually, on Windows 11 sometimes under a WorkerW window.
unsafe fn desktop_list() -> HWND {
    let cached = LIST.get();
    if !cached.is_null() && IsWindow(cached) != 0 { return cached; }
    let mut found = null_mut();
    let prog = FindWindowW(wide("Progman").as_ptr(), null());
    if !prog.is_null() {
        let def = FindWindowExW(prog, null_mut(), wide("SHELLDLL_DefView").as_ptr(), null());
        if !def.is_null() { found = FindWindowExW(def, null_mut(), wide("SysListView32").as_ptr(), null()); }
    }
    if found.is_null() {
        LIST.set(null_mut());
        EnumWindows(Some(find_view), 0);
        found = LIST.get();
    }
    LIST.set(found);
    found
}

enum Owner { Explorer(u32), Other, Unknown }

/// Checks whether the process owning `hwnd` is explorer.exe (WinRust's own desktop draws its icons itself and already
/// knows the work area).
unsafe fn owner_of(hwnd: HWND) -> Owner {
    let mut pid = 0u32;
    GetWindowThreadProcessId(hwnd, &mut pid);
    if pid == 0 { return Owner::Unknown; }
    let h = OpenProcess(0x1000, 0, pid); // PROCESS_QUERY_LIMITED_INFORMATION
    if h.is_null() { return Owner::Unknown; }
    let (mut buf, mut n) = ([0u16; 520], 520u32);
    let ok = QueryFullProcessImageNameW(h, 0, buf.as_mut_ptr(), &mut n) != 0;
    CloseHandle(h);
    if !ok { return Owner::Unknown; }
    if String::from_utf16_lossy(&buf[..n as usize]).to_lowercase().ends_with("explorer.exe") { Owner::Explorer(pid) } else { Owner::Other }
}

/// The work area the desktop icon list should have: the one the bar reserves while a fixed bar stands on the top
/// edge, the whole monitor otherwise (undoing our top-bar work area after the bar went to another edge or auto-hide
/// was switched on).
fn list_area(work: RECT, full: RECT, top_bar: bool) -> Option<RECT> {
    // Explorer's grid uses primary-screen coordinates; ignore secondary and uninitialized areas.
    (full.left <= work.left && work.left < work.right && work.right <= full.right
        && full.top <= work.top && work.top < work.bottom && work.bottom <= full.bottom)
        .then_some(if top_bar { work } else { full })
}

unsafe fn send_timeout(lv: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> Option<usize> {
    let mut res = 0usize;
    (SendMessageTimeoutW(lv, msg, wp, lp, SMTO_ABORTIFHUNG | SMTO_ERRORONEXIT, SEND_TIMEOUT_MS, &mut res) != 0).then_some(res)
}

unsafe fn sync_with_mem(lv: HWND, h: HANDLE, mem: *mut core::ffi::c_void, want: RECT) -> SyncOutcome {
    let Some(count) = send_timeout(lv, LVM_GETITEMCOUNT, 0, 0) else { return SyncOutcome::Failed(false); };
    let count = count as i32;
    let mut before: Vec<(i32, i32)> = Vec::new();
    if count > 0 && count <= 4096 {
        before.reserve(count as usize);
        for i in 0..count {
            let Some(got) = send_timeout(lv, LVM_GETITEMPOSITION, i as usize, mem as isize) else { return SyncOutcome::Failed(false); };
            let mut pt: POINT = zeroed();
            let ok = got != 0 && ReadProcessMemory(h, mem, &mut pt as *mut _ as *mut _, size_of::<POINT>(), null_mut()) != 0;
            before.push(if ok { (pt.x, pt.y) } else { (i32::MIN, i32::MIN) });
        }
    }
    let rc_buf = mem.cast::<u8>().add(256);
    if WriteProcessMemory(h, rc_buf as *mut core::ffi::c_void, &want as *const RECT as *const _, size_of::<RECT>(), null_mut()) == 0 {
        return SyncOutcome::Failed(false);
    }
    // an empty list gets the work area too: the first icon created later then lands inside it
    if send_timeout(lv, LVM_SETWORKAREAS, 1, rc_buf as isize).is_none() { return SyncOutcome::Failed(false); }
    // the list has re-laid its icons: put the ones that were already inside the work area back where they were
    for (i, &(x, y)) in before.iter().enumerate() {
        if x == i32::MIN || x < want.left || y < want.top || x >= want.right || y >= want.bottom { continue; }
        let lp = ((x as u32 & 0xffff) | ((y as u32 & 0xffff) << 16)) as isize;
        if send_timeout(lv, LVM_SETITEMPOSITION, i, lp).is_none() { return SyncOutcome::Failed(true); }
    }
    SyncOutcome::Applied
}

unsafe fn sync_list(lv: HWND, want: RECT) -> SyncOutcome {
    if IsWindow(lv) == 0 { return SyncOutcome::Failed(false); }
    let pid = match owner_of(lv) {
        Owner::Explorer(pid) => pid,
        Owner::Other => return SyncOutcome::Skipped,
        Owner::Unknown => return SyncOutcome::Failed(false),
    };
    let h = OpenProcess(0x0008 | 0x0010 | 0x0020, 0, pid); // VM_OPERATION | VM_READ | VM_WRITE
    if h.is_null() { return SyncOutcome::Failed(false); } // not cached: the next tick tries again
    let mem = VirtualAllocEx(h, null(), 4096, MEM_COMMIT | MEM_RESERVE, PAGE_READWRITE);
    if mem.is_null() { CloseHandle(h); return SyncOutcome::Failed(false); }
    let outcome = sync_with_mem(lv, h, mem, want);
    VirtualFreeEx(h, mem, 0, MEM_RELEASE);
    CloseHandle(h);
    outcome
}

unsafe fn worker_loop(mut req: Request) {
    loop {
        let outcome = sync_list(req.lv as HWND, req.rect());
        let next = {
            let mut s = STATE.lock().unwrap_or_else(|e| e.into_inner());
            let next = s.finish(req, outcome);
            if next.is_none() { IDLE.notify_all(); }
            next
        };
        let Some(n) = next else { return };
        req = n;
    }
}

/// Tells Explorer's desktop icon list the work area for the bar's current placement (see `list_area`) on a single-flight
/// background worker so a hung or restarting Explorer never blocks the UI thread. Cached only after the list was really
/// given the work area, so a timeout, process-open failure or allocation failure is tried again on the next tick.
pub(super) unsafe fn apply(work: RECT) {
    let (cx, cy) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
    let full = RECT { left: 0, top: 0, right: cx, bottom: cy };
    let Some(want) = list_area(work, full, at_top() && !i18n::style::autohide()) else { return };
    let lv = desktop_list();
    if lv.is_null() { return; }
    let key = [want.left, want.top, want.right, want.bottom];
    let req = Request { lv: lv as isize, key, whole_screen: key == [full.left, full.top, full.right, full.bottom] };
    let start = STATE.lock().unwrap_or_else(|e| e.into_inner()).enqueue(req);
    if let Some(first) = start && !shared::spawn(move || worker_loop(first)) {
        STATE.lock().unwrap_or_else(|e| e.into_inner()).spawn_failed();
        IDLE.notify_all();
    }
}

/// Called once a second: re-applies the work area when Explorer's desktop icon list was created again (an Explorer
/// restart), since the list exists only after the shell came up.
pub(super) unsafe fn ensure() {
    let (left, top, right, bottom) = BAR_WORK.get();
    apply(RECT { left, top, right, bottom });
}

/// Called on bar shutdown: stops new background syncs, waits briefly for an in-flight worker, and if we left Explorer's
/// desktop icon list with a top-bar work area, gives the whole monitor back using bounded-timeout messages.
pub(super) unsafe fn reset() {
    let deadline = Instant::now() + SHUTDOWN_WAIT;
    let lv = {
        let mut s = STATE.lock().unwrap_or_else(|e| e.into_inner());
        s.begin_shutdown();
        while s.in_flight.is_some() {
            let Some(left) = deadline.checked_duration_since(Instant::now()).filter(|d| !d.is_zero()) else { break };
            let (guard, res) = IDLE.wait_timeout(s, left).unwrap_or_else(|e| e.into_inner());
            s = guard;
            if res.timed_out() { break; }
        }
        s.reset_target()
    };
    let Some(lv) = lv else { return };
    let (cx, cy) = (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN));
    if cx <= 0 || cy <= 0 { return; }
    let outcome = sync_list(lv as HWND, RECT { left: 0, top: 0, right: cx, bottom: cy });
    STATE.lock().unwrap_or_else(|e| e.into_inner()).finish_reset(lv, [0, 0, cx, cy], outcome);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(r: RECT) -> (i32, i32, i32, i32) {
        (r.left, r.top, r.right, r.bottom)
    }

    fn req(lv: isize, key: [i32; 4], whole_screen: bool) -> Request {
        Request { lv, key, whole_screen }
    }

    #[test]
    fn a_top_bar_gets_its_work_area_and_anything_else_gets_the_whole_monitor_back() {
        let full = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
        let top = RECT { left: 0, top: 60, right: 1920, bottom: 1080 };
        let bottom = RECT { left: 0, top: 0, right: 1920, bottom: 1020 };
        let left = RECT { left: 60, top: 0, right: 1920, bottom: 1080 };
        for (x, y) in [(-1920, 0), (1920, 0), (0, -1080), (0, 1080)] {
            let other = RECT { left: x, top: y, right: x + 1920, bottom: y + 1080 };
            assert!(list_area(other, full, true).is_none());
        }
        assert_eq!(t(list_area(top, full, true).unwrap()), t(top)); // fixed top bar: the reserved strip
        assert_eq!(t(list_area(bottom, full, false).unwrap()), t(full)); // bar on another edge: undo the top-bar area
        assert_eq!(t(list_area(left, full, false).unwrap()), t(full)); // side bar: same
        assert_eq!(t(list_area(full, full, false).unwrap()), t(full)); // auto-hide switched on: same
    }

    #[test]
    fn success_marks_done_and_skips_redundant_ticks() {
        let mut s = SyncState::new();
        let top = req(10, [0, 48, 1920, 1080], false);
        assert_eq!(s.enqueue(top), Some(top));
        assert_eq!(s.finish(top, SyncOutcome::Applied), None);
        assert_eq!(s.done, Some((10, [0, 48, 1920, 1080])));
        assert_eq!(s.enqueue(top), None);
    }

    #[test]
    fn timeout_or_failure_does_not_mark_done_and_retries_next_tick() {
        let mut s = SyncState::new();
        let top = req(10, [0, 48, 1920, 1080], false);
        assert_eq!(s.enqueue(top), Some(top));
        assert_eq!(s.finish(top, SyncOutcome::Failed(false)), None);
        assert_eq!(s.done, None);
        assert_eq!(s.reset_target(), None);
        // next 1 s tick retries cleanly
        assert_eq!(s.enqueue(top), Some(top));
        // timeout on LVM_SETITEMPOSITION after LVM_SETWORKAREAS: still not DONE, but tracked for reset/undo
        assert_eq!(s.finish(top, SyncOutcome::Failed(true)), None);
        assert_eq!(s.done, None);
        assert_eq!(s.reset_target(), Some(10));
        assert_eq!(s.enqueue(top), Some(top));
    }

    #[test]
    fn newer_requests_during_flight_coalesce_and_rerun() {
        let mut s = SyncState::new();
        let r1 = req(10, [0, 40, 1920, 1080], false);
        let r2 = req(10, [0, 48, 1920, 1080], false);
        let r3 = req(20, [0, 56, 1920, 1080], false);
        assert_eq!(s.enqueue(r1), Some(r1));
        assert_eq!(s.enqueue(r2), None);
        assert_eq!(s.enqueue(r3), None); // replaces r2
        // finishing r1 immediately hands r3 to the worker (r2 was coalesced away)
        assert_eq!(s.finish(r1, SyncOutcome::Applied), Some(r3));
        assert_eq!(s.finish(r3, SyncOutcome::Applied), None);
        assert_eq!(s.done, Some((20, [0, 56, 1920, 1080])));
        assert_eq!(s.enqueue(r3), None);
    }

    #[test]
    fn identical_request_during_flight_does_not_spin_and_cancels_stale_pending() {
        let mut s = SyncState::new();
        let r1 = req(10, [0, 48, 1920, 1080], false);
        let r2 = req(10, [0, 60, 1920, 1080], false);
        assert_eq!(s.enqueue(r1), Some(r1));
        assert_eq!(s.enqueue(r1), None);
        assert_eq!(s.finish(r1, SyncOutcome::Failed(false)), None); // waits for next tick instead of looping

        assert_eq!(s.enqueue(r1), Some(r1));
        assert_eq!(s.enqueue(r2), None);
        assert_eq!(s.enqueue(r1), None); // reverted back to r1 while r1 is still in flight
        assert_eq!(s.finish(r1, SyncOutcome::Applied), None);
        assert_eq!(s.done, Some((10, [0, 48, 1920, 1080])));
    }

    #[test]
    fn whole_screen_leaves_untouched_list_alone_but_restores_modified_one() {
        let mut s = SyncState::new();
        let full = req(10, [0, 0, 1920, 1080], true);
        let top = req(10, [0, 48, 1920, 1080], false);
        // never changed by us: leave Explorer's layout alone
        assert_eq!(s.enqueue(full), None);
        assert_eq!(s.done, Some((10, [0, 0, 1920, 1080])));
        // move to top, then back to bottom while top is still in flight
        assert_eq!(s.enqueue(top), Some(top));
        assert_eq!(s.enqueue(full), None);
        assert_eq!(s.finish(top, SyncOutcome::Applied), Some(full));
        assert_eq!(s.finish(full, SyncOutcome::Applied), None);
        assert_eq!(s.reset_target(), None);
        assert_eq!(s.enqueue(full), None);
    }

    #[test]
    fn shutdown_stops_new_work_and_resets_modified_list_once_idle() {
        let mut s = SyncState::new();
        let top = req(10, [0, 48, 1920, 1080], false);
        let later = req(10, [0, 56, 1920, 1080], false);
        assert_eq!(s.enqueue(top), Some(top));
        assert_eq!(s.enqueue(later), None);
        s.begin_shutdown();
        assert_eq!(s.enqueue(later), None);
        assert_eq!(s.reset_target(), None); // still in flight
        // worker finishes top and drops queued work because shutdown started
        assert_eq!(s.finish(top, SyncOutcome::Applied), None);
        assert_eq!(s.reset_target(), Some(10));
        s.finish_reset(10, [0, 0, 1920, 1080], SyncOutcome::Applied);
        assert_eq!(s.reset_target(), None);
    }

    #[test]
    fn failed_worker_spawn_releases_flight_for_retry() {
        let mut s = SyncState::new();
        let top = req(10, [0, 48, 1920, 1080], false);
        assert_eq!(s.enqueue(top), Some(top));
        s.spawn_failed();
        assert_eq!(s.enqueue(top), Some(top));
    }
}
