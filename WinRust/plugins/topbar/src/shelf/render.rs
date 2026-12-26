use super::*;
use crate::paint::frame_buffer;

pub(super) fn foot_cover(dx: f32, dy: f32, foot: f32) -> f32 {
    ((dx * dx + dy * dy).sqrt() - foot + 0.5).clamp(0.0, 1.0)
}

/// The apps that run, in the dock's order: their icon and whether the window in front is theirs. For another monitor's
/// dock BTNS holds that dock's buttons (`second::notch`), a pin whose app runs on another monitor only among them.
pub(super) unsafe fn running() -> Vec<(HICON, bool)> {
    let fg = GetForegroundWindow();
    let here = |b: &Btn| if second::lent() { opt(Opt::OwnMonitor) == 0 || b.mon != 0 } else { b.mon == 0 };
    BTNS.with_borrow(|b| {
        b.iter()
            .filter(|b| !b.wins.is_empty() && here(b))
            .take(MAX_APPS)
            .map(|b| {
                let ic = match b.pin {
                    Some(p) => PINS.with_borrow(|pins| pins.get(p).map_or(null_mut(), |p| p.icon)),
                    None => b.icon,
                };
                let ic = if ic.is_null() { b.wins.first().map_or(ic, |&w| icon_of(w)) } else { ic };
                (second::icon_for(b, ic), b.wins.contains(&fg))
            })
            .collect()
    })
}

/// Draws the notch into a bitmap of its own, kept in the state for update() to show.
pub(super) unsafe fn render(key: isize, m: [i32; 4], hwnd: HWND, apps: &[(HICON, bool)], words: &[(String, u32)], accent: u32, ink: u32) {
    let scale = SCALE.get().to_bits();
    let font = st(key, |s| {
        if s.font.0.is_null() || s.font.1 != scale {
            if !s.font.0.is_null() {
                DeleteObject(s.font.0);
            }
            s.font = (CreateFontW(-sc(12), 0, 0, 0, 600, 0, 0, 0, 1, 0, 0, 5, 0, wide(winrust_common::style::sans_face()).as_ptr()), scale);
        }
        s.font.0
    });
    let screen = GetDC(null_mut());
    if screen.is_null() {
        return;
    }
    // every digit as wide as a 0: the notch keeps its width, and so its glass, from one second to the next
    let widths: Vec<i32> = words.iter().map(|(w, _)| text_size(screen, font, &w.replace(|c: char| c.is_ascii_digit(), "0")).0).collect();
    let tw = widths.iter().sum::<i32>() + (words.len() as i32 - 1).max(0) * sc(WORD_GAP);
    let n = apps.len() as i32;
    let icons = n * sc(ICON) + (n - 1).max(0) * sc(GAP);
    let rule = if n > 0 && !words.is_empty() { sc(GAP) * 2 + sc(1).max(1) } else { 0 }; // a hairline between the apps and the time
    let (wi, vis) = ((sc(PAD) * 2 + icons + rule + tw).max(sc(MIN_W)), sc(H));
    let rad = mac::radius(vis).clamp(sc(4), sc(11));
    let hi = vis + rad; // the lower corners lie under the screen's edge
    let foot = sc(FOOT);
    let w = wi + 2 * foot;
    let (dc, bits) = st(key, |s| frame_buffer(&s.inner, screen, wi, hi, true));
    // the second only when the first is there: the state's picture is the old one of `outer`, which goes with a new size
    let (odc, obits) = if bits.is_null() { (null_mut(), null_mut()) } else { st(key, |s| frame_buffer(&s.outer, screen, w, vis, true)) };
    ReleaseDC(null_mut(), screen);
    if obits.is_null() {
        return;
    }
    std::slice::from_raw_parts_mut(bits, (wi * hi) as usize).fill(0);

    // 1. the dock's glass, made for where the notch rests
    liquid::home(Some((m[0] + (m[2] - m[0] - wi) / 2, m[3] - vis)));
    liquid::base(hwnd, bits, wi, hi, rad, liquid::Mat::Bar, true);
    liquid::home(None);

    // 2. what stands on it
    {
        let _frame = liquid::frame(dc, bits, wi, hi);
        SetBkMode(dc, TRANSPARENT as i32);
        let mut x = sc(PAD);
        for (ic, front) in apps {
            if !ic.is_null() {
                mac::draw_icon(dc, *ic, x as f32, sc(TOP) as f32, sc(ICON) as f32, 0.0);
            }
            if *front {
                let d = sc(5) as f32 / 2.0;
                liquid::fill(dc, x as f32 + (sc(ICON) as f32 - d) / 2.0, (sc(TOP) + sc(ICON)) as f32 + sc(1) as f32, d, d, d, accent, 1.0);
            }
            x += sc(ICON) + sc(GAP);
        }
        if rule > 0 {
            liquid::fill(dc, x as f32, (sc(TOP) + sc(1)) as f32, sc(1).max(1) as f32, (sc(ICON) - sc(2)) as f32, 0.0, ink, 0.28);
            x += sc(1).max(1) + sc(GAP);
        }
        let old_font = SelectObject(dc, font);
        for ((word, colour), wd) in words.iter().zip(&widths) {
            text(dc, word, RECT { left: x, top: sc(TOP), right: wi, bottom: sc(TOP) + sc(ICON) }, *colour, DT_LEFT);
            x += wd + sc(WORD_GAP);
        }
        SelectObject(dc, old_font);
    }
    liquid::finish(hwnd, bits, wi, hi);
    let inner = std::slice::from_raw_parts(bits, (wi * hi) as usize);

    // 3. the part over the screen's edge, and a foot on each side: the glass's own colour beside it, row by row
    let px = std::slice::from_raw_parts_mut(obits, (w * vis) as usize);
    px.fill(0);
    for y in 0..vis {
        let row = &inner[(y * wi) as usize..((y + 1) * wi) as usize];
        px[(y * w + foot) as usize..(y * w + foot + wi) as usize].copy_from_slice(row);
        let fy = y - (vis - foot);
        if fy < 0 {
            continue;
        }
        for fx in 0..foot {
            let a = (foot_cover(fx as f32 + 0.5, fy as f32 + 0.5, foot as f32) * 255.0) as u32;
            let tone = |c: u32| a << 24 | ((c >> 16 & 255) * a / 255) << 16 | ((c >> 8 & 255) * a / 255) << 8 | ((c & 255) * a / 255);
            px[(y * w + fx) as usize] = tone(row[1]);
            px[(y * w + w - 1 - fx) as usize] = tone(row[(wi - 2) as usize]);
        }
    }
    st(key, |s| (s.dc, s.bits, s.w, s.h) = (odc, obits, w, vis));
}
