//! Recovery from a Win or Alt release the hook never saw (#3098).

use super::*;

/// Everything `kb_hook` has to reset when its Win view goes stale - a Win release was lost and the system
/// says both physical Win keys are up (#3098). The swallow bits belong to that state: leaving
/// `SWALLOWED_WIN` set made the hook eat every later non-modifier key, the "keyboard dead inside the
/// game" report.
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub(in crate::run) struct WinStaleReset {
    pub win_down: u8,
    pub win_held: u32,
    pub win_alone: bool,
    pub swallowed_win: u8,
    pub clear_swallowed_keys: bool,
}

/// `Some` when the hook still tracks a Win key as held (`seen != 0`) but Windows holds neither
/// (`system == 0`): a release went missing (Secure Desktop, Game Bar, a fullscreen focus fight), so
/// every piece of Win state is stale - the swallow bits included.
pub(in crate::run) fn win_reset_if_stale(seen: u8, system: u8) -> Option<WinStaleReset> {
    (seen != 0 && system == 0)
        .then_some(WinStaleReset { win_down: 0, win_held: 0, win_alone: false, swallowed_win: 0, clear_swallowed_keys: true })
}

/// Tracks `ALT_DOWN` and recovers a stuck Alt release (or stale `ALT_DOWN`) on real non-Alt key-downs.
pub(in crate::run) unsafe fn track_alt_key(vk: u32, down: bool, injected: bool) -> bool {
    let prev = ALT_DOWN.load(Relaxed);
    let next = super::hook_match::alt_down_after(prev, vk, down);
    if next != prev {
        ALT_DOWN.store(next, Relaxed);
        return false;
    }
    if matches!(vk as u16, VK_LMENU | VK_RMENU | VK_MENU) || !down || injected || SWITCHING.load(Relaxed) {
        return false;
    }
    let sys = (GetAsyncKeyState(VK_LMENU as i32) < 0) as u8 | ((GetAsyncKeyState(VK_RMENU as i32) < 0) as u8) << 1;
    let stuck = super::hook_match::alt_recovery_mask(next, sys, GetAsyncKeyState(VK_CONTROL as i32) < 0, REMOTE_FG.load(Relaxed), false);
    if stuck != 0 {
        let mut queued = false;
        for (bit, vk, ext) in [(1, VK_LMENU, false), (2, VK_RMENU, true)] {
            if stuck & bit != 0 { queued |= queue_release(vk, ext); }
        }
        if queued { return true; }
    }
    if next != 0 && sys == 0 {
        ALT_DOWN.store(0, Relaxed);
    }
    false
}
