//! Vertical (Left/Right) taskbar clock sizing, text fitting, and painting.
//!
//! Narrow side bars (`48`–`68` logical px) cannot fit a 10-character date (`2026-12-26`, `12/26/2026`) at the horizontal
//! bar's `12` px font inside `sc(6)` padding without DirectWrite ellipsis truncation. This module uses tight horizontal
//! insets on narrow side bars, steps down the font size via exact DirectWrite measurement down to a legible floor, and
//! falls back to compact date/time forms only when even that floor overflows.

use super::*;
use windows_sys::Win32::Graphics::Gdi::{GetCurrentObject, GetObjectW, LOGFONTW, OBJ_FONT};

/// Horizontal inset on each side (logical px) for the clock block on a narrow vertical bar.
pub(crate) const NARROW_PAD_X: i32 = 2;
/// Minimum logical font height before trying compact date/time fallbacks.
pub(crate) const MIN_LOGICAL_PX: i32 = 9;
/// Absolute logical font floor used only when compact fallbacks still overflow an ultra-narrow bar.
pub(crate) const FLOOR_LOGICAL_PX: i32 = 7;

type FontKey = (i32, i32, u8, [u16; 32]); // (px, weight, italic, face)

#[derive(Clone, PartialEq)]
struct FitKey { font: FontKey, avail_w: i32, min_px: i32, floor_px: i32, text: String, extra: String }

thread_local! {
    // Cached fitted HFONTs kept alive across `begin_text_frame`..`finish_text_frame` (evicting only the oldest entry).
    static SIDE_FONTS: RefCell<Vec<(FontKey, HFONT)>> = const { RefCell::new(Vec::new()) };
    static SIDE_FITS: RefCell<Vec<(FitKey, (String, i32))>> = const { RefCell::new(Vec::new()) };
}

/// Clock rect inside a vertical bar `bar_w` px wide: tight insets on narrow side bars, matching button insets with titles.
pub(crate) fn side_clock_rect(bar_w: i32, top: i32, bottom: i32, titles: bool, pad_narrow: i32, pad_wide: i32) -> RECT {
    let pad = if titles { pad_wide } else { pad_narrow }.max(0).min((bar_w - 1).max(0) / 2);
    RECT { left: pad, top, right: (bar_w - pad).max(pad), bottom }
}

/// Logical height of the vertical-bar clock block (without outer bottom padding): `44` px for 2 lines, `60` px with week,
/// growing proportionally when `FontPct > 100` so taller fonts never clip vertically.
pub(crate) fn vert_clock_height(has_week: bool, font_pct: i32) -> i32 {
    (if has_week { 60 } else { 44 } * font_pct.max(100) + 50) / 100
}

/// Scaled vertical clock height at the current DPI, week-number setting, and font percentage.
pub(crate) fn vert_clock_h() -> i32 {
    let has_week = unsafe { settings::clock_format::week(&display_now()).is_some() };
    let pct = match opt(Opt::FontPct) { 0 => 100, p => p as i32 };
    sc(vert_clock_height(has_week, pct))
}

/// Largest font pixel height in `[min_px, base_px]` whose measured width is `<= avail_w`, or `None` if `min_px` overflows.
pub(crate) fn best_fit_px(base_px: i32, min_px: i32, avail_w: i32, mut measure: impl FnMut(i32) -> i32) -> Option<i32> {
    let base_px = base_px.max(1);
    let min_px = min_px.clamp(1, base_px);
    if avail_w <= 0 { return None; }
    if measure(base_px) <= avail_w { return Some(base_px); }
    if min_px == base_px || measure(min_px) > avail_w { return None; }
    let (mut lo, mut hi, mut best) = (min_px, base_px - 1, min_px);
    while lo <= hi {
        let mid = lo + (hi - lo) / 2;
        if measure(mid) <= avail_w { best = mid; lo = mid + 1; } else { hi = mid - 1; }
    }
    Some(best)
}

