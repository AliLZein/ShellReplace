use super::*;

/// What sits in slot `i` of the row: `first` = Start before the lead buttons (#226), `corner` = Start is not in the row at all.
pub(crate) fn slot_key(i: i32, lead: &[i32], first: bool, corner: bool) -> i32 {
    let n = lead.len() as i32;
    if corner {
        return if i < n { lead[i as usize] } else { i - n + 1 };
    }
    match i - first as i32 {
        -1 => 0,
        k if k < n => lead[k as usize],
        _ => i - n,
    }
}

pub(crate) fn compute_widths(avail: i32, gap: i32, compact_n: i32, labeled_n: i32, icon_min: i32, icon_max: i32, label_max: i32, fit: bool) -> (i32, i32) {
    let total = (compact_n + labeled_n).max(1);
    // A content-fit bar keeps natural widths only while its row fits left of the tray. Its width is capped by the
    // screen, so past that point it compresses like every other bar instead of painting its last buttons under the
    // tray icons (#1915).
    if fit && compact_n * icon_max + labeled_n * label_max + (total - 1).max(0) * gap <= avail {
        return (icon_max, label_max);
    }
    let gaps = (total - 1).max(0) * gap;
    if labeled_n > 0 && avail - gaps - compact_n * icon_max >= labeled_n * icon_max {
        let lw = ((avail - gaps - compact_n * icon_max) / labeled_n).clamp(icon_max, label_max);
        (icon_max, lw)
    } else {
        let bw = ((avail - gaps) / total).clamp(icon_min, icon_max);
        (bw, bw)
    }
}

thread_local! { static GLIDE: Cell<(u64, f32)> = const { Cell::new((0, 0.0)) }; } // when the last frame was, the part of the way this one goes

/// The part of the way left that a frame `ms` after the last one goes: 0.3 for 16 ms, so the glide lasts the same at any
/// frame rate. The first frame after a rest counts as 16 ms.
fn glide_part(ms: u64) -> f32 {
    1.0 - 0.7f32.powf(if ms > 100 { 1.0 } else { ms.min(50) as f32 / 16.0 })
}

/// Once per painted row, before its `slide_x` calls: all buttons of a frame take the same step.
pub(crate) unsafe fn glide_frame() {
    let now = now_ms();
    GLIDE.set((now, glide_part(now.saturating_sub(GLIDE.get().0))));
}

#[test]
fn a_glide_takes_the_same_time_at_any_frame_rate() {
    let left = |ms: u64| (0..48 / ms).fold(1.0, |d, _| d * (1.0 - glide_part(ms)));
    assert!((left(16) - 0.343).abs() < 0.001);
    assert!((left(4) - left(16)).abs() < 0.001 && (left(8) - left(16)).abs() < 0.001);
    assert_eq!(glide_part(60_000), glide_part(16));
}

/// The x to draw `key` at when its slot is at `target`: a step of the glide from where it was; asks for another frame until it arrives.
/// With Windows' animation effects off it sits at the target at once.
pub(crate) fn slide_x(key: &Option<DragButton>, target: i32) -> i32 {
    let Some(key) = key else { return target };
    if !winrust_common::motion::enabled() {
        SLIDE.with_borrow_mut(|v| {
            if let Some(i) = v.iter().position(|(k, _)| k == key) {
                v[i].1 = target as f32;
            } else {
                v.push((key.clone(), target as f32));
            }
        });
        return target;
    }
    SLIDE.with_borrow_mut(|v| {
        let at = match v.iter_mut().find(|(k, _)| k == key) {
            Some(e) => e,
            None => { v.push((key.clone(), target as f32)); v.last_mut().unwrap() }
        };
        let d = target as f32 - at.1;
        at.1 = if d.abs() < 1.0 { target as f32 } else { at.1 + d * GLIDE.get().1 };
        if at.1 != target as f32 { BUSY.set(true); }
        at.1.round() as i32
    })
}

