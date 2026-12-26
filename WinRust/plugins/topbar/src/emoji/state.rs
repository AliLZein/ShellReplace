use super::*;
use super::input::wnd_proc;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::sync::Once;
use windows_sys::Win32::Graphics::Dwm::DwmSetWindowAttribute;
use windows_sys::Win32::Graphics::Gdi::{
    CLEARTYPE_QUALITY, ClientToScreen, CreateFontW, DEFAULT_CHARSET, DEFAULT_PITCH,
    FF_DONTCARE, GetMonitorInfoW, HFONT, MONITOR_DEFAULTTONEAREST, MONITORINFO,
    MonitorFromPoint, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS,
};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYEVENTF_KEYUP, KEYEVENTF_UNICODE, SendInput,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GUITHREADINFO, GetCursorPos, GetGUIThreadInfo, GetWindowThreadProcessId,
};

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Hit {
    Close,
    Grip,
    Mode(bool), // false = emoji, true = symbols
    Cat(u8),
    Pick(usize),
    Quick(usize),
    Search,
}

thread_local! {
    pub(super) static HW: Cell<HWND> = const { Cell::new(null_mut()) };
    pub(super) static TARGET: Cell<HWND> = const { Cell::new(null_mut()) };
    pub(super) static SYM_MODE: Cell<bool> = const { Cell::new(false) };
    pub(super) static CAT: Cell<u8> = const { Cell::new(1) };
    pub(super) static SEL: Cell<usize> = const { Cell::new(0) };
    pub(super) static SCROLL: Cell<usize> = const { Cell::new(0) };
    pub(super) static VISIBLE_ROWS: Cell<usize> = const { Cell::new(4) };
    pub(super) static HOVER: Cell<Option<Hit>> = const { Cell::new(None) };
    pub(super) static SEL_ALL: Cell<bool> = const { Cell::new(false) };
    pub(super) static QUERY: RefCell<String> = const { RefCell::new(String::new()) };
    pub(super) static MRU: RefCell<Vec<&'static str>> = RefCell::new(super::recent::load());
    pub(super) static HITS: RefCell<Vec<(RECT, Hit)>> = const { RefCell::new(Vec::new()) };
}

pub(super) fn push_mru(v: &mut Vec<&'static str>, ch: &'static str) {
    v.retain(|&x| x != ch);
    v.insert(0, ch);
    v.truncate(MRU_CAP);
}