/// Collapses spaces inserted after date separators before digits (e.g. `"26. 12. 2026"` -> `"26.12.2026"`).
pub(crate) fn collapse_date_spaces(s: &str) -> Option<String> {
    if s.contains(':') { return None; }
    let chars: Vec<char> = s.chars().collect();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        out.push(c);
        if matches!(c, '.' | '/' | '-') {
            let mut j = i + 1;
            while j < chars.len() && chars[j].is_whitespace() { j += 1; }
            if j > i + 1 && j < chars.len() && chars[j].is_ascii_digit() { i = j; continue; }
        }
        i += 1;
    }
    (out.len() < s.len()).then_some(out)
}

fn four_digit_year_span(s: &str) -> Option<(usize, usize)> {
    let mut run: Option<(usize, usize)> = None;
    for (i, c) in s.char_indices() {
        if c.is_ascii_digit() {
            run = Some(match run { Some((a, _)) => (a, i + 1), None => (i, i + 1) });
        } else if let Some((a, b)) = run.take() {
            if b - a == 4 { return Some((a, b)); }
        }
    }
    run.filter(|&(a, b)| b - a == 4)
}

/// Shortens a standalone 4-digit year to its last two digits (`"2026-12-26"` -> `"26-12-26"`).
pub(crate) fn shorten_four_digit_year(s: &str) -> Option<String> {
    if s.contains(':') { return None; }
    let (a, b) = four_digit_year_span(s)?;
    Some(format!("{}{}{}", &s[..a], &s[a + 2..b], &s[b..]))
}

/// Drops a trailing non-numeric word (such as a weekday suffix `"2026-12-26 Sat"` -> `"2026-12-26"`), never touching times.
pub(crate) fn drop_trailing_word(s: &str) -> Option<String> {
    if s.contains(':') { return None; }
    let (head, tail) = s.trim_end().rsplit_once(char::is_whitespace)?;
    let head = head.trim_end();
    (!head.is_empty() && !tail.chars().any(|c| c.is_ascii_digit())).then(|| head.to_string())
}

/// Strips the 4-digit year component from a 3-part separated date (`"2026-12-26"` -> `"12-26"`, `"12/26/2026"` -> `"12/26"`).
pub(crate) fn strip_year_segment(s: &str) -> Option<String> {
    if s.contains(':') { return None; }
    let core = s.trim().trim_end_matches('.');
    for sep in ['-', '/', '.'] {
        let p: Vec<&str> = core.split(sep).collect();
        if p.len() != 3 || !p.iter().all(|x| !x.is_empty() && x.chars().all(|c| c.is_ascii_digit())) { continue; }
        if p[0].len() == 4 { return Some(format!("{}{sep}{}", p[1], p[2])); }
        if p[2].len() == 4 { return Some(format!("{}{sep}{}", p[0], p[1])); }
    }
    None
}

/// Tightens whitespace inside a time string (`"12:34:56 PM"` -> `"12:34:56PM"`, `"오후 12:34"` -> `"오후12:34"`).
pub(crate) fn tighten_time_meridiem(s: &str) -> Option<String> {
    if !s.contains(':') || !s.chars().any(char::is_whitespace) { return None; }
    let out: String = s.chars().filter(|c| !c.is_whitespace()).collect();
    (!out.is_empty() && out.len() < s.len()).then_some(out)
}

/// Ordered compact fallbacks tried only when the full string still overflows at `MIN_LOGICAL_PX`.
pub(crate) fn compact_fallbacks(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut push = |cand: Option<String>| {
        if let Some(c) = cand { if !c.is_empty() && c != s && !out.contains(&c) { out.push(c); } }
    };
    let collapsed = collapse_date_spaces(s);
    push(collapsed.clone());
    let base = collapsed.as_deref().unwrap_or(s);
    push(shorten_four_digit_year(base));
    if let Some(no_word) = drop_trailing_word(base) {
        push(Some(no_word.clone()));
        push(shorten_four_digit_year(&no_word));
        push(strip_year_segment(&no_word));
    }
    push(strip_year_segment(base));
    push(tighten_time_meridiem(s));
    out
}

