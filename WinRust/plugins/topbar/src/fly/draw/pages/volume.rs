#![allow(unsafe_op_in_unsafe_fn)]
//! Compact Windows 10-style Volume flyout (`Kind::Volume`, #2709):
//! audio output device selector, mute button, interactive volume slider, and percentage readout.

use super::*;

pub(in crate::fly) const VOL_W: i32 = 360;
pub(in crate::fly) const VOL_H: i32 = 108;

pub(in crate::fly) fn volume_size() -> (i32, i32) {
    (VOL_W, VOL_H)
}

/// Hit-test rectangles for `Kind::Volume`: output selector, mute toggle, and volume slider only.
pub(in crate::fly) fn volume_rects(w: i32, _h: i32) -> Vec<(RECT, Act)> {
    vec![
        (r(14, 12, w - 14, 46), Act::Outputs),
        (r(16, 56, 52, 96), Act::Mute),
        (r(56, 56, w - 16, 96), Act::VolSlide),
    ]
}

/// Volume delta for keyboard navigation while `Kind::Volume` is focused.
pub(in crate::fly) fn volume_key_delta(vk: u16) -> Option<i32> {
    match vk {
        VK_RIGHT | VK_UP => Some(2),
        VK_LEFT | VK_DOWN => Some(-2),
        VK_PRIOR => Some(10),
        VK_NEXT => Some(-10),
        _ => None,
    }
}

