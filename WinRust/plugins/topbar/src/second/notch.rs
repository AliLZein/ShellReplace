//! The notch an Oxid dock on another monitor leaves while it is down, as the main one's (shelf): with this dock's apps,
//! scale and parts, on its own monitor.

use super::*;
use crate::shelf;

/// Shows, moves or hides the notch of the dock `w` for where that dock is now.
pub(crate) unsafe fn notch(w: HWND) {
    let Some((_, m)) = bars().into_iter().find(|b| b.0 == w) else { return };
    // how far it stands (0: it is down), and whether a fullscreen window took it away
    let (p, full) = dock_anim::ANIMS.with_borrow(|a| a.get(&(w as isize)).map(|a| (a.p, a.fullscreen))).unwrap_or((1.0, false));
    dock::as_dock(w, |_| shelf::update_at(w as isize, m, p, shelf::on() && !full));
}

/// The notches of every other monitor: once a second, and when another app comes to front.
pub(crate) unsafe fn notches() {
    if !crate::mac_dock() {
        return; // `dock_anim::forget` took them
    }
    for (w, _) in bars() {
        notch(w);
    }
}
