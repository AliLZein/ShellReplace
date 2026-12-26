//! Night Light schedule (#1831): turns the rust-settings colour filter on and off at the user's times.
//!
//! rust-settings saves the window as `SchedFrom`/`SchedTo` (minutes since midnight) next to the filter's `Kelvin`;
//! `SchedApplied` remembers the state the schedule last set. The overlay only acts when the window begins or ends
//! (a manual toggle inside the window stands until then) and once at start when the registry says something else.

use crate::shell::{dir, log};
use crate::{NO_WINDOW, quiet};
use std::{
    os::windows::process::CommandExt,
    path::PathBuf,
    sync::atomic::{AtomicBool, Ordering},
};
use winrust_common::reg;
use windows_sys::Win32::Foundation::SYSTEMTIME;
use windows_sys::Win32::System::SystemInformation::GetLocalTime;

pub(crate) const KEY: &str = r"HKCU\Software\WinRust\NightLight";
const FROM: &str = "SchedFrom";
const TO: &str = "SchedTo";
const APPLIED: &str = "SchedApplied";
const LAST: &str = "LastKelvin";
/// The strength a scheduled turn-on uses when the user has no remembered one yet.
pub(crate) const DEFAULT_KELVIN: u32 = 4800;

/// Minutes since midnight of a clock time (0..=1439).
pub(crate) fn minutes(hour: u32, minute: u32) -> u32 {
    hour.min(23) * 60 + minute.min(59)
}

/// The local time now, in minutes since midnight.
pub(crate) fn now_minutes() -> u32 {
    let mut t: SYSTEMTIME = unsafe { std::mem::zeroed() };
    unsafe { GetLocalTime(&mut t) };
    minutes(u32::from(t.wHour), u32::from(t.wMinute))
}

/// True when `now` is inside the window `from`..`to`: `from` counts, `to` does not; `from` > `to` wraps past midnight.
pub(crate) fn in_window(now: u32, from: u32, to: u32) -> bool {
    if from >= 1440 || to >= 1440 || from == to || now >= 1440 {
        return false;
    }
    if from < to { now >= from && now < to } else { now >= from || now < to }
}

/// The Kelvin to switch to now: None when the schedule has nothing to change, Some(0) to turn the filter off,
/// Some(k) to turn it on. `applied` is the state the schedule last set (None = never set).
pub(crate) fn next_kelvin(now: u32, from: u32, to: u32, applied: Option<bool>, last: Option<u32>) -> Option<u32> {
    let on = in_window(now, from, to);
    if applied == Some(on) {
        return None;
    }
    Some(if on { last.filter(|&k| k > 0).unwrap_or(DEFAULT_KELVIN) } else { 0 })
}

/// rust-settings.exe next to us (a dev or user-mode folder), else where the installer puts it.
fn settings_exe() -> PathBuf {
    let own = dir().join("rust-settings.exe");
    if own.is_file() { own } else { winrust_common::install::settings_exe() }
}

/// Whether the last `--nightset` failed, so the tick logs a missing rust-settings once.
static FAILED: AtomicBool = AtomicBool::new(false);

/// The schedule window saved by rust-settings, None when it is off or not valid.
pub(crate) fn window() -> Option<(u32, u32)> {
    let (from, to) = (reg::get_dword(KEY, FROM)?, reg::get_dword(KEY, TO)?);
    (from < 1440 && to < 1440 && from != to).then_some((from, to))
}

/// Applies the schedule once: switches Night Light through `rust-settings --nightset <k>` when the window's state
/// differs from what the schedule last set. Reads the registry; safe to call every few seconds.
pub(crate) fn apply() {
    let Some((from, to)) = window() else {
        // schedule off: forget what it last set, so turning it on again applies at once
        if reg::get_dword(KEY, APPLIED).is_some() {
            reg::delete_value(KEY, APPLIED);
        }
        return;
    };
    let applied = reg::get_dword(KEY, APPLIED).map(|v| v == 1);
    let last = reg::get_dword(KEY, LAST);
    let Some(k) = next_kelvin(now_minutes(), from, to, applied, last) else { return };
    match quiet(settings_exe()).arg("--nightset").arg(k.to_string()).creation_flags(NO_WINDOW).spawn() {
        Ok(p) => {
            log(&format!("night light schedule -> {k} K (pid {})", p.id()));
            reg::set_dword(KEY, APPLIED, u32::from(k > 0));
            FAILED.store(false, Ordering::Relaxed);
        }
        // logged once: the tick runs every 3 s and a bare folder has no rust-settings.exe to run
        Err(e) => {
            if !FAILED.swap(true, Ordering::Relaxed) {
                log(&format!("night light schedule: rust-settings --nightset {k} failed: {e}"));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_includes_its_start_and_excludes_its_end() {
        let (from, to) = (minutes(9, 0), minutes(17, 30));
        assert!(!in_window(minutes(8, 59), from, to));
        assert!(in_window(minutes(9, 0), from, to));
        assert!(in_window(minutes(17, 29), from, to));
        assert!(!in_window(minutes(17, 30), from, to));
        assert!(!in_window(minutes(23, 0), from, to));
    }

    #[test]
    fn overnight_window_wraps_past_midnight() {
        let (from, to) = (minutes(22, 0), minutes(7, 0));
        assert!(!in_window(minutes(21, 59), from, to));
        assert!(in_window(minutes(22, 0), from, to));
        assert!(in_window(minutes(23, 59), from, to));
        assert!(in_window(minutes(0, 0), from, to));
        assert!(in_window(minutes(6, 59), from, to));
        assert!(!in_window(minutes(7, 0), from, to));
        assert!(!in_window(minutes(12, 0), from, to));
    }

    #[test]
    fn empty_or_invalid_windows_never_match() {
        for (f, t) in [(0, 0), (600, 600), (0, 1440), (1440, 0), (2000, 100)] {
            assert!(!in_window(0, f, t));
            assert!(!in_window(600, f, t));
        }
        assert!(!in_window(1440, 0, 1440));
    }

    #[test]
    fn schedule_switches_when_the_window_changes_and_leaves_manual_toggles_alone() {
        let (from, to) = (minutes(22, 0), minutes(7, 0));
        // first look at night: on at the remembered strength, or the default when there is none
        assert_eq!(next_kelvin(minutes(23, 0), from, to, None, Some(5500)), Some(5500));
        assert_eq!(next_kelvin(minutes(23, 0), from, to, None, None), Some(DEFAULT_KELVIN));
        assert_eq!(next_kelvin(minutes(23, 0), from, to, None, Some(0)), Some(DEFAULT_KELVIN));
        // already on: nothing to do, also when the user turned the filter off by hand inside the window
        assert_eq!(next_kelvin(minutes(23, 0), from, to, Some(true), Some(5500)), None);
        // the window ends: off
        assert_eq!(next_kelvin(minutes(7, 0), from, to, Some(true), Some(5500)), Some(0));
        // already off during the day: nothing to do, also when the user turned it on by hand
        assert_eq!(next_kelvin(minutes(12, 0), from, to, Some(false), Some(5500)), None);
        // the window begins again
        assert_eq!(next_kelvin(minutes(22, 0), from, to, Some(false), Some(4200)), Some(4200));
    }

    #[test]
    fn clock_minutes_stay_inside_one_day() {
        assert_eq!(minutes(0, 0), 0);
        assert_eq!(minutes(22, 30), 1350);
        assert_eq!(minutes(23, 59), 1439);
        assert!(now_minutes() < 1440);
    }
}
