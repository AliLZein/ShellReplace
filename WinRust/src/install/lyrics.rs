//! The mod file of Rusty lyrics (plugins/rusty-lyrics): with it the search starts the program at logon. A test target, `std` only.
use std::{fs, path::Path};

const MOD: &str = "rusty-lyrics.txt";
const SETTINGS: &str = r"settings\rusty-lyrics.ini"; // the program makes it on its first run
const OLD: [&str; 2] = ["rusty-lyrics.rhai", "rusty-lyrics-start.txt"]; // of the separate program that this one replaces

/// Puts it into the mods folder. False: it is not there, and the program is not to be started.
pub(crate) fn add(mods: &Path) -> bool {
    let has = |f: &str| mods.join(f).exists();
    if has(SETTINGS) && !has(MOD) && !OLD.into_iter().any(has) {
        return false; // it ran here before, so the user removed it in the mod store: an update does not bring it back
    }
    for f in OLD {
        let _ = fs::remove_file(mods.join(f));
    }
    fs::create_dir_all(mods).is_ok() && fs::write(mods.join(MOD), include_str!("../../mods/rusty-lyrics.txt")).is_ok()
}

/// Takes it away together with the settings: after another install the lyrics are off again.
pub(crate) fn remove(mods: &Path) {
    for f in [MOD, SETTINGS] {
        let _ = fs::remove_file(mods.join(f));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A mods folder with these files in it, and what is in it afterwards.
    fn after(name: &str, files: &[&str], act: impl Fn(&Path) -> bool) -> (bool, Vec<String>) {
        let mods = std::env::temp_dir().join(format!("winrust-lyrics-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&mods);
        for f in files {
            fs::create_dir_all(mods.join(f).parent().unwrap()).unwrap();
            fs::write(mods.join(f), "x").unwrap();
        }
        let done = act(&mods);
        let mut left: Vec<String> = [MOD, OLD[0], OLD[1], SETTINGS, "other.txt"].into_iter().filter(|f| mods.join(f).exists()).map(String::from).collect();
        left.sort();
        let _ = fs::remove_dir_all(&mods);
        (done, left)
    }

    #[test]
    fn it_comes_with_the_first_install_and_with_updates() {
        assert_eq!(after("first", &[], add), (true, vec![MOD.into()])); // not even the folder was there
        assert_eq!(after("update", &[MOD, SETTINGS, "other.txt"], add), (true, vec!["other.txt".into(), MOD.into(), SETTINGS.into()]));
    }

    #[test]
    fn it_takes_over_from_the_separate_program() {
        assert_eq!(after("old", &[OLD[0], OLD[1], SETTINGS], add), (true, vec![MOD.into(), SETTINGS.into()]));
        assert_eq!(after("start", &[OLD[1], SETTINGS], add), (true, vec![MOD.into(), SETTINGS.into()]));
    }

    #[test]
    fn an_update_does_not_bring_back_what_the_user_removed() {
        assert_eq!(after("removed", &[SETTINGS], add), (false, vec![SETTINGS.into()]));
    }

    #[test]
    fn uninstalling_leaves_nothing_and_the_next_install_starts_anew() {
        assert_eq!(after("gone", &[MOD, SETTINGS, "other.txt"], |m| { remove(m); true }), (true, vec!["other.txt".into()]));
        assert_eq!(after("again", &[MOD, SETTINGS], |m| { remove(m); add(m) }), (true, vec![MOD.into()]));
    }

    #[test]
    fn the_mod_starts_the_program_where_the_bar_is_installed() {
        let text = include_str!("../../mods/rusty-lyrics.txt");
        assert!(text.contains("\nstartup Rusty lyrics = \"%ProgramFiles%\\topbar\\rusty-lyrics.exe\"\n"));
    }
}
