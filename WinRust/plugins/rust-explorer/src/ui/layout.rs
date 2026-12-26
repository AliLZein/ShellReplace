#![allow(unsafe_op_in_unsafe_fn)]
use super::*;
use std::path::Path;
use windows_sys::Win32::{UI::Input::KeyboardAndMouse::{GetFocus}};

// ---------- layout and hit testing ----------

pub(crate) struct Layout { pub(crate) tabs: Vec<RECT>, pub(crate) close: Vec<RECT>, pub(crate) plus: RECT, pub(crate) back: RECT, pub(crate) fwd: RECT, pub(crate) up: RECT, pub(crate) reload: RECT, pub(crate) new: RECT, pub(crate) pill: RECT, pub(crate) search: RECT, pub(crate) view: RECT, pub(crate) side: RECT, pub(crate) more: RECT, pub(crate) cmds: Vec<RECT> }

pub(crate) fn rc(l: i32, t: i32, r: i32, b: i32) -> RECT { RECT { left: l, top: t, right: r, bottom: b } }

/// Width of the New button: glyph, the translated label and the drop-down chevron at the window DPI.
pub(crate) fn new_button_w() -> i32 {
    NEW_W.with(|c| {
        if c.get() > 0 { return c.get(); }
        let text_w = unsafe {
            let dc = GetDC(ptr::null_mut());
            let f = font(13, 400, ui_face()) as HFONT;
            let old = SelectObject(dc, f);
            let label = w(new_label());
            let mut sz: SIZE = std::mem::zeroed();
            GetTextExtentPoint32W(dc, label.as_ptr(), label.len() as i32 - 1, &mut sz);
            SelectObject(dc, old);
            DeleteObject(f);
            ReleaseDC(ptr::null_mut(), dc);
            sz.cx
        };
        let width = (text_w + sc(54)).max(sc(74));
        c.set(width);
        width
    })
}

// Allow room for the full command strip and the breadcrumbs before sharing a row.
// Use only the client width so navigation and search never move the file list vertically.
fn separate_address(cw: i32) -> bool { cw < sc(1100) }

pub(crate) fn chrome_height(cw: i32) -> i32 {
    sc(CHROME_H) + if separate_address(cw) { sc(44) } else { 0 }
}

pub(crate) fn layout(cw: i32, n: usize) -> Layout {
    let (ty0, ty1) = (sc(8), sc(36));
    let tw = ((cw - sc(12) * 2 - sc(36)) / n.max(1) as i32 - sc(4)).clamp(sc(44), sc(220));
    let tabs: Vec<RECT> = (0..n as i32).map(|i| { let l = sc(12) + i * (tw + sc(4)); rc(l, ty0, l + tw, ty1) }).collect();
    // a tab too narrow for a name beside the cross has one only while it is the active one, as in browsers
    let active = ST.with(|s| s.try_borrow().map_or(0, |s| s.active));
    let close = tabs.iter().enumerate().map(|(i, t)| if tw < sc(72) && i != active { rc(0, 0, 0, 0) } else { rc(t.right - sc(26), (t.top + t.bottom) / 2 - sc(10), t.right - sc(6), (t.top + t.bottom) / 2 + sc(10)) }).collect();
    let px = tabs.last().map_or(sc(12), |t| t.right + sc(4));
    let plus = rc(px, ty0 + sc(2), px + sc(26), ty1 - sc(2));
    let (by0, by1, bs) = (sc(44), sc(80), sc(36));
    let gap = sc(4);
    let step = bs + gap;
    let pad = sc(12).min(((cw - bs) / 2).max(0));
    let slots = (cw - 2 * pad + gap) / step;
    let hidden = rc(0, 0, 0, 0);
    let mut left = pad;
    let mut take_left = |priority| {
        if slots < priority { return hidden; }
        let x = left;
        left += step;
        rc(x, by0, x + bs, by1)
    };
    let back = take_left(2);
    let fwd = take_left(5);
    let up = take_left(4);
    let reload = take_left(6);
    let mut right = cw - pad;
    let mut take_right = |priority| {
        if slots < priority { return hidden; }
        let x = right;
        right -= step;
        rc(x - bs, by0, x, by1)
    };
    let more = if slots == 0 { rc(0, by0, cw, by1) } else { take_right(1) };
    let side = take_right(8);
    let view = take_right(7);
    let search = take_right(3);
    let (can_new, drives) = ST.with(|s| s.try_borrow().map_or((false, false), |s| (can_create(&s.dir), this_pc(&s.dir))));
    let new_left = reload.right + sc(6);
    let new = if can_new && slots >= 9 {
        let room = search.left - new_left - sc(8);
        let width = if new_button_w() <= room { new_button_w() } else { bs };
        if width <= room { rc(new_left, by0, new_left + width, by1) } else { hidden }
    } else { hidden };
    // A separate address row frees the whole gap between navigation and Search.
    let start = new.right.max(left - gap) + sc(8);
    let reserve = if separate_address(cw) { 0 } else { sc(120) + sc(8) };
    let limit = search.left - sc(8) - reserve;
    let cmds: Vec<RECT> = if drives || slots < 8 { vec![] } else {
        (0..CMD_GLYPHS.len() as i32).map(|i| {
            let x = start + i * step;
            rc(x, by0, x + bs, by1)
        }).take_while(|r| r.right <= limit).collect()
    };
    let pill = if separate_address(cw) {
        let left = sc(12).min(cw / 2);
        rc(left, sc(CHROME_H), cw - left, chrome_height(cw) - sc(8))
    } else {
        rc(cmds.last().map_or(start, |r| r.right + sc(8)), by0, search.left - sc(8), by1)
    };
    Layout { tabs, close, plus, back, fwd, up, reload, new, pill, search, view, side, more, cmds }
}

