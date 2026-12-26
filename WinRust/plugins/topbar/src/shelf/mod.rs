//! topbar: the dock's notch. A dock that got out of an app's way (it lies flat: see liquid::tilt) leaves a miniature of
//! itself on the bottom edge of the screen: a tab of the dock's own glass with the icons of the apps that run, a dot
//! under the one in front, the typing language, the battery and the time. Clicks go through it, and it is gone
//! while the dock stands or a fullscreen app runs. The pointer on it, or at the screen's bottom edge as without the
//! notch, stands the dock up again.
//!
//! The glass is the dock's (liquid::base, with the dock's tint, clarity and light or dark): a rounded shape whose
//! lower corners lie under the screen's edge, so the tab grows out of the edge. Two feet widen it where it meets the
//! edge. The picture is kept; fading and rising cost one call a frame. The glass looks behind itself again now and
//! then: the app under it scrolls and plays.
//!
//! The dock of another monitor leaves its own (second/notch.rs), with that dock's apps, scale and parts.
use super::*;
use std::hash::{Hash, Hasher};

const CLASS: &str = "topbar_shelf";
// logical px
const H: i32 = 26; // what shows of it
const ICON: i32 = 16;
const TOP: i32 = 5; // the icons' upper edge (the dot of the app in front has the room below)
const GAP: i32 = 9;
const PAD: i32 = 13;
const WORD_GAP: i32 = 9; // between the language, the battery and the time
const FOOT: i32 = 9; // how far a foot reaches out along the edge, and up
const MAX_APPS: usize = 12;
const MIN_W: i32 = 48; // a dock without a clock and with no app running still leaves something to point at
const RISE_MS: f32 = 150.0; // it comes out of the edge once the dock is down
/// The glass looks behind itself again this often, as the dock's does (the setting; 0: only with a new picture).
fn look_ms() -> u64 {
    i18n::style::glass_cfg().look as u64 * 1000
}

/// The dock leaves a notch when it gets out of the way (the setting, and only for a dock at the bottom).
pub(crate) fn on() -> bool {
    mac_dock() && i18n::style::glass_cfg().shelf && !vert() && !at_top()
}

/// How far out the notch is after `dt` ms more: it waits until the dock is all the way down (`p` 0), then comes out of
/// the edge; a dock that stands up again sends it back at once: the two are not seen through each other.
pub(crate) fn out(v: f32, p: f32, dt: f32, active: bool) -> f32 {
    if !active {
        0.0
    } else if p <= 0.0 {
        (v + dt / RISE_MS).min(1.0)
    } else {
        v.min(1.0 - smooth(0.0, 0.12, p))
    }
}

/// The glass looks behind itself again (`every` 0: only for a change). A new time is no change: it may show seconds.
fn looks_again(changed: bool, resting: bool, since: u64, every: u64) -> bool {
    changed || resting && every > 0 && since >= every
}

/// The typing language as the notch names it: two letters of the dock's label ("ENG" is "EN", "ARA" is "AR"); a label
/// in another script as it is; nothing while the language is not known.
pub(crate) fn short_lang(label: &str) -> String {
    if label.chars().count() >= 2 && label.chars().all(|c| c.is_ascii_alphabetic()) {
        label[..2].to_uppercase()
    } else if label == "—" {
        String::new()
    } else {
        label.to_string()
    }
}

/// Where the notch's top edge is, while it is on screen.
pub(crate) unsafe fn top() -> Option<i32> {
    st(MAIN, |s| s.shown.then(|| crate::barmon::top() + crate::barmon::height() - s.h))
}

/// The pointer is on the notch: pointing at it stands the dock up, like the screen's edge under it.
pub(crate) unsafe fn under(pt: POINT) -> bool {
    under_at(MAIN, crate::barmon::rect(), pt)
}

/// The same for the notch `key` on the monitor `m`.
pub(crate) unsafe fn under_at(key: isize, m: [i32; 4], pt: POINT) -> bool {
    st(key, |s| s.shown && s.v >= 1.0 && on_tab(m, (s.w, s.h), (pt.x, pt.y)))
}

