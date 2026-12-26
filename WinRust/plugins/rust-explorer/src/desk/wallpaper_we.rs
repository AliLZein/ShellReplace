//! Wallpaper Engine (Windows 10) anchor pair, adopted wallpaper host and the stand-in DefView wndproc;
//! used by `wallpaper.rs`.

use crate::*;
use std::cell::Cell;
use windows_sys::Win32::Graphics::Gdi::{
    AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BLENDFUNCTION, BITMAPINFO, BITMAPINFOHEADER, CreateCompatibleDC, CreateDIBSection,
    DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, ReleaseDC, SelectObject,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetLayeredWindowAttributes, ULW_ALPHA, UpdateLayeredWindow};

thread_local! {
    /// Top-level anchor pair for Wallpaper Engine on Windows 10: a `WorkerW` holding a `SHELLDLL_DefView`
    /// child (`w_host`), immediately followed down the top-level Z order by another tall `WorkerW` (`w_wall`).
    /// WE's Win10 attach callback checks `FindWindowExW(NULL, w_host, "WorkerW")` and rejects any `w_wall`
    /// shorter than 257px, so nothing (e.g. ShellAppRuntime's 37px `WorkerW`s) may sit between them.
    static WPE_HOST: Cell<isize> = const { Cell::new(0) };
    static WPE_WALL: Cell<isize> = const { Cell::new(0) };
    pub(super) static WPE_ADOPTED: Cell<isize> = const { Cell::new(0) }; // the wallpaper host reparented under rs-desktop
    static WPE_PAINTED_RECT: Cell<Option<(i32, i32, i32, i32)>> = const { Cell::new(None) };
}

const WS_EX_NOACTIVATE_U: u32 = 0x0800_0000;
const WS_EX_TRANSPARENT_U: u32 = 0x0000_0020;
const MIN_WPE_W: i32 = 64;
const MIN_WPE_H: i32 = 300;

/// Give an anchor a ULW surface made of pure alpha-0 pixels (not just LWA_ALPHA constant alpha). WE's attach code and
/// window style churn can clear SetLayeredWindowAttributes flags, which turns a plain layered window into an opaque black
/// sheet; a ULW alpha-0 surface stays invisible unless someone replaces the ULW surface itself.
unsafe fn paint_wpe_transparent(hwnd: HWND) -> bool {
    if hwnd.is_null() || IsWindow(hwnd) == 0 { return false; }
    let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
    if ex & WS_EX_LAYERED == 0 {
        SetWindowLongW(hwnd, GWL_EXSTYLE, (ex | WS_EX_LAYERED) as i32);
        SetWindowPos(hwnd, ptr::null_mut(), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
    }
    let mut r: RECT = std::mem::zeroed();
    GetWindowRect(hwnd, &mut r);
    let w = (r.right - r.left).max(MIN_WPE_W);
    let h = (r.bottom - r.top).max(MIN_WPE_H);
    let scr = GetDC(ptr::null_mut());
    let dc = CreateCompatibleDC(scr);
    let mut bits: *mut core::ffi::c_void = ptr::null_mut();
    let mut bi: BITMAPINFO = std::mem::zeroed();
    bi.bmiHeader.biSize = std::mem::size_of::<BITMAPINFOHEADER>() as u32;
    bi.bmiHeader.biWidth = w;
    bi.bmiHeader.biHeight = -h; // top-down
    bi.bmiHeader.biPlanes = 1;
    bi.bmiHeader.biBitCount = 32;
    bi.bmiHeader.biCompression = BI_RGB;
    let bmp = CreateDIBSection(dc, &bi, DIB_RGB_COLORS, &mut bits, ptr::null_mut(), 0);
    let mut ok = false;
    if !bmp.is_null() {
        if !bits.is_null() { ptr::write_bytes(bits as *mut u8, 0, (w as usize) * (h as usize) * 4); }
        let old = SelectObject(dc, bmp as _);
        let dst = POINT { x: r.left, y: r.top };
        let sz = windows_sys::Win32::Foundation::SIZE { cx: w, cy: h };
        let src = POINT { x: 0, y: 0 };
        let bf = BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, BlendFlags: 0, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8 };
        ok = UpdateLayeredWindow(hwnd, scr, &dst, &sz, dc, &src, 0, &bf, ULW_ALPHA) != 0;
        SelectObject(dc, old);
        DeleteObject(bmp as _);
    }
    DeleteDC(dc);
    ReleaseDC(ptr::null_mut(), scr);
    ok
}

/// True when an anchor lost its ULW alpha-0 surface (WS_EX_LAYERED cleared, switched to LWA_ALPHA, moved, or resized).
unsafe fn needs_wpe_transparent(hwnd: HWND) -> bool {
    if hwnd.is_null() || IsWindow(hwnd) == 0 { return false; }
    let ex = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
    if ex & WS_EX_LAYERED == 0 { return true; }
    // GetLayeredWindowAttributes succeeds only when SetLayeredWindowAttributes was used instead of ULW.
    if GetLayeredWindowAttributes(hwnd, ptr::null_mut(), ptr::null_mut(), ptr::null_mut()) != 0 { return true; }
    let mut r: RECT = std::mem::zeroed();
    GetWindowRect(hwnd, &mut r);
    let cur = (r.left, r.top, (r.right - r.left).max(MIN_WPE_W), (r.bottom - r.top).max(MIN_WPE_H));
    WPE_PAINTED_RECT.get() != Some(cur)
}

