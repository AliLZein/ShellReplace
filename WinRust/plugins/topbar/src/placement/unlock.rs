//! topbar: the work area after the session is unlocked.

use super::*;
use windows_sys::Win32::System::RemoteDesktop::{NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification};

pub(crate) const UNLOCK_TIMER: usize = 50; // looks at the work area again after an unlock

/// Waits between the looks after an unlock, in ms: 1.5, 4, 9 and 19 seconds after it.
const LOOKS: [u32; 4] = [1500, 2500, 5000, 10_000];

thread_local! {
    static LOOK: Cell<usize> = const { Cell::new(0) }; // the look UNLOCK_TIMER waits for
}

/// Windows sends WM_WTSSESSION_CHANGE only to windows that asked for it. The bar lives as long as its process.
pub(crate) unsafe fn listen_unlock(hwnd: HWND) {
    WTSRegisterSessionNotification(hwnd, NOTIFY_FOR_THIS_SESSION);
}

/// On unlock Windows takes the bar's strip back several times within a second (#2014). That used up the corrections of
/// `drift_gate`, and maximized windows stayed under the bar until its minute was over. A few later looks put the strip
/// back once things are quiet: one correction each, so a real fight with Explorer (#312) still ends.
pub(crate) unsafe fn session_changed(hwnd: HWND, event: u32) {
    if event == WTS_SESSION_UNLOCK {
        reset_drift_gate();
        LOOK.set(0);
        SetTimer(hwnd, UNLOCK_TIMER, LOOKS[0], None);
    }
}

pub(crate) unsafe fn unlock_look(hwnd: HWND) {
    let next = LOOK.get() + 1;
    LOOK.set(next);
    match LOOKS.get(next) {
        Some(&ms) => _ = SetTimer(hwnd, UNLOCK_TIMER, ms, None),
        None => _ = KillTimer(hwnd, UNLOCK_TIMER),
    }
    if work_area_drifted() {
        fix_work_area_drift(hwnd);
    }
}

#[cfg(test)]
#[test]
fn looks_after_an_unlock_come_soon_and_end_before_the_drift_gate_opens() {
    // the strip is lost four times in the first second: the gate lets three corrections through and closes
    let mut g = (0, 0);
    let ok: Vec<bool> = [100, 400, 700, 900].map(|t| { let (n, ok) = drift_gate(g, t); g = n; ok }).to_vec();
    assert_eq!(ok, [true, true, true, false]);
    assert!(LOOKS[0] <= 2000, "windows stay under the bar until the first look");
    assert!(LOOKS.is_sorted(), "a lasting fight gets fewer and fewer corrections");
    assert!(LOOKS.iter().sum::<u32>() < 60_000);
}