pub(crate) fn move_item<T>(items: &mut Vec<T>, from: usize, to: usize) -> bool {
    if from >= items.len() || to >= items.len() || from == to { return false; }
    let item = items.remove(from);
    items.insert(to, item);
    true
}

pub(crate) fn button_key(index: i32) -> Option<DragButton> {
    if index < 1 { return None; }
    BTNS.with_borrow(|b| b.get(index as usize).and_then(key_for_button))
}

impl ButtonDrag {
    pub(crate) fn track(&mut self, x: i32, y: i32, under: impl FnOnce() -> Option<DragButton>) -> Option<DragButton> {
        self.cur_x = x;
        if !self.moved && ((x - self.start_x).abs() >= sc(4) || (y - self.start_y).abs() >= sc(4)) {
            self.moved = under().as_ref() != Some(&self.button);
        }
        self.moved.then(|| self.button.clone())
    }
}

pub(crate) fn key_for_button(button: &Btn) -> Option<DragButton> {
    match button.pin {
        Some(i) => PINS.with_borrow(|pins| pins.get(i).map(|p| DragButton::Pin(p.lnk.clone()))),
        None => button.wins.first().map(|w| DragButton::Window(*w as isize)),
    }
}

thread_local! {
    // every button's windows at the last refresh, before the monitors share them out
    static GROUPS: RefCell<Vec<Vec<isize>>> = const { RefCell::new(Vec::new()) };
}

/// `order` knows a group by its first window. When that one is gone, the group's place goes to the button that now starts
/// with another of its windows, or the button would jump to the end.
pub(super) fn keep_places(order: &mut [DragButton], btns: &[Btn]) {
    let old = GROUPS.replace(btns.iter().map(|b| b.wins.iter().map(|&w| w as isize).collect()).collect());
    let firsts: Vec<isize> = btns.iter().filter(|b| b.pin.is_none()).filter_map(|b| b.wins.first().map(|&w| w as isize)).collect();
    for key in order {
        let DragButton::Window(w) = *key else { continue };
        if firsts.contains(&w) { continue; }
        let Some(group) = old.iter().find(|g| g.first() == Some(&w)) else { continue };
        if let Some(&next) = firsts.iter().find(|f| group.contains(f)) { *key = DragButton::Window(next); }
    }
}

/// Moves `from` to the place of `to` in `order`. A button of one monitor may lack its group's first window, the one that
/// `order` knows the group by.
fn move_key(order: &mut Vec<DragButton>, groups: &[Vec<isize>], from: &DragButton, to: &DragButton) -> bool {
    let place = |key: &DragButton| {
        let first = groups.iter().find(|g| matches!(key, DragButton::Window(w) if g.contains(w))).map(|g| DragButton::Window(g[0]));
        order.iter().position(|x| x == first.as_ref().unwrap_or(key))
    };
    let (Some(from), Some(to)) = (place(from), place(to)) else { return false };
    move_item(order, from, to)
}

pub(crate) fn save_button_order() {
    BUTTON_ORDER.with_borrow(|order| {
        let pins = order.iter().filter_map(|key| match key { DragButton::Pin(path) => Some(std::path::Path::new(&wstr_of(path)).file_name().unwrap_or_default().to_string_lossy().into_owned()), _ => None }).collect::<Vec<_>>().join("\n");
        let _ = std::fs::write(appdata_file("topbar-pin-order.txt"), pins);
    });
}

pub(crate) fn reorder_buttons(from: DragButton, to: DragButton) {
    let changed = BUTTON_ORDER.with_borrow_mut(|order| GROUPS.with_borrow(|groups| move_key(order, groups, &from, &to)));
    if changed {
        let pins: Vec<Vec<u16>> = BUTTON_ORDER.with_borrow(|order| order.iter().filter_map(|key| match key { DragButton::Pin(path) => Some(path.clone()), _ => None }).collect());
        PINS.with_borrow_mut(|items| items.sort_by_key(|item| pins.iter().position(|p| *p == item.lnk).unwrap_or(usize::MAX)));
        refresh_buttons();
    }
}