#[allow(clippy::too_many_arguments)]
pub(in crate::fly::draw) unsafe fn paint_volume(dc: HDC, w: i32, h: i32, f_txt: HFONT, f_small: HFONT, f_glyph: HFONT, f_semi: HFONT, f_gs: HFONT) {
    let rs = volume_rects(w, h);
    let out_rc = rs[0].0;
    let mute_rc = rs[1].0;
    let vol_rc = rs[2].0;
    let (vol, muted) = VOL.get();
    let vpct = if muted { 0 } else { vol.clamp(0, 100) };
    let over = OVER.get();
    let hot = |a: Act| over == Some(a);

    if crate::mac() {
        use crate::mac::{fill_round, wash};
        let light = style().light();
        let white = rgb(255, 255, 255);
        let soft = mix(pal().text, pal().dim, 0.45);
        // Output device selector pill
        wash(dc, out_rc, if hot(Act::Outputs) { 0.17 } else { 0.08 }, (out_rc.bottom - out_rc.top) / 2);
        SelectObject(dc, f_gs);
        crate::status::themes::control(dc, "\u{E7F5}", RECT { right: out_rc.left + sc(34), ..out_rc }, soft, DT_CENTER);
        SelectObject(dc, f_small);
        crate::OUTPUT_NAME.with_borrow(|name| {
            let label = if name.is_empty() { output_title() } else { name.as_str() };
            text(dc, label, RECT { left: out_rc.left + sc(34), right: out_rc.right - sc(30), ..out_rc }, pal().text, DT_LEFT | DT_END_ELLIPSIS);
        });
        SelectObject(dc, f_gs);
        crate::status::themes::control(dc, "\u{E76C}", RECT { left: out_rc.right - sc(30), ..out_rc }, soft, DT_CENTER);
        // Mute button
        let mb = RECT { left: mute_rc.left + sc(2), top: mute_rc.top + sc(4), right: mute_rc.right - sc(2), bottom: mute_rc.bottom - sc(4) };
        wash(dc, mb, if hot(Act::Mute) { 0.18 } else { 0.09 }, (mb.bottom - mb.top) / 2);
        SelectObject(dc, f_glyph);
        crate::status::themes::control(dc, if muted || vol == 0 { "\u{E74F}" } else { "\u{E767}" }, mb, if muted { BAD } else { pal().text }, DT_CENTER);
        // Capsule slider aligned with slide()'s active span + percentage readout
        let cap = RECT { left: vol_rc.left + sc(4), top: vol_rc.top + sc(7), right: vol_rc.right - sc(SL_PCT_W + 4), bottom: vol_rc.bottom - sc(7) };
        let (cw, kd) = ((cap.right - cap.left) as f32, (cap.bottom - cap.top) as f32);
        wash(dc, cap, 0.12, (kd / 2.0) as i32);
        let end = kd + (cw - kd).max(0.0) * (vpct as f32 / 100.0);
        let (x, yy) = (cap.left as f32, cap.top as f32);
        fill_round(dc, x, yy, end, kd, kd / 2.0, if light { pal().accent } else { rgb(236, 237, 240) }, 1.0);
        fill_round(dc, x + end - kd - 1.0, yy - 1.0, kd + 2.0, kd + 2.0, kd / 2.0 + 1.0, rgb(0, 0, 0), 0.16);
        fill_round(dc, x + end - kd, yy, kd, kd, kd / 2.0, white, 1.0);
        SelectObject(dc, f_semi);
        text(dc, &format!("{vpct}%"), RECT { left: vol_rc.right - sc(SL_PCT_W), right: vol_rc.right - sc(4), ..vol_rc }, pal().text, DT_RIGHT);
        return;
    }

    let card = card();
    let g = |a: Act, rc: RECT, from: u32, to: u32, rad: i32| glow(dc, rc.top * 4096 + rc.left + 1_000_000, hot(a), rc, from, to, rad);
    // Output device selector row
    g(Act::Outputs, out_rc, pal().bg, mix(card, pal().text, 0.08), sc(10));
    SelectObject(dc, f_txt);
    crate::OUTPUT_NAME.with_borrow(|name| {
        let label = if name.is_empty() { output_title() } else { name.as_str() };
        text(dc, label, RECT { left: out_rc.left + sc(10), right: out_rc.right - sc(32), ..out_rc }, pal().text, DT_LEFT | DT_END_ELLIPSIS);
    });
    SelectObject(dc, f_gs);
    crate::status::themes::control(dc, "\u{E76C}", RECT { left: out_rc.right - sc(32), ..out_rc }, pal().dim, DT_CENTER);

    // Subtle divider between device header and slider row
    fill(dc, r(16, 51, w - 16, 52), pal().line, 0);

    // Mute speaker button
    g(Act::Mute, RECT { top: mute_rc.top + sc(2), bottom: mute_rc.bottom - sc(2), ..mute_rc }, pal().bg, mix(card, pal().text, 0.08), sc(36));
    SelectObject(dc, f_glyph);
    crate::status::themes::control(dc, if muted || vol == 0 { "\u{E74F}" } else { "\u{E767}" }, mute_rc, if muted { BAD } else { mix(pal().dim, pal().text, 0.5) }, DT_CENTER);

    // Interactive volume track + percentage readout
    track(dc, vol_rc, vpct as f32 / 100.0);
    SelectObject(dc, f_semi);
    text(dc, &format!("{vpct}%"), RECT { left: vol_rc.right - sc(SL_PCT_W), right: vol_rc.right - sc(4), ..vol_rc }, pal().dim, DT_RIGHT);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn overlaps(a: RECT, b: RECT) -> bool {
        a.left < b.right && a.right > b.left && a.top < b.bottom && a.bottom > b.top
    }

    #[test]
    fn volume_flyout_has_compact_dimensions_and_only_volume_controls() {
        let (w, h) = volume_size();
        assert_eq!(w, 360);
        assert!((100..=120).contains(&h), "compact height: {h}");
        let rs = volume_rects(w, h);
        assert_eq!(rs.len(), 3);
        assert!(rs.iter().any(|(_, a)| *a == Act::Outputs));
        assert!(rs.iter().any(|(_, a)| *a == Act::Mute));
        assert!(rs.iter().any(|(_, a)| *a == Act::VolSlide));
        // Zero quick tiles, brightness slider, media controls, or settings buttons.
        assert!(rs.iter().all(|(_, a)| !matches!(a, Act::Tile(_) | Act::BrightSlide | Act::Media(_) | Act::Settings(_))));
        let (sw, sh) = (sc(w), sc(h));
        for (i, &(a, _)) in rs.iter().enumerate() {
            assert!(a.left >= 0 && a.top >= 0 && a.right <= sw && a.bottom <= sh, "rect {i} out of bounds");
            for &(b, _) in &rs[i + 1..] {
                assert!(!overlaps(a, b), "volume rects overlap");
            }
        }
    }

    #[test]
    fn volume_keyboard_arrows_step_cleanly() {
        assert_eq!(volume_key_delta(VK_RIGHT), Some(2));
        assert_eq!(volume_key_delta(VK_UP), Some(2));
        assert_eq!(volume_key_delta(VK_LEFT), Some(-2));
        assert_eq!(volume_key_delta(VK_DOWN), Some(-2));
        assert_eq!(volume_key_delta(VK_PRIOR), Some(10));
        assert_eq!(volume_key_delta(VK_NEXT), Some(-10));
        assert_eq!(volume_key_delta(VK_ESCAPE), None);
    }
}
