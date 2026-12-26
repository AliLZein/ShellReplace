//! The built-in panel's brightness through the video driver (`\\.\LCD`, what Windows' own slider talks to): needs no admin
//! rights and no WMI. No panel (a desktop PC) = the open fails.
use std::ptr::{null, null_mut};
use windows_sys::Win32::{
    Foundation::{CloseHandle, INVALID_HANDLE_VALUE},
    Storage::FileSystem::{CreateFileW, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING},
    System::{
        IO::DeviceIoControl,
        Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS},
    },
};

const QUERY: u32 = 0x23_0498; // IOCTL_VIDEO_QUERY_DISPLAY_BRIGHTNESS: answers (policy, AC %, DC %)
const SET: u32 = 0x23_049C; // IOCTL_VIDEO_SET_DISPLAY_BRIGHTNESS: takes the same three bytes (policy 3: both)

fn lcd_io(code: u32, input: Option<[u8; 3]>) -> Option<[u8; 3]> {
    let path: Vec<u16> = r"\\.\LCD".encode_utf16().chain([0]).collect();
    unsafe {
        let h = CreateFileW(path.as_ptr(), 0xC000_0000, FILE_SHARE_READ | FILE_SHARE_WRITE, null(), OPEN_EXISTING, 0, null_mut());
        if h == INVALID_HANDLE_VALUE {
            return None;
        }
        let (mut out, mut n) = ([0u8; 3], 0u32);
        let ok = match input {
            Some(i) => DeviceIoControl(h, code, i.as_ptr().cast(), 3, null_mut(), 0, &mut n, null_mut()),
            None => DeviceIoControl(h, code, null(), 0, out.as_mut_ptr().cast(), 3, &mut n, null_mut()),
        } != 0;
        CloseHandle(h);
        ok.then_some(out)
    }
}

/// The panel's level in percent and whether the PC is on AC power, read together so an AC/battery switch is not
/// mistaken for a manual brightness change.
pub fn panel_with_power() -> Option<(u8, bool)> {
    let mut s: SYSTEM_POWER_STATUS = unsafe { std::mem::zeroed() };
    let ac = unsafe { GetSystemPowerStatus(&mut s) } != 0 && s.ACLineStatus == 1;
    lcd_io(QUERY, None).map(|b| (if ac { b[1] } else { b[2] }, ac)).filter(|(v, _)| *v <= 100)
}

/// The panel's level in percent for the current power source.
pub fn panel() -> Option<u8> {
    panel_with_power().map(|(v, _)| v)
}

/// False when there is no such panel.
pub fn set_panel(percent: u8) -> bool {
    let v = percent.min(100);
    lcd_io(SET, Some([3, v, v])).is_some()
}
