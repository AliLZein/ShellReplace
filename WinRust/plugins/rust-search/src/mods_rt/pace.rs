//! When a timer block of a mod runs next.
use std::time::{Duration, Instant};

/// One interval after the time it was due, not after the time it ran: the tick (once a second) comes a few milliseconds early
/// or late, and a block due just after a tick would wait for the next one. Later than two ticks (sleep, a stall), missed runs
/// are dropped and the interval starts now.
pub(super) fn next_run(due: Instant, every: f64, now: Instant) -> Instant {
    let late = now.saturating_duration_since(due);
    let from = if late < Duration::from_secs(2) { due } else { now };
    from + Duration::from_secs_f64(every)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Runs of a block with interval `every`, first due after one interval, when the timer is handled at these times (seconds).
    fn runs(every: f64, ticks: &[f64]) -> Vec<f64> {
        let start = Instant::now();
        let at = |s: f64| start + Duration::from_secs_f64(s);
        let mut next = at(every);
        ticks.iter().copied().filter(|&t| {
            let due = at(t) >= next;
            if due {
                next = next_run(next, every, at(t));
            }
            due
        }).collect()
    }

    #[test]
    fn a_late_tick_costs_no_run() {
        let ticks = [1.0, 2.012, 3.003, 4.015, 5.002, 6.0];
        assert_eq!(runs(1.0, &ticks), ticks, "every second");
        // the first tick came a moment early, so each run is due just before the next one
        assert_eq!(runs(1.0, &[0.995, 1.995, 3.004, 3.996, 5.001, 5.995]), [1.995, 3.004, 3.996, 5.001, 5.995]);
        assert_eq!(runs(2.0, &[1.0, 2.012, 3.003, 4.003, 5.0, 6.001]), [2.012, 4.003, 6.001], "every two seconds");
        assert_eq!(runs(1.5, &[1.0, 2.0, 3.0, 4.0, 5.0, 6.0]), [2.0, 3.0, 5.0, 6.0], "the average holds");
    }

    #[test]
    fn missed_runs_are_not_made_up() {
        assert_eq!(runs(1.0, &[1.0, 2.0, 3600.0, 3601.0, 3602.0]), [1.0, 2.0, 3600.0, 3601.0, 3602.0]);
        let after_sleep = [1800.0, 4300.0, 4301.0, 5400.0, 6099.0, 6100.0];
        assert_eq!(runs(1800.0, &after_sleep), [1800.0, 4300.0, 6100.0], "once after a sleep, then a full interval");
        assert_eq!(runs(1800.0, &[1800.0, 20000.0, 20001.0, 20002.0, 21800.0]), [1800.0, 20000.0, 21800.0]);
    }
}