/// Anchor pair is WS_VISIBLE (so WE's visibility checks and GetWindowRect pass) yet alpha-0 layered +
/// WS_EX_TRANSPARENT: 100% see-through and click-through on screen until w_wall is folded into rs-desktop.
unsafe fn place_wpe_pair_bottom(host: HWND, wall: HWND) {
    let (vx, vy, vw, vh) = virt();
    let (w, h) = (vw.max(MIN_WPE_W), vh.max(MIN_WPE_H));
    SetWindowPos(host, HWND_BOTTOM, vx, vy, vw, h, SWP_NOACTIVATE);
    SetWindowPos(wall, HWND_BOTTOM, vx, vy, vw, h, SWP_NOACTIVATE);
    if paint_wpe_transparent(host) && paint_wpe_transparent(wall) {
        WPE_PAINTED_RECT.set(Some((vx, vy, w, h)));
    } else {
        WPE_PAINTED_RECT.set(None);
    }
    // ULW resets the window rect to psize at dst; re-assert bottom Z order (host then wall -> wall directly below host).
    SetWindowPos(host, HWND_BOTTOM, vx, vy, vw, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
    SetWindowPos(wall, HWND_BOTTOM, vx, vy, vw, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
}

unsafe fn create_wpe_pair() {
    let inst = GetModuleHandleW(ptr::null());
    let ex = WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE_U | WS_EX_TRANSPARENT_U | WS_EX_LAYERED;
    let host = CreateWindowExW(ex, w("WorkerW").as_ptr(), w("rs-wpe-host").as_ptr(),
        WS_POPUP | WS_VISIBLE, 0, 0, 64, 64, ptr::null_mut(), ptr::null_mut(), inst, ptr::null());
    if host.is_null() { return; }
    let wall = CreateWindowExW(ex, w("WorkerW").as_ptr(), w("rs-wpe-wall").as_ptr(),
        WS_POPUP | WS_VISIBLE, 0, 0, 64, 64, ptr::null_mut(), ptr::null_mut(), inst, ptr::null());
    if wall.is_null() { DestroyWindow(host); return; }
    CreateWindowExW(0, w("SHELLDLL_DefView").as_ptr(), ptr::null(), WS_CHILD, 0, 0, 64, 64, host, 0 as _, inst, ptr::null());
    SetLayeredWindowAttributes(host, 0, 0, LWA_ALPHA);
    SetLayeredWindowAttributes(wall, 0, 0, LWA_ALPHA);
    place_wpe_pair_bottom(host, wall);
    WPE_HOST.set(host as isize);
    WPE_WALL.set(wall as isize);
}

/// Once WE's wallpaper lives inside rs-desktop, the top-level rs-wpe-host anchor is an empty stand-in. Keep it hidden so
/// it can never drift above rs-desktop and paint a black sheet over both the wallpaper and the icons.
pub(super) unsafe fn hide_wpe_host() {
    let host = WPE_HOST.get() as HWND;
    if !host.is_null() && IsWindow(host) != 0 && IsWindowVisible(host) != 0 {
        ShowWindow(host, SW_HIDE);
    }
}

pub(super) unsafe fn ensure_wpe_pair() {
    let host = WPE_HOST.get() as HWND;
    let wall = WPE_WALL.get() as HWND;
    if !wall.is_null() && IsWindow(wall) != 0 {
        if !GetParent(wall).is_null() {
            // w_wall was already folded into rs-desktop: never create a second pair over it just because WE briefly
            // hid its child window (e.g. while switching wallpapers). Keep the empty top-level host hidden.
            hide_wpe_host();
            return;
        }
        if !host.is_null() && IsWindow(host) != 0 {
            if GetWindow(host, GW_HWNDNEXT) != wall {
                place_wpe_pair_bottom(host, wall);
                return;
            }
            // Only re-upload the ULW alpha-0 surface if style/LWA/size actually drifted instead of churning DIBs every 2s.
            if needs_wpe_transparent(host) || needs_wpe_transparent(wall) {
                place_wpe_pair_bottom(host, wall);
            }
            return;
        }
        DestroyWindow(wall); // orphaned top-level wall without a valid host
        WPE_WALL.set(0);
    }
    create_wpe_pair();
}

unsafe fn has_wpe_content(wall: HWND) -> bool {
    if wall.is_null() || IsWindow(wall) == 0 { return false; }
    if !GetPropW(wall, w("WallpaperEngineParent").as_ptr()).is_null() { return true; }
    let mut c = GetWindow(wall, GW_CHILD);
    while !c.is_null() {
        if IsWindowVisible(c) != 0 { return true; }
        c = GetWindow(c, GW_HWNDNEXT);
    }
    false
}

/// Once WE has mounted a wallpaper into `w_wall`, move `w_wall` into `rs-desktop` just below the icon
/// list and above the static wallpaper `WorkerW`. `check_live` keeps the icon list ARGB-transparent so
/// the stack is: WE wallpaper (bottom) -> icons -> topbar, never covered by rs-desktop's static picture.
pub(super) unsafe fn adopt_wpe_wall(h: HWND, list: HWND) {
    let wall = WPE_WALL.get() as HWND;
    if wall.is_null() || IsWindow(wall) == 0 || !GetParent(wall).is_null() { return; }
    if !has_wpe_content(wall) { return; }
    if SetParent(wall, h).is_null() { return; }
    let style = GetWindowLongW(wall, GWL_STYLE) as u32;
    SetWindowLongW(wall, GWL_STYLE, ((style | WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS) & !(WS_POPUP | WS_CAPTION)) as i32);
    // make the folded-in wallpaper host opaque again so WE's renderer shows at full strength above the static picture
    let ex = GetWindowLongW(wall, GWL_EXSTYLE) as u32;
    SetWindowLongW(wall, GWL_EXSTYLE, (ex & !(WS_EX_LAYERED | WS_EX_TRANSPARENT_U)) as i32);
    SetWindowPos(wall, ptr::null_mut(), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE | SWP_FRAMECHANGED);
    WPE_ADOPTED.set(wall as isize);
    hide_wpe_host(); // the top-level anchor host is now an empty stand-in: remove it from the screen entirely
    layout_wpe_wall(h, list);
}

pub(super) unsafe fn layout_wpe_wall(h: HWND, list: HWND) {
    let wall = WPE_ADOPTED.get() as HWND;
    if wall.is_null() || IsWindow(wall) == 0 || GetParent(wall) != h { return; }
    let mut r: RECT = std::mem::zeroed();
    GetClientRect(h, &mut r);
    let (cw, ch) = (r.right, r.bottom);
    if IsWindowVisible(wall) == 0 { ShowWindow(wall, SW_SHOWNOACTIVATE); }
    // directly below the icon list (above the static WorkerW which sits at HWND_BOTTOM)
    if !list.is_null() && GetWindow(list, GW_HWNDNEXT) != wall {
        SetWindowPos(wall, list, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    }
    let mut wr: RECT = std::mem::zeroed();
    GetWindowRect(wall, &mut wr);
    let mut tl = POINT { x: wr.left, y: wr.top };
    ScreenToClient(h, &mut tl);
    if tl.x != 0 || tl.y != 0 || (wr.right - wr.left) != cw || (wr.bottom - wr.top) != ch {
        SetWindowPos(wall, ptr::null_mut(), 0, 0, cw, ch, SWP_NOZORDER | SWP_NOACTIVATE);
    }
    // WE's wallpaper renderer child (WPEVideoWallpaper / WPEDesktopCEFWindow ...) fills its host
    GetWindowRect(wall, &mut wr);
    let prefix: Vec<u16> = "WPE".encode_utf16().collect();
    let mut c = GetWindow(wall, GW_CHILD);
    while !c.is_null() {
        let mut cls = [0u16; 32];
        let n = GetClassNameW(c, cls.as_mut_ptr(), 32) as usize;
        if IsWindowVisible(c) != 0 && cls[..n].starts_with(&prefix) {
            let mut cr: RECT = std::mem::zeroed();
            GetWindowRect(c, &mut cr);
            if (cr.right - cr.left) != cw || (cr.bottom - cr.top) != ch || cr.left != wr.left || cr.top != wr.top {
                SetWindowPos(c, ptr::null_mut(), 0, 0, cw, ch, SWP_NOZORDER | SWP_NOACTIVATE);
            }
        }
        c = GetWindow(c, GW_HWNDNEXT);
    }
}

/// WndProc of the stand-in SHELLDLL_DefView child under `rs-desktop`. It exists only to catch mouse input over a live
/// wallpaper when our icon list is hidden, and to be findable by apps that look for a DefView under Progman. Plain
/// DefWindowProc drops WM_CONTEXTMENU (sent to DefView itself, never to Progman), which made right-clicking the desktop
/// over Wallpaper Engine do nothing (#1306). Forward menu requests to the real desktop window so desk::context_menu runs.
pub unsafe extern "system" fn defview_proc(h: HWND, m: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match m {
        WM_ERASEBKGND => return 1,
        WM_SETCURSOR => {
            if (lp & 0xffff) as u32 == HTCLIENT {
                SetCursor(LoadCursorW(ptr::null_mut(), IDC_ARROW));
                return 1;
            }
        }
        WM_CONTEXTMENU => {
            let parent = GetParent(h);
            if !parent.is_null() {
                PostMessageW(parent, WM_CONTEXTMENU, h as WPARAM, lp);
            }
            return 0;
        }
        _ => {}
    }
    DefWindowProcW(h, m, wp, lp)
}
