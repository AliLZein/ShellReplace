//! Which window goes where: the open tiles of each monitor laid out by `layout`.
use super::*;
use super::layout::{Cut, tile};
use std::collections::HashMap;

/// Like Hyprland, more room at the screen's edges than between the windows: half a gap goes off before tiling.
pub(super) fn margin(work: Rect, gap: i32) -> Rect {
    [work[0] + gap / 2, work[1] + gap / 2, work[2] - gap / 2, work[3] - gap / 2]
}

/// Where every tiled window of `open` belongs now, monitor by monitor. Maximized ones are left out.
pub(super) unsafe fn targets(state: &State, open: &[HWND]) -> Vec<(HWND, Rect)> {
    places_and_cuts(state, open, &mut Vec::new())
}

/// As `targets`, also telling where each split ran.
pub(super) unsafe fn places_and_cuts(state: &State, open: &[HWND], cuts: &mut Vec<Cut>) -> Vec<(HWND, Rect)> {
    let mut monitors: HashMap<Rect, (Rect, i32, Vec<(HWND, [i32; 2])>)> = HashMap::new();
    for win in &state.order {
        if !open.contains(&win.w) || !tileable(win.w) || IsZoomed(win.w) != 0 {
            continue;
        }
        let Some((screen, work, dpi)) = monitor(win.w) else { continue };
        let gap = state.gap * dpi / 96;
        monitors.entry(screen).or_insert_with(|| (margin(work, gap), gap, Vec::new())).2.push((win.w, win.min));
    }
    monitors.into_values().flat_map(|(work, gap, wins)| {
        let min: Vec<[i32; 2]> = wins.iter().map(|w| w.1).collect();
        let places = tile(state.mode, work, &min, gap, state.ratio, &state.shares, cuts);
        wins.into_iter().map(|w| w.0).zip(places)
    }).collect()
}
