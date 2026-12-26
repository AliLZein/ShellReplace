//! Pure DisplayConfig refresh-rate extraction and GDI reconciliation.
//!
//! Under Windows Variable Refresh Rate (VRR), GDI's `EnumDisplaySettingsW(ENUM_CURRENT_SETTINGS)`
//! can report a stale `dmDisplayFrequency` (such as 60 Hz on a 120 Hz VRR display) while
//! DisplayConfig (`QueryDisplayConfig` with `QDC_VIRTUAL_REFRESH_RATE_AWARE`) reports the active
//! refresh rate. Reconciling only when GDI and DisplayConfig disagree by more than 1 Hz preserves
//! legacy fractional labels such as 59 Hz (59.94 Hz) on non-VRR monitors.

use windows_sys::Win32::Devices::Display::*;

const MODE_IDX_INVALID: u32 = 0xffff_ffff;
const MAX_REFRESH_HZ: u32 = 2000;

fn rounded_hz(num: u32, den: u32) -> u32 {
    let (n, d) = (num as u64, den as u64);
    ((n * 2 + d) / (2 * d)).min(u32::MAX as u64) as u32
}

/// True when `num / den` is a sane DisplayConfig refresh rate (not zero, sentinel, `<= 1 Hz`, or absurdly large).
pub(super) fn valid_rational(num: u32, den: u32) -> bool {
    if num == 0 || den == 0 || num == u32::MAX || den == u32::MAX {
        return false;
    }
    let hz = rounded_hz(num, den);
    hz > 1 && hz <= MAX_REFRESH_HZ
}

/// Extracts a valid `(numerator, denominator)` refresh rate from an active DisplayConfig path.
/// Prefers `targetInfo.refreshRate` (which carries the active virtual/OS rate under VRR/DRR when
/// queried with `QDC_VIRTUAL_REFRESH_RATE_AWARE`), falling back to the linked target mode's
/// `targetVideoSignalInfo.vSyncFreq` when `targetInfo.refreshRate` is unset or invalid.
pub(super) fn path_refresh_rate(path: &DISPLAYCONFIG_PATH_INFO, modes: &[DISPLAYCONFIG_MODE_INFO]) -> Option<(u32, u32)> {
    let pr = path.targetInfo.refreshRate;
    if valid_rational(pr.Numerator, pr.Denominator) {
        return Some((pr.Numerator, pr.Denominator));
    }
    let idx = unsafe { path.targetInfo.Anonymous.modeInfoIdx };
    if idx == MODE_IDX_INVALID {
        return None;
    }
    let mode = modes.get(idx as usize)?;
    if mode.infoType != DISPLAYCONFIG_MODE_INFO_TYPE_TARGET {
        return None;
    }
    let vs = unsafe { mode.Anonymous.targetMode.targetVideoSignalInfo.vSyncFreq };
    valid_rational(vs.Numerator, vs.Denominator).then_some((vs.Numerator, vs.Denominator))
}

/// True when DisplayConfig's rational rate should override GDI's `dmDisplayFrequency`:
/// either GDI reported an unknown/default rate (`<= 1`), or the two disagree by more than 1 Hz.
pub(super) fn needs_override(gdi_hz: u32, dc_rate: (u32, u32)) -> bool {
    let (num, den) = dc_rate;
    if !valid_rational(num, den) {
        return false;
    }
    if gdi_hz <= 1 {
        return true;
    }
    let (n, d, g) = (num as u64, den as u64, gdi_hz as u64);
    n.abs_diff(g * d) > d
}

fn snap_rational_hz(num: u32, den: u32, avail_rates: &[u32]) -> u32 {
    let (n, d) = (num as u64, den as u64);
    let floored = (n / d) as u32;
    let rounded = rounded_hz(num, den);
    if rounded == floored {
        return rounded;
    }
    let has_round = avail_rates.contains(&rounded);
    let has_floor = floored > 1 && avail_rates.contains(&floored);
    match (has_round, has_floor) {
        (true, false) => rounded,
        (false, true) => floored,
        (true, true) => {
            // Both adjacent integers exist (e.g. [59, 60] or [119, 120]):
            // NTSC 1000/1001 timings sit ~0.1% below `rounded` (GDI labels them `floored`),
            // while nominal integer timings sit within ~0.03% of `rounded`.
            let target = rounded as u64 * d;
            if (target - n) * 2000 >= target { floored } else { rounded }
        }
        (false, false) => rounded,
    }
}

