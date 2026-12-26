/// Minimum axis length that keeps natural button widths and the right-hand controls clear.
pub(crate) const fn content_width(
    compact_n: i32,
    labeled_n: i32,
    gap: i32,
    icon_max: i32,
    label_max: i32,
    left: i32,
    right: i32,
) -> i32 {
    let compact_n = if compact_n > 0 { compact_n } else { 0 };
    let labeled_n = if labeled_n > 0 { labeled_n } else { 0 };
    let count = compact_n + labeled_n;
    let gap_n = if count > 1 { count - 1 } else { 0 };
    let buttons = compact_n * icon_max + labeled_n * label_max + gap_n * gap;
    left + buttons + right
}

/// Floating bars and explicit content-fit mode keep controls at their natural widths.
pub(crate) const fn keep_natural_widths(content_fit: bool, floating_bar: bool) -> bool {
    content_fit || floating_bar
}

/// Width of one compact (icon-only) button: the icon plus its air on both sides, the same number `layout()` draws as
/// `bw`. The icon size setting moves it, so it cannot be a fixed bar-size slot.
pub(crate) const fn compact_width(icon_px: i32, air: i32) -> i32 {
    let icon_px = if icon_px > 0 { icon_px } else { 0 };
    let air = if air > 0 { air } else { 0 };
    icon_px + 2 * air
}

/// What `content_width()` has to reserve per compact (icon-only) button. A row with labels draws its icon-only
/// buttons at the bar-size icon slot, a row without them at the icon's own pitch; reserving the other one made the
/// bar narrower than the row it holds and its last buttons ran into the tray (#1915, #540).
pub(crate) const fn compact_reserve(labels: bool, icon_slot: i32, pitch: i32) -> i32 {
    if labels {
        icon_slot
    } else {
        pitch
    }
}

/// Width of one compact (icon-only) button in a row of `n` that has `room` to live in: the pitch while the row
/// fits, otherwise squeezed to fit and never below `min_w`. A content-fit bar is capped by the screen, so it
/// squeezes too instead of painting its last buttons under the tray icons (#1915).
pub(crate) const fn compact_slot(n: i32, room: i32, gap: i32, pitch: i32, min_w: i32) -> i32 {
    let n = if n > 0 { n } else { 1 };
    if n * (pitch + gap) - gap <= room {
        return pitch;
    }
    let squeezed = (room + gap) / n - gap;
    if squeezed < min_w {
        min_w
    } else if squeezed > pitch {
        pitch
    } else {
        squeezed
    }
}

/// Width of the dock: fit to natural content when enabled, otherwise keep its configured default.
pub(crate) const fn dock_width(screen_w: i32, default_w: i32, content_w: Option<i32>, dock_min_w: i32, fit_min_w: i32) -> i32 {
    match content_w {
        Some(w) => fitted_width(screen_w, w, fit_min_w),
        None => fitted_width(screen_w, default_w, dock_min_w),
    }
}

pub(crate) const fn centered_x(screen_w: i32, content_w: i32) -> i32 {
    (screen_w - content_w) / 2
}

pub(crate) const fn fitted_width(screen_w: i32, content_w: i32, min_w: i32) -> i32 {
    let screen_w = if screen_w > 0 { screen_w } else { 0 };
    let content_w = if content_w < screen_w { content_w } else { screen_w };
    let min_w = if min_w < screen_w { min_w } else { screen_w };
    let min_w = if min_w > 0 { min_w } else { 0 };
    if content_w > min_w { content_w } else { min_w }
}

/// Width of a bar on the left or right edge in logical px, for the bar size's delta `d`; with window titles it is a list.
pub(crate) const fn side_width(d: i32, titles: bool) -> i32 {
    if titles { 220 + 4 * d } else { 60 + d }
}

/// The icon size of a titled row `row` px high: rows get lower as windows are added, and the icon stays inside.
pub(crate) const fn side_icon(row: i32, icon_px: i32, air: i32) -> i32 {
    let room = if row > air { row - air } else { 1 };
    if icon_px < room { icon_px } else { room }
}

/// Width of each app cell in the Oxid dock: natural `cell` while `apps_n * cell <= room`, otherwise shrunk to fit `room`
/// without letting apps cross into the right-hand controls.
pub(crate) const fn dock_cell(apps_n: i32, room: i32, cell: i32, min_cell: i32) -> i32 {
    let cell = if cell > 0 { cell } else { 1 };
    let min_cell = if min_cell > 0 { min_cell } else { 1 };
    let floor = if min_cell < cell { min_cell } else { cell };
    if apps_n <= 0 || apps_n * cell <= room {
        cell
    } else if room <= 0 {
        floor
    } else {
        let fit = room / apps_n;
        if fit < floor { floor } else if fit > cell { cell } else { fit }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_titled_side_bar_is_a_list_at_every_bar_size() {
        for d in [-12, -6, 0, 8] {
            assert_eq!(side_width(d, false), 60 + d);
            assert!(side_width(d, true) >= 160, "{d}");
        }
        assert!(side_width(-12, true) < side_width(-6, true) && side_width(0, true) < side_width(8, true));
    }

    #[test]
    fn the_icon_of_a_titled_row_shrinks_with_the_row() {
        assert_eq!(side_icon(40, 20, 2), 20); // room to spare: the size asked for
        assert_eq!(side_icon(22, 20, 2), 20);
        assert_eq!(side_icon(16, 20, 2), 14);
        assert_eq!(side_icon(1, 20, 2), 1);
    }
}
