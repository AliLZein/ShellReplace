//! Windows' power mode (best power efficiency / balanced / best performance): an "overlay" on the active power plan. Used by
//! the topbar's Energy saver tile and the Power page of rust-settings.
//! The three calls are exported by powrprof.dll (Windows 10 1709 and up) but undocumented and missing in its import library,
//! so they are looked up at run time. Windows keeps one mode for mains and one for battery; the calls act on the current one.
use std::sync::OnceLock;
use windows_sys::{
    Win32::{
        Foundation::HMODULE,
        System::{
            LibraryLoader::{GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW},
            Power::{GetSystemPowerStatus, SYSTEM_POWER_STATUS},
        },
    },
    core::GUID,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Efficiency,
    Balanced,
    Performance,
}

impl Mode {
    /// In the order Windows lists them.
    pub const ALL: [Mode; 3] = [Mode::Efficiency, Mode::Balanced, Mode::Performance];

    fn id(self) -> u128 {
        match self {
            Mode::Efficiency => 0x961cc777_2547_4f9d_8174_7d86181b8a7a,
            Mode::Balanced => 0,
            Mode::Performance => 0xded574b5_45a0_4f42_8737_46345c09c238,
        }
    }

    /// None: an overlay that is none of the three.
    fn of(g: &GUID) -> Option<Mode> {
        // "Better performance", the middle of the Windows 10 slider when a PC maker set it as the default
        const BETTER: u128 = 0x3af9b8d9_7c97_431d_ad78_34a8bfea439f;
        let is = |id: u128| {
            let k = GUID::from_u128(id);
            (g.data1, g.data2, g.data3, g.data4) == (k.data1, k.data2, k.data3, k.data4)
        };
        Mode::ALL.into_iter().find(|m| is(m.id())).or_else(|| is(BETTER).then_some(Mode::Balanced))
    }
}

type GetOverlayFn = unsafe extern "system" fn(*mut GUID) -> u32;
type SetOverlayFn = unsafe extern "system" fn(*const GUID) -> u32;

fn powrprof_module() -> HMODULE {
    static MODULE: OnceLock<usize> = OnceLock::new();
    *MODULE.get_or_init(|| {
        let dll: Vec<u16> = "powrprof.dll".encode_utf16().chain([0]).collect();
        // stays loaded for the process lifetime so repeated lookups do not leak module refcounts
        unsafe { LoadLibraryExW(dll.as_ptr(), std::ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32) as usize }
    }) as HMODULE
}

fn powrprof(name: &[u8]) -> Option<usize> {
    let module = powrprof_module();
    if module.is_null() {
        return None;
    }
    unsafe { GetProcAddress(module, name.as_ptr()).map(|f| f as usize) }
}

fn read(name: &[u8]) -> Option<GUID> {
    let f = powrprof(name)?;
    let mut g = GUID::from_u128(0);
    (unsafe { std::mem::transmute::<usize, GetOverlayFn>(f)(&mut g) } == 0).then_some(g)
}

/// The mode that was chosen (None where Windows has no such setting, or for an unknown overlay).
pub fn chosen() -> Option<Mode> {
    read(b"PowerGetActualOverlayScheme\0").and_then(|g| Mode::of(&g))
}

/// The mode Windows really runs in, which something else than the user's choice may decide.
/// None where Windows has no such setting, Some(None) for an unknown overlay.
pub fn in_force() -> Option<Option<Mode>> {
    read(b"PowerGetEffectiveOverlayScheme\0").or_else(|| read(b"PowerGetActualOverlayScheme\0")).map(|g| Mode::of(&g))
}

fn set_with(f: SetOverlayFn, m: Mode) -> bool {
    let g = GUID::from_u128(m.id());
    unsafe { f(&g) == 0 }
}

/// Applies the mode at once, for the current power source; no admin rights needed. False: Windows refused.
pub fn set(m: Mode) -> bool {
    powrprof(b"PowerSetActiveOverlayScheme\0")
        .is_some_and(|f| set_with(unsafe { std::mem::transmute::<usize, SetOverlayFn>(f) }, m))
}

/// Windows' battery saver (energy saver) is on.
pub fn battery_saver() -> bool {
    let mut s: SYSTEM_POWER_STATUS = unsafe { std::mem::zeroed() };
    unsafe { GetSystemPowerStatus(&mut s) != 0 && s.SystemStatusFlag == 1 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlays_are_told_apart() {
        assert_eq!(Mode::ALL, [Mode::Efficiency, Mode::Balanced, Mode::Performance]);
        for m in Mode::ALL {
            assert_eq!(Mode::of(&GUID::from_u128(m.id())), Some(m));
        }
        assert_eq!(Mode::of(&GUID::from_u128(0x3af9b8d9_7c97_431d_ad78_34a8bfea439f)), Some(Mode::Balanced));
        assert_eq!(Mode::of(&GUID::from_u128(1)), None);
    }

    #[test]
    fn set_passes_guid_pointer_and_checks_status() {
        use std::cell::RefCell;
        thread_local! {
            static SEEN: RefCell<Option<GUID>> = const { RefCell::new(None) };
        }
        unsafe extern "system" fn accept(g: *const GUID) -> u32 {
            assert!(!g.is_null());
            SEEN.with(|s| *s.borrow_mut() = Some(unsafe { *g }));
            0
        }
        unsafe extern "system" fn refuse(g: *const GUID) -> u32 {
            assert!(!g.is_null());
            87 // ERROR_INVALID_PARAMETER
        }
        for m in Mode::ALL {
            SEEN.with(|s| *s.borrow_mut() = None);
            assert!(set_with(accept, m));
            let got = SEEN.with(|s| s.borrow().expect("guid passed by pointer"));
            assert_eq!(Mode::of(&got), Some(m));
            assert!(!set_with(refuse, m));
        }
    }

    #[test]
    fn powrprof_handle_is_cached_and_readonly_queries_work() {
        let first = powrprof_module();
        assert!(!first.is_null(), "powrprof.dll should load from System32");
        for _ in 0..32 {
            assert_eq!(powrprof_module(), first);
        }
        assert_eq!(powrprof(b"WinRustNoSuchPowerOverlayExport\0"), None);
        let get_actual = powrprof(b"PowerGetActualOverlayScheme\0");
        assert_eq!(powrprof(b"PowerGetActualOverlayScheme\0"), get_actual);
        let set_active = powrprof(b"PowerSetActiveOverlayScheme\0");
        assert_eq!(powrprof(b"PowerSetActiveOverlayScheme\0"), set_active);
        // Read-only queries must not crash or change the live system power mode.
        let _ = chosen();
        let _ = in_force();
        let _ = battery_saver();
    }
}