#[cfg(test)]
pub(super) fn filter_items(sym_mode: bool, cat: u8, query: &str, mru: &[&'static str]) -> Vec<&'static str> {
    filter_localized(sym_mode, cat, query, mru, lang!() == winrust_common::Lang::ZhTw)
}

pub(super) fn filter_localized(sym_mode: bool, cat: u8, query: &str, mru: &[&'static str], tw: bool) -> Vec<&'static str> {
    let q = query.trim().to_ascii_lowercase();
    let pool = if sym_mode { SYMBOLS } else { EMOJIS };
    if !q.is_empty() {
        return pool
            .iter()
            .enumerate()
            .filter(|(i, e)| q.split_whitespace().all(|word| e.name.contains(word) || e.kw.contains(word) ||
                (tw && labels_tw(sym_mode).get(*i).is_some_and(|(_, name, kw)| name.contains(word) || kw.contains(word)))))
            .map(|(_, e)| e.ch)
            .collect();
    }
    if sym_mode {
        return SYMBOLS.iter().map(|e| e.ch).collect();
    }
    if cat == 0 {
        return mru.to_vec();
    }
    EMOJIS.iter().filter(|e| e.cat == cat).map(|e| e.ch).collect()
}

/// Where an arrow key puts the selection among `n` items, and the first row the grid must then show.
pub(super) fn arrow(key: u16, sel: usize, scroll: usize, visible: usize, n: usize) -> (usize, usize) {
    let sel = match key {
        VK_LEFT => sel.saturating_sub(1),
        VK_UP => sel.saturating_sub(COLS),
        VK_DOWN => (sel + COLS).min(n - 1),
        _ => (sel + 1).min(n - 1),
    };
    let row = sel / COLS;
    // the nearest first row that has the selection's row on screen: the wheel may have left it on either side
    (sel, scroll.clamp(row.saturating_sub(visible.saturating_sub(1)), row))
}

pub(super) fn utf16_inputs(s: &str) -> Vec<INPUT> {
    let mut out = Vec::new();
    for code in s.encode_utf16() {
        for flags in [KEYEVENTF_UNICODE, KEYEVENTF_UNICODE | KEYEVENTF_KEYUP] {
            let mut inp: INPUT = unsafe { zeroed() };
            inp.r#type = INPUT_KEYBOARD;
            inp.Anonymous = INPUT_0 {
                ki: KEYBDINPUT { wVk: 0, wScan: code, dwFlags: flags, time: 0, dwExtraInfo: 0 },
            };
            out.push(inp);
        }
    }
    out
}

pub(super) fn clamp_to_work(x: i32, y: i32, w: i32, h: i32, work: RECT) -> (i32, i32) {
    let min_x = work.left + 8;
    let max_x = (work.right - w - 8).max(min_x);
    let min_y = work.top + 8;
    let max_y = (work.bottom - h - 8).max(min_y);
    (x.clamp(min_x, max_x), y.clamp(min_y, max_y))
}

/// The caret of `target` (else the pointer) and its monitor.
unsafe fn anchor(target: HWND) -> (POINT, HMONITOR) {
    let mut pt = POINT { x: 0, y: 0 };
    let mut found = false;
    if !target.is_null() {
        let tid = GetWindowThreadProcessId(target, null_mut());
        let mut gui: GUITHREADINFO = zeroed();
        gui.cbSize = size_of::<GUITHREADINFO>() as u32;
        if tid != 0 && GetGUIThreadInfo(tid, &mut gui) != 0 && !gui.hwndFocus.is_null() {
            let rc = gui.rcCaret;
            if rc.right > rc.left || rc.bottom > rc.top {
                pt = POINT { x: rc.left, y: rc.bottom + sc(6) };
                if ClientToScreen(gui.hwndFocus, &mut pt) != 0 {
                    found = true;
                }
            }
        }
    }
    if !found {
        GetCursorPos(&mut pt);
        pt.y += sc(14);
    }
    (pt, MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST))
}

unsafe fn anchor_pos((pt, mon): (POINT, HMONITOR), w: i32, h: i32) -> (i32, i32) {
    let mut mi: MONITORINFO = zeroed();
    mi.cbSize = size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(mon, &mut mi) != 0 {
        clamp_to_work(pt.x, pt.y, w, h, mi.rcWork)
    } else {
        (pt.x.max(8), pt.y.max(8))
    }
}

pub(super) unsafe fn make_font(px: i32, face: &str, weight: i32) -> HFONT {
    let f = wide(face);
    CreateFontW(
        -px, 0, 0, 0, weight, 0, 0, 0,
        DEFAULT_CHARSET as u32, OUT_DEFAULT_PRECIS as u32, CLIP_DEFAULT_PRECIS as u32,
        CLEARTYPE_QUALITY as u32, (DEFAULT_PITCH | FF_DONTCARE) as u32, f.as_ptr(),
    )
}

pub unsafe fn close_picker() {
    super::keys::OPEN_HW.store(0, Ordering::SeqCst);
    let hw = HW.get();
    if !hw.is_null() {
        KillTimer(hw, super::input::CLOSE_TIMER);
        ShowWindow(hw, SW_HIDE);
    }
}

pub(super) unsafe fn pick_char(ch: &'static str) {
    let target = TARGET.get();
    if target.is_null() || IsWindow(target) == 0 || GetForegroundWindow() != target {
        return;
    }
    let inputs = utf16_inputs(ch);
    if inputs.is_empty() || SendInput(inputs.len() as u32, inputs.as_ptr(), size_of::<INPUT>() as i32) == 0 {
        return;
    }
    if !SYM_MODE.get() && (CAT.get() != 0 || QUERY.with_borrow(|q| !q.is_empty())) {
        MRU.with_borrow_mut(|v| { push_mru(v, ch); super::recent::save(v); });
        let hw = HW.get();
        if !hw.is_null() { InvalidateRect(hw, null(), 0); }
    }
}

pub(super) fn entry_name(sym_mode: bool, ch: &str) -> &'static str {
    if lang!() == winrust_common::Lang::ZhTw {
        return labels_tw(sym_mode).iter().find(|e| e.0 == ch).map(|e| e.1).unwrap_or("");
    }
    let pool = if sym_mode { SYMBOLS } else { EMOJIS };
    pool.iter().find(|e| e.ch == ch).map(|e| e.name).unwrap_or("")
}

// Paint and input handlers share the last result without holding a borrow across Win32 calls.
struct ItemCache {
    sym_mode: bool,
    cat: u8,
    query: String,
    tw: bool,
    items: Rc<[&'static str]>,
}

fn cached_items(sym_mode: bool, cat: u8, query: &str, mru: &[&'static str], tw: bool) -> Rc<[&'static str]> {
    thread_local! {
        static CACHE: RefCell<Option<ItemCache>> = const { RefCell::new(None) };
    }
    let query = query.trim();
    let recent = !sym_mode && cat == 0 && query.is_empty();
    CACHE.with_borrow_mut(|cache| {
        if let Some(last) = cache.as_ref() {
            if last.sym_mode == sym_mode && last.cat == cat && last.tw == tw
                && last.query.eq_ignore_ascii_case(query) && (!recent || last.items.as_ref() == mru)
            {
                return Rc::clone(&last.items);
            }
        }
        let items: Rc<[_]> = filter_localized(sym_mode, cat, query, mru, tw).into_iter().filter(|ch| sym_mode || super::font::has(ch)).collect();
        *cache = Some(ItemCache { sym_mode, cat, query: query.to_owned(), tw, items: Rc::clone(&items) });
        items
    })
}

pub(super) fn current_items() -> Rc<[&'static str]> {
    let tw = lang!() == winrust_common::Lang::ZhTw;
    QUERY.with_borrow(|q| MRU.with_borrow(|mru| cached_items(SYM_MODE.get(), CAT.get(), q, mru, tw)))
}

pub(super) unsafe fn draw_color_emojis(mem: HDC, rc: &RECT, draws: &[(&str, RECT, bool, u32)]) -> bool {
    let px_grid = sc(20);
    let px_tab = sc(14);
    let batch: Vec<(&str, RECT, i32, u32)> = draws
        .iter()
        .map(|&(ch, r, is_tab, col)| (ch, r, if is_tab { px_tab } else { px_grid }, col))
        .collect();
    winrust_common::dwrite::draw_text_batch(
        mem,
        *rc,
        "Segoe UI Emoji",
        400,
        DT_CENTER | DT_VCENTER | DT_SINGLELINE | DT_NOPREFIX,
        &batch,
    )
}

/// Win+. / Win+;: opens the emoji picker near the active caret (or cursor), toggling closed if already open.
pub unsafe fn show() {
    static REG: Once = Once::new();
    let cls = wide("topbar_emoji");
    REG.call_once(|| {
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wnd_proc),
            hInstance: GetModuleHandleW(null()),
            lpszClassName: cls.as_ptr(),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            ..zeroed()
        };
        RegisterClassW(&wc);
    });

    let mut hw = HW.get();
    if !hw.is_null() && IsWindowVisible(hw) != 0 {
        close_picker();
        return;
    }

    let target = GetForegroundWindow();
    TARGET.set(target);
    SEL.set(0);
    SCROLL.set(0);
    HOVER.set(None);
    SEL_ALL.set(false);
    QUERY.with_borrow_mut(|q| q.clear());

    let anchor = anchor(target);
    let (mut dpi, mut dy) = (96, 96);
    windows_sys::Win32::UI::HiDpi::GetDpiForMonitor(anchor.1, 0, &mut dpi, &mut dy); // 0: MDT_EFFECTIVE_DPI
    super::input::PICKER_SCALE.set(dpi as f32 / 96.0);
    let (w, h) = super::input::at_scale(|| (sc(W_DP), sc(H_DP)));
    if hw.is_null() {
        hw = CreateWindowExW(
            WS_EX_TOOLWINDOW | WS_EX_TOPMOST | WS_EX_NOACTIVATE,
            cls.as_ptr(),
            null(),
            WS_POPUP,
            0, 0, w, h,
            null_mut(), null_mut(), GetModuleHandleW(null()), null(),
        );
        if hw.is_null() {
            return;
        }
        HW.set(hw);
        let corner: i32 = 2; // DWMWCP_ROUND
        DwmSetWindowAttribute(hw, 33, &corner as *const i32 as _, 4);
    }

    let (x, y) = anchor_pos(anchor, w, h);
    SetWindowPos(hw, HWND_TOPMOST, x, y, w, h, SWP_SHOWWINDOW | SWP_NOACTIVATE);
    super::keys::OPEN_HW.store(hw as isize, Ordering::SeqCst);
    super::input::sync_mouse_state();
    SetTimer(hw, super::input::CLOSE_TIMER, super::input::CLOSE_POLL_MS, None);
    InvalidateRect(hw, null(), 0);
}

#[cfg(test)]
mod cache_tests {
    use super::*;

    #[test]
    fn reuses_equivalent_searches_and_refreshes_changed_inputs() {
        let first = cached_items(false, 1, " Crab ", &[], false);
        assert!(Rc::ptr_eq(&first, &cached_items(false, 1, "crab", &[], false)));
        assert!(cached_items(false, 1, "螃蟹", &[], false).is_empty());
        assert!(cached_items(false, 1, "螃蟹", &[], true).contains(&"🦀"));
        assert!(first.contains(&"🦀"));

        for (sym, cat, mru) in [
            (false, 1, &["🔥", "👍"]), (false, 0, &["🔥", "👍"]),
            (false, 0, &["👍", "🔥"]), (true, 0, &["👍", "🔥"]),
        ] {
            let all = filter_items(sym, cat, "", mru);
            assert_eq!(cached_items(sym, cat, "", mru, false).to_vec(), all.into_iter().filter(|ch| sym || crate::emoji::font::has(ch)).collect::<Vec<_>>());
        }
    }
}
