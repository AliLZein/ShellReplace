//! Where everything stands on the installer's desktop, logical px. Pure: tested on its own (`[[test]] installer-desktop`).

pub(crate) const DESK_W: f32 = 980.0;
/// The picture ends here and the footer with the buttons starts.
pub(crate) const DESK_H: f32 = 594.0;
/// The taskbar at the bottom of the picture: the topbar component.
pub(crate) const BAR_T: f32 = 548.0;
/// Below the windows: the headline and up to three lines under it.
pub(crate) const SAY_T: f32 = 456.0;
const _: () = assert!(SAY_T < BAR_T && BAR_T < DESK_H);

/// A component's window on the desktop: left, top, right, bottom. None = the taskbar (topbar), or a component nobody placed.
pub(crate) fn place(name: &str) -> Option<[f32; 4]> {
    let (l, t, w, h) = match name {
        "rust-settings" => (20.0, 20.0, 190.0, 130.0),
        "rust-shortcuts" => (20.0, 164.0, 190.0, 126.0),
        "wintools" => (20.0, 304.0, 190.0, 140.0),
        "rust-explorer" => (226.0, 20.0, 262.0, 190.0),
        "rust-explorer-app" => (226.0, 224.0, 172.0, 140.0),
        "rust-search" => (414.0, 224.0, 200.0, 156.0),
        "rtaskmgr-win32" => (504.0, 20.0, 210.0, 190.0),
        "photoview" => (730.0, 20.0, 230.0, 160.0),
        "wiztree" => (630.0, 224.0, 180.0, 156.0),
        "debloat" => (826.0, 194.0, 134.0, 122.0),
        "purge" => (826.0, 330.0, 134.0, 118.0),
        _ => return None,
    };
    Some([l, t, l + w, t + h])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `name: ..` of every entry of the PLUGINS table.
    fn plugin_names() -> Vec<&'static str> {
        let table = include_str!("../main.rs").split_once("const PLUGINS").unwrap().1;
        let names: Vec<&str> = table.lines().filter_map(|l| l.trim().strip_prefix("name: ")).map(|n| match n.split(',').next().unwrap() {
            "RUST_EXPLORER" => "rust-explorer",
            quoted => quoted.trim_matches('"'),
        }).collect();
        assert!(names.contains(&"topbar") && names.len() >= 12, "the PLUGINS table was not read: {names:?}");
        names
    }

    #[test]
    fn every_component_has_a_window() {
        for n in plugin_names() {
            assert!(n == "topbar" || place(n).is_some(), "{n} has no place on the installer's desktop: the window could not install it");
        }
    }

    #[test]
    fn windows_stay_on_the_desktop_and_apart() {
        let all: Vec<_> = plugin_names().into_iter().filter_map(|n| Some((n, place(n)?))).collect();
        for (k, (n, a)) in all.iter().enumerate() {
            assert!(a[0] >= 0.0 && a[1] >= 0.0 && a[2] <= DESK_W && a[3] <= SAY_T, "{n} leaves the desktop");
            for (m, b) in &all[k + 1..] {
                assert!(a[2] <= b[0] || b[2] <= a[0] || a[3] <= b[1] || b[3] <= a[1], "{n} covers {m}");
            }
        }
    }
}
