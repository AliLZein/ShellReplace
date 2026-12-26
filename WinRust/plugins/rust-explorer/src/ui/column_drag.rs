//! rust-explorer: dragging the column dividers of the details list, a step painted at once for the newest place of the pointer.
#![allow(unsafe_op_in_unsafe_fn)]
use super::*;
use winrust_common::backbuf::BackBuffer;

const MK_LBUTTON: usize = 0x0001;

/// A divider being dragged: its column, how far from the divider it was taken, the widths at the start.
#[derive(Clone, Copy)]
struct Drag { k: usize, grip: i32, from: [i32; 4] }

thread_local! {
    static DRAG: Cell<Option<Drag>> = const { Cell::new(None) };
    static HELD: Cell<bool> = const { Cell::new(false) }; // the header waits for the list
}

/// Width of the dragged column with the pointer at `x`: the divider stays as far from the pointer as it was taken.
fn target(d: &Drag, x: i32) -> i32 { x - d.grip - d.from[..d.k].iter().sum::<i32>() }

/// Moves the divider to the pointer and paints at once: the list first, which takes the longest, then the header, so that both
/// halves of a divider reach the screen in the same frame.
unsafe fn step(hdr: HWND, d: &Drag, x: i32) {
    let list = GetParent(hdr);
    resize_column(list, d.from, d.k, target(d, x));
    HELD.set(true); // the list has its header paint before its own rows
    RedrawWindow(list, ptr::null(), ptr::null_mut(), RDW_UPDATENOW | RDW_NOCHILDREN);
    HELD.set(false);
    InvalidateRect(hdr, ptr::null(), 0);
    UpdateWindow(hdr);
}

/// `x` of the newest pointer move that waits for the header, else `x`: a step takes longer than a fast mouse needs for the next move.
unsafe fn newest(hdr: HWND, mut x: i32) -> i32 {
    let mut msg: MSG = std::mem::zeroed();
    while PeekMessageW(&mut msg, hdr, WM_MOUSEMOVE, WM_MOUSEMOVE, PM_REMOVE) != 0 {
        if msg.message == WM_QUIT { PostQuitMessage(msg.wParam as i32); break; } // comes through every filter
        if msg.wParam & MK_LBUTTON == 0 { break; } // moved after the button was let go
        x = (msg.lParam & 0xFFFF) as i16 as i32;
    }
    x
}

/// Paints the header offscreen first: it clears itself and then draws its titles, which flickers while a divider moves.
unsafe fn paint(h: HWND) -> bool {
    thread_local!(static PICTURE: BackBuffer = const { BackBuffer::new() });
    let mut cr: RECT = std::mem::zeroed();
    GetClientRect(h, &mut cr);
    let mut ps: PAINTSTRUCT = std::mem::zeroed();
    let wdc = BeginPaint(h, &mut ps);
    let dc = PICTURE.with(|p| p.get(wdc, cr.right, cr.bottom));
    if !dc.is_null() {
        DefSubclassProc(h, WM_PRINTCLIENT, dc as usize, PRF_CLIENT as isize);
        PICTURE.with(|p| p.show(wdc, &cr));
    }
    EndPaint(h, &ps);
    if dc.is_null() { InvalidateRect(h, ptr::null(), 0); } // no memory: the header paints itself
    !dc.is_null()
}

/// The column dividers are dragged here, not by the header itself: the header's own drag draws a tracking line and
/// sets the widths too, which ghosts on fast moves. The header's own hit test (HDM_HITTEST) says what is a divider,
/// so no press on a divider, however close to it, falls through to the header; a drag moves the divider right of
/// column `k` through `resize_column`; the right edge of the last column does not move, so the columns always fill
/// the list.
pub(crate) unsafe extern "system" fn hdr_sub(h: HWND, m: u32, wp: WPARAM, lp: LPARAM, _id: usize, _data: usize) -> LRESULT {
    match m {
        WM_PAINT if HELD.get() => {
            ValidateRect(h, ptr::null());
            return 0;
        }
        WM_PAINT if paint(h) => return 0,
        WM_ERASEBKGND => return 1,
        WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
            let mut ht: HDHITTESTINFO = std::mem::zeroed();
            ht.pt = POINT { x: (lp & 0xFFFF) as i16 as i32, y: ((lp >> 16) & 0xFFFF) as i16 as i32 };
            SendMessageW(h, HDM_HITTEST, 0, &mut ht as *mut _ as isize);
            if ht.flags & HHT_ONDIVIDER != 0 {
                let list = GetParent(h);
                let k = ht.iItem;
                if m == WM_LBUTTONDOWN && (0..3).contains(&k) && columns_resizable(list) {
                    let (k, from, x) = (k as usize, widths_now(list), ht.pt.x);
                    DRAG.set(Some(Drag { k, grip: x - from[..=k].iter().sum::<i32>(), from }));
                    SetCapture(h);
                }
                return 0; // a divider: the header itself must not start a drag
            }
            if checks::press_all(GetParent(h), h, ht.pt) { return 0; } // the box over the list: no sorting
        }
        WM_MOUSEMOVE => {
            if let Some(d) = DRAG.get() {
                step(h, &d, newest(h, (lp & 0xFFFF) as i16 as i32));
                SetCursor(LoadCursorW(ptr::null_mut(), IDC_SIZEWE));
                return 0;
            }
        }
        WM_LBUTTONUP => {
            if DRAG.take().is_some() {
                ReleaseCapture();
                return 0;
            }
        }
        WM_CAPTURECHANGED => { DRAG.set(None); }
        WM_SETCURSOR if DRAG.get().is_some() => {
            SetCursor(LoadCursorW(ptr::null_mut(), IDC_SIZEWE));
            return 1;
        }
        _ => {}
    }
    DefSubclassProc(h, m, wp, lp)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_divider_keeps_its_distance_from_the_pointer() {
        let from = [400, 120, 80, 60];
        let d = Drag { k: 1, grip: -3, from };
        assert_eq!(target(&d, 517), 120, "taken 3 px left of the divider: nothing jumps on the press");
        assert_eq!(target(&d, 537), 140);
    }

    #[test]
    fn dragging_there_and_back_restores_the_widths() {
        let (from, min) = ([400, 120, 80, 60], [200, 100, 60, 50]);
        assert_eq!(resized(from, min, 0, 440), Some([440, 100, 60, 60]));
        assert_eq!(resized(from, min, 0, 400), None, "back where it began: the widths of the start");
    }

    #[test]
    fn only_what_moves_is_drawn_again() {
        let cur = [400, 120, 80, 60];
        assert_eq!(changed_from(cur, [380, 140, 80, 60], 60), Some(320), "the names left of their cut stay");
        assert_eq!(changed_from(cur, [440, 100, 60, 60], 60), Some(340));
        assert_eq!(changed_from(cur, [400, 100, 100, 60], 60), Some(400));
        assert_eq!(changed_from(cur, cur, 60), None);
    }

    #[test]
    fn a_minimum_that_grew_takes_its_room_from_the_name() {
        assert_eq!(grown([400, 120, 80, 60], [100, 60, 75]), [385, 120, 80, 75]);
        assert_eq!(grown([400, 120, 80, 60], [100, 60, 50]), [400, 120, 80, 60]);
    }
}
