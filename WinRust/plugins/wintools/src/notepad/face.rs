//! The font picked in View > Font, kept for the next start.
use super::codec::write_atomic;
use crate::gui::*;
use std::path::PathBuf;
use windows_sys::Win32::{Graphics::Gdi::LOGFONTW, UI::HiDpi::GetDpiForSystem};

fn file() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join(r"WinRust\notepad-font.txt"))
}

/// One line: height, the DPI it was picked at, weight, italic, charset, name.
fn line(f: &LOGFONTW, dpi: i32) -> String {
    [f.lfHeight.to_string(), dpi.to_string(), f.lfWeight.to_string(), f.lfItalic.to_string(), f.lfCharSet.to_string(), from_w(&f.lfFaceName)].join("\t")
}

/// The font of such a line, at the size it has on a screen of `dpi`.
fn parse(s: &str, dpi: i32) -> Option<LOGFONTW> {
    let mut parts = s.trim_end_matches(['\r', '\n']).splitn(6, '\t');
    let mut f: LOGFONTW = unsafe { std::mem::zeroed() };
    let (height, at): (i32, i32) = (parts.next()?.parse().ok()?, parts.next()?.parse().ok()?);
    if !(1..=2000).contains(&height.abs()) || !(48..=960).contains(&at) {
        return None;
    }
    f.lfHeight = height * dpi / at;
    f.lfWeight = parts.next()?.parse().ok()?;
    f.lfItalic = parts.next()?.parse().ok()?;
    f.lfCharSet = parts.next()?.parse().ok()?;
    let name: Vec<u16> = parts.next()?.encode_utf16().collect();
    f.lfFaceName.get_mut(..name.len()).filter(|_| (1..32).contains(&name.len()))?.copy_from_slice(&name);
    Some(f)
}

pub(super) fn load() -> Option<LOGFONTW> {
    parse(&std::fs::read_to_string(file()?).ok()?, unsafe { GetDpiForSystem() } as i32)
}

pub(super) fn keep(f: &LOGFONTW) {
    let Some(p) = file() else { return };
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let _ = write_atomic(&p, line(f, unsafe { GetDpiForSystem() } as i32).as_bytes()); // not kept, it still holds for this window
}

#[cfg(test)]
mod tests {
    use super::{line, parse};
    use crate::gui::from_w;

    #[test]
    fn a_kept_font_comes_back() {
        let s = "-24\t96\t700\t255\t204\tCascadia Mono";
        let f = parse(s, 96).unwrap();
        assert_eq!((f.lfHeight, f.lfWeight, f.lfItalic, f.lfCharSet, from_w(&f.lfFaceName).as_str()), (-24, 700, 255, 204, "Cascadia Mono"));
        assert_eq!(line(&f, 96), s);
        assert_eq!(parse(s, 144).unwrap().lfHeight, -36); // the same size on a denser screen
    }

    #[test]
    fn a_damaged_line_is_no_font() {
        let long = format!("-24\t96\t400\t0\t0\t{}", "x".repeat(32));
        for s in ["", "Consolas", "0\t96\t400\t0\t0\tArial", "-24\t0\t400\t0\t0\tArial", "-24\t96\t400\t0\t0\t", "-24\t96\t400\t0\t0", &long] {
            assert!(parse(s, 96).is_none(), "{s:?}");
        }
    }
}
