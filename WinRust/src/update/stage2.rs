//! Which Stage 2 action `autoupdate` takes after the release check, and so whether the UpdateLock is released.
//! Pure: a test target (std only), kept out of the Windows-only code in apply.rs.

/// What runs after `check()` in `autoupdate`.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Stage2 {
    /// Run the freshly swapped `WinRust.exe autoupdate apply` (or `autoupdate` for a legacy release) as a child
    /// process. The UpdateLock must be released first: the child acquires the same mutex itself.
    Child,
    /// Apply the embedded plugins in this process with `from_self`. The UpdateLock stays held.
    InProcess,
    /// Nothing to apply; the lock is released when `autoupdate` returns.
    Skip,
}

/// Picks the Stage 2 action. `swapped_self`: `check()` put in a new WinRust.exe; `standalone`: this exe is
/// `WinRust Updater.exe`; `check_ok`: the release check succeeded; `approved`: a manual update the user approved;
/// `plugins_pending`: version.txt names a version other than plugins.txt.
pub(crate) fn stage2_action(swapped_self: bool, standalone: bool, check_ok: bool, approved: bool, plugins_pending: bool) -> Stage2 {
    if swapped_self || (standalone && check_ok && plugins_pending) {
        Stage2::Child
    } else if (approved && !check_ok) || standalone {
        Stage2::Skip
    } else {
        Stage2::InProcess
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_swapped_self_runs_the_child_so_the_lock_is_released_first() {
        assert_eq!(stage2_action(true, false, true, false, false), Stage2::Child);
        assert_eq!(stage2_action(true, true, true, false, false), Stage2::Child);
        assert_eq!(stage2_action(true, false, true, true, true), Stage2::Child);
    }

    #[test]
    fn the_standalone_updater_runs_the_child_only_after_a_successful_check_with_plugins_pending() {
        assert_eq!(stage2_action(false, true, true, false, true), Stage2::Child);
        assert_eq!(stage2_action(false, true, true, false, false), Stage2::Skip);
        assert_eq!(stage2_action(false, true, false, false, true), Stage2::Skip);
    }

    #[test]
    fn in_process_apply_keeps_the_lock() {
        assert_eq!(stage2_action(false, false, true, false, false), Stage2::InProcess);
        assert_eq!(stage2_action(false, false, true, true, true), Stage2::InProcess);
        assert_eq!(stage2_action(false, false, false, false, false), Stage2::InProcess);
    }

    #[test]
    fn a_failed_manual_check_skips_stage_two() {
        assert_eq!(stage2_action(false, false, false, true, true), Stage2::Skip);
    }
}