/// The point is on a notch `w` wide and `h` high, in the middle of the bottom edge of the monitor.
fn on_tab([l, _, r, b]: [i32; 4], (w, h): (i32, i32), (x, y): (i32, i32)) -> bool {
    let left = l + (r - l - w) / 2;
    x >= left && x < left + w && y >= b - h && y < b
}

/// `update` for the notch `key`, as its own dock.
unsafe fn step(key: isize) {
    if key == MAIN { update() } else { second::notch(key as HWND) }
}

unsafe extern "system" fn proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == WM_PAINT {
        // its glass came (liquid/capture.rs and gpu.rs ask for a paint then): drawn over it
        let mut ps: PAINTSTRUCT = zeroed();
        BeginPaint(h, &mut ps);
        EndPaint(h, &ps);
        if let Some(key) = key_of(h) {
            st(key, |s| s.glass = true);
            step(key);
        }
        return 0;
    }
    if msg == WM_TIMER {
        match key_of(h) {
            Some(key) if wp == 2 => fade_step(key), // on its way to new glass
            Some(key) => step(key), // on its way out of the edge
            None => {}
        }
        return 0;
    }
    DefWindowProcW(h, msg, wp, lp)
}

/// Shows, moves or hides the notch for where the dock is now, and draws it again if the apps, the app in front or the
/// time changed. Called on every step of the dock's way down or up, once a second, when another app comes to front,
/// and by its own timer while it comes out.
pub(crate) unsafe fn update() {
    update_at(MAIN, crate::barmon::rect(), BAR_P.get(), on() && !FULLSCREEN.load(Relaxed));
}