/// Reconciles GDI's `dmDisplayFrequency` with DisplayConfig's rational refresh rate and the
/// enumerated refresh rates `avail_rates` at the current resolution.
pub(super) fn resolve_refresh_hz(gdi_hz: u32, dc_rate: Option<(u32, u32)>, avail_rates: &[u32]) -> u32 {
    let Some((num, den)) = dc_rate.filter(|&r| needs_override(gdi_hz, r)) else {
        return gdi_hz;
    };
    snap_rational_hz(num, den, avail_rates)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target_mode(num: u32, den: u32) -> DISPLAYCONFIG_MODE_INFO {
        let mut m: DISPLAYCONFIG_MODE_INFO = unsafe { std::mem::zeroed() };
        m.infoType = DISPLAYCONFIG_MODE_INFO_TYPE_TARGET;
        m.Anonymous.targetMode.targetVideoSignalInfo.vSyncFreq = DISPLAYCONFIG_RATIONAL { Numerator: num, Denominator: den };
        m
    }

    fn source_mode() -> DISPLAYCONFIG_MODE_INFO {
        let mut m: DISPLAYCONFIG_MODE_INFO = unsafe { std::mem::zeroed() };
        m.infoType = DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE;
        m
    }

    fn path_with(refresh: (u32, u32), mode_idx: u32) -> DISPLAYCONFIG_PATH_INFO {
        let mut p: DISPLAYCONFIG_PATH_INFO = unsafe { std::mem::zeroed() };
        p.targetInfo.refreshRate = DISPLAYCONFIG_RATIONAL { Numerator: refresh.0, Denominator: refresh.1 };
        p.targetInfo.Anonymous.modeInfoIdx = mode_idx;
        p
    }

    #[test]
    fn rational_validation_rejects_invalid_and_handles_large_values() {
        assert!(!valid_rational(0, 0));
        assert!(!valid_rational(0, 1000));
        assert!(!valid_rational(120, 0));
        assert!(!valid_rational(u32::MAX, u32::MAX));
        assert!(!valid_rational(u32::MAX, 1000));
        assert!(!valid_rational(120_000, u32::MAX));
        assert!(!valid_rational(1, 1));
        assert!(!valid_rational(1_000, 1_000));
        assert!(!valid_rational(2_001_000, 1_000));
        assert!(!valid_rational(u32::MAX - 1, 1));

        assert!(valid_rational(59_940, 1_000));
        assert!(valid_rational(120_000, 1_000));
        assert!(valid_rational(119_998, 1_000));
        assert!(valid_rational(119_880, 1_000));
        assert!(valid_rational(143_996, 1_000));
        assert!(valid_rational(164_830, 1_000));
        assert!(valid_rational(239_964, 1_000));
        assert!(valid_rational(2_000_000, 1_000));

        // Large numerator that would overflow u32 if doubled before widening to u64.
        let big_num = u32::MAX - 1;
        let big_den = big_num / 120;
        assert!(valid_rational(big_num, big_den));
        assert_eq!(rounded_hz(big_num, big_den), 120);
    }

    #[test]
    fn path_refresh_prefers_target_info_and_falls_back_to_vsync() {
        let modes = [target_mode(165_000, 1_000), source_mode()];

        // Valid targetInfo.refreshRate wins over vSyncFreq (e.g. VRR/DRR virtual rate 120 Hz on a 165 Hz signal).
        let p = path_with((120_000, 1_000), 0);
        assert_eq!(path_refresh_rate(&p, &modes), Some((120_000, 1_000)));

        // Unset / sentinel targetInfo.refreshRate falls back to target mode vSyncFreq.
        assert_eq!(path_refresh_rate(&path_with((0, 0), 0), &modes), Some((165_000, 1_000)));
        assert_eq!(path_refresh_rate(&path_with((u32::MAX, u32::MAX), 0), &modes), Some((165_000, 1_000)));

        // Invalid index, out-of-bounds index, or non-target mode returns None.
        assert_eq!(path_refresh_rate(&path_with((0, 0), MODE_IDX_INVALID), &modes), None);
        assert_eq!(path_refresh_rate(&path_with((0, 0), 99), &modes), None);
        assert_eq!(path_refresh_rate(&path_with((0, 0), 1), &modes), None);

        // Invalid vSyncFreq also returns None.
        let bad_modes = [target_mode(0, 0), target_mode(1, 1)];
        assert_eq!(path_refresh_rate(&path_with((0, 0), 0), &bad_modes), None);
        assert_eq!(path_refresh_rate(&path_with((0, 0), 1), &bad_modes), None);
    }

    #[test]
    fn resolve_fixes_vrr_mismatch_for_120_144_165_240_hz() {
        let acer = [48, 60, 75, 100, 120, 144, 165, 170];
        assert_eq!(resolve_refresh_hz(60, Some((120_000, 1_000)), &acer), 120);
        assert_eq!(resolve_refresh_hz(60, Some((119_998, 1_000)), &acer), 120);
        assert_eq!(resolve_refresh_hz(60, Some((119_880, 1_000)), &acer), 120);
        assert_eq!(resolve_refresh_hz(60, Some((143_996, 1_000)), &acer), 144);
        assert_eq!(resolve_refresh_hz(60, Some((164_830, 1_000)), &acer), 165);
        assert_eq!(resolve_refresh_hz(60, Some((239_964, 1_000)), &[60, 120, 240]), 240);
        // Works even when avail_rates does not list the rate (e.g. custom timing or empty list).
        assert_eq!(resolve_refresh_hz(60, Some((120_000, 1_000)), &[]), 120);
        assert_eq!(resolve_refresh_hz(60, Some((119_998, 1_000)), &[]), 120);
    }

    #[test]
    fn resolve_preserves_non_vrr_and_fractional_59_hz_monitors() {
        // Secondary DELL U2422H @ 59 Hz (59.940 Hz): must stay 59, not flip to 60.
        assert_eq!(resolve_refresh_hz(59, Some((59_940, 1_000)), &[59, 60]), 59);
        assert_eq!(resolve_refresh_hz(59, Some((60_000, 1_001)), &[59, 60]), 59);

        // Non-VRR 60 Hz and high-refresh monitors stay unchanged when within 1 Hz.
        assert_eq!(resolve_refresh_hz(60, Some((60_000, 1_000)), &[59, 60]), 60);
        assert_eq!(resolve_refresh_hz(60, Some((59_997, 1_000)), &[59, 60]), 60);
        assert_eq!(resolve_refresh_hz(120, Some((119_998, 1_000)), &[60, 120]), 120);
        assert_eq!(resolve_refresh_hz(165, Some((164_830, 1_000)), &[60, 165]), 165);
        assert_eq!(resolve_refresh_hz(165, Some((164_958, 1_000)), &[60, 165]), 165);
    }

    #[test]
    fn resolve_handles_unknown_gdi_and_missing_or_invalid_displayconfig() {
        // GDI 0 or 1 (default/unknown): trust valid DisplayConfig.
        assert_eq!(resolve_refresh_hz(0, Some((120_000, 1_000)), &[60, 120]), 120);
        assert_eq!(resolve_refresh_hz(1, Some((59_940, 1_000)), &[59, 60]), 59);
        assert_eq!(resolve_refresh_hz(1, Some((59_997, 1_000)), &[59, 60]), 60);
        assert_eq!(resolve_refresh_hz(0, Some((59_940, 1_000)), &[59]), 59);
        assert_eq!(resolve_refresh_hz(0, Some((119_880, 1_000)), &[119, 120]), 119);
        assert_eq!(resolve_refresh_hz(0, Some((119_998, 1_000)), &[119, 120]), 120);

        // Missing or invalid DisplayConfig keeps GDI unchanged.
        assert_eq!(resolve_refresh_hz(60, None, &[60, 120]), 60);
        assert_eq!(resolve_refresh_hz(60, Some((0, 0)), &[60, 120]), 60);
        assert_eq!(resolve_refresh_hz(60, Some((120, 0)), &[60, 120]), 60);
        assert_eq!(resolve_refresh_hz(60, Some((u32::MAX, u32::MAX)), &[60, 120]), 60);
        assert_eq!(resolve_refresh_hz(60, Some((1, 1)), &[60, 120]), 60);
        assert_eq!(resolve_refresh_hz(60, Some((5_000, 1)), &[60, 120]), 60);
    }
}
