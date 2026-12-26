use super::*;
use super::layout::{clear_selection, hit_at};
use super::paint::{copy_selection, dragged_width, paint, select_all};
use super::snapshot::{btn_rect, inside, snapshot};
use crate::ui::sc;
use crate::wm::WM_PREVIEW;
#[cfg(test)]
use super::snapshot::location_of;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{TME_LEAVE, TRACKMOUSEEVENT, TrackMouseEvent, VK_A, VK_CONTROL, VK_ESCAPE};

/// Ends a drag: stops the clock, lays the pane out at the final width under the pointer and saves it.
unsafe fn finish_drag(h: HWND, start_x: i32, start_w: i32) {
    KillTimer(h, TIMER_DRAG);
    ui::timer_precise(false);
    let mut pt: POINT = std::mem::zeroed();
    GetCursorPos(&mut pt);
    let dip = dragged_width(h, start_w, start_x, pt.x);
    PENDING.set(None);
    if W_CUR.replace(dip) != dip { ui::relayout_pane(h); }
    save_w();
    InvalidateRect(h, ptr::null(), 0);
}

pub(crate) unsafe extern "system" fn proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let (x, y) = ((lp & 0xFFFF) as i16 as i32, ((lp >> 16) & 0xFFFF) as i16 as i32);
    match m {
        WM_PAINT => { paint(h); 0 }
        WM_ERASEBKGND => 1,
        WM_SIZE => { InvalidateRect(h, ptr::null(), 0); 0 }
        WM_TIMER if wp == TIMER_DRAG => {
            if let Some(dip) = PENDING.take() {
                if W_CUR.get() != dip { W_CUR.set(dip); ui::relayout_pane(h); }
            }
            if DRAG.get().is_some() { winrust_common::frames::next(h, TIMER_DRAG); }
            0
        }
        WM_TIMER if wp == 4 => { InvalidateRect(h, ptr::null(), 0); 0 }
        WM_MOUSEWHEEL => {
            let delta = ((wp >> 16) & 0xFFFF) as i16 as i32;
            let max = MAX_SCROLL.get();
            if max > 0 && delta != 0 {
                let cur = SCROLL.get();
                let next = (cur - delta * sc(36) / 120).clamp(0, max);
                if next != cur {
                    SCROLL.set(next);
                    InvalidateRect(h, ptr::null(), 0);
                }
            }
            0
        }
        // the preview worker finished: keep it when its (path, px) is still the one on screen
        WM_PREVIEW => {
            let res = PREVIEW_DONE.lock().ok().and_then(|mut d| d.take());
            if let Some(res) = res {
                if res.seq == PREVIEW_GEN.load(Ord::Relaxed) {
                    let old = PREVIEW.with_borrow_mut(|p| p.replace(res));
                    if let Some(old) = old { drop_bitmap(old.bmp); }
                    InvalidateRect(h, ptr::null(), 0);
                } else {
                    drop_bitmap(res.bmp);
                }
            }
            0
        }
        WM_MOUSEMOVE => {
            if let Some((start_x, start_w)) = DRAG.get() {
                let mut pt: POINT = std::mem::zeroed();
                GetCursorPos(&mut pt);
                let dip = dragged_width(h, start_w, start_x, pt.x);
                // only remember the width: the 8 ms timer lays out and repaints the list and the pane together, so a flood of
                // pointer messages cannot starve the paint of the pane on the right
                if W_CUR.get() != dip { PENDING.set(Some(dip)); }
                return 0;
            }
            let mut cr: RECT = std::mem::zeroed();
            GetClientRect(h, &mut cr);
            if SEL_DRAG.get() {
                if let Some((off, _)) = hit_at(h, cr, x, y, false) {
                    let changed = SELECTION.with_borrow_mut(|s| match s.as_mut() {
                        Some(s) if s.focus != off => { s.focus = off; true }
                        _ => false,
                    });
                    if changed { InvalidateRect(h, ptr::null(), 0); }
                }
                return 0;
            }
            let over = inside(&btn_rect(cr), x, y);
            let grip = on_grip(&cr, x);
            TEXT_HOT.set(hit_at(h, cr, x, y, true).is_some());
            let mut tme = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
            TrackMouseEvent(&mut tme);
            if HOVER.replace(over) != over || GRIP_HOT.replace(grip) != grip { InvalidateRect(h, ptr::null(), 0); }
            0
        }
        WM_MOUSELEAVE => {
            TEXT_HOT.set(false);
            if HOVER.replace(false) | GRIP_HOT.replace(false) { InvalidateRect(h, ptr::null(), 0); }
            0
        }
        WM_SETCURSOR => {
            if (lp & 0xFFFF) as u32 == HTCLIENT {
                let mut pt: POINT = std::mem::zeroed();
                GetCursorPos(&mut pt);
                ScreenToClient(h, &mut pt);
                let mut cr: RECT = std::mem::zeroed();
                GetClientRect(h, &mut cr);
                if DRAG.get().is_some() || on_grip(&cr, pt.x) {
                    SetCursor(LoadCursorW(ptr::null_mut(), IDC_SIZEWE));
                    return 1;
                }
                if SEL_DRAG.get() || TEXT_HOT.get() {
                    SetCursor(LoadCursorW(ptr::null_mut(), IDC_IBEAM));
                    return 1;
                }
            }
            DefWindowProcW(h, m, wp, lp)
        }
        WM_LBUTTONDOWN => {
            let mut cr: RECT = std::mem::zeroed();
            GetClientRect(h, &mut cr);
            if on_grip(&cr, x) {
                let mut pt: POINT = std::mem::zeroed();
                GetCursorPos(&mut pt);
                DRAG.set(Some((pt.x, cr.right)));
                PENDING.set(None);
                ui::timer_precise(true);
                winrust_common::frames::next(h, TIMER_DRAG);
                SetCapture(h);
                SetCursor(LoadCursorW(ptr::null_mut(), IDC_SIZEWE));
                InvalidateRect(h, ptr::null(), 0);
            } else if inside(&btn_rect(cr), x, y) {
                let info = snapshot();
                if info.can_props {
                    ui::press(PROP_KEY);
                    InvalidateRect(h, ptr::null(), 0);
                    UpdateWindow(h);
                    properties(&info.path);
                }
            } else {
                SetFocus(h);
                if let Some((off, text)) = hit_at(h, cr, x, y, true) {
                    SELECTION.with_borrow_mut(|s| *s = Some(Selection { anchor: off, focus: off, text }));
                    SEL_DRAG.set(true);
                    SetCapture(h);
                    InvalidateRect(h, ptr::null(), 0);
                } else if clear_selection() {
                    InvalidateRect(h, ptr::null(), 0);
                }
            }
            0
        }
        WM_LBUTTONUP => {
            if let Some((start_x, start_w)) = DRAG.take() {
                ReleaseCapture();
                finish_drag(h, start_x, start_w);
            }
            if SEL_DRAG.take() {
                ReleaseCapture();
                let mut cr: RECT = std::mem::zeroed();
                GetClientRect(h, &mut cr);
                if let Some((off, _)) = hit_at(h, cr, x, y, false) {
                    SELECTION.with_borrow_mut(|s| { if let Some(s) = s.as_mut() { s.focus = off; } });
                }
                let empty = SELECTION.with_borrow(|s| s.as_ref().is_none_or(|s| s.anchor == s.focus));
                if empty { SELECTION.with_borrow_mut(|s| *s = None); }
                InvalidateRect(h, ptr::null(), 0);
            }
            0
        }
        // the capture went elsewhere (Alt+Tab, a popup): the drag ends at the last width
        WM_CAPTURECHANGED => {
            if let Some((start_x, start_w)) = DRAG.take() {
                finish_drag(h, start_x, start_w);
            }
            if SEL_DRAG.take() {
                let empty = SELECTION.with_borrow(|s| s.as_ref().is_none_or(|s| s.anchor == s.focus));
                if empty { SELECTION.with_borrow_mut(|s| *s = None); }
                InvalidateRect(h, ptr::null(), 0);
            }
            0
        }
        WM_KEYDOWN => {
            let ctrl = GetKeyState(VK_CONTROL as i32) < 0;
            let vk = wp as u16;
            if ctrl && vk == VK_A {
                if select_all(h) { InvalidateRect(h, ptr::null(), 0); }
                return 0;
            }
            if ctrl && vk == 0x43 /* C */ {
                if copy_selection(h) { return 0; }
            }
            if vk == VK_ESCAPE {
                if clear_selection() { InvalidateRect(h, ptr::null(), 0); }
                return 0;
            }
            DefWindowProcW(h, m, wp, lp)
        }
        WM_COPY => { copy_selection(h); 0 }
        WM_DESTROY => {
            if DRAG.take().is_some() {
                KillTimer(h, TIMER_DRAG);
                ui::timer_precise(false);
            }
            SEL_DRAG.set(false);
            TEXT_HOT.set(false);
            SELECTION.with_borrow_mut(|s| *s = None);
            SCROLL.set(0);
            MAX_SCROLL.set(0);
            CONTENT_KEY.with_borrow_mut(|k| *k = None);
            PENDING.set(None);
            PREVIEW_GEN.fetch_add(1, Ord::Relaxed); // a decode still on its way is stale now
            PREVIEW_ASKED.with_borrow_mut(|a| *a = None);
            if let Some(old) = PREVIEW.with_borrow_mut(|p| p.take()) { drop_bitmap(old.bmp); }
            if let Ok(mut d) = PREVIEW_DONE.lock() { if let Some(old) = d.take() { drop_bitmap(old.bmp); } }
            ICON.with_borrow_mut(|c| { if let Some((_, _, old)) = c.take() { if old != 0 { DeleteObject(old as HGDIOBJ); } } });
            0
        }
        _ => DefWindowProcW(h, m, wp, lp),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    #[test]
    fn pane_width_never_squeezes_the_list_below_its_minimum() {
        assert_eq!(fit_width(900, 300, 220, 220), 300); // room for the full pane
        assert_eq!(fit_width(600, 300, 220, 220), 300);
        assert_eq!(fit_width(500, 300, 220, 220), 280); // shrinks to leave the list 220
        assert_eq!(fit_width(440, 300, 220, 220), 220); // narrowest pane
        assert_eq!(fit_width(439, 300, 220, 220), 0); // no room for both: hidden
    }

    #[test]
    fn dragged_width_stays_between_the_limits_and_leaves_the_list_its_minimum() {
        assert_eq!(clamp_pane_px(300, 1200, 220, 480, 220), 300); // within limits
        assert_eq!(clamp_pane_px(50, 1200, 220, 480, 220), 220); // never below the minimum
        assert_eq!(clamp_pane_px(900, 1200, 220, 480, 220), 480); // never above the maximum
        assert_eq!(clamp_pane_px(480, 650, 220, 480, 220), 430); // the file list keeps 220
        assert_eq!(clamp_pane_px(300, 440, 220, 480, 220), 220); // narrowest pane
        assert_eq!(clamp_pane_px(300, 430, 220, 480, 220), 220); // no room: still the minimum, fit_width hides it
    }

    #[test]
    fn location_is_the_parent_folder_or_this_pc() {
        assert_eq!(location_of(Path::new(r"C:\Users\me\notes.txt")), r"C:\Users\me");
        assert_eq!(location_of(Path::new(r"C:\Windows")), r"C:\");
        assert_eq!(location_of(Path::new(r"C:\")), "Этот компьютер"); // unit tests read Russian
    }

    #[test]
    fn icons_and_pictures_are_the_ones_with_their_own_image() {
        assert!(is_picture(Path::new("photo.JPG")) && is_picture(Path::new("a.png")) && is_picture(Path::new("app.ico")));
        assert!(!is_picture(Path::new("notes.txt")) && !is_picture(Path::new("folder")));
    }

    #[test]
    fn icon_resolution_is_the_largest_entry() {
        // ICONDIR (type 1, 2 entries): 16x16, then 0x0 stored for 256x256
        let mut d = vec![0u8, 0, 1, 0, 2, 0];
        d.extend([16, 16, 0, 0, 1, 0, 32, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        d.extend([0, 0, 0, 0, 1, 0, 32, 0, 0, 0, 0, 0, 0, 0, 0, 0]);
        assert_eq!(ico_dims(&d), Some((256, 256)));
        assert_eq!(ico_dims(&d[..22]), Some((16, 16))); // only the first entry is there
        assert_eq!(ico_dims(&d[..10]), None); // header cut before its first entry
        assert_eq!(ico_dims(&[0, 0, 2, 0, 1, 0]), None); // not an icon
    }

    #[test]
    fn properties_button_keeps_a_fixed_width() {
        let wide = btn_rect(RECT { left: 0, top: 0, right: sc(400), bottom: sc(600) });
        let narrow = btn_rect(RECT { left: 0, top: 0, right: sc(220), bottom: sc(600) });
        assert_eq!((wide.right - wide.left, narrow.right - narrow.left), (sc(BTN_W_DIP), sc(BTN_W_DIP)));
    }
}
