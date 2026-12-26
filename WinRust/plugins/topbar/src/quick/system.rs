use super::*;
use winrust_common::power_mode::{self, Mode};

/// On while the power mode is "best power efficiency" or Windows' battery saver is on.
pub fn energy_saver() -> bool {
    power_mode::chosen() == Some(Mode::Efficiency) || power_mode::battery_saver()
}

pub fn set_energy_saver(on: bool) {
    static BEFORE: std::sync::Mutex<Option<Mode>> = std::sync::Mutex::new(None); // the mode the tile was switched on over
    let mut before = BEFORE.lock().unwrap();
    let now = power_mode::chosen();
    if on {
        *before = now;
        power_mode::set(Mode::Efficiency);
    } else if now == Some(Mode::Efficiency) {
        power_mode::set(before.take().filter(|m| *m != Mode::Efficiency).unwrap_or(Mode::Balanced));
    } else { // Windows' own battery saver lights the tile: only Windows can switch it off
        unsafe { crate::open(&crate::wide("ms-settings:batterysaver")) };
    }
}

// ---- accessibility ----

const SKF_ON: u32 = 1; // STICKYKEYS / FILTERKEYS: the feature is on

pub fn sticky_keys() -> bool {
    let mut k = STICKYKEYS { cbSize: size_of::<STICKYKEYS>() as u32, dwFlags: 0 };
    unsafe { SystemParametersInfoW(SPI_GETSTICKYKEYS, k.cbSize, &mut k as *mut _ as _, 0) != 0 && k.dwFlags & SKF_ON != 0 }
}

pub fn filter_keys() -> bool {
    let mut k = FILTERKEYS { cbSize: size_of::<FILTERKEYS>() as u32, dwFlags: 0, iWaitMSec: 0, iDelayMSec: 0, iRepeatMSec: 0, iBounceMSec: 0 };
    unsafe { SystemParametersInfoW(SPI_GETFILTERKEYS, k.cbSize, &mut k as *mut _ as _, 0) != 0 && k.dwFlags & SKF_ON != 0 }
}

/// Switches sticky keys (`filter` false) or filter keys; the setting is kept for the user.
pub fn set_keys(filter: bool, on: bool) {
    unsafe {
        if filter {
            let mut k = FILTERKEYS { cbSize: size_of::<FILTERKEYS>() as u32, dwFlags: 0, iWaitMSec: 0, iDelayMSec: 0, iRepeatMSec: 0, iBounceMSec: 0 };
            SystemParametersInfoW(SPI_GETFILTERKEYS, k.cbSize, &mut k as *mut _ as _, 0);
            k.dwFlags = if on { k.dwFlags | SKF_ON } else { k.dwFlags & !SKF_ON };
            SystemParametersInfoW(SPI_SETFILTERKEYS, k.cbSize, &mut k as *mut _ as _, SPIF_UPDATEINIFILE | SPIF_SENDCHANGE);
        } else {
            let mut k = STICKYKEYS { cbSize: size_of::<STICKYKEYS>() as u32, dwFlags: 0 };
            SystemParametersInfoW(SPI_GETSTICKYKEYS, k.cbSize, &mut k as *mut _ as _, 0);
            k.dwFlags = if on { k.dwFlags | SKF_ON } else { k.dwFlags & !SKF_ON };
            SystemParametersInfoW(SPI_SETSTICKYKEYS, k.cbSize, &mut k as *mut _ as _, SPIF_UPDATEINIFILE | SPIF_SENDCHANGE);
        }
    }
}

/// A process entry's exe name (UTF-16, up to its NUL) is `exe`, ASCII case ignored: what comparing
/// `String::from_utf16_lossy(name)` with `eq_ignore_ascii_case` says, without making the String.
pub(super) fn exe_is(name: &[u16], exe: &str) -> bool {
    let name = &name[..name.iter().position(|&c| c == 0).unwrap_or(name.len())];
    let mut want = exe.chars();
    char::decode_utf16(name.iter().copied())
        .all(|c| want.next().is_some_and(|w| c.unwrap_or(char::REPLACEMENT_CHARACTER).eq_ignore_ascii_case(&w)))
        && want.next().is_none()
}