/// The notch `key` on the monitor `m`, whose dock stands `p` far (0: it is down). `active`: there may be one at all.
pub(crate) unsafe fn update_at(key: isize, m: [i32; 4], p: f32, active: bool) {
    let t = now_ms();
    let (v, hwnd) = st(key, |s| {
        let dt = if s.v <= 0.0 { 15.0 } else { t.saturating_sub(s.at).min(50) as f32 };
        s.at = t;
        s.v = if winrust_common::motion::enabled() {
            out(s.v, p, dt, active)
        } else if active && p <= 0.0 {
            1.0
        } else {
            0.0 // with Windows' animation effects off the notch is there at once
        };
        (s.v, s.hwnd)
    });
    if v <= 0.0 {
        if !on() {
            gone(key);
        } else if !hwnd.is_null() {
            hide(key);
        }
        return;
    }
    let hwnd = if hwnd.is_null() {
        let hi = GetModuleHandleW(null());
        let class = wide(CLASS);
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hInstance: hi, lpszClassName: class.as_ptr(), ..zeroed() });
        // never takes a click: what is under it stays the app's
        let ex = WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_LAYERED | WS_EX_TRANSPARENT;
        let h = CreateWindowExW(ex, class.as_ptr(), null(), WS_POPUP, 0, 0, 1, 1, null_mut(), null_mut(), hi, null());
        if h.is_null() {
            return;
        }
        st(key, |s| s.hwnd = h);
        liquid::aside(h, true); // the dock's glass does not see it
        h
    } else {
        hwnd
    };
    let apps = running();
    let (time, _) = clock_texts();
    let p_ = pal();
    let g = i18n::style::glass_cfg();
    // after the apps: the typing language, the battery, the time (the first two a little dimmer: the time leads)
    let quiet = mix(p_.text, p_.dim, 0.45);
    let mut words: Vec<(String, u32)> = Vec::new();
    let lang = LANG_LABEL.with_borrow(|l| short_lang(l));
    if !lang.is_empty() {
        words.push((lang, quiet));
    }
    let (pct, ac) = BAT.get();
    if pct >= 0 {
        words.push((format!("{pct}%"), if pct <= 20 && !ac { rgb(255, 105, 97) } else { quiet }));
    }
    let mut hs = std::collections::hash_map::DefaultHasher::new();
    (apps.iter().map(|(i, f)| (*i as isize, *f)).collect::<Vec<_>>(), &words, SCALE.get().to_bits(), p_.accent, p_.text).hash(&mut hs);
    (g.liquid, g.tint, g.clarity, g.round, winrust_common::style::mac_light()).hash(&mut hs);
    let still = hs.finish();
    if !second::hides().clock {
        time.hash(&mut hs); // a dock without a clock leaves a notch without the time
        words.push((time, p_.text));
    }
    let sig = hs.finish() | 1;
    // the glass looks behind itself again when more than the time changed, and now and then while it rests (not on its
    // way: the dock is still in the picture then)
    let (fresh, look) = st(key, |s| (s.sig != sig, s.sig != 0 && looks_again(s.still != still, v >= 1.0 && p <= 0.0, t.saturating_sub(s.look), look_ms())));
    let glass = st(key, |s| std::mem::take(&mut s.glass));
    if fresh || look || glass {
        if look {
            liquid::refresh(hwnd);
        }
        // new glass alone (the same icons and words over it): the picture on screen goes over to the new one
        let old = st(key, |s| if !fresh && s.shown && !s.bits.is_null() { std::slice::from_raw_parts(s.bits, (s.w * s.h) as usize).to_vec() } else { Vec::new() });
        render(key, m, hwnd, &apps, &words, p_.accent, p_.text);
        st(key, |s| {
            s.look = if look || s.sig == 0 { t } else { s.look }; // a new second over the same glass is not a look
            (s.sig, s.still, s.fade) = (sig, still, None);
            if !old.is_empty() && old.len() == (s.w * s.h) as usize && !s.bits.is_null() {
                let px = std::slice::from_raw_parts_mut(s.bits, old.len());
                if px[..] != old[..] && winrust_common::motion::enabled() {
                    let to = px.to_vec();
                    px.copy_from_slice(&old);
                    s.fade = Some((old, to, t));
                    winrust_common::frames::next(hwnd, 2);
                }
            }
        });
    }
    st(key, |s| {
        if s.dc.is_null() {
            return;
        }
        let e = 1.0 - (1.0 - v) * (1.0 - v) * (1.0 - v);
        let y = m[3] - s.h + ((1.0 - e) * s.h as f32 * 0.8) as i32;
        let a = (v * 255.0) as u8;
        if fresh || look || glass || s.drawn != (a, y) || !s.shown {
            let dst = POINT { x: m[0] + (m[2] - m[0] - s.w) / 2, y };
            let (size, src) = (SIZE { cx: s.w, cy: s.h }, POINT { x: 0, y: 0 });
            let blend = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: a, AlphaFormat: AC_SRC_ALPHA as u8 };
            UpdateLayeredWindow(s.hwnd, null_mut(), &dst, &size, s.dc, &src, 0, &blend, ULW_ALPHA);
            if !s.shown {
                SetWindowPos(s.hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW);
            }
            (s.shown, s.drawn) = (true, (a, y));
        }
    });
    if v < 1.0 && p <= 0.0 {
        winrust_common::frames::next(hwnd, 1);
    } else {
        KillTimer(hwnd, 1);
    }
}

mod render;
mod state;