pub(crate) fn inside(r: &RECT, x: i32, y: i32) -> bool { x >= r.left && x < r.right && y >= r.top && y < r.bottom }

/// The tab under (x, y), the chrome's client coordinates: files dragged over the tabs go there.
pub unsafe fn tab_at(chrome: HWND, x: i32, y: i32) -> Option<usize> {
    let mut r: RECT = std::mem::zeroed();
    GetClientRect(chrome, &mut r);
    let n = ST.with(|c| c.try_borrow().map_or(1, |s| s.tabs.len()));
    layout(r.right, n).tabs.iter().position(|t| inside(t, x, y))
}

/// The gap between the tabs (0..=len) nearest to client x: where a dragged tab lands.
pub(crate) fn tab_gap(tabs: &[RECT], x: i32) -> usize {
    tabs.iter().position(|t| x < (t.left + t.right) / 2).unwrap_or(tabs.len())
}

/// The other explorer window under the screen point `sp` (None: empty desktop, another app, or this same window).
pub(crate) unsafe fn other_explorer_at(sp: POINT, own: HWND) -> HWND {
    let hit = WindowFromPoint(sp);
    if hit.is_null() { return ptr::null_mut(); }
    let root = GetAncestor(hit, GA_ROOT);
    if root.is_null() || root == own { return ptr::null_mut(); }
    let mut cls = [0u16; 32];
    let n = GetClassNameW(root, cls.as_mut_ptr(), cls.len() as i32).max(0) as usize;
    if String::from_utf16_lossy(&cls[..n.min(cls.len())]) == "RustExplorer" { root } else { ptr::null_mut() }
}

/// Tells another explorer window that a dragged tab is over it at screen point `sp`; Some(slot) = it accepted the drop.
pub(crate) unsafe fn send_tab_hover(target: HWND, sp: POINT) -> Option<usize> {
    if target.is_null() { return None; }
    let mut res = 0usize;
    let ok = SendMessageTimeoutW(target, WM_TAB_DRAG, sp.x as isize as usize, sp.y as isize, SMTO_ABORTIFHUNG, 500, &mut res) != 0 && res > 0;
    ok.then(|| res - 1)
}

pub(crate) unsafe fn send_tab_leave(target: HWND) {
    if target.is_null() { return; }
    let mut res = 0usize;
    let _ = SendMessageTimeoutW(target, WM_TAB_DRAG_LEAVE, 0, 0, SMTO_ABORTIFHUNG, 300, &mut res);
}

/// Hands `dir` to the other window `target`, to become its tab at `slot`; true when it took it.
pub(crate) unsafe fn send_tab_move(target: HWND, slot: usize, dir: &Path) -> bool {
    use windows_sys::Win32::System::DataExchange::COPYDATASTRUCT;
    let text = format!("{slot}\0{}", dir.to_string_lossy());
    let wide: Vec<u16> = text.encode_utf16().collect();
    let c = COPYDATASTRUCT { dwData: TAB_MOVE_MAGIC, cbData: (wide.len() * 2) as u32, lpData: wide.as_ptr() as *mut _ };
    let mut res = 0usize;
    SendMessageTimeoutW(target, WM_COPYDATA, 0, &c as *const _ as isize, SMTO_ABORTIFHUNG, 3000, &mut res) != 0 && res == 1
}

