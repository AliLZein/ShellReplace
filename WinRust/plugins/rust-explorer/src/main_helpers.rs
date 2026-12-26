#![allow(unsafe_op_in_unsafe_fn)]
use super::*;

/// Named shell locations arrive as `::{GUID}` or `shell:...`, not file-system paths.
pub(crate) fn namespace_target() -> Option<String> {
    winrust_common::launch::args().skip(1).find_map(|a| {
        let t = a.trim_matches('"').rsplit(',').next().unwrap_or("").to_string(); // `/e,::{...}`
        let l = t.to_lowercase();
        (l.starts_with("::{") || l.starts_with("shell:")).then_some(t)
    })
}

/// `--bin`, or the Recycle Bin's own address (`::{645FF040-...}`, `shell:RecycleBinFolder`) from Start, search or a shortcut.
pub(crate) fn bin_wanted() -> bool {
    winrust_common::launch::args().any(|a| a == "--bin") || namespace_target().is_some_and(|t| { let l = t.to_lowercase(); l.contains("645ff040-5081-101b-9f08-00aa002f954e") || l.ends_with("recyclebinfolder") })
}

pub(crate) fn focus_is_text_input(root: HWND) -> bool {
    unsafe {
        let focus = windows_sys::Win32::UI::Input::KeyboardAndMouse::GetFocus();
        if focus.is_null() || (focus != root && IsChild(root, focus) == 0) { return false; }
        let mut class = [0u16; 64];
        let n = GetClassNameW(focus, class.as_mut_ptr(), class.len() as i32).max(0) as usize;
        let cls = String::from_utf16_lossy(&class[..n.min(class.len())]).to_ascii_lowercase();
        cls == "edit" || cls.starts_with("richedit") || cls == "scintilla"
    }
}

/// The window over its whole monitor without caption and border; again = back where it was.
pub(crate) unsafe fn toggle_fullscreen(h: HWND) { unsafe {
    thread_local! { static WAS: std::cell::Cell<Option<WINDOWPLACEMENT>> = const { std::cell::Cell::new(None) }; }
    let style = GetWindowLongW(h, GWL_STYLE) as u32;
    if style & WS_OVERLAPPEDWINDOW != 0 {
        let mut place: WINDOWPLACEMENT = std::mem::zeroed();
        place.length = size_of::<WINDOWPLACEMENT>() as u32;
        let mut mi: windows_sys::Win32::Graphics::Gdi::MONITORINFO = std::mem::zeroed();
        mi.cbSize = size_of_val(&mi) as u32;
        use windows_sys::Win32::Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MonitorFromWindow};
        if GetWindowPlacement(h, &mut place) == 0 || GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut mi) == 0 {
            return;
        }
        WAS.set(Some(place));
        SetWindowLongW(h, GWL_STYLE, (style & !WS_OVERLAPPEDWINDOW) as i32);
        let r = mi.rcMonitor;
        SetWindowPos(h, HWND_TOP, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOOWNERZORDER | SWP_FRAMECHANGED);
    } else if let Some(place) = WAS.take() {
        SetWindowLongW(h, GWL_STYLE, (style | WS_OVERLAPPEDWINDOW) as i32);
        SetWindowPlacement(h, &place);
        SetWindowPos(h, ptr::null_mut(), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOOWNERZORDER | SWP_FRAMECHANGED);
    }
}}

/// The mouse wheel over the folder area (items, empty space and margins). With Ctrl: bigger or smaller, as in Explorer.
/// Without it: empty space in the list reports itself transparent, so there and in the left margin Windows gives the wheel
/// to the window behind the list, which passes it on (#1779). True when the message is done with.
pub(crate) unsafe fn folder_wheel(msg: &MSG) -> bool { unsafe {
    let list = ST.with_borrow(|st| st.list);
    if msg.wParam & 0x0008 != 0 { // 8 = MK_CONTROL
        if msg.hwnd != list && !ui::over_list_area(list, msg.lParam) { return false; }
        zoom(GetAncestor(msg.hwnd, GA_ROOT), (msg.wParam >> 16) as u16 as i16 as i32);
    } else {
        if desk() || msg.hwnd != GetParent(list) || !ui::over_list_area(list, msg.lParam) { return false; }
        SendMessageW(list, WM_MOUSEWHEEL, msg.wParam, msg.lParam);
    }
    true
}}
