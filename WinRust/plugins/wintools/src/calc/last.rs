//! The mode the calculator was closed in: the next start opens it again, as in Windows.
use super::ui::Mode;
use std::path::PathBuf;

const NAMES: [(Mode, &str); 4] = [(Mode::Standard, "standard"), (Mode::Scientific, "scientific"), (Mode::Programmer, "programmer"), (Mode::Converter, "converter")];

fn file() -> Option<PathBuf> {
    Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join(r"WinRust\calc-mode.txt"))
}

fn named(s: &str) -> Mode {
    NAMES.iter().find(|n| n.1 == s.trim()).map_or(Mode::Standard, |n| n.0)
}

pub(super) fn mode() -> Mode {
    file().and_then(|p| std::fs::read_to_string(p).ok()).map_or(Mode::Standard, |s| named(&s))
}

pub(super) fn keep(mode: Mode) {
    let Some(p) = file().filter(|_| self::mode() != mode) else { return };
    if let Some(dir) = p.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if let Some((_, name)) = NAMES.iter().find(|n| n.0 == mode) {
        let _ = crate::notepad::write_atomic(&p, name.as_bytes()); // not kept: the next start is in the standard mode
    }
}

#[test]
fn a_kept_mode_comes_back() {
    for (mode, name) in NAMES {
        assert_eq!(named(&format!("{name}\r\n")), mode);
    }
    assert_eq!((named(""), named("graph")), (Mode::Standard, Mode::Standard));
}
