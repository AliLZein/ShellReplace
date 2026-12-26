//! `%APPDATA%\WinRust\mods\settings\rusty-lyrics.ini`: `key = word` lines, read again and again while the program runs. The
//! menu and the settings window write what the user picks into the same file: there is only this one place for a setting.
use std::path::PathBuf;
use winrust_common::style::{read_or_missing, write_atomic_bytes};

// a setting and its comment make a paragraph: a file that lacks one gets it as it stands here
const DEFAULTS: &str = "\
# Rusty lyrics: right-click the lyrics for a menu, or change a word here and save.

# on or off. Off ends the program, \"Rusty lyrics: on\" in the search (Alt+Space) starts it again.
# While it is on, the artist, title and length of each song Spotify plays go to lrclib.net to find the lyrics.
show = off

# right (beside the tray) or left (the left end of the bar)
side = right

# the text leaves after so many seconds of pause. 0: it never does
hide = 60

# on: the text leaves while a song has no lyrics
hide_no_lyrics = off

# primary, all or others: the monitors to show it on. The other monitors need a bar of their own.
monitors = primary

# on: a card with more of the lyrics opens while the mouse rests on the text
card = on

# a left click on the text: nothing, spotify (opens it) or pause (pauses, or plays on)
click = nothing

# the text's size in percent
size = 100

# the most room it takes on the bar, 200 to 600
width = 360

# 2: the current line and the next one, 1: only the current one
lines = 2

# in thousandths of a second. 500: the lyrics come half a second earlier, -500: half a second later
offset = 0
";

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Monitors {
    Primary,
    All,
    Others,
}

impl Monitors {
    /// Whether the text goes on this bar (0 is the main one) when there are so many others. Without another one it stays
    /// on the main bar.
    pub fn has(self, bar: usize, others: usize) -> bool {
        match self {
            Monitors::Primary => bar == 0,
            Monitors::All => true,
            Monitors::Others => bar > 0 || others == 0,
        }
    }
}

/// What a left click on the text does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Click {
    Nothing,
    Spotify,
    Pause,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Settings {
    pub show: bool,
    pub left: bool,
    pub hide: u64, // seconds, 0: never
    pub hide_no_lyrics: bool,
    pub monitors: Monitors,
    pub card: bool,
    pub click: Click,
    pub size: i32, // percent
    pub width: i32, // logical pixels
    pub one: bool, // only the current line
    pub offset: i64, // ms, earlier
}

impl Settings {
    /// None for an empty file: an editor is just writing it.
    fn parse(ini: &str) -> Option<Settings> {
        let ini = ini.to_lowercase();
        let value = |key| ini.lines().filter_map(|l| l.split_once('=')).find(|(k, _)| k.trim() == key).map_or("", |(_, v)| v.trim());
        (!ini.trim().is_empty()).then(|| Settings {
            show: value("show") == "on",
            left: value("side") == "left",
            hide: value("hide").parse().unwrap_or(60),
            hide_no_lyrics: value("hide_no_lyrics") == "on",
            monitors: match value("monitors") { "all" => Monitors::All, "others" => Monitors::Others, _ => Monitors::Primary },
            card: value("card") != "off",
            click: match value("click") { "spotify" => Click::Spotify, "pause" => Click::Pause, _ => Click::Nothing },
            size: value("size").parse().unwrap_or(100).clamp(60, 200),
            width: value("width").parse().unwrap_or(360).clamp(200, 600),
            one: value("lines") == "1",
            offset: value("offset").parse().unwrap_or(0).clamp(-10_000, 10_000),
        })
    }

    pub fn read() -> Option<Settings> {
        Self::parse(&std::fs::read_to_string(file()?).ok()?)
    }
}

pub fn file() -> Option<PathBuf> {
    winrust_common::mods::dir().map(|d| d.join(r"settings\rusty-lyrics.ini"))
}

fn is(line: &str, key: &str) -> bool {
    line.split_once('=').is_some_and(|(k, _)| k.trim().eq_ignore_ascii_case(key))
}

/// The same file with another word after `key =`; everything else stays as the user wrote it.
fn with(ini: &str, key: &str, word: &str) -> String {
    let new = format!("{key} = {word}");
    let mut lines: Vec<&str> = ini.lines().map(|l| if is(l, key) { new.as_str() } else { l }).collect();
    if !lines.contains(&new.as_str()) { lines.push(&new); }
    lines.join("\n") + "\n"
}

/// The same file with the settings it does not have yet, so that a file of an older version shows what there is.
fn whole(ini: &str) -> String {
    let lacks = |part: &&str| part.lines().last().and_then(|l| l.split_once(" =")).is_some_and(|(key, _)| !ini.lines().any(|l| is(l, key)));
    DEFAULTS.split("\n\n").filter(lacks).fold(ini.into(), |all, part| format!("{}\n\n{}\n", all.trim_end(), part.trim_end()))
}

fn switch(on: bool) -> &'static str {
    if on { "on" } else { "off" }
}

/// Where there is no file (any more), one with the lyrics on or off as they are now.
fn begun(ini: &str, show: bool) -> String {
    if ini.trim().is_empty() { with(DEFAULTS, "show", switch(show)) } else { ini.into() }
}