use render::{render, running};
pub(crate) use state::{gone, release, retop};
use state::{MAIN, fade_step, hide, key_of, st};
#[cfg(test)]
use render::foot_cover;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_notch_waits_for_the_dock_to_be_down_and_leaves_as_it_stands_up() {
        assert_eq!(out(0.0, 0.5, 15.0, true), 0.0); // the dock is on its way down: not yet
        let mut v = 0.0;
        for _ in 0..12 {
            v = out(v, 0.0, 15.0, true); // down: it comes out
        }
        assert_eq!(v, 1.0);
        assert!(out(1.0, 0.05, 15.0, true) < 1.0); // the dock stands up: back in
        assert_eq!(out(1.0, 0.12, 15.0, true), 0.0); // and gone before the dock is seen
        assert_eq!(out(1.0, 0.0, 15.0, false), 0.0); // a fullscreen app, or the setting off
    }

    #[test]
    fn a_notch_is_pointed_at_on_its_own_monitor_only() {
        let (left, right) = ([-1920, 0, 0, 1080], [0, 0, 1920, 1080]);
        assert!(on_tab(left, (300, 26), (-960, 1070)));
        assert!(!on_tab(right, (300, 26), (-960, 1070)));
        assert!(on_tab(right, (300, 26), (960, 1079)));
        assert!(!on_tab(left, (300, 26), (-960, 1053))); // above it
        assert!(!on_tab(left, (300, 26), (-1200, 1070))); // beside it
    }

    #[test]
    fn a_new_second_alone_does_not_copy_the_screen() {
        assert!(!looks_again(false, true, 1000, 2000)); // only the time changed, the last look is fresh
        assert!(looks_again(false, true, 2000, 2000)); // the setting's time is up
        assert!(looks_again(true, false, 0, 2000)); // another app in front: at once
        assert!(!looks_again(false, false, 9000, 2000)); // on its way: the dock is still in the picture
        assert!(!looks_again(false, true, 9000, 0)); // the setting: never by itself
    }

    #[test]
    fn the_typing_language_in_two_letters() {
        assert_eq!((short_lang("ENG"), short_lang("ARA"), short_lang("en")), ("EN".into(), "AR".into(), "EN".into()));
        assert_eq!((short_lang("中"), short_lang("—"), short_lang("")), ("中".into(), String::new(), String::new()));
    }

    #[test]
    fn the_docks_icon_and_height_are_set_apart() {
        use winrust_common::style::{dock_sizes, nearest_size, DOCK_HEIGHTS, DOCK_ICONS};
        assert_eq!(dock_sizes(0, 0, 33.2), (33.2, 42.2)); // neither set: as before
        assert_eq!(dock_sizes(24, 47, 33.2), (24.0, 47.0)); // a small icon in a tall dock
        assert_eq!(dock_sizes(38, 34, 33.2), (27.0, 34.0)); // a big icon in a small dock: what fits
        assert_eq!(dock_sizes(0, 34, 30.0), (27.0, 34.0));
        assert_eq!((nearest_size(&DOCK_ICONS, 33.2), nearest_size(&DOCK_HEIGHTS, 42.2)), (2, 2)); // M and M
        // the side text and symbols grow with the dock, whatever the icon: 11 to 16 px of text, 13 to 17 px symbols
        let px: Vec<(i32, i32)> = DOCK_HEIGHTS.iter().map(|&d| winrust_common::style::dock_side(d as f32)).map(|(t, g)| ((13.0 * t).round() as i32, (16.0 * g).round() as i32)).collect();
        assert_eq!(px, [(11, 13), (13, 14), (14, 16), (15, 16), (16, 17)]);
    }

    #[test]
    fn the_status_symbols_stand_evenly() {
        // 3 px a unit; the volume's ink 45 px, "77%" 66 px
        let s = crate::mac::status_layout(3.0, 45, Some(66));
        let wifi = (s.wifi.0 - 25, s.wifi.0 - 25 + 51); // a 41 px symbol is 51 px wide
        let pad = wifi.0 - s.pill;
        assert_eq!(pad, 27);
        assert_eq!((s.vol - wifi.1, s.bat.0 - (s.vol + 45)), (pad, pad)); // the same air between the three
        assert_eq!(s.w - (s.pct + 66), pad); // and after the percentage
        assert_eq!((s.wifi.1, s.bat.2), (41, 33)); // one height: the symbol is as tall as its size, the battery a little less
        assert!(s.cuts.0 > wifi.1 && s.cuts.0 < s.vol && s.cuts.1 > s.vol + 45 && s.cuts.1 < s.bat.0);
        let none = crate::mac::status_layout(3.0, 45, None);
        assert_eq!((none.bat.0, none.w), (-1, none.vol + 45 + pad)); // no battery: the pill ends after the volume
        assert_eq!((none.dev_n, none.dev_cut), (0, i32::MAX));
        let with_devs = crate::mac::status_layout_devs(3.0, 45, Some(66), &[54, 60], [true; 2]);
        assert_eq!(with_devs.dev_n, 2);
        assert_eq!(with_devs.devs[0].glyph - (with_devs.pct + 66), pad);
        assert!(with_devs.dev_cut > with_devs.pct + 66 && with_devs.dev_cut < with_devs.devs[0].glyph);
        assert_eq!(with_devs.devs[1].glyph - (with_devs.devs[0].pct + 54), pad);
        assert_eq!(with_devs.w - (with_devs.devs[1].pct + 60), pad);
        let desk_dev = crate::mac::status_layout_devs(3.0, 45, None, &[54], [true; 2]);
        assert_eq!((desk_dev.bat.0, desk_dev.dev_n), (-1, 1));
        assert_eq!(desk_dev.devs[0].glyph - (desk_dev.vol + 45), pad);
        assert!(desk_dev.dev_cut > desk_dev.vol + 45 && desk_dev.dev_cut < desk_dev.devs[0].glyph);
        // the language or the network hidden: what is left moves up, and no part of the pill is the network's any more
        let no_lang = crate::mac::status_layout_devs(3.0, 45, Some(66), &[], [false, true]);
        assert_eq!((no_lang.lang, no_lang.pill, s.w - no_lang.w), (0, 0, s.pill));
        let no_net = crate::mac::status_layout_devs(3.0, 45, Some(66), &[], [true, false]);
        assert_eq!((no_net.vol - no_net.pill, no_net.cuts.0, s.w - no_net.w), (pad, 0, 51 + pad));
    }

    #[test]
    fn a_maximized_window_without_any_frame_is_in_full_screen() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{WS_CAPTION, WS_MAXIMIZE, WS_POPUP, WS_THICKFRAME, WS_VISIBLE};
        assert!(crate::bare(WS_VISIBLE | WS_MAXIMIZE)); // a browser's video: maximized, title and border gone
        assert!(crate::bare(WS_VISIBLE | WS_POPUP));
        assert!(!crate::bare(WS_VISIBLE | WS_MAXIMIZE | WS_THICKFRAME)); // frameless by design, maximized: an app
        assert!(!crate::bare(WS_VISIBLE | WS_MAXIMIZE | WS_CAPTION | WS_THICKFRAME)); // an ordinary maximized window
    }

    #[test]
    fn a_screenshot_opens_in_snipping_tool_then_paint() {
        let app = |class: &str, id: &str| (class.to_string(), id.to_string());
        let all = [app("AppXphotos", "Microsoft.Windows.Photos_8wekyb3d8bbwe!App"), app("AppXpaint", "Microsoft.Paint_8wekyb3d8bbwe!App"), app("AppXsnip", "Microsoft.ScreenSketch_8wekyb3d8bbwe!App")];
        assert_eq!(crate::shot::editor_class(&all).as_deref(), Some("AppXsnip"));
        assert_eq!(crate::shot::editor_class(&all[..2]).as_deref(), Some("AppXpaint"));
        assert_eq!(crate::shot::editor_class(&all[..1]), None); // a viewer is no editor: the file's own "edit" then
    }

    #[test]
    fn the_desktop_corner_is_there_with_the_dock_but_not_in_full_screen() {
        let wanted = crate::mac::corner_wanted;
        assert!(wanted(false, true, true, false)); // the dock is up, over the desktop or over a maximized app
        assert!(!wanted(true, true, true, false)); // a film has the screen: that corner is its "leave full screen"
        assert!(!wanted(false, false, true, false)); // the dock is down
        assert!(!wanted(false, true, true, true)); // an area of the screen is being picked
        assert!(!wanted(false, true, false, false)); // WinRust's own bar has no such corner
    }

    #[test]
    fn a_readout_keeps_to_what_is_on_screen() {
        let y = crate::tip_resting_y;
        assert_eq!(y(true, Some(2322), 2400, 74, 18), None); // the dock is up: over its own symbol, as ever
        assert_eq!(y(false, Some(2322), 2400, 74, 18), Some(2230)); // the dock is down: right above the notch
        assert_eq!(y(false, None, 2400, 74, 18), Some(2308)); // a film has the screen: at its bottom edge
    }

    #[test]
    fn a_foot_runs_from_the_tabs_side_to_the_edge() {
        let f = 27.0;
        assert_eq!(foot_cover(0.5, 0.5, f), 0.0); // the upper outer corner: open
        assert_eq!(foot_cover(f - 0.5, f - 0.5, f), 1.0); // the corner between tab and edge: glass
        assert!(foot_cover(f - 0.5, 0.5, f) > 0.0 && foot_cover(f - 0.5, 0.5, f) < 1.0); // it meets the tab's side
        assert!(foot_cover(0.5, f - 0.5, f) > 0.0 && foot_cover(0.5, f - 0.5, f) < 1.0); // and thins out along the edge
    }
}
