//! Standalone WinRust Updater GUI (`WinRust.exe --updater`): no tray icon, launched from Start search or Settings.
//! Uses a single clean horizontal progress bar (matching WinRust Setup), friendly error messages (including GitHub
//! rate limits), shared stale-process detection, and a post-update restart picker so users can choose which apps
//! to restart (or restart all) to load the new binaries.
//! Supports `--demo-update` (preview progress & restart without changing disk) and `--apply <ver>` (start right away).
use crate::*;
use i18n::install::{restart_all_stale_components, restart_stale_component};
use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex};

pub(super) const UW_W: f32 = 520.0;
pub(super) const UW_H: f32 = 628.0;
pub(super) const WM_UPD_DONE: u32 = WM_APP + 20;
pub(super) const WARN_AMBER: u32 = rgb(240, 173, 78);

pub(super) const ID_CHECK: usize = 1;
pub(super) const ID_UPDATE: usize = 2;
pub(super) const ID_AUTO: usize = 3;
pub(super) const ID_RESTART_SEL: usize = 4;
pub(super) const ID_RESTART_ALL: usize = 5;
pub(super) const ID_NOTIFY: usize = 6;
pub(super) const ID_ROW_BASE: usize = 100;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum RowBadge {
    Waiting,
    Updating,
    Updated,
    Restarted,
    Failed,
}

#[derive(Clone, Default)]
pub(super) struct State {
    #[cfg(debug_assertions)]
    pub(super) demo: bool,
    pub(super) busy: bool,
    pub(super) has_error: bool,
    pub(super) status: String,
    pub(super) latest: Option<String>,
    pub(super) checked: Option<u64>,
    pub(super) auto_on: bool,
    pub(super) notify_on: bool,
    // Single clean progress bar (shown while updating or restarting, matching WinRust Setup).
    pub(super) prog_active: bool,
    pub(super) prog_label: String,
    pub(super) prog_pct: u8,
    pub(super) components: Vec<(&'static str, &'static str)>,
    pub(super) row_state: HashMap<&'static str, RowBadge>,
    pub(super) restart_needed: HashSet<&'static str>,
    pub(super) restart_checked: HashSet<&'static str>,
    pub(super) hover: Option<usize>,
}

thread_local! {
    pub(super) static ST: std::cell::RefCell<Option<Arc<Mutex<State>>>> = const { std::cell::RefCell::new(None) };
    pub(super) static SCALE: Cell<f32> = const { Cell::new(1.0) };
}

pub(super) fn px(v: f32) -> i32 {
    (v * SCALE.get()).round() as i32
}

pub(super) fn status_box() -> Box4 { [24.0, 74.0, UW_W - 24.0, 114.0] }
pub(super) fn row_auto() -> Box4 { [24.0, 122.0, UW_W - 24.0, 166.0] }
pub(super) fn row_notify() -> Box4 { [24.0, 172.0, UW_W - 24.0, 216.0] }
pub(super) fn list_box(prog_active: bool) -> Box4 {
    let top = if prog_active { 266.0 } else { 250.0 };
    [24.0, top, UW_W - 24.0, UW_H - 72.0]
}
pub(super) fn row_h() -> f32 { 23.0 }

pub(super) fn btn_check(restart_mode: bool) -> Box4 {
    if restart_mode {
        [24.0, UW_H - 54.0, 118.0, UW_H - 20.0]
    } else {
        [UW_W - 280.0, UW_H - 54.0, UW_W - 156.0, UW_H - 20.0]
    }
}
pub(super) fn btn_update() -> Box4 { [UW_W - 144.0, UW_H - 54.0, UW_W - 24.0, UW_H - 20.0] }
pub(super) fn btn_restart_sel() -> Box4 { [UW_W - 310.0, UW_H - 54.0, UW_W - 148.0, UW_H - 20.0] }
pub(super) fn btn_restart_all() -> Box4 { [UW_W - 138.0, UW_H - 54.0, UW_W - 24.0, UW_H - 20.0] }

pub(super) fn row_rect(i: usize, prog_active: bool) -> Box4 {
    let lb = list_box(prog_active);
    let y0 = lb[1] + 6.0 + i as f32 * row_h();
    [lb[0] + 6.0, y0, lb[2] - 6.0, y0 + row_h()]
}

pub(super) fn max_visible_rows(prog_active: bool) -> usize {
    let lb = list_box(prog_active);
    ((lb[3] - lb[1] - 12.0) / row_h()) as usize
}

pub(super) fn hit_at(x: i32, y: i32, restart_mode: bool, prog_active: bool, comp_count: usize) -> Option<usize> {
    let s = SCALE.get();
    let lx = x as f32 / s;
    let ly = y as f32 / s;
    let inside = |b: Box4| lx >= b[0] && lx < b[2] && ly >= b[1] && ly < b[3];
    if inside(btn_check(restart_mode)) {
        return Some(ID_CHECK);
    }
    if restart_mode {
        if inside(btn_restart_sel()) { return Some(ID_RESTART_SEL); }
        if inside(btn_restart_all()) { return Some(ID_RESTART_ALL); }
    } else if inside(btn_update()) {
        return Some(ID_UPDATE);
    }
    if inside(row_auto()) {
        return Some(ID_AUTO);
    }
    if inside(row_notify()) {
        return Some(ID_NOTIFY);
    }
    if restart_mode {
        let vis = comp_count.min(max_visible_rows(prog_active));
        for i in 0..vis {
            if inside(row_rect(i, prog_active)) {
                return Some(ID_ROW_BASE + i);
            }
        }
    }
    None
}

// ---------- safe per-component restart ----------

pub(crate) fn restart_component(id: &str) -> Result<(), String> {
    restart_stale_component(id, |t| crate::task::run(t).is_ok(), crate::task::run_prefix)
}

pub(crate) fn restart_all_stale() -> Result<usize, String> {
    restart_all_stale_components(|t| crate::task::run(t).is_ok(), crate::task::run_prefix)
}