/// Fits `text` into `avail_w`: prefers the full text in `[min_px, base_px]`, then compact fallbacks (plus optional
/// `extra_fallback` such as the bare week number) in `[min_px, base_px]`, and finally shrinks down to `floor_px`.
pub(crate) fn fit_line(
    text: &str,
    extra_fallback: Option<&str>,
    base_px: i32,
    min_px: i32,
    floor_px: i32,
    avail_w: i32,
    mut measure: impl FnMut(&str, i32) -> i32,
) -> (String, i32) {
    let base_px = base_px.max(1);
    let min_px = min_px.clamp(1, base_px);
    let floor_px = floor_px.clamp(1, min_px);
    if text.is_empty() || avail_w <= 0 { return (text.to_string(), base_px); }
    if let Some(px) = best_fit_px(base_px, min_px, avail_w, |px| measure(text, px)) {
        return (text.to_string(), px);
    }
    let mut fallbacks = match extra_fallback {
        Some(extra) if !extra.is_empty() && extra != text => vec![extra.to_string()],
        _ => compact_fallbacks(text),
    };
    for cand in &fallbacks {
        if let Some(px) = best_fit_px(base_px, min_px, avail_w, |px| measure(cand, px)) {
            return (cand.clone(), px);
        }
    }
    if floor_px < min_px {
        for cand in fallbacks.iter().map(String::as_str).chain(std::iter::once(text)) {
            if let Some(px) = best_fit_px(min_px - 1, floor_px, avail_w, |px| measure(cand, px)) {
                return (cand.to_string(), px);
            }
        }
    }
    (fallbacks.pop().unwrap_or_else(|| text.to_string()), floor_px)
}

unsafe fn font_key(f: HFONT) -> Option<FontKey> {
    let mut lf: LOGFONTW = zeroed();
    let got = GetObjectW(f, size_of::<LOGFONTW>() as i32, &mut lf as *mut _ as *mut _);
    (got >= size_of::<LOGFONTW>() as i32).then_some((lf.lfHeight.unsigned_abs() as i32, lf.lfWeight, lf.lfItalic, lf.lfFaceName))
}

unsafe fn cached_font(base_font: HFONT, base_key: FontKey, px: i32) -> HFONT {
    if px == base_key.0 { return base_font; }
    let key = (px.max(1), base_key.1, base_key.2, base_key.3);
    SIDE_FONTS.with_borrow_mut(|pool| {
        if let Some(&(_, f)) = pool.iter().find(|&&(k, _)| k == key) { return f; }
        let f = CreateFontW(-key.0, 0, 0, 0, key.1, key.2 as u32, 0, 0, 1, 0, 0, 5, 0, key.3.as_ptr());
        if f.is_null() { return base_font; }
        if pool.len() >= 64 {
            let (_, old) = pool.remove(0);
            if !old.is_null() { DeleteObject(old); }
        }
        pool.push((key, f));
        f
    })
}

/// Resolves `(drawn_text, fitted_font)` for one vertical clock line, cached across repaints.
pub(crate) unsafe fn fit_vert_line(dc: HDC, base_font: HFONT, s: &str, extra_fallback: Option<&str>, avail_w: i32) -> (String, HFONT) {
    if s.is_empty() || avail_w <= 0 { return (s.to_string(), base_font); }
    let Some(base_key) = font_key(base_font) else { return (s.to_string(), base_font); };
    let base_px = base_key.0.max(1);
    let min_px = sc(MIN_LOGICAL_PX).max(7).min(base_px);
    let floor_px = sc(FLOOR_LOGICAL_PX).max(6).min(min_px);
    let key = FitKey { font: base_key, avail_w, min_px, floor_px, text: s.to_string(), extra: extra_fallback.unwrap_or("").to_string() };
    let (drawn, px) = SIDE_FITS.with_borrow_mut(|cache| {
        if let Some((_, res)) = cache.iter().find(|(k, _)| *k == key) { return res.clone(); }
        let res = fit_line(s, extra_fallback, base_px, min_px, floor_px, avail_w, |cand, px| {
            text_size(dc, cached_font(base_font, base_key, px), cand).0
        });
        if cache.len() >= 12 { cache.remove(0); }
        cache.push((key, res.clone()));
        res
    });
    (drawn, cached_font(base_font, base_key, px))
}

