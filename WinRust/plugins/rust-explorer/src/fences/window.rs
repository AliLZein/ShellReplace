use super::*;
use windows::Win32::System::Ole::RevokeDragDrop;

// ---------- the window ----------

pub(crate) unsafe extern "system" fn fence_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    unsafe {
    let i = GetWindowLongPtrW(h, GWLP_USERDATA) as usize;
    match m {
        // the popup menus are owner-drawn: their rows are measured and painted through the host window
        WM_DRAWITEM | WM_MEASUREITEM if menu::message(h, m, lp) => 1,
        // the rename box is a popup owned by the fence: its WM_CTLCOLOREDIT comes here, not to the edit's subclass
        WM_CTLCOLOREDIT => {
            let c = colors();
            let dc = wp as HDC;
            SetTextColor(dc, c.text);
            SetBkColor(dc, rename_bg(&c));
            EDIT_BRUSH.get() as LRESULT
        }
        // resizing goes through the system's own non-client hit test: the edges then answer regardless of what the
        // layered pixels hold there. lParam is in SCREEN coordinates, while the window size is in client pixels.
        // Only the outer grip resizes; the title bar stays client area for the fence's own move tracking (a drag
        // that ends over another fence merges into it), including the blank space after the tabs and "+".
        // Activation from a click or SetFocus may try to raise an owned popup above normal applications. A fence is a
        // wallpaper-level widget: clamp every z-order change back to the bottom of the non-bottommost windows.
        WM_WINDOWPOSCHANGING => {
            if lp != 0 {
                let pos = &mut *(lp as *mut WINDOWPOS);
                if pos.flags & SWP_NOZORDER == 0 { pos.hwndInsertAfter = HWND_BOTTOM; }
            }
            0
        }
        WM_NCHITTEST => {
            let screen = mouse_point(lp);
            let mut origin = POINT { x: 0, y: 0 };
            ClientToScreen(h, &mut origin);
            let mut rc = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            GetClientRect(h, &mut rc);
            fence_hit_test(screen, origin, rc.right - rc.left, rc.bottom - rc.top, sc(EDGE).max(6)) as LRESULT
        }
        WM_GETMINMAXINFO => {
            if lp != 0 {
                let mm = &mut *(lp as *mut MINMAXINFO);
                let sheets = FENCES.lock().map(|f| f.get(i).map(|f| f.sheets.len()).unwrap_or(1)).unwrap_or(1);
                mm.ptMinTrackSize.x = min_fence_width(sheets);
            }
            0
        }
        // the bar's colour or opacity changed: repaint at once (the broadcast reaches owned popups too)
        m if m == winrust_common::style::msg() => { winrust_common::style::reload(); InvalidateRect(h, ptr::null(), 0); 0 }
        // the system move/resize (WM_NCHITTEST's HTCAPTION / HT edges) has ended: keep the new place and size
        WM_EXITSIZEMOVE => {
            let mut rc = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            GetWindowRect(h, &mut rc);
            if let Ok(mut f) = FENCES.lock() { if let Some(f) = f.get_mut(i) { f.x = rc.left; f.y = rc.top; f.w = rc.right - rc.left; f.h = rc.bottom - rc.top; } }
            save();
            0
        }
        WM_RENAME_TAB => { open_tab_edit(h, wp); 0 }
        WM_PAINT => {
            // a layered window: the paint validates the region and draws the whole surface through UpdateLayeredWindow
            let mut ps: PAINTSTRUCT = std::mem::zeroed();
            let dc = BeginPaint(h, &mut ps);
            EndPaint(h, &ps);
            if !dc.is_null() { paint(h, i); }
            0
        }
        WM_LBUTTONDOWN => {
            SetFocus(h);
            lower_fence(h); // focus must not bring a fence over application windows
            let pt = mouse_point(lp);
            let mut rc = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            GetClientRect(h, &mut rc);
            // the live client size, not the saved one: the two drift apart while a drag is in progress
            let w = rc.right - rc.left;
            let n = FENCES.lock().ok().and_then(|f| f.get(i).and_then(|f| f.sheets.get(f.active)).map(|s| s.items.len())).unwrap_or(0);
            // the edges resize through WM_NCHITTEST (the system), so only the client area arrives here
            if pt.y < title_h() {
                clear_selections(); // pressing a tab, "+" or blank title-bar space cancels item highlights
                // a tab: switch the active sheet; the "+" at its right adds one. The lock is taken and dropped
                // before any repaint: paint re-enters and takes the same lock (a let-chain held it across the call)
                let mut left = sc(TITLE_INSET);
                let nsheets = FENCES.lock().map(|f| f.get(i).map(|f| f.sheets.len()).unwrap_or(0)).unwrap_or(0);
                let mut hit: Option<(usize, i32)> = None;
                for k in 0..nsheets { let start = left; let right = left + tab_width(k); if pt.x >= start && pt.x < right { hit = Some((k, start)); } left = right + sc(TAB_GAP); }
                if let Some((k, tab_left)) = hit {
                    trace(&format!("fence{i} down tab{k}"));
                    // commit an open rename before the active tab changes, else its deferred focus-loss commit would land on tab k
                    close_tab_edit(true);
                    let switched = FENCES.lock().ok().is_some_and(|mut f| f.get_mut(i).is_some_and(|f| {
                        let switched = f.active != k;
                        f.active = k;
                        f.sel.borrow_mut().clear();
                        switched
                    }));
                    if switched { save(); } // remember where each fence was left, beyond this session
                    InvalidateRect(h, ptr::null(), 0);
                    // a plain click switches here; moving past the drag threshold turns the press into a sheet drag
                    let mut sp = pt; ClientToScreen(h, &mut sp);
                    *SHEET_DRAG.lock().unwrap_or_else(|e| e.into_inner()) = Some(SheetDrag {
                        fence: i, from: k, start_x: sp.x, start_y: sp.y,
                        grab_x: pt.x - tab_left, grab_y: pt.y - sc(4), dragging: false, target: None,
                    });
                    SetCapture(h);
                    return 0;
                }
                if pt.x >= left && pt.x < left + sc(PLUS_W) {
                    trace("down plus");
                    let added = FENCES.lock().ok().and_then(|mut f| {
                        let f = f.get_mut(i)?;
                        if f.sheets.len() >= MAX_SHEETS { return None; }
                        let n = f.sheets.len() + 1;
                        f.sheets.push(Sheet::new(&default_sheet_title(n)));
                        f.active = f.sheets.len() - 1;
                        Some(())
                    });
                    if added.is_some() { fit_min_width(h, i); save(); InvalidateRect(h, ptr::null(), 0); }
                    return 0;
                }
                // the title bar: move the fence. The track stores SCREEN coordinates: the window moves under the
                // pointer during the drag, so client coordinates would shift with every step and the fence lagged
                let mut sp = pt; ClientToScreen(h, &mut sp);
                let mut origin = POINT { x: 0, y: 0 }; ClientToScreen(h, &mut origin);
                *TRACK.lock().unwrap_or_else(|e| e.into_inner()) = Some((h as isize, 0, sp.x, sp.y, origin.x, origin.y, 0));
                SetCapture(h);
                return 0;
            }
            let item_hit = FENCES.lock().ok().and_then(|f| f.get(i).and_then(|f| f.sheets.get(f.active)).and_then(|sh| item_at(pt, sh, w, n)));
            if let Some(k) = item_hit {
                trace(&format!("fence{i} down item{k}"));
                let ctrl = GetKeyState(windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_CONTROL as i32) < 0;
                let shift = GetKeyState(windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_SHIFT as i32) < 0;
                if let Some(mut d) = press_item(i, k, ctrl, shift) {
                    let mut sp = pt; ClientToScreen(h, &mut sp);
                    d.start_x = sp.x; d.start_y = sp.y;
                    *ITEM_DRAG.lock().unwrap_or_else(|e| e.into_inner()) = Some(d);
                    SetCapture(h);
                }
                InvalidateRect(h, ptr::null(), 0);
                return 0;
            }
            clear_selections(); // blank body of a fence: same as clicking its chrome
            // Holding the left button on blank space starts a rubber-band selection over the active sheet's items.
            let start = POINT { x: lp as i16 as i32, y: (lp >> 16) as i16 as i32 };
            *MARQUEE.lock().unwrap_or_else(|e| e.into_inner()) = Some(Marquee { fence: i, start, current: start });
            SetCapture(h);
            trace(&format!("fence{i} down background -> marquee start ({},{})", start.x, start.y));
            InvalidateRect(h, ptr::null(), 0);
            0
        }
        WM_LBUTTONDBLCLK => {
            let pt = POINT { x: lp as i16 as i32, y: (lp >> 16) as i16 as i32 };
            // a double click on a tab renames it (the press that made it a double click switched to that tab)
            if pt.y < title_h() { open_tab_edit(h, i); return 0; }
            let (w, n) = FENCES.lock().map(|f| f.get(i).map(|f| (f.w, f.sheets.get(f.active).map(|s| s.items.len()).unwrap_or(0)))).ok().flatten().unwrap_or((0, 0));
            let hit = FENCES.lock().ok().and_then(|f| f.get(i).and_then(|f| f.sheets.get(f.active)).and_then(|sh| item_at(pt, sh, w, n)));
            if let Some(k) = hit {
                let target = (|| {
                    let f = FENCES.lock().ok()?;
                    let f = f.get(i)?;
                    let s = f.sheets.get(f.active)?;
                    let name = s.items.get(k)?.clone();
                    let path = item_path(s, &name);
                    let is_dir = path.is_dir();
                    Some((path, is_dir))
                })();
                if let Some((path, is_dir)) = target { activate(h, path, is_dir); }
            }
            0
        }
        WM_RBUTTONUP => { context_menu(h, i, POINT { x: lp as i16 as i32, y: (lp >> 16) as i16 as i32 }); 0 }
        // a right click on the title bar or an edge (non-client after WM_NCHITTEST) opens the same menu
        WM_NCRBUTTONUP => {
            let mut pt = POINT { x: lp as i16 as i32, y: (lp >> 16) as i16 as i32 };
            ScreenToClient(h, &mut pt);
            context_menu(h, i, pt);
            0
        }
        WM_SETCURSOR => {
            let sheet_dragging = SHEET_DRAG.lock().map(|d| d.as_ref().is_some_and(|d| d.dragging)).unwrap_or(false);
            let item_dragging = ITEM_DRAG.lock().map(|d| d.as_ref().is_some_and(|d| d.dragging)).unwrap_or(false);
            if sheet_dragging || item_dragging { SetCursor(LoadCursorW(ptr::null_mut(), IDC_SIZEALL)); 1 } else { DefWindowProcW(h, m, wp, lp) }
        }
        WM_MOUSEMOVE => {
            if update_marquee_move(h, i, lp) { return 0; }
            if update_item_drag_move(h, i, lp) { return 0; }
            if update_sheet_drag_move(h, i, lp) { return 0; }
            // re-entrancy guard: SetWindowPos below can dispatch messages back into this proc while the track state
            // is away; the async position change keeps the sync SendMessage path out of the drag entirely
            if IN_MOVE.swap(true, Relaxed) { return 0; }
            let track = TRACK.lock().unwrap_or_else(|e| e.into_inner()).take();
            // only the move is tracked by hand (a drag that ends over another fence merges into it); the resize
            // is the system's (WM_NCHITTEST's HT edges), (x0,y0) = the pointer's screen point at press,
            // (w0,h0) = the window's screen origin then
            if let Some((hwnd, mode, x0, y0, w0, h0, _)) = track {
                let pt = POINT { x: lp as i16 as i32, y: (lp >> 16) as i16 as i32 };
                let mut sp = pt; ClientToScreen(h, &mut sp);
                let (nx, ny) = (w0 + (sp.x - x0), h0 + (sp.y - y0));
                trace(&format!("move mode{mode} -> ({nx},{ny})"));
                let _ = SetWindowPos(h, ptr::null_mut(), nx, ny, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_ASYNCWINDOWPOS);
                if let Ok(mut f) = FENCES.lock() { if let Some(f) = f.get_mut(i) { f.x = nx; f.y = ny; } }
                TRACK.lock().unwrap_or_else(|e| e.into_inner()).replace((hwnd, mode, x0, y0, w0, h0, 0));
                IN_MOVE.store(false, Relaxed);
                return 0;
            }
            IN_MOVE.store(false, Relaxed);
            0
        }
        WM_KEYDOWN => {
            let vk = wp as u16;
            let ctrl = GetKeyState(windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_CONTROL as i32) < 0;
            if vk == windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_RETURN {
                let selected = selection_indices(i);
                if !selected.is_empty() { open_items(h, i, &selected); return 0; }
            } else if vk == windows_sys::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE {
                clear_selections();
                return 0;
            } else if ctrl && vk == b'A' as u16 {
                select_all_items(i);
                return 0;
            }
            DefWindowProcW(h, m, wp, lp)
        }
        WM_NCLBUTTONDOWN | WM_NCRBUTTONDOWN => { clear_selections(); DefWindowProcW(h, m, wp, lp) }
        WM_LBUTTONUP | WM_CAPTURECHANGED => {
            trace(&format!("up/capturechanged msg={m}"));
            // ReleaseCapture() dispatches WM_CAPTURECHANGED synchronously back into this proc: both states are taken
            // and every lock dropped BEFORE releasing, so the re-entrant arm does not deadlock or finish twice.
            let marquee = MARQUEE.lock().unwrap_or_else(|e| e.into_inner()).take();
            if let Some(q) = marquee {
                if q.fence == i {
                    if m == WM_LBUTTONUP { ReleaseCapture(); }
                    return 0;
                }
            }
            let item_drag = ITEM_DRAG.lock().unwrap_or_else(|e| e.into_inner()).take();
            if let Some(d) = item_drag {
                if m == WM_LBUTTONUP {
                    if d.dragging {
                        let pt = mouse_point(lp);
                        let mut drop = pt; ClientToScreen(h, &mut drop);
                        // Over an unselected cell of this same fence: manually reposition the dragged selection.
                        // Over the dragged cells themselves: no-op. Outside all fences on the desktop: release.
                        if let Some(target) = item_reorder_target(i, pt, drop) { reorder_items_at(h, i, target); }
                        else { finish_item_drag(h, i, drop); }
                    } else if d.collapse_on_up {
                        if let Ok(mut fences) = FENCES.lock() {
                            if let Some(f) = fences.get_mut(i) { f.sel.borrow_mut().select_only(d.item); }
                        }
                        InvalidateRect(h, ptr::null(), 0);
                    }
                    ReleaseCapture();
                } else if d.dragging {
                    invalidate_fence(i);
                }
                return 0;
            }
            let sheet = SHEET_DRAG.lock().unwrap_or_else(|e| e.into_inner()).take();
            if let Some(d) = sheet {
                if let Some(SheetDrop::Fence { fence, .. }) = d.target { if fence != i { invalidate_fence(fence); } }
                if m == WM_LBUTTONUP {
                    if d.dragging {
                        let pt = POINT { x: lp as i16 as i32, y: (lp >> 16) as i16 as i32 };
                        let mut drop = pt;
                        ClientToScreen(h, &mut drop);
                        let destroyed = drop_dragged_sheet(h, i, d, drop);
                        if !destroyed { ReleaseCapture(); }
                    } else {
                        ReleaseCapture();
                    }
                } else if d.dragging {
                    invalidate_fence(i);
                }
                return 0;
            }
            let track = TRACK.lock().unwrap_or_else(|e| e.into_inner()).take();
            if m == WM_LBUTTONUP {
                if let Some((_, mode, _, _, wx, wy, _)) = track {
                    // a move that ends over another fence merges into it: the sheets go there, this fence goes away.
                    // An over-capacity merge is refused and already restored to (wx, wy); persist that original place.
                    match if mode == 0 { merge_if_over(h, i, (wx, wy)) } else { MergeAttempt::NoTarget } {
                        MergeAttempt::Merged => return 0,
                        MergeAttempt::Full => { save(); ReleaseCapture(); return 0; }
                        MergeAttempt::NoTarget => {}
                    }
                    save();
                    ReleaseCapture();
                }
            }
            0
        }
        WM_DESTROY => { trace("fence destroy"); let _ = RevokeDragDrop(windows::Win32::Foundation::HWND(h)); 0 }
        _ => DefWindowProcW(h, m, wp, lp),
    }
    }
}
