//! Windows' own popup menus in the light or dark of the style.
use std::sync::LazyLock;
use windows_sys::Win32::{
    System::LibraryLoader::{GetProcAddress, LoadLibraryW},
    UI::{
        Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW},
        WindowsAndMessaging::{SPI_GETHIGHCONTRAST, SystemParametersInfoW},
    },
};

const WIN10_1809_BUILD: u32 = 17763;
const WIN10_1903_BUILD: u32 = 18362;

/// Windows shows a contrast theme: its colours are the user's, not ours.
pub fn high_contrast() -> bool {
    let mut c = HIGHCONTRASTW { cbSize: size_of::<HIGHCONTRASTW>() as u32, ..Default::default() };
    unsafe { SystemParametersInfoW(SPI_GETHIGHCONTRAST, c.cbSize, (&raw mut c).cast(), 0) != 0 && c.dwFlags & HCF_HIGHCONTRASTON != 0 }
}

/// Argument for `uxtheme.dll` ordinal 135, or `None` before Windows 10 1809 where it does not exist.
/// On 1809 / LTSC 2019 (build 17763), ordinal 135 is `AllowDarkModeForApp(BOOL)`: passing `3` (`ForceLight`)
/// evaluates as `TRUE` and turns dark menu text on in light themes (#2940). From 1903 (build 18362) onward,
/// ordinal 135 is `SetPreferredAppMode(PreferredAppMode)` (`0` Default, `2` ForceDark, `3` ForceLight).
pub fn uxtheme_mode(build: u32, light: bool, high_contrast: bool) -> Option<i32> {
    if build >= WIN10_1903_BUILD {
        Some(if high_contrast { 0 } else if light { 3 } else { 2 })
    } else if build >= WIN10_1809_BUILD {
        Some(if high_contrast || light { 0 } else { 1 })
    } else {
        None
    }
}

/// Applies the light or dark popup menu theme for this process (uxtheme's unnamed exports 135 and 136).
/// Missing or pre-1809 Windows = stays light; high contrast = Windows' own colours.
pub fn set_menu_theme(light: bool) {
    let Some(mode) = uxtheme_mode(crate::windows_build(), light, high_contrast()) else { return };
    type SetMode = extern "system" fn(i32) -> i32; // AllowDarkModeForApp (1809) / SetPreferredAppMode (1903+)
    type Flush = extern "system" fn(); // FlushMenuThemes
    static UXTHEME: LazyLock<Option<(SetMode, Option<Flush>)>> = LazyLock::new(|| unsafe {
        let m = LoadLibraryW(windows_sys::w!("uxtheme.dll"));
        if m.is_null() {
            return None;
        }
        let get = |n: usize| GetProcAddress(m, n as *const u8);
        let set = std::mem::transmute::<unsafe extern "system" fn() -> isize, SetMode>(get(135)?);
        let flush = get(136).map(|f| std::mem::transmute::<unsafe extern "system" fn() -> isize, Flush>(f));
        Some((set, flush))
    });
    if let Some((set, flush)) = *UXTHEME {
        set(mode);
        if let Some(flush) = flush {
            flush();
        }
    }
}

/// This program's popup menus follow the style, which Windows leaves light unless a program asks (uxtheme's unnamed
/// exports 135 and 136; missing = they stay light). Call it before a menu opens, or when the style changes.
pub fn menus() {
    set_menu_theme(super::style().light());
}

#[cfg(test)]
mod tests {
    use super::uxtheme_mode;

    #[test]
    fn uxtheme_mode_matches_windows_build_abi() {
        for (light, hc) in [(true, false), (false, false), (true, true), (false, true)] {
            assert_eq!(uxtheme_mode(0, light, hc), None);
            assert_eq!(uxtheme_mode(17762, light, hc), None);
        }
        for build in [17763, 18361] {
            assert_eq!(uxtheme_mode(build, true, false), Some(0));
            assert_eq!(uxtheme_mode(build, false, false), Some(1));
            assert_eq!(uxtheme_mode(build, true, true), Some(0));
            assert_eq!(uxtheme_mode(build, false, true), Some(0));
        }
        for build in [18362, 19044, 22000, 26100] {
            assert_eq!(uxtheme_mode(build, true, false), Some(3));
            assert_eq!(uxtheme_mode(build, false, false), Some(2));
            assert_eq!(uxtheme_mode(build, true, true), Some(0));
            assert_eq!(uxtheme_mode(build, false, true), Some(0));
        }
    }
}
