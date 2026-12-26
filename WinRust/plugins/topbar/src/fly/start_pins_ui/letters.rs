//! Start menu letter-index jump grid: state, pure grid layout, hit-testing, and painting.

use super::*;

thread_local! {
    pub(in crate::fly) static START_LETTERS: Cell<bool> = const { Cell::new(false) };
}

#[derive(Clone)]
pub(in crate::fly) struct LetterCell {
    pub(in crate::fly) label: String,
    pub(in crate::fly) rect: RECT,
    pub(in crate::fly) enabled: bool,
}

pub(in crate::fly) fn start_letters_active() -> bool {
    START_LETTERS.get()
        && !crate::mac()
        && style() != i18n::style::Style::Win7
        && !super::layout::all_grid()
        && QUERY.with_borrow(|q| q.is_empty())
        && !ime::composing()
        && OPEN_PIN_GROUP.get().is_none()
}

pub(in crate::fly) fn close_start_letters() -> bool {
    if START_LETTERS.replace(false) {
        OVER.set(None);
        forget_moving();
        true
    } else {
        false
    }
}

pub(in crate::fly) fn toggle_start_letters() {
    START_LETTERS.set(!START_LETTERS.get());
    OVER.set(None);
    forget_moving();
}

fn is_standard_bucket(s: &str) -> bool {
    s == "#" || (s.len() == 1 && s.as_bytes()[0].is_ascii_uppercase())
}

pub(in crate::fly) fn collect_letter_buckets(nodes: &[StartNode]) -> (HashSet<String>, Vec<String>) {
    let mut present = HashSet::new();
    let mut extra = Vec::new();
    for node in nodes {
        if let StartNode::LetterHeader { label, .. } = node {
            if present.insert(label.clone()) && !is_standard_bucket(label) {
                extra.push(label.clone());
            }
        }
    }
    extra.sort();
    (present, extra)
}

/// Computes non-overlapping, viewport-fitted letter-index cells for `#`, `A`..=`Z`, and any sorted non-Latin buckets.
pub(in crate::fly) fn letter_cells(present_buckets: &HashSet<String>, extra_buckets: &[String], area: RECT) -> Vec<LetterCell> {
    let mut labels = Vec::with_capacity(27 + extra_buckets.len());
    labels.push("#".to_string());
    for ch in 'A'..='Z' {
        labels.push(ch.to_string());
    }
    let mut extras: Vec<String> = extra_buckets
        .iter()
        .filter(|s| !s.is_empty() && !is_standard_bucket(s))
        .cloned()
        .collect();
    extras.sort();
    extras.dedup();
    labels.extend(extras);

    let avail_w = (area.right - area.left).max(0);
    let avail_h = (area.bottom - area.top).max(0);
    let n = labels.len();
    if avail_w <= 0 || avail_h <= 0 || n == 0 {
        return Vec::new();
    }

    let cols = if n <= 30 { 6 } else if n <= 48 { 7 } else { 8 }.min(n).max(1);
    let rows = n.div_ceil(cols);
    if avail_w < cols as i32 || avail_h < rows as i32 {
        return Vec::new();
    }

    let (pad_div_x, pad_div_y) = if rows <= 5 { (10, 12) } else { (18, 22) };
    let mut pad_x = avail_w / pad_div_x;
    let mut pad_y = avail_h / pad_div_y;
    if avail_w - 2 * pad_x < cols as i32 {
        pad_x = 0;
    }
    if avail_h - 2 * pad_y < rows as i32 {
        pad_y = 0;
    }
    let inner_w = avail_w - 2 * pad_x;
    let inner_h = avail_h - 2 * pad_y;
    let max_cw = inner_w / cols as i32;
    let max_ch = inner_h / rows as i32;
    let side = max_cw.min(max_ch).max(1);
    let cell_w = (side * 6 / 5).min(max_cw).max(1);
    let cell_h = side.min(max_ch).max(1);
    let grid_w = cell_w * cols as i32;
    let grid_h = cell_h * rows as i32;
    let origin_x = area.left + (avail_w - grid_w) / 2;
    let origin_y = area.top + (avail_h - grid_h) / 2;
    let gap = (side / 12).min((cell_w - 1) / 2).min((cell_h - 1) / 2).max(0);

    labels
        .into_iter()
        .enumerate()
        .map(|(i, label)| {
            let (col, row) = ((i % cols) as i32, (i / cols) as i32);
            let sx = origin_x + col * cell_w;
            let sy = origin_y + row * cell_h;
            let rect = RECT {
                left: sx + gap,
                top: sy + gap,
                right: sx + cell_w - gap,
                bottom: sy + cell_h - gap,
            };
            let enabled = present_buckets.contains(&label);
            LetterCell { label, rect, enabled }
        })
        .collect()
}