/// Which of `exes` the process names name, one bit each (bit i: `exes[i]`); stops reading names once every one is found.
pub(super) fn find_exes(names: impl IntoIterator<Item = impl AsRef<[u16]>>, exes: &[&str]) -> u32 {
    debug_assert!(exes.len() < 32);
    let all = (1u32 << exes.len()) - 1;
    let mut found = 0;
    for n in names {
        for (i, e) in exes.iter().enumerate() {
            if found & (1 << i) == 0 && exe_is(n.as_ref(), e) {
                found |= 1 << i;
            }
        }
        if found == all {
            break;
        }
    }
    found
}

/// Which of these programs run, by exe name, from one process snapshot (see `find_exes`).
pub(super) fn running_of(exes: &[&str]) -> u32 {
    use windows_sys::Win32::{Foundation::CloseHandle, System::Diagnostics::ToolHelp::*};
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut ok = Process32FirstW(snap, &mut e) != 0;
        let names = std::iter::from_fn(|| {
            let n = ok.then_some(e.szExeFile)?;
            ok = Process32NextW(snap, &mut e) != 0;
            Some(n)
        });
        let found = find_exes(names, exes);
        CloseHandle(snap);
        found
    }
}

/// Whether a program of that exe name is running (Narrator.exe, Magnify.exe).
pub fn running(exe: &str) -> bool {
    running_of(&[exe]) != 0
}

/// Anything of the accessibility group is on (lights the tile).
pub fn accessibility_on() -> bool {
    sticky_keys() || filter_keys() || running_of(&["Narrator.exe", "Magnify.exe"]) != 0
}

// ---- mobile hotspot (#176) ----

// -1: no internet connection to share (or no hotspot), 0 off, 1 on, -2 not read yet
pub(super) static HOT: AtomicI8 = AtomicI8::new(-2);

fn tethering() -> Option<windows::Networking::NetworkOperators::NetworkOperatorTetheringManager> {
    use windows::Networking::{Connectivity::NetworkInformation, NetworkOperators::NetworkOperatorTetheringManager};
    unsafe { let _ = windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED); }
    let p = NetworkInformation::GetInternetConnectionProfile().ok()?;
    NetworkOperatorTetheringManager::CreateFromConnectionProfile(&p).ok()
}

pub(super) fn read_hotspot() {
    use windows::Networking::NetworkOperators::TetheringOperationalState;
    let s = tethering().and_then(|m| m.TetheringOperationalState().ok());
    HOT.store(match s { Some(TetheringOperationalState::On | TetheringOperationalState::InTransition) => 1, Some(TetheringOperationalState::Off) => 0, _ => -1 }, Relaxed);
}

pub fn hotspot() -> Option<bool> {
    match HOT.load(Relaxed) {
        0 => Some(false),
        1 => Some(true),
        _ => None,
    }
}

/// Starts or stops sharing the internet connection over Wi-Fi (the network name and password are the ones set in Windows).
pub fn set_hotspot(on: bool) {
    HOT.store(on as i8, Relaxed);
    crate::shared::spawn(move || {
        if let Some(m) = tethering() {
            let _ = if on { m.StartTetheringAsync().and_then(|a| a.join()).map(|_| ()) } else { m.StopTetheringAsync().and_then(|a| a.join()).map(|_| ()) };
        }
        read_hotspot();
    });
}

// ---- night light (#166) ----
// Windows keeps it in a CloudStore blob; byte 18 is 0x15 when on, 0x13 when off, and "on" carries two more bytes (10 00) at 23.
// shortcut: the blob layout is undocumented (the same as the community toggles use); if Windows changes it the tile shows None.
