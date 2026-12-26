//! Animation timing for the settings window and its picker.

use crate::*;
use std::{
    sync::{Condvar, Mutex, OnceLock, atomic::{AtomicBool, Ordering}},
    thread,
    time::{Duration, Instant},
};
use windows_sys::Win32::Graphics::Dwm::{DWM_TIMING_INFO, DwmFlush, DwmGetCompositionTimingInfo};

pub(crate) const WM_ANIM_TICK: u32 = WM_APP + 10;

/// A 16 ms delay can take two 15.625 ms system ticks.
pub(crate) fn frame_interval_ms(refresh_hz: u32) -> u32 {
    let hz = refresh_hz.max(1);
    ((1000 + hz / 2) / hz).clamp(4, 15)
}

pub(crate) fn nominal_frame_dt(refresh_hz: u32) -> f32 {
    let hz = if refresh_hz == 0 { 60 } else { refresh_hz.clamp(30, 360) };
    1.0 / hz as f32
}

pub(crate) fn step_dt(elapsed_secs: Option<f32>, refresh_hz: u32) -> f32 {
    match elapsed_secs {
        Some(elapsed) if elapsed <= 0.1 => elapsed.clamp(0.001, 0.033),
        _ => nominal_frame_dt(refresh_hz),
    }
}

#[derive(Clone, Copy)]
struct Rate {
    monitor: isize,
    hz: u32,
    sampled: Instant,
}

impl Rate {
    fn current(self, monitor: isize, now: Instant) -> Option<u32> {
        (self.monitor == monitor && now.saturating_duration_since(self.sampled) < Duration::from_secs(1))
            .then_some(self.hz)
    }
}

thread_local! {
    static RATE: std::cell::Cell<Option<Rate>> = const { std::cell::Cell::new(None) };
}

pub(crate) fn forget_rate() { RATE.set(None); }

pub(crate) unsafe fn display_refresh_hz(hwnd: HWND) -> u32 {
    // Keep tracking moves between displays on every frame. Re-query the driver
    // on a monitor or mode change, with a lazy expiry for unannounced changes.
    let monitor = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    let sampled = Instant::now();
    if let Some(hz) = RATE.get().and_then(|r| r.current(monitor as isize, sampled)) {
        return hz;
    }
    let hz = unsafe { read_rate(monitor) };
    RATE.set(Some(Rate { monitor: monitor as isize, hz, sampled }));
    hz
}

unsafe fn read_rate(monitor: HMONITOR) -> u32 {
    unsafe {
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        if !monitor.is_null() && GetMonitorInfoW(monitor, (&raw mut info).cast()) != 0 {
            let mut dm = display::blank();
            if EnumDisplaySettingsW(info.szDevice.as_ptr(), ENUM_CURRENT_SETTINGS, &mut dm) != 0 && dm.dmDisplayFrequency > 1 {
                return dm.dmDisplayFrequency;
            }
        }
        let mut info = DWM_TIMING_INFO { cbSize: size_of::<DWM_TIMING_INFO>() as u32, ..Default::default() };
        // DWM requires a null window handle since Windows 8.1.
        if DwmGetCompositionTimingInfo(null_mut(), &mut info) == 0 && info.rateRefresh.uiDenominator > 0 {
            let rate = info.rateRefresh;
            let hz = (rate.uiNumerator as f64 / rate.uiDenominator as f64).round() as u32;
            if hz > 1 {
                return hz;
            }
        }
        60
    }
}

struct TickGate(AtomicBool);

impl TickGate {
    fn try_post(&self) -> bool {
        !self.0.swap(true, Ordering::Relaxed)
    }

    fn ack(&self) -> bool {
        self.0.swap(false, Ordering::Relaxed)
    }
}

struct PacerState {
    active: bool,
    stop: bool,
    hwnd: isize,
    fallback_ms: u32,
}

static PACER: Mutex<PacerState> = Mutex::new(PacerState { active: false, stop: false, hwnd: 0, fallback_ms: 15 });
static WAKE: Condvar = Condvar::new();
static TICK_PENDING: TickGate = TickGate(AtomicBool::new(false));

// A single short wait can land just before vblank. Repeated instant
// successes mean DWM is not pacing us (e.g. on an inactive desktop).
fn unpaced(previous_fast: &mut bool, elapsed: Duration) -> bool {
    let fast = elapsed < Duration::from_millis(1);
    std::mem::replace(previous_fast, fast) && fast
}