/// A file that cannot be read is not replaced.
fn change(show: bool, new: impl FnOnce(&str) -> String) -> std::io::Result<()> {
    let Some(file) = file() else { return Ok(()) };
    let old = read_or_missing(&file)?;
    let new = new(&begun(&old, show));
    if new == old { Ok(()) } else { write_atomic_bytes(&file, new.as_bytes()) }
}

/// Makes the file if there is none, adds what it lacks, and switches the lyrics on or off if asked to.
pub fn prepare(show: Option<bool>) -> std::io::Result<()> {
    change(false, |old| show.map_or_else(|| whole(old), |on| with(&whole(old), "show", switch(on))))
}

/// Writes what the user picked. `show`: whether the lyrics are on now.
pub fn set(show: bool, key: &str, word: &str) -> std::io::Result<()> {
    change(show, |old| with(old, key, word))
}

/// Everything as it was at first, but on or off as it is. The user's own lines stay.
fn reset(ini: &str) -> String {
    DEFAULTS.lines().filter_map(|l| l.split_once(" = ")).filter(|(key, _)| !key.starts_with('#') && *key != "show").fold(whole(ini), |all, (key, word)| with(&all, key, word))
}

pub fn restore(show: bool) -> std::io::Result<()> {
    change(show, reset)
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub const FIRST: Settings = Settings { show: false, left: false, hide: 60, hide_no_lyrics: false, monitors: Monitors::Primary, card: true, click: Click::Nothing, size: 100, width: 360, one: false, offset: 0 };

    /// What the program reads after the menu has written this.
    pub fn after(key: &str, word: &str) -> Settings {
        Settings::parse(&with(DEFAULTS, key, word)).unwrap()
    }

    #[test]
    fn nothing_is_shown_or_sent_until_it_is_switched_on() {
        assert_eq!(Settings::parse(DEFAULTS), Some(FIRST));
        assert_eq!(after("show", "on"), Settings { show: true, ..FIRST });
        assert_eq!(with(&with(DEFAULTS, "show", "on"), "show", "off"), DEFAULTS);
    }

    #[test]
    fn the_file_of_the_separate_program_still_works() {
        let ini = "# side: right or left\n Show=on\n side = Left \nlanguage = de\n";
        assert_eq!(Settings::parse(ini), Some(Settings { show: true, left: true, ..FIRST }));
        assert_eq!(with(ini, "show", "off"), "# side: right or left\nshow = off\n side = Left \nlanguage = de\n");
        assert_eq!(with("side = left", "show", "on"), "side = left\nshow = on\n");
        assert_eq!(Settings::parse(" \n"), None); // an editor is just writing it: keep what we have
    }

    #[test]
    fn an_older_file_gets_only_what_it_lacks() {
        let old = "# mine\nshow = on\nHide = 5\n";
        let new = whole(old);
        assert!(new.starts_with(old) && new.ends_with("\noffset = 0\n"), "{new}");
        assert_eq!(Settings::parse(&new), Some(Settings { show: true, hide: 5, ..FIRST }));
        assert_eq!(new.matches("hide = ").count(), 0);
        assert_eq!((whole(&new), whole(DEFAULTS)), (new, DEFAULTS.into()));
    }

    #[test]
    fn a_file_that_is_gone_does_not_switch_the_lyrics_on() {
        for show in [false, true] {
            let new = with(&begun(" \n", show), "width", "420");
            assert_eq!(Settings::parse(&new), Some(Settings { show, width: 420, ..FIRST }));
        }
        assert_eq!(begun("side = left", true), "side = left");
    }

    #[test]
    fn a_word_nobody_knows_leaves_the_default() {
        let ini = "show = on\nhide = soon\nhide_no_lyrics = maybe\nmonitors = 7\ncard =\nclick = ?\nsize = big\nwidth =\nlines = 3\noffset = 1.5";
        assert_eq!(Settings::parse(ini), Some(Settings { show: true, ..FIRST }));
    }

    #[test]
    fn a_number_out_of_range_is_brought_back() {
        let of = |ini| Settings::parse(ini).map(|s| (s.size, s.width, s.offset)).unwrap();
        assert_eq!(of("size = 1\nwidth = 9999\noffset = -99999"), (60, 600, -10_000));
        assert_eq!(of("size = 130\nwidth = 240\noffset = -500"), (130, 240, -500));
    }

    #[test]
    fn restoring_keeps_what_is_the_users_own() {
        let new = reset("# mine\nshow = on\nside = left\nlanguage = de\nsize = 130\n");
        assert_eq!(Settings::parse(&new), Some(Settings { show: true, ..FIRST }));
        assert!(new.starts_with("# mine\n") && new.contains("\nlanguage = de\n"), "{new}");
    }

    #[test]
    fn the_text_is_never_on_no_monitor_at_all() {
        let on = |m: Monitors, others| (0..=others).filter(|&i| m.has(i, others)).collect::<Vec<_>>();
        assert_eq!([Monitors::Primary, Monitors::All, Monitors::Others].map(|m| on(m, 2)), [vec![0], vec![0, 1, 2], vec![1, 2]]);
        assert_eq!([Monitors::Primary, Monitors::All, Monitors::Others].map(|m| on(m, 0)), [vec![0], vec![0], vec![0]]);
    }
}
