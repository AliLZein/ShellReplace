//! Snipping overlay window procedure.

use std::cell::Cell;
use super::*;
use super::actions::*;
use super::draw::sel_bounds;
use super::input::*;
use super::paint_view::paint;

thread_local! {
    static RBTN_CANCEL: Cell<bool> = const { Cell::new(false) };
}

pub(super) fn rbtn_cancel_armed() -> bool {
    RBTN_CANCEL.get()
}

unsafe fn pin_selection(hw: HWND) {
    // Leave focused text fields, modal dialogs and in-progress gestures alone.
    if GetFocus() == hw && ST.with_borrow(|slot| slot.as_ref().is_some_and(|s| {
        can_pin(s.sel.is_some(), s.video, s.drag.is_some() || s.active_stroke.is_some())
    })) {
        handle_sel_action(hw, SelAction::Pin);
    }
}

pub(super) unsafe extern "system" fn proc(hw: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg != WM_DESTROY && scroll::active() {
        return scroll::dispatch(hw, msg, wp, lp);
    }
    match msg {
        modes::CYCLE => {
            if GetFocus() == hw { modes::cycle(hw); }
            0
        }
        WM_ERASEBKGND => 1,
        WM_SETCURSOR => {
            let cur = ST.with_borrow(|slot| slot.as_ref().map_or(IDC_CROSS, |s| s.cursor));
            set_pointer(cur);
            1
        }
        WM_TIMER if wp == ANIM_TIMER => {
            let mut dirty: [Option<RECT>; 2] = [None, None];
            let done = ST.with_borrow_mut(|slot| {
                let Some(s) = slot.as_mut() else { return true };
                let pad = (4.0 * s.scale).round() as i32;
                let top_slide = (26.0 * s.scale).round() as i32;
                let sel_slide = (12.0 * s.scale).round() as i32;

                let top_done = s.open_at.elapsed().as_secs_f32() * 1000.0 >= TOP_ANIM_MS;
                let sel_done = s.sel_bar_at.is_none_or(|t| t.elapsed().as_secs_f32() * 1000.0 >= SEL_ANIM_MS);
                let mode_active = s.mode_anim.is_some();
                let mode_done = s.mode_anim.is_none_or(|(_, t)| t.elapsed().as_secs_f32() * 1000.0 >= MODE_ANIM_MS);
                if mode_done {
                    s.mode_anim = None;
                }
                let video_active = s.video_anim.is_some();
                let video_done = s.video_anim.is_none_or(|t| t.elapsed().as_secs_f32() * 1000.0 >= MODE_ANIM_MS);
                if video_done {
                    s.video_anim = None;
                }
                let tool_active = s.tool_anim.is_some();
                let tool_done = s.tool_anim.is_none_or(|(_, t)| t.elapsed().as_secs_f32() * 1000.0 >= MODE_ANIM_MS);
                if tool_done {
                    s.tool_anim = None;
                }
                let top_press_active = s.top_press_anim.is_some();
                let top_press_done = s.top_press_anim.is_none_or(|(_, _, t)| t.elapsed().as_secs_f32() * 1000.0 >= PRESS_ANIM_MS);
                let sel_press_active = s.sel_press_anim.is_some();
                let sel_press_done = s.sel_press_anim.is_none_or(|(_, _, t)| t.elapsed().as_secs_f32() * 1000.0 >= PRESS_ANIM_MS);

                if !top_done || mode_active || video_active || top_press_active {
                    let b = s.top_bar.bar;
                    dirty[0] = Some(RECT { left: b.left - pad, top: (b.top - top_slide).max(0), right: b.right + pad, bottom: b.bottom + pad });
                }
                if (!sel_done || tool_active || sel_press_active)
                    && let Some(sel) = s.sel
                    && s.drag.is_none()
                    && sel.w() >= 12
                    && sel.h() >= 12
                {
                    let (bounds, top_bar) = sel_bounds(s, sel);
                    let sb = ui::selection_layout(sel, bounds, top_bar, s.video, !s.strokes.is_empty(), s.scale, &s.toolbar);
                    let b = sb.bar;
                    dirty[1] = Some(RECT { left: b.left - pad, top: (b.top - sel_slide).max(0), right: b.right + pad, bottom: b.bottom + sel_slide });
                }
                top_done && sel_done && mode_done && video_done && tool_done && top_press_done && sel_press_done
            });
            if done {
                KillTimer(hw, ANIM_TIMER);
            } else {
                winrust_common::frames::next(hw, ANIM_TIMER);
            }
            for r in dirty.into_iter().flatten() {
                InvalidateRect(hw, &r, 0);
            }
            0
        }
        PIN_SELECTION => {
            pin_selection(hw);
            0
        }
        WM_PAINT => {
            paint(hw);
            0
        }
        WM_LBUTTONDOWN => on_lbutton_down(hw, lp),
        WM_MOUSEMOVE => on_mouse_move(hw, wp, lp),
        WM_LBUTTONUP => on_lbutton_up(hw),
        // Destroy on button-up so the release cannot reach a context menu behind the overlay.
        WM_RBUTTONDOWN => {
            RBTN_CANCEL.set(true);
            if GetCapture() != hw { SetCapture(hw); }
            0
        }
        WM_RBUTTONUP => {
            if RBTN_CANCEL.replace(false) {
                if GetCapture() == hw { ReleaseCapture(); }
                DestroyWindow(hw);
            }
            0
        }
        WM_CAPTURECHANGED => {
            if lp as HWND != hw { RBTN_CANCEL.set(false); }
            0
        }
        WM_CHAR => {
            text_tool::on_char(hw, wp);
            0
        }
        WM_KEYDOWN => {
            let ctrl = GetKeyState(VK_CONTROL as i32) < 0;
            let shift = GetKeyState(VK_SHIFT as i32) < 0;
            let alt = GetKeyState(VK_MENU as i32) < 0;
            let (video, selected, editing_text) = ST.with_borrow(|slot| {
                slot.as_ref().map_or((false, false, false), |s| (s.video, s.sel.is_some(), text_tool::active(s)))
            });
            if editing_text {
                if wp == VK_ESCAPE as usize {
                    ST.with_borrow_mut(|slot| if let Some(s) = slot.as_mut() { text_tool::cancel(s); });
                    InvalidateRect(hw, null(), 0);
                } else if wp == VK_RETURN as usize {
                    ST.with_borrow_mut(|slot| if let Some(s) = slot.as_mut() { text_tool::commit(s); });
                    InvalidateRect(hw, null(), 0);
                }
                return 0;
            }
            if wp == VK_ESCAPE as usize {
                if selected {
                    handle_sel_action(hw, SelAction::Clear);
                } else {
                    DestroyWindow(hw);
                }
            } else if video {
                if wp == VK_RETURN as usize {
                    record(hw);
                }
            } else if matches!(wp as u16, VK_LEFT | VK_UP | VK_RIGHT | VK_DOWN) {
                lens::nudge(hw, wp as u16, ctrl, shift);
            } else if !ctrl && !shift && !alt && wp == b'C' as usize {
                if lens::copy_color(hw) { DestroyWindow(hw); }
            } else if selected && redo_key(wp as u16, ctrl, shift, alt) {
                history_step(hw, true);
            } else if let Some(action) = capture_key(wp as u16, ctrl, shift, alt, selected) {
                if action == SelAction::Pin { pin_selection(hw); }
                else if wp == VK_RETURN as usize && auto_copy_on(video) { complete(hw, CompleteKind::AutoCopy); }
                else { handle_sel_action(hw, action); }
            }
            0
        }
        WM_DESTROY => {
            RBTN_CANCEL.set(false);
            modes::listen(null_mut(), 0);
            scroll::clear();
            KillTimer(hw, ANIM_TIMER);
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hw, msg, wp, lp),
    }
}

fn redo_key(key: u16, ctrl: bool, shift: bool, alt: bool) -> bool {
    ctrl && !alt && matches!((key, shift), (VK_Y, false) | (VK_Z, true))
}

#[test]
fn redo_shortcuts_leave_undo_and_modified_keys_alone() {
    assert!(redo_key(VK_Y, true, false, false));
    assert!(redo_key(VK_Z, true, true, false));
    assert!(!redo_key(VK_Z, true, false, false));
    assert!(!redo_key(VK_Y, true, true, false));
    assert!(!redo_key(VK_Y, true, false, true));
    assert!(!redo_key(VK_Y, false, false, false));
}