fn pace() {
    let mut state = PACER.lock().unwrap();
    let mut previous_fast = false;
    loop {
        while !state.active && !state.stop {
            previous_fast = false;
            state = WAKE.wait(state).unwrap();
        }
        if state.stop {
            return;
        }
        let fallback_ms = state.fallback_ms;
        // Keep both waits outside the lock so painting and shutdown never wait for vblank.
        drop(state);
        let start = Instant::now();
        if unsafe { DwmFlush() } != 0 || unpaced(&mut previous_fast, start.elapsed()) {
            thread::sleep(Duration::from_millis(fallback_ms as u64));
        }
        // Serialize the final check and asynchronous post with deactivation and shutdown.
        state = PACER.lock().unwrap();
        if state.active && TICK_PENDING.try_post() {
            if unsafe { PostMessageW(state.hwnd as HWND, WM_ANIM_TICK, 0, 0) } == 0 {
                ack_tick();
            }
        }
    }
}

pub(crate) fn set_animating(hwnd: HWND, hz: u32, active: bool) {
    static STARTED: OnceLock<()> = OnceLock::new();
    let mut state = PACER.lock().unwrap();
    if !active {
        state.active = false;
        ack_tick();
        return;
    }
    if state.stop {
        return;
    }
    state.hwnd = hwnd as isize;
    state.fallback_ms = frame_interval_ms(hz);
    if !state.active {
        STARTED.get_or_init(|| { thread::spawn(pace); });
        state.active = true;
        WAKE.notify_one();
    }
}

pub(crate) fn ack_tick() -> bool {
    TICK_PENDING.ack()
}

pub(crate) fn shutdown() {
    let mut state = PACER.lock().unwrap();
    state.active = false;
    state.stop = true;
    state.hwnd = 0;
    ack_tick();
    WAKE.notify_one();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pacing_allows_a_short_first_wait_but_does_not_spin() {
        let mut fast = false;
        assert!(!unpaced(&mut fast, Duration::ZERO));
        assert!(!unpaced(&mut fast, Duration::from_micros(2700)));
        assert!(!unpaced(&mut fast, Duration::from_micros(900)));
        assert!(unpaced(&mut fast, Duration::ZERO));
        assert!(unpaced(&mut fast, Duration::ZERO));
        assert!(!unpaced(&mut fast, Duration::from_millis(7)));
    }

    #[test]
    fn rate_cache_tracks_monitor_and_expires_without_a_timer() {
        let sampled = Instant::now();
        let rate = Rate { monitor: 1, hz: 144, sampled };
        assert_eq!(rate.current(1, sampled + Duration::from_millis(999)), Some(144));
        assert_eq!(rate.current(2, sampled), None);
        assert_eq!(rate.current(1, sampled + Duration::from_secs(1)), None);
        RATE.set(Some(rate));
        forget_rate();
        assert!(RATE.get().is_none());
    }

    #[test]
    fn frame_interval_tracks_refresh_without_exceeding_one_15_625_ms_tick() {
        for (hz, ms) in [(60, 15), (0, 15), (30, 15), (120, 8), (144, 7), (165, 6), (240, 4), (u32::MAX, 4)] {
            assert_eq!(frame_interval_ms(hz), ms, "{hz} Hz");
        }
        for hz in 0..=1000 {
            assert!((4..=15).contains(&frame_interval_ms(hz)), "{hz} Hz");
        }
    }

    #[test]
    fn only_one_tick_can_be_pending_until_acknowledged() {
        let gate = TickGate(AtomicBool::new(false));
        assert!(gate.try_post());
        assert!(!gate.try_post());
        assert!(gate.ack());
        assert!(!gate.ack()); // a queued tick arriving after animation stopped
        assert!(gate.try_post());
    }

    #[test]
    fn new_or_resumed_animation_starts_at_the_bounded_display_rate() {
        for (hz, expected) in [(0, 60), (1, 30), (60, 60), (144, 144), (240, 240), (500, 360)] {
            let dt = 1.0 / expected as f32;
            assert_eq!(step_dt(None, hz), dt);
            assert_eq!(step_dt(Some(0.101), hz), dt);
        }
    }

    #[test]
    fn continuous_animation_uses_bounded_elapsed_time_through_100_ms() {
        assert_eq!(step_dt(Some(0.0), 120), 0.001);
        assert_eq!(step_dt(Some(0.012), 120), 0.012);
        assert_eq!(step_dt(Some(0.1), 120), 0.033);
    }
}