/// Hover of a dragged tab from another explorer window: marks the gap in this window's tab bar (or the end when over the
/// list). Returns the insert slot, or None when the point is outside this window.
pub unsafe fn remote_tab_drag(h: HWND, sx: i32, sy: i32) -> Option<usize> {
    let (chrome, n) = ST.with_borrow(|st| (st.tab, st.tabs.len()));
    if chrome.is_null() { return None; }
    let mut wr: RECT = std::mem::zeroed();
    GetWindowRect(h, &mut wr);
    if sx < wr.left || sx >= wr.right || sy < wr.top || sy >= wr.bottom {
        clear_remote_tab_drag(h);
        return None;
    }
    let mut p = POINT { x: sx, y: sy };
    ScreenToClient(chrome, &mut p);
    let mut cr: RECT = std::mem::zeroed();
    GetClientRect(chrome, &mut cr);
    let slot = if p.y >= 0 && p.y < sc(40) { tab_gap(&layout(cr.right, n).tabs, p.x) } else { n };
    if REMOTE_HOVER.replace(Some(slot)) != Some(slot) { InvalidateRect(chrome, ptr::null(), 0); }
    Some(slot)
}

pub unsafe fn clear_remote_tab_drag(_h: HWND) {
    if REMOTE_HOVER.replace(None).is_some() {
        let chrome = ST.with_borrow(|st| st.tab);
        if !chrome.is_null() { InvalidateRect(chrome, ptr::null(), 0); }
    }
}

pub(crate) fn hit(l: &Layout, x: i32, y: i32) -> i32 {
    for (i, c) in l.close.iter().enumerate() { if inside(c, x, y) && l.tabs.len() > 1 { return CLOSE + i as i32; } }
    for (i, t) in l.tabs.iter().enumerate() { if inside(t, x, y) { return TAB + i as i32; } }
    for (k, r) in [(BACK, &l.back), (FWD, &l.fwd), (UP, &l.up), (RELOAD, &l.reload), (NEW, &l.new), (SEARCH, &l.search), (VIEW, &l.view), (SIDE, &l.side), (MORE, &l.more), (PLUS, &l.plus)] {
        if inside(r, x, y) { return k; }
    }
    for (i, r) in l.cmds.iter().enumerate() { if inside(r, x, y) { return CMD + i as i32; } }
    let sr = SCOPE_RECT.get();
    if (asking() || searching()) && sr.right > sr.left && inside(&sr, x, y) { return SCOPE; }
    NONE
}

/// Screen point under the New button: where its drop-down opens.
pub fn new_menu_anchor() -> Option<POINT> {
    let (chrome, n) = ST.with_borrow(|st| (st.tab, st.tabs.len()));
    if chrome.is_null() { return None; }
    unsafe {
        let mut wr: RECT = std::mem::zeroed();
        let mut cr: RECT = std::mem::zeroed();
        GetWindowRect(chrome, &mut wr);
        GetClientRect(chrome, &mut cr);
        let l = layout(cr.right, n);
        (l.new.right > l.new.left).then(|| POINT { x: wr.left + l.new.left, y: wr.bottom + sc(2) })
    }
}

/// Where the View button's menu opens.
pub fn view_menu_anchor() -> Option<POINT> {
    let (chrome, n) = ST.with_borrow(|st| (st.tab, st.tabs.len()));
    if chrome.is_null() { return None; }
    unsafe {
        let (mut wr, mut cr): (RECT, RECT) = (std::mem::zeroed(), std::mem::zeroed());
        GetWindowRect(chrome, &mut wr);
        GetClientRect(chrome, &mut cr);
        let v = layout(cr.right, n).view;
        (v.right > v.left).then(|| POINT { x: wr.left + v.left, y: wr.bottom + sc(2) })
    }
}

/// Puts the address box inside the pill.
pub fn place_edit(chrome: HWND) {
    unsafe {
        let Some((edit, dir)) = ST.with(|c| c.try_borrow().ok().map(|s| (s.edit, s.dir.clone()))) else { return };
        if edit.is_null() { return; }
        let mut r: RECT = std::mem::zeroed();
        GetClientRect(chrome, &mut r);
        let p = layout(r.right, 1).pill;
        let eh = sc(20);
        let right_pad = if asking() || searching() {
            scope_chip_metrics(chrome, &dir).map_or(sc(16), |(_, w)| w + sc(16))
        } else {
            sc(16)
        };
        MoveWindow(edit, p.left + sc(40), (p.top + p.bottom - eh) / 2, (p.right - p.left - sc(40) - right_pad).max(0), eh, 1);
        if GetFocus() != edit { ShowWindow(edit, SW_HIDE); } // the path parts are painted instead until the pill is clicked
    }
}
