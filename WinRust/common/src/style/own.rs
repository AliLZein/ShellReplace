//! A style of its own for one program (#1426): rust-explorer can be light while the bar stays dark. The program keeps the
//! choice and hands it over here; the others never call this and go on with the shared style.
use super::{ALL, Style, windows_looks::windows_is_light};
use std::{io, path::PathBuf, sync::atomic::{AtomicBool, AtomicU8, Ordering::Relaxed}};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum OwnStyle {
    /// No style of its own: the shared one, with the user's colours.
    Bar,
    /// Windows 11 light or dark, whichever Windows' app mode says.
    Windows,
    Fixed(Style),
}

impl OwnStyle {
    pub fn name(self) -> &'static str {
        match self {
            OwnStyle::Bar => "bar",
            OwnStyle::Windows => "windows",
            OwnStyle::Fixed(s) => s.name(),
        }
    }
    /// Unknown or empty text (no file, a hand edit) is the shared style.
    pub fn parse(s: &str) -> OwnStyle {
        let s = s.trim();
        if s.eq_ignore_ascii_case("windows") { return OwnStyle::Windows; }
        ALL.into_iter().find(|v| v.name().eq_ignore_ascii_case(s)).map_or(OwnStyle::Bar, OwnStyle::Fixed)
    }
    fn shown(self, light: impl FnOnce() -> bool) -> Option<Style> {
        match self {
            OwnStyle::Bar => None,
            OwnStyle::Windows => Some(if light() { Style::Win11Light } else { Style::Win11Dark }),
            OwnStyle::Fixed(s) => Some(s),
        }
    }
}

/// %APPDATA%\WinRust\tools-style.txt: the look of Notepad and the other wintools, picked in rust-settings (#2698).
fn tools_file() -> Option<PathBuf> {
    std::env::var_os("APPDATA").filter(|a| !a.is_empty()).map(|a| PathBuf::from(a).join(r"WinRust\tools-style.txt"))
}

/// The saved look of the tools, the shared one until the user picks another.
pub fn tools_style() -> OwnStyle {
    OwnStyle::parse(&tools_file().and_then(|f| std::fs::read_to_string(f).ok()).unwrap_or_default())
}

/// Saves the look of the tools; telling the open ones (`broadcast`) is up to the caller.
pub fn try_set_tools_style(own: OwnStyle) -> io::Result<()> {
    let file = tools_file().ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "APPDATA"))?;
    super::write_atomic_bytes(&file, own.name().as_bytes())
}

static SHOWN: AtomicU8 = AtomicU8::new(u8::MAX); // index into ALL; MAX = the shared style
static FOLLOWS: AtomicBool = AtomicBool::new(false); // SHOWN goes with Windows' app mode

/// This process's own style, None while it shows the shared one.
pub(super) fn active() -> Option<Style> {
    ALL.get(SHOWN.load(Relaxed) as usize).copied()
}

/// Gives this process a style of its own; repainting is up to the caller. The WINRUST_STYLE preview goes first.
pub fn set_own_style(own: OwnStyle) {
    let own = if std::env::var_os("WINRUST_STYLE").is_some() { OwnStyle::Bar } else { own };
    let shown = own.shown(windows_is_light);
    SHOWN.store(shown.and_then(|s| ALL.iter().position(|&v| v == s)).map_or(u8::MAX, |i| i as u8), Relaxed);
    FOLLOWS.store(own == OwnStyle::Windows, Relaxed);
}

/// After a Windows appearance notification: whether the own style changed, None without one.
pub(super) fn refresh() -> Option<bool> {
    let before = active()?;
    if FOLLOWS.load(Relaxed) { set_own_style(OwnStyle::Windows); }
    Some(active() != Some(before))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_round_trip_and_junk_is_the_shared_style() {
        for own in ALL.into_iter().map(OwnStyle::Fixed).chain([OwnStyle::Bar, OwnStyle::Windows]) {
            assert_eq!(OwnStyle::parse(own.name()), own);
        }
        assert_eq!(OwnStyle::parse(" Windows\r\n"), OwnStyle::Windows);
        assert_eq!(OwnStyle::parse("WIN98"), OwnStyle::Fixed(Style::Win98));
        assert_eq!(OwnStyle::parse(""), OwnStyle::Bar);
        assert_eq!(OwnStyle::parse("neon"), OwnStyle::Bar);
    }

    #[test]
    fn only_the_windows_choice_asks_for_the_app_mode() {
        assert_eq!(OwnStyle::Windows.shown(|| true), Some(Style::Win11Light));
        assert_eq!(OwnStyle::Windows.shown(|| false), Some(Style::Win11Dark));
        assert_eq!(OwnStyle::Bar.shown(|| unreachable!()), None);
        assert_eq!(OwnStyle::Fixed(Style::Road).shown(|| unreachable!()), Some(Style::Road));
    }
}