pub(crate) unsafe fn drag_target(hwnd: HWND, x: i32, y: i32) -> Option<DragButton> {
    let mut rect: RECT = zeroed();
    GetClientRect(hwnd, &mut rect);
    let (axis, length) = if vert() { (y, rect.bottom) } else { (x, rect.right) };
    let layout = layout(length);
    let count = primary_n() as i32;
    let lead = layout.lead - i32::from(i18n::style::start_left()); // the same slots as Layout::btn_pos
    let limit = if mac_dock() { layout.apps.0 - mac::divider_room() } else { layout.apps.0 };
    let slot = if layout.btn_x.is_empty() {
        drag_slot(axis, layout.x0, layout.bw, layout.gap, count, limit, lead)
    } else if count <= 1 || axis < if mac_dock() { mac::apps_x0() } else { layout.x0 } || axis >= limit {
        None
    } else {
        let n = (count as usize).min(layout.btn_x.len());
        Some((1..n).find(|&i| axis < layout.btn_x[i] + layout.btn_w[i] + layout.gap / 2).unwrap_or(n - 1) as i32)
    };
    slot.and_then(button_key)
}

/// The button under `axis`: button i sits in slot i + `lead` from x0 (Layout::btn_pos); Start (0) is never a target.
pub(crate) fn drag_slot(axis: i32, x0: i32, bw: i32, gap: i32, count: i32, apps_left: i32, lead: i32) -> Option<i32> {
    if count <= 1 || bw <= 0 || gap < 0 || axis < x0 || axis >= apps_left { return None; }
    Some(((axis - x0 + gap / 2) / (bw + gap) - lead).clamp(1, count - 1))
}

#[cfg(test)]
mod group_tests {
    use super::*;
    use DragButton::Window;

    #[test]
    fn a_group_keeps_its_place_when_its_first_window_closes() {
        // window numbers that are no windows, with an app each: 1 and 2 belong to a, 3 to b, 4 to c
        let app = |w: usize| ["a", "a", "b", "c"][w - 1];
        for w in 1..=4 {
            EXE_CACHE.with_borrow_mut(|c| c.insert(w, (0, format!(r"c:\{}.exe", app(w)))));
            META.with_borrow_mut(|m| m.insert(w, (0, unsafe { now_ms() }, app(w).into(), null_mut())));
        }
        let bar = |wins: &[usize]| {
            let btns = super::super::build::build_buttons(wins.iter().map(|&w| w as HWND).collect());
            btns.iter().skip(1).map(|b| app(b.wins[0] as usize)).collect::<String>()
        };
        bar(&[1, 2, 3, 4]);
        BUTTON_ORDER.with_borrow_mut(|o| { let b = o.iter().position(|k| *k == Window(3)).unwrap(); move_item(o, b, 0) }); // the user drags b to the front
        assert_eq!(bar(&[2, 3, 4]), "bac", "window 1 closed, its app is still open");
        assert_eq!(bar(&[3, 4]), "bc", "the app closed");
        assert_eq!(bar(&[1, 3, 4]), "bca", "opened again: a new button goes last");
    }

    #[test]
    fn a_group_moves_by_any_of_its_windows() {
        // window 1 is on another monitor, so this bar's button of the group [1, 2] goes by window 2
        let groups = [vec![], vec![1, 2], vec![3], vec![4]];
        let order = || vec![Window(1), Window(3), Window(4)];
        let moved = |from, to| {
            let mut order = order();
            let done = move_key(&mut order, &groups, &Window(from), &Window(to));
            (done, order.iter().map(|k| if let Window(w) = k { *w } else { 0 }).collect::<Vec<_>>())
        };
        assert_eq!(moved(2, 4), (true, vec![3, 4, 1]));
        assert_eq!(moved(4, 2), (true, vec![4, 1, 3]));
        assert_eq!(moved(1, 2), (false, vec![1, 3, 4])); // one button
        assert_eq!(moved(3, 9), (false, vec![1, 3, 4])); // gone meanwhile
    }
}
