//! Virtual desktop monitor arrangement, edge snapping, and position persistence.

use super::{attached, blank};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Graphics::Gdi::*;

// ---- arrangement: where the displays sit next to each other ----

/// A display on the virtual desktop (desktop pixels).
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Mon {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub primary: bool,
}

/// The attached displays in the order of the picker.
pub fn layout() -> Vec<Mon> {
    attached()
        .into_iter()
        .filter_map(|(n, primary)| {
            let mut d = blank();
            (unsafe { EnumDisplaySettingsW(n.as_ptr(), ENUM_CURRENT_SETTINGS, &mut d) } != 0).then(|| {
                let p = unsafe { d.Anonymous1.Anonymous2.dmPosition };
                Mon { x: p.x, y: p.y, w: d.dmPelsWidth as i32, h: d.dmPelsHeight as i32, primary }
            })
        })
        .collect()
}

fn overlaps(a: (i32, i32, i32, i32), b: &Mon) -> bool {
    a.0 < b.x + b.w && a.0 + a.2 > b.x && a.1 < b.y + b.h && a.1 + a.3 > b.y
}

/// Where a display of size w x h dropped at (x, y) lands: flush against the nearest edge of another display (Windows refuses
/// gaps and overlaps), sliding along that edge as far as the drop was.
pub fn snap(x: i32, y: i32, w: i32, h: i32, others: &[Mon]) -> (i32, i32) {
    let mut best: Option<((i32, i32), i64)> = None;
    for o in others {
        let along_y = y.clamp(o.y - h + 1, o.y + o.h - 1);
        let along_x = x.clamp(o.x - w + 1, o.x + o.w - 1);
        for c in [(o.x + o.w, along_y), (o.x - w, along_y), (along_x, o.y + o.h), (along_x, o.y - h)] {
            if others.iter().any(|m| overlaps((c.0, c.1, w, h), m)) {
                continue;
            }
            let d = (c.0 - x) as i64 * (c.0 - x) as i64 + (c.1 - y) as i64 * (c.1 - y) as i64;
            if best.is_none_or(|b| d < b.1) {
                best = Some((c, d));
            }
        }
    }
    best.map_or((x, y), |b| b.0)
}

/// Moves display `i` so its corner is at (x, y) (already snapped); everything is shifted so the main display stays at (0, 0).
/// Tested first, then applied and saved. Returns false when Windows refuses.
pub fn move_monitor(i: usize, x: i32, y: i32) -> bool {
    let att = attached();
    let mut mons = layout();
    if i >= mons.len() || mons.len() != att.len() {
        return false;
    }
    (mons[i].x, mons[i].y) = (x, y);
    let Some(p) = mons.iter().find(|m| m.primary).copied() else { return false };
    let mut moves = vec![];
    for ((n, _), m) in att.iter().zip(&mons) {
        let mut d = blank();
        if unsafe { EnumDisplaySettingsW(n.as_ptr(), ENUM_CURRENT_SETTINGS, &mut d) } == 0 {
            return false;
        }
        d.Anonymous1.Anonymous2.dmPosition.x = m.x - p.x;
        d.Anonymous1.Anonymous2.dmPosition.y = m.y - p.y;
        d.dmFields = DM_POSITION;
        if unsafe { ChangeDisplaySettingsExW(n.as_ptr(), &d, null_mut(), CDS_TEST, null()) } != DISP_CHANGE_SUCCESSFUL {
            return false;
        }
        moves.push((*n, d, m.primary));
    }
    for (n, d, primary) in &moves {
        unsafe { ChangeDisplaySettingsExW(n.as_ptr(), d, null_mut(), CDS_UPDATEREGISTRY | CDS_NORESET | if *primary { CDS_SET_PRIMARY } else { 0 }, null()) };
    }
    unsafe { ChangeDisplaySettingsExW(null(), null(), null_mut(), 0, null()) == DISP_CHANGE_SUCCESSFUL }
}

#[cfg(test)]
mod arrange_tests {
    use super::*;

    fn m(x: i32, y: i32, w: i32, h: i32) -> Mon {
        Mon { x, y, w, h, primary: false }
    }

    #[test]
    fn a_dropped_display_lands_flush_against_the_nearest_edge() {
        let main = [m(0, 0, 1920, 1080)];
        assert_eq!(snap(1950, 100, 1280, 720, &main), (1920, 100)); // right of it, keeps its height offset
        assert_eq!(snap(-1300, -50, 1280, 720, &main), (-1280, -50)); // left
        assert_eq!(snap(300, 1200, 1280, 720, &main), (300, 1080)); // below
        assert_eq!(snap(100, 5000, 1280, 720, &main), (100, 1080)); // far away still touches it
        // dropped on top of it: pushed out to some edge
        let r = snap(1000, 400, 800, 600, &main);
        assert!(!overlaps((r.0, r.1, 800, 600), &main[0]));
    }
}
