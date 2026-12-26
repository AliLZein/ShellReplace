//! HDR of the displays through DisplayConfig: WinRust Settings' switch and the bar's shortcut (#2480).
use std::ptr::null_mut;
use windows_sys::Win32::Devices::Display::{
    DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO, DISPLAYCONFIG_DEVICE_INFO_HEADER, DISPLAYCONFIG_DEVICE_INFO_SET_ADVANCED_COLOR_STATE,
    DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO, DisplayConfigGetDeviceInfo, DisplayConfigSetDeviceInfo, GetDisplayConfigBufferSizes,
    QDC_ONLY_ACTIVE_PATHS, QueryDisplayConfig,
};

// Windows 11 24H2 (wingdi.h); windows-sys does not have them. The older pair calls every "advanced color" HDR, also the
// automatic colour management of an ordinary display.
const GET_ADVANCED_COLOR_INFO_2: i32 = 15;
const SET_HDR_STATE: i32 = 16;

#[repr(C)]
struct Get {
    h: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    value: u32, // bit 0 supported, bit 1 enabled, bit 2 wide colour enforced, bit 3 force disabled
    encoding: i32,
    bits: u32,
}

#[repr(C)]
struct Get2 {
    h: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    value: u32, // bit 4 HDR supported, bit 5 HDR switched on by the user
    encoding: i32,
    bits: u32,
    mode: i32,
}

#[repr(C)]
struct Set {
    h: DISPLAYCONFIG_DEVICE_INFO_HEADER,
    enable: u32,
}

fn header(ty: i32, size: usize, p: &DISPLAYCONFIG_PATH_INFO) -> DISPLAYCONFIG_DEVICE_INFO_HEADER {
    DISPLAYCONFIG_DEVICE_INFO_HEADER { r#type: ty, size: size as u32, adapterId: p.targetInfo.adapterId, id: p.targetInfo.id }
}

/// The flags of the newer query; None before Windows 11 24H2.
fn flags_2(p: &DISPLAYCONFIG_PATH_INFO) -> Option<u32> {
    let mut g = Get2 { h: header(GET_ADVANCED_COLOR_INFO_2, size_of::<Get2>(), p), value: 0, encoding: 0, bits: 0, mode: 0 };
    (unsafe { DisplayConfigGetDeviceInfo(&mut g.h) } == 0).then_some(g.value)
}

fn flags(p: &DISPLAYCONFIG_PATH_INFO) -> Option<u32> {
    let mut g = Get { h: header(DISPLAYCONFIG_DEVICE_INFO_GET_ADVANCED_COLOR_INFO, size_of::<Get>(), p), value: 0, encoding: 0, bits: 0 };
    (unsafe { DisplayConfigGetDeviceInfo(&mut g.h) } == 0).then_some(g.value)
}

fn of_flags_2(value: u32) -> Option<bool> {
    (value & 0x10 != 0).then_some(value & 0x20 != 0)
}

fn of_flags(value: u32) -> Option<bool> {
    (value & 1 != 0 && value & 8 == 0).then_some(value & 2 != 0)
}

/// HDR of a display: None = it cannot do HDR, else on or off.
pub fn state(p: &DISPLAYCONFIG_PATH_INFO) -> Option<bool> {
    match flags_2(p) {
        Some(v) => of_flags_2(v),
        None => of_flags(flags(p)?),
    }
}

/// Switches HDR of a display; false when Windows refuses.
pub fn set(p: &DISPLAYCONFIG_PATH_INFO, on: bool) -> bool {
    let ty = if flags_2(p).is_some() { SET_HDR_STATE } else { DISPLAYCONFIG_DEVICE_INFO_SET_ADVANCED_COLOR_STATE };
    let s = Set { h: header(ty, size_of::<Set>(), p), enable: on as u32 };
    unsafe { DisplayConfigSetDeviceInfo(&s.h) == 0 }
}

fn displays() -> Vec<DISPLAYCONFIG_PATH_INFO> {
    unsafe {
        let (mut np, mut nm) = (0u32, 0u32);
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut np, &mut nm) != 0 {
            return vec![];
        }
        let mut paths = vec![std::mem::zeroed::<DISPLAYCONFIG_PATH_INFO>(); np as usize];
        let mut modes = vec![std::mem::zeroed::<DISPLAYCONFIG_MODE_INFO>(); nm as usize];
        if QueryDisplayConfig(QDC_ONLY_ACTIVE_PATHS, &mut np, paths.as_mut_ptr(), &mut nm, modes.as_mut_ptr(), null_mut()) != 0 {
            return vec![];
        }
        paths.truncate(np as usize);
        paths
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Toggled {
    On,
    Off,
    /// No connected display can do HDR.
    NoDisplay,
    Refused,
}

/// What to switch every HDR display to: off while any is on, so that one press always brings the ordinary colours back.
fn target(states: &[bool]) -> Option<bool> {
    (!states.is_empty()).then(|| !states.contains(&true))
}

/// Switches HDR on or off on all displays that can do it. Takes as long as the displays need: call from a thread that may block.
pub fn toggle() -> Toggled {
    let all: Vec<_> = displays().into_iter().filter_map(|p| state(&p).map(|on| (p, on))).collect();
    let Some(to) = target(&all.iter().map(|d| d.1).collect::<Vec<_>>()) else { return Toggled::NoDisplay };
    let refused = all.iter().filter(|d| d.1 != to).filter(|d| !set(&d.0, to)).count();
    match (refused, to) {
        (0, true) => Toggled::On,
        (0, false) => Toggled::Off,
        _ => Toggled::Refused,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hdr_needs_support_and_no_force_disable() {
        assert_eq!(of_flags(0), None);
        assert_eq!(of_flags(1), Some(false));
        assert_eq!(of_flags(3), Some(true));
        assert_eq!(of_flags(1 | 8), None);
    }

    #[test]
    fn colour_management_of_an_ordinary_display_is_not_hdr() {
        assert_eq!(of_flags_2(0b1100_0011), None, "advanced color active, but only as wide colour");
        assert_eq!(of_flags_2(0b0001_0001), Some(false));
        assert_eq!(of_flags_2(0b0011_0011), Some(true));
        assert_eq!(of_flags_2(0b1101_0011), Some(false), "an HDR display with only wide colour on");
    }

    #[test]
    fn one_press_turns_everything_off_before_anything_goes_on() {
        assert_eq!(target(&[]), None);
        assert_eq!(target(&[false]), Some(true));
        assert_eq!(target(&[true]), Some(false));
        assert_eq!(target(&[false, true]), Some(false));
        assert_eq!(target(&[false, false]), Some(true));
    }

    #[test]
    fn requests_have_the_sizes_windows_checks() {
        // the header is 20 bytes; Windows refuses a request whose size is not that of its structure
        assert_eq!((size_of::<Get>(), size_of::<Get2>(), size_of::<Set>()), (32, 36, 24));
    }

    #[test]
    #[ignore = "reads this machine's displays, changes nothing; run with --ignored --nocapture"]
    fn live_displays() {
        for p in displays() {
            println!("newer {:?}, older {:?}, hdr {:?}", flags_2(&p), flags(&p), state(&p));
        }
    }
}
