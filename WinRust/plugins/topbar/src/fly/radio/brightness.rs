use super::*;

/// The screen's brightness as the panel's driver gives it, None when there is no such panel (a desktop monitor).
/// Never WMI: the island asks twice a second.
pub(crate) fn brightness_fast() -> Option<i32> {
    winrust_common::brightness::panel().map(i32::from)
}

pub(in crate::fly) fn read_brightness() -> i32 {
    brightness_fast().or_else(|| {
        // no answer from the driver: WMI (some panels only show up there)
        crate::wmi::int(r"root\WMI", "SELECT CurrentBrightness FROM WmiMonitorBrightness", "CurrentBrightness")
    }).unwrap_or(-1)
}

pub(in crate::fly) fn set_brightness(v: i32) {
    static WANT: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);
    static WRITING: std::sync::Mutex<()> = std::sync::Mutex::new(());
    WANT.store(v.clamp(0, 100), std::sync::atomic::Ordering::SeqCst);
    crate::shared::spawn(move || {
        let _one = WRITING.lock().unwrap_or_else(|e| e.into_inner());
        let v = WANT.swap(-1, std::sync::atomic::Ordering::SeqCst);
        if v < 0 { return; } // an earlier writer already took the newest level
        let b = v as u8;
        if !winrust_common::brightness::set_panel(b) {
            crate::wmi::set_brightness(b);
        }
        wake_reads(BRIGHTNESS_CHANGED);
    });
}
