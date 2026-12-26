//! Windows 7 look bar backgrounds: Aero glass for Win7 and the flat dark surface for Win7 Dark.

use super::*;

/// The Windows 7 look's bar background: Aero glass for the Win7 style, the flat dark surface for Win7 Dark.
pub(crate) unsafe fn win7_layer(dc: HDC, cr: RECT) {
    if win7_aero() {
        aero_layer(dc, cr);
    } else {
        win7_dark_layer(dc, cr);
    }
}

/// A vertical Windows 7 bar: the gradient running left to right, the hairline and the light catch on the screen side.
/// Returns false on a horizontal bar, where the caller draws its own background.
unsafe fn win7_vertical(dc: HDC, cr: RECT) -> bool {
    if !vert() {
        return false;
    }
    let p = pal();
    let (w, h) = (cr.right, cr.bottom);
    let left = mix(p.bg, 0, 0.12);
    let right = mix(p.bg, p.text, 0.04);
    for x in 0..w {
        let c = if w > 1 { mix(left, right, x as f32 / (w - 1) as f32) } else { right };
        fill(dc, RECT { left: x, top: 0, right: x + 1, bottom: h }, c, 0);
    }
    let left_side = i18n::style::side() == i18n::style::Side::Left;
    let edge = if left_side { w - 1 } else { 0 };
    fill(dc, RECT { left: edge, top: 0, right: edge + 1, bottom: h }, mix(p.line, p.text, 0.12), 0);
    let catch = if left_side { 0 } else { 1 };
    fill(dc, RECT { left: catch, top: 0, right: catch + 1, bottom: h }, mix(p.bg, p.text, 0.07), 0);
    true
}

/// The Windows 7 style's bar background: Aero glass (a bright upper half with a sharp break to a deeper lower half,
/// and the hairline facing the windows). The bar is opaque over the desktop; this is the painted look.
unsafe fn aero_layer(dc: HDC, cr: RECT) {
    if win7_vertical(dc, cr) {
        return;
    }
    let p = pal();
    let h = cr.bottom;
    // Sakura and Lagoon: the colour runs along the bar from the first glow to the second, with a bright edge to the windows
    if let Some([a, b, _]) = i18n::style::style().glows() {
        let step = sc(3).max(1);
        for x in (0..cr.right).step_by(step as usize) {
            let t = x as f32 / cr.right.max(1) as f32;
            fill(dc, RECT { left: x, top: 0, right: x + step, bottom: h }, mix(p.bg, mix(a, b, t), 0.22), 0);
        }
        let edge = if at_top() { h - 2 } else { 0 };
        fill(dc, RECT { left: 0, top: edge, right: cr.right, bottom: edge + 2 }, mix(p.bg, p.accent, 0.75), 0);
        return;
    }
    let half = (h / 2).max(1);
    for y in 0..h {
        let c = if y < half {
            mix(p.bg, p.text, 0.30 - 0.18 * y as f32 / half as f32)
        } else {
            let t = (y - half) as f32 / (h - half).max(1) as f32;
            mix(mix(p.bg, 0, 0.22), mix(p.bg, p.text, 0.06), t * t)
        };
        fill(dc, RECT { left: 0, top: y, right: cr.right, bottom: y + 1 }, c, 0);
    }
    // the hairline faces the windows
    let edge = if at_top() { h - 1 } else { 0 };
    fill(dc, RECT { left: 0, top: edge, right: cr.right, bottom: edge + 1 }, mix(p.line, p.text, 0.10), 0);
    if !at_top() {
        fill(dc, RECT { left: 0, top: 1, right: cr.right, bottom: 2 }, mix(p.bg, p.text, 0.07), 0);
    }
}

/// The Win7 dark style's bar background, as #1422 drew it: a sleek dark surface (near-black, a faint vertical
/// gradient from a darker top to a slightly lighter bottom, a thin light catch along the top edge and the hairline
/// facing the windows). The bar is opaque over the desktop; this is the painted look.
unsafe fn win7_dark_layer(dc: HDC, cr: RECT) {
    if win7_vertical(dc, cr) {
        return;
    }
    let p = pal();
    let h = cr.bottom;
    // top a touch darker than the bottom
    let top = mix(p.bg, 0, 0.12);
    let bottom = mix(p.bg, p.text, 0.04);
    for y in 0..h {
        let c = if h > 1 { mix(top, bottom, y as f32 / (h - 1) as f32) } else { bottom };
        fill(dc, RECT { left: 0, top: y, right: cr.right, bottom: y + 1 }, c, 0);
    }
    // the light catch under the top edge
    fill(dc, RECT { left: 0, top: 0, right: cr.right, bottom: (h / 6).max(1) }, mix(p.bg, p.text, 0.025), 0);
    // the hairline faces the windows
    let edge = if at_top() { h - 1 } else { 0 };
    fill(dc, RECT { left: 0, top: edge, right: cr.right, bottom: edge + 1 }, mix(p.line, p.text, 0.10), 0);
    if !at_top() {
        fill(dc, RECT { left: 0, top: 1, right: cr.right, bottom: 2 }, mix(p.bg, p.text, 0.07), 0);
    }
}
