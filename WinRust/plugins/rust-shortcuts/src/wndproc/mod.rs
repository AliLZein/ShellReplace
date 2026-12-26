mod actions;
mod input;

use actions::{
    TIMER_SEARCH_ANIM, TIMER_SEARCH_CARET, reload_state, scroll_list, set_search_focus,
    stop_recording,
};
use crate::APP;
use crate::paint::{destroy_fonts, frame, paint, refresh_fonts};
use crate::state::*;
use std::{mem::zeroed, ptr::null};
use windows_sys::Win32::{
    Foundation::{HWND, LPARAM, LRESULT, POINT, RECT, WPARAM},
    Graphics::Gdi::InvalidateRect,
    System::DataExchange::COPYDATASTRUCT,
    UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
};
use winrust_common::shortcuts::{self as sc, TOOLS};

const WM_MOUSELEAVE: u32 = 0x02A3;

pub(crate) unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    if msg == winrust_common::style::msg() {
        winrust_common::style::reload();
        frame(hwnd);
        InvalidateRect(hwnd, null(), 0);
        return 0;
    }
    if msg == sc::msg() {
        reload_state(hwnd);
        return 0;
    }
    match msg {
        WM_PAINT => {
            paint(hwnd);
            0
        }
        WM_SIZE => {
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_ERASEBKGND => 1,
        WM_GETMINMAXINFO => {
            if lp != 0 {
                let dpi = APP.with_borrow(|a| a.dpi.max(96));
                let m = &mut *(lp as *mut MINMAXINFO);
                m.ptMinTrackSize = POINT { x: 820 * dpi / 96, y: 540 * dpi / 96 };
            }
            0
        }
        WM_DPICHANGED => {
            let new_dpi = (wp & 0xFFFF) as i32;
            if new_dpi > 0 {
                APP.with_borrow_mut(|a| a.dpi = new_dpi);
                refresh_fonts();
                if lp != 0 {
                    let r = &*(lp as *const RECT);
                    SetWindowPos(hwnd, std::ptr::null_mut(), r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
                }
                InvalidateRect(hwnd, null(), 0);
            }
            0
        }
        WM_COPYDATA => {
            if lp == 0 {
                return 0;
            }
            let cds = &*(lp as *const COPYDATASTRUCT);
            if !cds.lpData.is_null() && cds.cbData > 0 {
                let bytes = std::slice::from_raw_parts(cds.lpData as *const u8, cds.cbData as usize);
                if let Ok(arg) = std::str::from_utf8(bytes) {
                    let (tool, all) = parse_cli_arg(arg);
                    APP.with_borrow_mut(|a| {
                        if let Some(tl) = tool {
                            a.nav = Some(tl);
                            if !a.installed[tool_idx(tl)] {
                                a.show_all = true;
                            }
                        } else if all {
                            a.show_all = true;
                        }
                        a.scroll = 0;
                        a.query.clear(); // what was typed before would filter the page that was asked for
                        a.armed_reset = false; // it was armed for the page shown before
                    });
                    InvalidateRect(hwnd, null(), 0);
                }
            }
            1
        }
        WM_MOUSEMOVE => {
            let (x, y) = ((lp & 0xFFFF) as i16 as i32, ((lp >> 16) & 0xFFFF) as i16 as i32);
            let mut rc: RECT = zeroed();
            GetClientRect(hwnd, &mut rc);
            let changed = APP.with_borrow_mut(|a| {
                let s = a.dpi as f64 / 96.0;
                let h = hit_test(a, (rc.right as f64 / s).round() as i32, (rc.bottom as f64 / s).round() as i32, (x as f64 / s).round() as i32, (y as f64 / s).round() as i32);
                let c = a.hover != h;
                a.hover = h;
                c
            });
            if changed {
                InvalidateRect(hwnd, null(), 0);
            }
            let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: hwnd, dwHoverTime: 0 };
            TrackMouseEvent(&mut t);
            0
        }
        WM_SETCURSOR if (lp & 0xFFFF) as u32 == HTCLIENT => {
            let cur = APP.with_borrow(|a| match a.hover {
                Some(Hit::Search) => IDC_IBEAM,
                Some(_) => IDC_HAND,
                None => IDC_ARROW,
            });
            SetCursor(LoadCursorW(std::ptr::null_mut(), cur));
            1
        }
        WM_MOUSELEAVE => {
            APP.with_borrow_mut(|a| a.hover = None);
            InvalidateRect(hwnd, null(), 0);
            0
        }
        WM_MOUSEWHEEL => {
            let d = ((wp >> 16) as i16) as i32;
            scroll_list(hwnd, |pos, _| pos - d / 3);
            0
        }
        WM_VSCROLL => {
            match (wp & 0xffff) as i32 {
                SB_LINEUP => scroll_list(hwnd, |pos, _| pos - ROW_H),
                SB_LINEDOWN => scroll_list(hwnd, |pos, _| pos + ROW_H),
                SB_PAGEUP => scroll_list(hwnd, |pos, page| pos - page),
                SB_PAGEDOWN => scroll_list(hwnd, |pos, page| pos + page),
                SB_TOP => scroll_list(hwnd, |_, _| 0),
                SB_BOTTOM => scroll_list(hwnd, |_, _| i32::MAX),
                SB_THUMBTRACK | SB_THUMBPOSITION => {
                    // The complete list fits the 16-bit position carried by both notifications.
                    const { assert!(sc::ALL.len() * ROW_H as usize + TOOLS.len() * GROUP_H as usize <= u16::MAX as usize) };
                    scroll_list(hwnd, |_, _| i32::from((wp >> 16) as u16));
                }
                _ => {}
            }
            0
        }
        winrust_common::touch::WM_GESTURENOTIFY => {
            winrust_common::touch::allow_vertical_pan(hwnd);
            DefWindowProcW(hwnd, msg, wp, lp)
        }
        winrust_common::touch::WM_GESTURE => {
            let dpi = APP.with_borrow(|a| a.dpi.max(96) as u32);
            if let Some(dy) = winrust_common::touch::vertical_pan_logical(hwnd, lp, dpi) {
                if dy != 0 {
                    scroll_list(hwnd, |pos, _| pos.saturating_add(dy));
                }
                0
            } else {
                DefWindowProcW(hwnd, msg, wp, lp)
            }
        }
        WM_LBUTTONUP => input::on_lbutton_up(hwnd, lp),
        WM_RBUTTONUP => input::on_rbutton_up(hwnd, lp),
        WM_CONTEXTMENU if lp == -1 => input::on_menu_key(hwnd),
        WM_TIMER => {
            match wp {
                TIMER_SEARCH_ANIM => {
                    // by elapsed time: 0.11 of the way per 16 ms (a first frame counts as one)
                    thread_local!(static LAST: std::cell::Cell<Option<std::time::Instant>> = const { std::cell::Cell::new(None) });
                    let ms = LAST.replace(Some(std::time::Instant::now())).map_or(16.0, |t| t.elapsed().as_secs_f32() * 1000.0);
                    let step = 0.11 * if ms > 50.0 { 1.0 } else { ms / 16.0 };
                    let keep = APP.with_borrow_mut(|a| {
                        let (next, keep) = step_search_anim(a.search_anim, a.search_focused, step);
                        a.search_anim = next;
                        keep
                    });
                    if !keep {
                        KillTimer(hwnd, TIMER_SEARCH_ANIM);
                    } else {
                        winrust_common::frames::next(hwnd, TIMER_SEARCH_ANIM);
                    }
                    InvalidateRect(hwnd, null(), 0);
                }
                TIMER_SEARCH_CARET => {
                    let focused = APP.with_borrow_mut(|a| {
                        if a.search_focused {
                            a.search_caret_on = !a.search_caret_on;
                            true
                        } else {
                            a.search_caret_on = false;
                            false
                        }
                    });
                    if !focused {
                        KillTimer(hwnd, TIMER_SEARCH_CARET);
                    }
                    InvalidateRect(hwnd, null(), 0);
                }
                _ => {}
            }
            0
        }
        WM_CHAR => input::on_char(hwnd, wp),
        WM_KEYDOWN | WM_SYSKEYDOWN => input::on_keydown(hwnd, msg, wp, lp),
        WM_KEYUP | WM_SYSKEYUP => input::on_keyup(hwnd, msg, wp, lp),
        WM_ACTIVATE if (wp & 0xFFFF) as u32 == WA_INACTIVE => {
            if APP.with_borrow(|a| a.recording.is_some()) {
                stop_recording();
                InvalidateRect(hwnd, null(), 0);
            }
            if APP.with_borrow(|a| a.search_focused) {
                set_search_focus(hwnd, false);
            }
            0
        }
        WM_DESTROY => {
            KillTimer(hwnd, TIMER_SEARCH_ANIM);
            KillTimer(hwnd, TIMER_SEARCH_CARET);
            stop_recording();
            destroy_fonts();
            PostQuitMessage(0);
            0
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}