/// Paints the stacked vertical-bar clock (time, date, optional week line) inside `cb` without clipping or ellipsis.
pub(crate) unsafe fn paint_vert_clock(dc: HDC, cb: RECT, f_bold: HFONT, f_small: HFONT) {
    let (tm, dt) = clock_texts_on(true);
    // the bar is too narrow for the week number beside the date: a third line, and the number alone where even that is cut
    let week = settings::clock_format::week(&display_now());
    let end = if week.is_some() { cb.bottom - (cb.bottom - cb.top) / 3 } else { cb.bottom };
    let mid = (cb.top + end) / 2;
    let avail_w = (cb.right - cb.left).max(1);
    let dim = mix(pal().dim, pal().text, 0.35);
    let prev = GetCurrentObject(dc, OBJ_FONT as u32);

    let (tm_s, tm_f) = fit_vert_line(dc, f_bold, &tm, None, avail_w);
    SelectObject(dc, tm_f);
    text(dc, &tm_s, RECT { left: cb.left, top: cb.top, right: cb.right, bottom: if dt.is_empty() { end } else { mid + sc(1) } }, pal().text, DT_CENTER);

    if !dt.is_empty() {
        let (dt_s, dt_f) = fit_vert_line(dc, f_small, &dt, None, avail_w);
        SelectObject(dc, dt_f);
        text(dc, &dt_s, RECT { left: cb.left, top: mid - sc(1), right: cb.right, bottom: end }, dim, DT_CENTER);
    }

    if let Some(n) = week {
        let label = settings::clock_format::week_label(n);
        let fallback = n.to_string();
        let (wk_s, wk_f) = fit_vert_line(dc, f_small, &label, Some(&fallback), avail_w);
        SelectObject(dc, wk_f);
        text(dc, &wk_s, RECT { top: end, ..cb }, dim, DT_CENTER);
    }
    SelectObject(dc, prev);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Deterministic proportional width model (similar to Segoe UI Variable: digits/letters ~0.56*px, punctuation ~0.30..0.42*px).
    fn approx_width(s: &str, px: i32) -> i32 {
        let units: f32 = s.chars().map(|c| match c {
            '.' | ':' | ' ' => 0.30,
            '-' | '/' => 0.42,
            'M' | 'W' => 0.78,
            _ => 0.56,
        }).sum();
        (units * px as f32).ceil() as i32
    }

    #[test]
    fn side_clock_rect_uses_tight_insets_on_narrow_bars_and_wide_insets_with_titles() {
        let edges = |r: RECT| (r.left, r.top, r.right, r.bottom);
        assert_eq!(edges(side_clock_rect(60, 100, 144, false, 2, 6)), (2, 100, 58, 144));
        assert_eq!(edges(side_clock_rect(48, 100, 144, false, 2, 6)), (2, 100, 46, 144));
        assert_eq!(edges(side_clock_rect(220, 100, 144, true, 2, 6)), (6, 100, 214, 144));
        assert_eq!(edges(side_clock_rect(120, 200, 288, false, 4, 12)), (4, 200, 116, 288)); // 200% DPI
        let tiny = side_clock_rect(2, 0, 10, false, 6, 6);
        assert!(tiny.left <= tiny.right);
    }

    #[test]
    fn vert_clock_height_matches_2_and_3_lines_and_scales_for_large_fonts() {
        assert_eq!(vert_clock_height(false, 100), 44);
        assert_eq!(vert_clock_height(true, 100), 60);
        assert_eq!(vert_clock_height(false, 80), 44);
        assert_eq!(vert_clock_height(false, 150), 66);
        assert_eq!(vert_clock_height(true, 150), 90);
    }

    #[test]
    fn best_fit_px_picks_largest_fitting_size() {
        assert_eq!(best_fit_px(12, 9, 60, |px| 5 * px), Some(12));
        assert_eq!(best_fit_px(12, 9, 56, |px| 5 * px), Some(11));
        assert_eq!(best_fit_px(12, 9, 45, |px| 5 * px), Some(9));
        assert_eq!(best_fit_px(12, 9, 44, |px| 5 * px), None);
        assert_eq!(best_fit_px(12, 9, 0, |px| 5 * px), None);
    }

    #[test]
    fn compact_fallback_helpers_handle_all_date_and_time_formats() {
        assert_eq!(collapse_date_spaces("26. 12. 2026").as_deref(), Some("26.12.2026"));
        assert_eq!(collapse_date_spaces("2026. 12. 26.").as_deref(), Some("2026.12.26."));
        assert_eq!(collapse_date_spaces("2026-12-26"), None);
        assert_eq!(collapse_date_spaces("12:34 PM"), None);

        assert_eq!(shorten_four_digit_year("2026-12-26").as_deref(), Some("26-12-26"));
        assert_eq!(shorten_four_digit_year("12/26/2026").as_deref(), Some("12/26/26"));
        assert_eq!(shorten_four_digit_year("26.12.2026").as_deref(), Some("26.12.26"));
        assert_eq!(shorten_four_digit_year("2026/12/26").as_deref(), Some("26/12/26"));
        assert_eq!(shorten_four_digit_year("2026年12月26日").as_deref(), Some("26年12月26日"));
        assert_eq!(shorten_four_digit_year("2026-12-26 Sat").as_deref(), Some("26-12-26 Sat"));
        assert_eq!(shorten_four_digit_year("115/12/26"), None);
        assert_eq!(shorten_four_digit_year("12:34:56 PM"), None);

        assert_eq!(drop_trailing_word("2026-12-26 Sat").as_deref(), Some("2026-12-26"));
        assert_eq!(drop_trailing_word("26.12.2026 Сб").as_deref(), Some("26.12.2026"));
        assert_eq!(drop_trailing_word("12:34 PM"), None);
        assert_eq!(drop_trailing_word("26. 12. 2026"), None);

        assert_eq!(strip_year_segment("2026-12-26").as_deref(), Some("12-26"));
        assert_eq!(strip_year_segment("12/26/2026").as_deref(), Some("12/26"));
        assert_eq!(strip_year_segment("26.12.2026").as_deref(), Some("26.12"));
        assert_eq!(strip_year_segment("2026.12.26.").as_deref(), Some("12.26"));

        assert_eq!(tighten_time_meridiem("12:34:56 PM").as_deref(), Some("12:34:56PM"));
        assert_eq!(tighten_time_meridiem("12:34\u{202F}PM").as_deref(), Some("12:34PM"));
        assert_eq!(tighten_time_meridiem("23:59:59"), None);
    }

    #[test]
    fn pure_fit_line_never_overflows_across_bar_widths_and_dpi_scales() {
        let dates = ["12/26/2026", "26.12.2026", "2026-12-26", "26/12/2026", "26. 12. 2026", "2026-12-26 Sat"];
        let times = ["04:12", "12:34 PM", "12:34:56 PM", "23:59:59"];
        for scale in [1.0f32, 1.25, 1.5, 2.0] {
            let s = |v: i32| (v as f32 * scale) as i32;
            let (base_t, base_d) = ((13.0 * scale).round() as i32, (12.0 * scale).round() as i32);
            let (min_px, floor_px) = (s(MIN_LOGICAL_PX).max(7), s(FLOOR_LOGICAL_PX).max(6));
            for bar_w in [44, 48, 54, 60, 68, 72] {
                let avail_w = s(bar_w) - 2 * s(NARROW_PAD_X);
                for dt in dates {
                    let (drawn, px) = fit_line(dt, None, base_d, min_px, floor_px, avail_w, approx_width);
                    let w = approx_width(&drawn, px);
                    assert!(w <= avail_w, "scale={scale} bar={bar_w} date={dt:?} -> {drawn:?}@{px}px ({w} > {avail_w})");
                    assert!(px >= floor_px && px <= base_d);
                }
                for tm in times {
                    let (drawn, px) = fit_line(tm, None, base_t, min_px, floor_px, avail_w, approx_width);
                    let w = approx_width(&drawn, px);
                    assert!(w <= avail_w, "scale={scale} bar={bar_w} time={tm:?} -> {drawn:?}@{px}px ({w} > {avail_w})");
                    assert!(px >= floor_px && px <= base_t);
                }
            }
            let normal_avail = s(60) - 2 * s(NARROW_PAD_X);
            for dt in ["12/26/2026", "26.12.2026", "2026-12-26", "26/12/2026"] {
                let (drawn, px) = fit_line(dt, None, base_d, min_px, floor_px, normal_avail, approx_width);
                assert_eq!(drawn, dt, "normal bar should keep full 4-digit year for {dt} at {scale}x");
                assert!(px >= min_px);
            }
            // Week label falls back to bare week number when a localized label overflows `min_px`
            let (wk, wk_px) = fit_line("52. týden", Some("52"), base_d, min_px, floor_px, s(36), approx_width);
            assert_eq!(wk, "52");
            assert!(approx_width(&wk, wk_px) <= s(36));
        }
    }

    #[test]
    fn dwrite_side_clock_fits_without_clipping_at_every_bar_width_and_dpi() {
        let old = SCALE.get();
        let dates = ["12/26/2026", "26.12.2026", "2026-12-26", "26/12/2026", "2026/12/26", "26. 12. 2026", "2026-12-26 Sat"];
        let times = ["04:12", "12:34 PM", "12:34:56 PM", "23:59:59"];
        unsafe {
            let dc = CreateCompatibleDC(null_mut());
            assert!(!dc.is_null());
            for scale in [1.0f32, 1.25, 1.5, 2.0] {
                SCALE.set(scale);
                let [_, f_small, _, f_bold] = bar_fonts();
                for bar_w in [44, 48, 54, 60, 68, 72] {
                    let r = side_clock_rect(sc(bar_w), 0, sc(44), false, sc(NARROW_PAD_X), sc(6));
                    let avail_w = r.right - r.left;
                    for dt in dates {
                        let (drawn, font) = fit_vert_line(dc, f_small, dt, None, avail_w);
                        let w = text_size(dc, font, &drawn).0;
                        assert!(w <= avail_w, "scale={scale} bar={bar_w} date={dt:?} -> {drawn:?} width {w} > {avail_w}");
                    }
                    for tm in times {
                        let (drawn, font) = fit_vert_line(dc, f_bold, tm, None, avail_w);
                        let w = text_size(dc, font, &drawn).0;
                        assert!(w <= avail_w, "scale={scale} bar={bar_w} time={tm:?} -> {drawn:?} width {w} > {avail_w}");
                    }
                }
                for bar_w in [60, 68] {
                    let r = side_clock_rect(sc(bar_w), 0, sc(44), false, sc(NARROW_PAD_X), sc(6));
                    let avail_w = r.right - r.left;
                    for dt in ["12/26/2026", "26.12.2026", "2026-12-26", "26/12/2026"] {
                        let (drawn, font) = fit_vert_line(dc, f_small, dt, None, avail_w);
                        assert_eq!(drawn, dt, "scale={scale} bar={bar_w} shortened {dt:?} to {drawn:?}");
                        assert!(text_size(dc, font, &drawn).0 <= avail_w);
                    }
                }
                // Wide side_titles bar keeps base fonts untouched
                let wide_r = side_clock_rect(sc(220), 0, sc(44), true, sc(NARROW_PAD_X), sc(6));
                let (drawn_d, font_d) = fit_vert_line(dc, f_small, "2026-12-26", None, wide_r.right - wide_r.left);
                assert_eq!(drawn_d, "2026-12-26");
                assert_eq!(font_d, f_small);
                let (drawn_t, font_t) = fit_vert_line(dc, f_bold, "12:34 PM", None, wide_r.right - wide_r.left);
                assert_eq!(drawn_t, "12:34 PM");
                assert_eq!(font_t, f_bold);
                // Horizontal bar clock cell sizing stays unchanged
                let tw = text_size(dc, f_bold, "12:34 PM").0;
                let dw = text_size(dc, f_small, "2026-12-26").0;
                assert_eq!(clock_cell_w(tw, dw), (tw.max(dw) + 2 * sc(CLOCK_PAD)).max(sc(CLOCK_MIN)));
            }
            DeleteDC(dc);
        }
        SCALE.set(old);
    }
}