/// Finds the scroll offset for `bucket`'s `LetterHeader`, clamped to `0..=max_scroll`.
pub(in crate::fly) fn letter_scroll_target(nodes: &[StartNode], bucket: &str, max_scroll: i32) -> Option<i32> {
    let max_scroll = max_scroll.max(0);
    nodes.iter().find_map(|n| match n {
        StartNode::LetterHeader { label, top, .. } if label == bucket => Some((*top).clamp(0, max_scroll)),
        _ => None,
    })
}

fn first_app_under_letter(nodes: &[StartNode], bucket: &str) -> Option<usize> {
    let mut found = false;
    for node in nodes {
        match node {
            StartNode::LetterHeader { label, .. } if label == bucket => found = true,
            StartNode::LetterHeader { .. } if found => break,
            StartNode::AppRow { idx, .. } if found => return Some(*idx),
            _ => {}
        }
    }
    None
}

pub(in crate::fly) fn letter_grid_area(w: i32) -> RECT {
    r(12, list_y(), w - 12, start_vp_bottom())
}

pub(in crate::fly) fn start_letter_cells(w: i32) -> Vec<LetterCell> {
    let layout = start_layout(w);
    let (present, extra) = collect_letter_buckets(&layout.nodes);
    letter_cells(&present, &extra, letter_grid_area(w))
}

/// Hit-test rects for the default Start menu viewport: either the active letter grid or the scrolled list/pins.
pub(in crate::fly) fn start_content_rects(w: i32) -> Vec<(RECT, Act)> {
    if start_letters_active() {
        return start_letter_cells(w)
            .into_iter()
            .enumerate()
            .filter(|(_, cell)| cell.enabled)
            .map(|(i, cell)| (cell.rect, Act::JumpLetter(i)))
            .collect();
    }
    let layout = start_layout(w);
    let sy = SCROLL_Y.get();
    let mut nodes_v = Vec::new();
    for (node_idx, node) in layout.nodes.iter().enumerate() {
        match *node {
            StartNode::PinTile { idx, left, top, right, bottom } => {
                if let Some(rc) = clip_to_vp(start_node_rect(left, top, right, bottom, sy)) {
                    nodes_v.push((rc, Act::PinItem(idx)));
                }
            }
            StartNode::AppRow { idx, left, top, right, bottom, .. } => {
                if let Some(rc) = clip_to_vp(start_node_rect(left, top, right, bottom, sy)) {
                    nodes_v.push((rc, Act::App(idx)));
                }
            }
            StartNode::LetterHeader { top, bottom, .. } => {
                if let Some(rc) = clip_to_vp(start_node_rect(12, top, w - 12, bottom, sy)) {
                    nodes_v.push((rc, Act::LetterHeader(node_idx)));
                }
            }
            StartNode::SectionHeader { .. } => {}
        }
    }
    nodes_v
}

/// Jumps the unfiltered All apps list to the clicked letter bucket and closes the letter grid.
pub(in crate::fly) fn jump_to_letter(w: i32, idx: usize) -> bool {
    let layout = start_layout(w);
    let (present, extra) = collect_letter_buckets(&layout.nodes);
    let cells = letter_cells(&present, &extra, letter_grid_area(w));
    let Some(cell) = cells.get(idx).filter(|c| c.enabled) else {
        close_start_letters();
        return false;
    };
    let max_y = max_scroll_y(layout.content_h);
    if let Some(target) = letter_scroll_target(&layout.nodes, &cell.label, max_y) {
        SCROLL_Y.set(target);
        if let Some(app_idx) = first_app_under_letter(&layout.nodes, &cell.label) {
            SEL.set(layout.pin_count + app_idx);
        }
        clear_tile_glide();
    }
    close_start_letters();
    true
}

