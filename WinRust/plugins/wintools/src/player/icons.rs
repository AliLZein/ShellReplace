use super::gdip as g;
use super::state::*;
use crate::gui::*;
use super::paint::label;
use windows_sys::Win32::Graphics::Gdi::*;
use winrust_common::style::{self, pal};

pub(super) fn prev_next_icon(dc: HDC, cx: f32, cy: f32, dir: f32, colour: u32) {
    let u = px(13) as f32 / 10.0;
    // the bar sits at the outer edge, the triangle points away from it
    let (bx0, bx1) = (cx + dir * 5.5 * u, cx + dir * 8.5 * u);
    g::round_fill(dc, r(bx0.min(bx1).round() as i32, (cy - 7.5 * u).round() as i32, bx0.max(bx1).round() as i32, (cy + 7.5 * u).round() as i32), colour, px(2));
    let tip = cx + dir * 2.4 * u;
    let base = cx - dir * 5.0 * u;
    let half = 6.8 * u;
    g::poly(dc, &[(tip, cy), (base, cy - half), (base, cy + half)], colour, 0.9 * u);
}

/// Play triangle or pause bars, centred on (cx, cy), as anti-aliased shapes.
pub(super) fn play_pause_icon(dc: HDC, cx: f32, cy: f32, playing: bool, colour: u32) {
    if playing {
        let (bw, bh, gap) = (px(5) as f32, px(18) as f32, px(6) as f32);
        let left = cx - (bw * 2.0 + gap) / 2.0;
        for k in 0..2 {
            let x = left + k as f32 * (bw + gap);
            g::round_fill(dc, r(x.round() as i32, (cy - bh / 2.0).round() as i32, (x + bw).round() as i32, (cy + bh / 2.0).round() as i32), colour, px(4));
        }
    } else {
        let s = px(18) as f32;
        let ox = s * 0.07;
        g::poly(dc, &[(cx - s * 0.30 + ox, cy - s * 0.44), (cx - s * 0.30 + ox, cy + s * 0.44), (cx + s * 0.48 + ox, cy)], colour, px(2) as f32);
    }
}

/// A small folder silhouette for the Open button.
pub(super) fn folder_icon(dc: HDC, rect: RECT, colour: u32) {
    let w = px(15) as f32;
    let h = px(12) as f32;
    let x = (rect.left + rect.right) as f32 / 2.0 - w / 2.0;
    let y = (rect.top + rect.bottom) as f32 / 2.0 - h / 2.0;
    g::round_fill(dc, r(x.round() as i32, y.round() as i32, (x + w * 0.48).round() as i32, (y + h * 0.36).round() as i32), colour, px(2));
    g::round_fill(dc, r(x.round() as i32, (y + h * 0.24).round() as i32, (x + w).round() as i32, (y + h).round() as i32), colour, px(3));
}

pub(super) fn speaker_icon(dc: HDC, rect: RECT, colour: u32, vol: f32) {
    let cx = (rect.left + rect.right) as f32 / 2.0 - px(1) as f32;
    let cy = (rect.top + rect.bottom) as f32 / 2.0;
    let s = px(16) as f32;
    let pts = [
        (cx - s * 0.46, cy - s * 0.18),
        (cx - s * 0.20, cy - s * 0.18),
        (cx + s * 0.12, cy - s * 0.50),
        (cx + s * 0.12, cy + s * 0.50),
        (cx - s * 0.20, cy + s * 0.18),
        (cx - s * 0.46, cy + s * 0.18),
    ];
    g::poly(dc, &pts, colour, px(1) as f32);
    if vol > 0.001 {
        let waves = if vol < 0.45 { 1 } else { 2 };
        for k in 0..waves {
            let rad = s * (0.26 + 0.24 * k as f32);
            g::arc(dc, cx + s * 0.18, cy, rad, colour, px(2) as f32 * 0.8, -52.0, 104.0);
        }
    } else {
        let (lx, ly) = (cx + s * 0.30, cy - s * 0.24);
        g::line(dc, lx, ly, lx + s * 0.34, ly + s * 0.48, colour, px(2) as f32 * 0.8);
    }
}

/// The painted top bar: the menu titles, with a soft pill under the pointer or the open one.
pub(super) fn paint_bar(dc: HDC, g: &Geom) {
    let c = pal();
    let sq = style::style().square();
    let (hot, open) = UI.with_borrow(|u| (u.hot, u.open));
    TITLES.with_borrow(|titles| {
        for (i, title) in titles.iter().enumerate() {
            let rc = g.menu[i];
            let is_open = open == Some(i);
            if is_open {
                g::round_fill(dc, rc, c.active, if sq { 0 } else { px(8) });
            } else if hot == Part::Menu(i) {
                g::round_fill(dc, rc, c.hover, if sq { 0 } else { px(8) });
            }
            label(dc, title, rc, c.text, 9, 400, DT_CENTER | DT_VCENTER | DT_SINGLELINE);
        }
    });
}

