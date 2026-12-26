//! When a fullscreen window counts as left, with no Windows call.

const FRONT_STABLE_MS: u64 = 200;

/// A full screen window that is minimized or hidden while another program's window holds the front has been left (Win key,
/// Win+D, the game stepped aside): no game mode switch looks like that, so the bar need not wait out the settling time.
/// `stable_ms` is how long that other window has held the front.
pub(crate) fn left_for_real(minimized: bool, other_program_in_front: bool, stable_ms: u64) -> bool {
    minimized && other_program_in_front && stable_ms >= FRONT_STABLE_MS
}

/// Telegram Desktop's fullscreen media viewer closes by hiding its window and giving the front back to the chat window of
/// the same process (#2003): the viewer still exists and the foreground window is no other program, so neither the "gone"
/// nor the "another program" rule fires and the bar waited out the whole settling time. A hidden fullscreen window with a
/// shown, not minimized, not fullscreen window of its own program in front is the user back in that app: no wait. A game
/// switching modes keeps its window shown, or brings up a fullscreen window of its own.
pub(crate) fn back_to_own_window(hidden: bool, same_process: bool, fg_shown: bool, fg_minimized: bool, fg_fullscreen: bool) -> bool {
    hidden && same_process && fg_shown && !fg_minimized && !fg_fullscreen
}

/// Shell hook notifications that can signal a fullscreen transition without changing the foreground window (#3148):
/// HSHELL_WINDOWACTIVATED (4), HSHELL_RUDEAPPACTIVATED (0x8004), or HSHELL_WINDOWDESTROYED (2) for the tracked window.
pub(crate) fn shell_hook_checks_fullscreen(wp: usize, w: isize, fs_wnd: isize) -> bool {
    matches!(wp, 4 | 0x8004) || (wp == 2 && w != 0 && w == fs_wnd)
}

/// Keep the 250 ms watch running while auto-hide, dock, desktop-hide, active fullscreen, or exit-settling needs it.
pub(crate) fn needs_fs_poll(autohide: bool, dock: bool, desk_hide: bool, fullscreen: bool, fs_off_pending: bool) -> bool {
    autohide || dock || desk_hide || fullscreen || fs_off_pending
}

#[cfg(test)]
mod tests {
    use super::{needs_fs_poll, shell_hook_checks_fullscreen};

    #[test]
    fn shell_hook_triggers_fullscreen_check_on_activation_and_tracked_destroy() {
        assert!(shell_hook_checks_fullscreen(4, 100, 0));
        assert!(shell_hook_checks_fullscreen(0x8004, 100, 0));
        assert!(shell_hook_checks_fullscreen(2, 100, 100));
        assert!(!shell_hook_checks_fullscreen(2, 200, 100));
        assert!(!shell_hook_checks_fullscreen(2, 0, 0));
        assert!(!shell_hook_checks_fullscreen(0x8006, 100, 100));
    }

    #[test]
    fn fs_poll_stays_active_while_fullscreen_even_without_autohide() {
        assert!(needs_fs_poll(false, false, false, true, false));
        assert!(needs_fs_poll(false, false, false, false, true));
        assert!(needs_fs_poll(true, false, false, false, false));
        assert!(!needs_fs_poll(false, false, false, false, false));
    }
}