/// Paints the compact Windows 10-style letter-index grid inside Start's clipped viewport.
pub(in crate::fly) unsafe fn paint_start_letters(dc: HDC, w: i32, over: Option<Act>, hov: u32, f_title: HFONT, f_semi: HFONT, f_txt: HFONT) {
    let cells = start_letter_cells(w);
    let cell_h = cells.first().map_or(0, |c| c.rect.bottom - c.rect.top);
    let font = if cell_h >= sc(34) { f_title } else { f_semi };
    SelectObject(dc, font);
    for (i, cell) in cells.iter().enumerate() {
        if RectVisible(dc, &cell.rect) == 0 {
            continue;
        }
        if cell.enabled {
            let is_hot = over == Some(Act::JumpLetter(i));
            row_glow(dc, 6_000_000 + i as i32, is_hot, cell.rect, pal().bg, hov, sc(8));
            text(dc, &cell.label, cell.rect, pal().text, DT_CENTER);
        } else {
            text(dc, &cell.label, cell.rect, pal().dim, DT_CENTER);
        }
    }
    SelectObject(dc, f_txt);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rects_overlap(a: RECT, b: RECT) -> bool {
        a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom
    }

    fn assert_cells_valid(cells: &[LetterCell], area: RECT) {
        for (i, c) in cells.iter().enumerate() {
            assert!(c.rect.left < c.rect.right, "non-empty width for {}", c.label);
            assert!(c.rect.top < c.rect.bottom, "non-empty height for {}", c.label);
            assert!(c.rect.left >= area.left && c.rect.right <= area.right, "x bounds for {}", c.label);
            assert!(c.rect.top >= area.top && c.rect.bottom <= area.bottom, "y bounds for {}", c.label);
            for other in &cells[i + 1..] {
                assert!(!rects_overlap(c.rect, other.rect), "{} overlaps {}", c.label, other.label);
            }
        }
    }

    #[test]
    fn letter_cells_builds_standard_buckets_enabled_flags_and_deduped_extras() {
        let present: HashSet<String> = ["#", "A", "M", "Z", "Б", "Я"].into_iter().map(String::from).collect();
        let extras = ["Я", "А", "A", "#", "", "Б", "Б"].map(String::from);
        let area = RECT { left: 12, top: 128, right: 548, bottom: 528 };
        let cells = letter_cells(&present, &extras, area);

        let labels: Vec<&str> = cells.iter().map(|c| c.label.as_str()).collect();
        assert_eq!(labels[0], "#");
        for (i, ch) in ('A'..='Z').enumerate() {
            assert_eq!(labels[i + 1], ch.to_string());
        }
        assert_eq!(&labels[27..], &["А", "Б", "Я"]);

        for c in &cells {
            assert_eq!(c.enabled, present.contains(&c.label), "enabled mismatch for {}", c.label);
        }
        assert_cells_valid(&cells, area);
    }

    #[test]
    fn letter_cells_fits_large_cyrillic_and_narrow_viewports_without_overlap() {
        let mut extras: Vec<String> = ('А'..='Я').map(|c| c.to_string()).collect();
        extras.push("Ё".to_string());
        let present: HashSet<String> = extras.iter().cloned().chain(["A".to_string()]).collect();

        for area in [
            RECT { left: 12, top: 128, right: 548, bottom: 528 },
            RECT { left: 12, top: 66, right: 548, bottom: 186 },
            RECT { left: 0, top: 0, right: 160, bottom: 120 },
        ] {
            let cells = letter_cells(&present, &extras, area);
            assert_eq!(cells.len(), 27 + extras.len());
            assert_cells_valid(&cells, area);
        }
        assert!(letter_cells(&present, &extras, RECT { left: 0, top: 0, right: 0, bottom: 100 }).is_empty());
    }

    #[test]
    fn letter_scroll_target_jumps_clamps_and_handles_missing() {
        let nodes = vec![
            StartNode::SectionHeader { text: "All", top: 0, bottom: 34 },
            StartNode::LetterHeader { label: "#".into(), top: 34, bottom: 58 },
            StartNode::AppRow { idx: 0, left: 12, top: 58, right: 548, bottom: 98, tile: false },
            StartNode::LetterHeader { label: "M".into(), top: 420, bottom: 444 },
            StartNode::LetterHeader { label: "Z".into(), top: 960, bottom: 984 },
        ];
        assert_eq!(letter_scroll_target(&nodes, "#", 800), Some(34));
        assert_eq!(letter_scroll_target(&nodes, "M", 800), Some(420));
        assert_eq!(letter_scroll_target(&nodes, "Z", 800), Some(800));
        assert_eq!(letter_scroll_target(&nodes, "Z", 0), Some(0));
        assert_eq!(letter_scroll_target(&nodes, "Q", 800), None);
    }

    #[test]
    fn start_rects_emit_clickable_headers_and_letter_grid_jump_and_dismissal() {
        if crate::mac() || crate::win7() {
            return;
        }
        struct Restore {
            apps: Vec<AppEntry>,
            pins: crate::start_pins::PinLayout,
            grid_opt: u32,
            no_pins_opt: u32,
            prev_scale: f32,
            prev_room: i32,
            prev_fly: Option<Kind>,
            prev_fh: HWND,
        }
        impl Drop for Restore {
            fn drop(&mut self) {
                *lock_apps() = std::mem::take(&mut self.apps);
                APPS_GEN.fetch_add(1, Release);
                *lock_pins() = std::mem::take(&mut self.pins);
                PINNED_GEN.set(PINNED_GEN.get().wrapping_add(1));
                crate::set_opt(crate::Opt::StartGrid, self.grid_opt);
                crate::set_opt(crate::Opt::NoStartPins, self.no_pins_opt);
                QUERY.set(String::new());
                QUERY_GEN.set(QUERY_GEN.get().wrapping_add(1));
                SCROLL_Y.set(0);
                SEL.set(0);
                OVER.set(None);
                OPEN_PIN_GROUP.set(None);
                close_start_letters();
                SCALE.set(self.prev_scale);
                BAR_ROOM.set(self.prev_room);
                FLY.set(self.prev_fly);
                FH.set(self.prev_fh);
                FILTER_CACHE.set(None);
            }
        }
        let _guard = Restore {
            apps: lock_apps().clone(),
            pins: lock_pins().clone(),
            grid_opt: crate::opt(crate::Opt::StartGrid),
            no_pins_opt: crate::opt(crate::Opt::NoStartPins),
            prev_scale: SCALE.get(),
            prev_room: BAR_ROOM.get(),
            prev_fly: FLY.get(),
            prev_fh: FH.get(),
        };

        // Populate enough apps across buckets so jumping to Z requires scrolling.
        let mut test_apps = Vec::new();
        for name in [
            "7-Zip", "Alpha", "Alps", "Apex", "Arc", "Atom",
            "Brave", "Blender", "Chrome", "Code", "Discord",
            "Edge", "Figma", "Git", "HandBrake", "Inkscape",
            "Krita", "LibreOffice", "Miro", "Notepad", "Obsidian",
            "Paint", "Steam", "Terminal", "VLC", "WinSCP", "Zed", "Яндекс",
        ] {
            test_apps.push(AppEntry::new(name.into(), wide(&format!("C:\\Apps\\{name}.lnk")), false));
        }
        *lock_apps() = test_apps;
        APPS_GEN.fetch_add(1, Release);
        lock_pins().items.clear();
        PINNED_GEN.set(PINNED_GEN.get().wrapping_add(1));
        crate::set_opt(crate::Opt::StartGrid, 0);
        crate::set_opt(crate::Opt::NoStartPins, 1);
        SCALE.set(1.0);
        BAR_ROOM.set(640);
        QUERY.set(String::new());
        QUERY_GEN.set(QUERY_GEN.get().wrapping_add(1));
        SCROLL_Y.set(0);
        SEL.set(0);
        OPEN_PIN_GROUP.set(None);
        close_start_letters();
        FILTER_CACHE.set(None);

        // 1. Unfiltered All apps list emits clickable LetterHeader rects.
        let base_rects = rects(Kind::Start);
        let first_header = base_rects.iter().find(|(_, a)| matches!(a, Act::LetterHeader(_))).copied();
        assert!(first_header.is_some(), "expected clickable LetterHeader in unfiltered Start list");
        let (hrc, hact) = first_header.unwrap();
        let hit = act_at(Kind::Start, (hrc.left + hrc.right) / 2, (hrc.top + hrc.bottom) / 2);
        assert!(hit.map(|(_, a)| a) == Some(hact));

        // 2. Clicking a LetterHeader opens the letter grid; only enabled buckets get Act::JumpLetter.
        unsafe { run_act(hact, hrc, hrc.left) };
        assert!(start_letters_active());

        let w = size(Kind::Start).0;
        let all_cells = start_letter_cells(w);
        let enabled_indices: HashSet<usize> = all_cells.iter().enumerate().filter(|(_, c)| c.enabled).map(|(i, _)| i).collect();
        let disabled_cell = all_cells.iter().find(|c| !c.enabled).expect("expected at least one empty letter (e.g. Q/X)");

        let grid_rects = rects(Kind::Start);
        assert!(grid_rects.iter().all(|(_, a)| !matches!(a, Act::App(_) | Act::PinItem(_) | Act::LetterHeader(_))));
        let jump_indices: HashSet<usize> = grid_rects.iter().filter_map(|(_, a)| match *a { Act::JumpLetter(i) => Some(i), _ => None }).collect();
        assert_eq!(jump_indices, enabled_indices);

        // Disabled letter cell has no hit target in rects(Kind::Start).
        let dx = (disabled_cell.rect.left + disabled_cell.rect.right) / 2;
        let dy = (disabled_cell.rect.top + disabled_cell.rect.bottom) / 2;
        assert!(act_at(Kind::Start, dx, dy).is_none(), "disabled letter must not be clickable");

        // 3. Clicking an enabled letter cell (e.g. "Я") closes the grid and scrolls to its header.
        let ya_idx = all_cells.iter().position(|c| c.label == "Я" && c.enabled).expect("Cyrillic Я bucket must be enabled");
        let ya_rc = all_cells[ya_idx].rect;
        unsafe { run_act(Act::JumpLetter(ya_idx), ya_rc, ya_rc.left) };
        assert!(!start_letters_active(), "jumping to a letter must close the letter grid");
        let layout = start_layout(w);
        let expected_y = letter_scroll_target(&layout.nodes, "Я", max_scroll_y(layout.content_h)).unwrap();
        assert!(expected_y > 0);
        assert_eq!(SCROLL_Y.get(), expected_y);

        // 4. Esc dismisses the letter grid without closing Start.
        FLY.set(Some(Kind::Start));
        FH.set(null_mut());
        toggle_start_letters();
        assert!(start_letters_active());
        unsafe { wnd_key::on_key(null_mut(), WM_KEYDOWN, VK_ESCAPE as WPARAM, 0, Kind::Start) };
        assert!(!start_letters_active(), "Esc must close the letter grid");
        assert!(FLY.get() == Some(Kind::Start), "Esc must keep Start open");

        // 5. Clicking outside an enabled cell (e.g. a disabled letter or search box) dismisses the letter grid.
        toggle_start_letters();
        assert!(start_letters_active());
        unsafe { wnd_mouse::on_mouse(null_mut(), WM_LBUTTONDOWN, 0, 0, Kind::Start, dx, dy) };
        assert!(!start_letters_active(), "clicking a disabled cell must dismiss the letter grid");
        assert!(FLY.get() == Some(Kind::Start));

        toggle_start_letters();
        assert!(start_letters_active());
        unsafe { wnd_mouse::on_mouse(null_mut(), WM_LBUTTONDOWN, 0, 0, Kind::Start, 100, 36) };
        assert!(!start_letters_active(), "clicking the search box must dismiss the letter grid");

        // 6. Typing a search query dismisses the letter grid cleanly.
        toggle_start_letters();
        assert!(start_letters_active());
        QUERY.set("ch".into());
        unsafe { query_changed(null_mut()) };
        assert!(!start_letters_active(), "searching must dismiss the letter grid");
        assert!(!START_LETTERS.get());
    }
}
