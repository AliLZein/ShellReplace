//! Remember the photo mode per user. Only another press of the opening shortcut cycles it.
use super::*;
use std::sync::atomic::{AtomicU32, AtomicUsize};

pub(super) const CYCLE: u32 = WM_APP + 32;
static WINDOW: AtomicUsize = AtomicUsize::new(0);
static TRIGGER: AtomicU32 = AtomicU32::new(0);
const FILE: &str = "topbar-snip-mode.txt";

pub(super) fn listen(hwnd: HWND, key: u32) {
    TRIGGER.store(key, Relaxed);
    WINDOW.store(hwnd as usize, Relaxed);
}

pub(super) fn request(key: u32) {
    let hwnd = WINDOW.load(Relaxed) as HWND;
    if !hwnd.is_null() && key == TRIGGER.load(Relaxed) {
        unsafe { PostMessageW(hwnd, CYCLE, 0, 0); }
    }
}

fn decode(value: &str) -> Mode {
    match value.trim() {
        "window" => Mode::Window,
        "full" => Mode::Full,
        _ => Mode::Region,
    }
}

fn encode(mode: Mode) -> &'static str {
    match mode {
        Mode::Region => "region",
        Mode::Window => "window",
        Mode::Full => "full",
    }
}

pub(super) fn load() -> Mode {
    decode(&std::fs::read_to_string(crate::appdata_file(FILE)).unwrap_or_default())
}

pub(super) fn save(mode: Mode) {
    let _ = winrust_common::style::write_atomic_bytes(&crate::appdata_file(FILE), encode(mode).as_bytes());
}

fn next(mode: Mode, selected: bool, editing: bool) -> Option<Mode> {
    if selected || editing { return None; }
    Some(match mode {
        Mode::Region => Mode::Window,
        Mode::Window => Mode::Full,
        Mode::Full => Mode::Region,
    })
}

pub(super) unsafe fn cycle(hwnd: HWND) {
    let mode = ST.with_borrow(|slot| {
        let s = slot.as_ref()?;
        let full = Rect { left: 0, top: 0, right: s.w, bottom: s.h };
        // Full preselects the screen. Permit cycling out until the user edits it.
        let selected = s.sel.is_some_and(|sel| s.mode != Mode::Full || sel != full);
        let editing = s.video || s.drag.is_some() || s.tool.is_some() || !s.strokes.is_empty();
        next(s.mode, selected, editing)
    });
    if let Some(mode) = mode { actions::set_mode(hwnd, mode); }
}

#[test]
fn photo_modes_round_trip_and_cycle_without_discarding_edits() {
    assert_eq!(decode("unknown"), Mode::Region);
    let mut mode = Mode::Region;
    for expected in [Mode::Window, Mode::Full, Mode::Region] {
        assert_eq!(decode(encode(mode)), mode);
        assert_eq!(next(mode, true, false), None);
        assert_eq!(next(mode, false, true), None);
        mode = next(mode, false, false).unwrap();
        assert_eq!(mode, expected);
    }
}
