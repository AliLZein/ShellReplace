//! Which pin a window belongs to: the rule that puts a window on a pinned button, kept apart from the Win32 code so it
//! also compiles and tests on the host (`rustc --test plugins/topbar/src/pinmatch.rs`).

/// One pin of the window's executable: its index in the bar's pin list and the AppUserModelID its shortcut carries
/// (lower-case, "" when it has none).
pub(crate) type PinKey<'a> = (usize, &'a str);

/// The pins a window of `exe` with the app id `id` may join: those of its executable in bar order, then those of another
/// one that carry its app id. A web app is pinned by its browser's proxy (msedge_proxy.exe) and runs in the browser: its
/// window belongs there also while the browser itself is pinned (#2098). `pins` are (target, key).
pub(crate) fn candidates<'a>(pins: impl Iterator<Item = (&'a str, PinKey<'a>)> + Clone, exe: &str, id: &str) -> Vec<PinKey<'a>> {
    let own = |target: &str| !target.is_empty() && target == exe;
    let same = pins.clone().filter(|(t, _)| own(t));
    same.chain(pins.filter(|(t, (_, a))| !own(t) && !id.is_empty() && *a == id)).map(|(_, k)| k).collect()
}

/// The pin a window belongs to, if any. `pins` are the window's `candidates`; `claimed` remembers
/// which AUMID-less pins already stand for a window's AppUserModelID in this pass.
pub(crate) fn pick_pin(pins: &[PinKey], claimed: &mut Vec<(usize, String)>, id: &str) -> Option<usize> {
    if let Some((i, _)) = pins.iter().find(|(_, a)| !id.is_empty() && *a == id) {
        return Some(*i);
    }
    if id.is_empty() {
        // A window without an app id still joins a pin of its exe: the first without one, or the first pin of
        // its exe when every pin carries one (ZapFast: the shortcut has an app id, its window none; lost in #612)
        return pins.iter().find(|(_, a)| a.is_empty()).or_else(|| pins.first()).map(|(i, _)| *i);
    }
    // A pin without an AppUserModelID cannot tell web apps apart: it stands for one of them only, and the next
    // different one gets its own button instead of joining it (#508).
    if let Some((i, _)) = claimed.iter().find(|(_, a)| a == id) {
        return Some(*i);
    }
    let free = pins.iter().find(|(i, a)| a.is_empty() && !claimed.iter().any(|(c, _)| c == i)).map(|(i, _)| *i)?;
    claimed.push((free, id.to_string()));
    Some(free)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two web apps of one browser, neither pin carrying an AppUserModelID: each window must get a button of its own
    /// instead of both collapsing into the first pin (#508).
    #[test]
    fn web_apps_of_one_browser_do_not_share_a_pin() {
        let pins = [(0, ""), (1, "")];
        let mut claimed = Vec::new();
        assert_eq!(pick_pin(&pins, &mut claimed, "brave_webapp_a"), Some(0));
        assert_eq!(pick_pin(&pins, &mut claimed, "brave_webapp_b"), Some(1));
    }

    /// One pin cannot stand for two different web apps: the second one stays a button of its own.
    #[test]
    fn one_pin_takes_only_one_unknown_web_app() {
        let pins = [(0, "")];
        let mut claimed = Vec::new();
        assert_eq!(pick_pin(&pins, &mut claimed, "webapp_a"), Some(0));
        assert_eq!(pick_pin(&pins, &mut claimed, "webapp_b"), None);
    }

    /// Several windows of the same web app stay together on the pin they already claimed.
    #[test]
    fn windows_of_the_same_web_app_share_their_pin() {
        let pins = [(0, ""), (1, "")];
        let mut claimed = Vec::new();
        assert_eq!(pick_pin(&pins, &mut claimed, "webapp_a"), Some(0));
        assert_eq!(pick_pin(&pins, &mut claimed, "webapp_a"), Some(0));
    }

    /// A pin that carries the window's own AppUserModelID still wins, AUMID-less pins or not.
    #[test]
    fn an_exact_app_id_still_wins() {
        let pins = [(0, ""), (1, "exact")];
        let mut claimed = Vec::new();
        assert_eq!(pick_pin(&pins, &mut claimed, "exact"), Some(1));
    }

    /// Windows without an AppUserModelID keep grouping on the first AUMID-less pin: two Notepad windows, one button.
    #[test]
    fn windows_without_an_app_id_keep_grouping() {
        let pins = [(0, "")];
        let mut claimed = Vec::new();
        assert_eq!(pick_pin(&pins, &mut claimed, ""), Some(0));
        assert_eq!(pick_pin(&pins, &mut claimed, ""), Some(0));
    }

    /// A window without an AppUserModelID joins a pin of its exe that carries one when that is the only pin
    /// (ZapFast: the shortcut has `me.paolino.zapfast`, its window none).
    #[test]
    fn a_window_without_an_app_id_joins_a_pin_with_one() {
        let pins = [(0, "me.paolino.zapfast")];
        let mut claimed = Vec::new();
        assert_eq!(pick_pin(&pins, &mut claimed, ""), Some(0));
    }

    /// A window without an AppUserModelID still prefers the pin of its exe that has none.
    #[test]
    fn a_window_without_an_app_id_prefers_a_pin_without_one() {
        let pins = [(0, "exact"), (1, "")];
        let mut claimed = Vec::new();
        assert_eq!(pick_pin(&pins, &mut claimed, ""), Some(1));
    }

    /// Edge and one of its web apps are both pinned: the app's window joins its own pin, not Edge's and no new button (#2098).
    #[test]
    fn a_web_app_joins_its_pin_next_to_its_browsers() {
        const EDGE: &str = r"c:\edge\msedge.exe";
        const PROXY: &str = r"c:\edge\msedge_proxy.exe";
        for edge_id in ["msedge", ""] {
            let pins = [(EDGE, (0, edge_id)), (PROXY, (1, "netflix")), (PROXY, (2, "music"))];
            let pick = |id| pick_pin(&candidates(pins.into_iter(), EDGE, id), &mut Vec::new(), id);
            assert_eq!(pick("netflix"), Some(1));
            assert_eq!(pick("music"), Some(2));
            assert_eq!(pick("msedge"), Some(0));
            assert_eq!(pick(""), Some(0), "a window without an app id takes no web app's pin");
        }
        assert!(candidates([(PROXY, (0, "netflix")), ("", (1, ""))].into_iter(), EDGE, "").is_empty());
    }

    /// The pin of the window's own executable comes before another one's with the same app id.
    #[test]
    fn a_pin_of_the_same_exe_comes_first() {
        let pins = [("old.exe", (0, "app")), ("app.exe", (1, "app"))];
        assert_eq!(candidates(pins.into_iter(), "app.exe", "app"), [(1, "app"), (0, "app")]);
    }

    /// A pin that belongs to another app is never taken by a window with an AppUserModelID.
    #[test]
    fn a_pin_with_another_app_id_never_takes_it() {
        let pins = [(0, "other")];
        let mut claimed = Vec::new();
        assert_eq!(pick_pin(&pins, &mut claimed, "mine"), None);
    }
}
