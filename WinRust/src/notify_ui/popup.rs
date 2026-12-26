use super::toast::{label_not_now, label_update_now, launch_update, notify_body, notify_title};
use crate::*;

const NW: f32 = 368.0;
const NH: f32 = 128.0;

const ID_NOT_NOW: usize = 1;
const ID_UPDATE_NOW: usize = 2;
const TIMER_DISMISS: usize = 1;

struct NotifyData {
    version: String,
    scale: f32,
    hover: Option<usize>,
}

thread_local! {
    static ND: std::cell::RefCell<Option<NotifyData>> = const { std::cell::RefCell::new(None) };
}


// ---------- custom popup fallback (used when `topbar` is installed) ----------

fn spx(s: f32, v: f32) -> i32 {
    (v * s).round() as i32
}

fn btn_not_now() -> Box4 { [NW - 224.0, NH - 44.0, NW - 122.0, NH - 14.0] }
fn btn_update_now() -> Box4 { [NW - 114.0, NH - 44.0, NW - 14.0, NH - 14.0] }

fn hit(x: i32, y: i32, s: f32) -> Option<usize> {
    let lx = x as f32 / s;
    let ly = y as f32 / s;
    let inside = |b: Box4| lx >= b[0] && lx < b[2] && ly >= b[1] && ly < b[3];
    if inside(btn_not_now()) { Some(ID_NOT_NOW) }
    else if inside(btn_update_now()) { Some(ID_UPDATE_NOW) }
    else { None }
}

unsafe fn n_round_fill(g: *mut GpGraphics, b: Box4, rad: f32, s: f32, color: u32) {
    let (x, y, w, h) = (b[0] * s, b[1] * s, (b[2] - b[0]) * s, (b[3] - b[1]) * s);
    let d = (rad * 2.0 * s).min(h).min(w).max(0.01);
    let mut path = null_mut::<GpPath>();
    GdipCreatePath(FillModeAlternate, &mut path);
    GdipAddPathArc(path, x, y, d, d, 180.0, 90.0);
    GdipAddPathArc(path, x + w - d, y, d, d, 270.0, 90.0);
    GdipAddPathArc(path, x + w - d, y + h - d, d, d, 0.0, 90.0);
    GdipAddPathArc(path, x, y + h - d, d, d, 90.0, 90.0);
    GdipClosePathFigure(path);
    let mut br = null_mut::<GpSolidFill>();
    GdipCreateSolidFill(argb(color, 255), &mut br);
    GdipFillPath(g, br as *mut GpBrush, path);
    GdipDeleteBrush(br as *mut GpBrush);
    GdipDeletePath(path);
}

unsafe fn n_round_box(g: *mut GpGraphics, b: Box4, rad: f32, s: f32, fill: u32, line: u32) {
    if line != fill {
        n_round_fill(g, b, rad, s, line);
        let i = 1.0 / s;
        n_round_fill(g, [b[0] + i, b[1] + i, b[2] - i, b[3] - i], rad - i, s, fill);
    } else {
        n_round_fill(g, b, rad, s, fill);
    }
}

unsafe fn n_text(dc: HDC, text: &str, b: Box4, s: f32, size: f32, wt: i32, color: u32, flags: u32) {
    let f = CreateFontW(-spx(s, size), 0, 0, 0, wt, 0, 0, 0, 1, 0, 0, 5, 0, wide(winrust_common::style::sans_face()).as_ptr());
    let of = SelectObject(dc, f);
    SetTextColor(dc, color);
    SetBkMode(dc, TRANSPARENT as i32);
    let mut r = RECT { left: spx(s, b[0]), top: spx(s, b[1]), right: spx(s, b[2]), bottom: spx(s, b[3]) };
    DrawTextW(dc, wide(text).as_ptr(), -1, &mut r, flags | DT_NOPREFIX);
    SelectObject(dc, of);
    DeleteObject(f);
}

unsafe fn paint(hwnd: HWND) {
    let mut ps: PAINTSTRUCT = zeroed();
    let dc = BeginPaint(hwnd, &mut ps);
    let mut rc = RECT::default();
    GetClientRect(hwnd, &mut rc);
    let (cw, ch) = (rc.right, rc.bottom);
    if cw <= 0 || ch <= 0 {
        EndPaint(hwnd, &ps);
        return;
    }
    let mem = CreateCompatibleDC(dc);
    let bmp = CreateCompatibleBitmap(dc, cw, ch);
    let old = SelectObject(mem, bmp);
    let mut g = null_mut::<GpGraphics>();
    GdipCreateFromHDC(mem, &mut g);
    GdipSetSmoothingMode(g, SmoothingModeAntiAlias);

    let (ver, s, hover) = ND.with_borrow(|d| d.as_ref().map(|n| (n.version.clone(), n.scale, n.hover)).unwrap_or_default());

    let bg = CreateSolidBrush(rgb(26, 26, 26));
    FillRect(mem, &rc, bg);
    DeleteObject(bg);
    let brd = CreateSolidBrush(BORDER);
    FrameRect(mem, &rc, brd);
    DeleteObject(brd);
    let acc = CreateSolidBrush(ACCENT);
    FillRect(mem, &RECT { left: 0, top: 0, right: cw, bottom: spx(s, 3.0) }, acc);
    DeleteObject(acc);

    n_round_fill(g, [16.0, 20.0, 26.0, 30.0], 5.0, s, ACCENT);
    let title = notify_title(&ver);
    n_text(mem, &title, [34.0, 14.0, NW - 16.0, 38.0], s, 14.0, 600, TEXT, DT_LEFT | DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS);
    n_text(mem, notify_body(&ver), [16.0, 42.0, NW - 16.0, 74.0], s, 11.8, 400, DIM, DT_LEFT | DT_WORDBREAK);

    let nn = btn_not_now();
    let nn_bg = if hover == Some(ID_NOT_NOW) { lerp(PANEL, TEXT, 0.10) } else { PANEL };
    n_round_box(g, nn, 6.0, s, nn_bg, BORDER);
    n_text(mem, label_not_now(), nn, s, 12.0, 600, TEXT, DT_CENTER | DT_SINGLELINE | DT_VCENTER);

    let un = btn_update_now();
    let un_bg = if hover == Some(ID_UPDATE_NOW) { lerp(ACCENT, TEXT, 0.14) } else { ACCENT };
    n_round_box(g, un, 6.0, s, un_bg, un_bg);
    n_text(mem, label_update_now(&ver), un, s, 12.0, 600, rgb(18, 18, 18), DT_CENTER | DT_SINGLELINE | DT_VCENTER);

    GdipDeleteGraphics(g);
    BitBlt(dc, 0, 0, cw, ch, mem, 0, 0, SRCCOPY);
    SelectObject(mem, old);
    DeleteObject(bmp);
    DeleteDC(mem);
    EndPaint(hwnd, &ps);
}

unsafe extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_PAINT => { paint(hwnd); 0 }
        WM_TIMER => {
            if wp == TIMER_DISMISS {
                DestroyWindow(hwnd);
            }
            0
        }
        WM_MOUSEMOVE => {
            let (x, y) = ((lp & 0xFFFF) as i16 as i32, ((lp >> 16) & 0xFFFF) as i16 as i32);
            let changed = ND.with_borrow_mut(|d| {
                let Some(n) = d.as_mut() else { return false };
                let h = hit(x, y, n.scale);
                let ch = n.hover != h;
                n.hover = h;
                ch
            });
            if changed { InvalidateRect(hwnd, null(), 0); }
            0
        }
        WM_LBUTTONDOWN => {
            let (x, y) = ((lp & 0xFFFF) as i16 as i32, ((lp >> 16) & 0xFFFF) as i16 as i32);
            let action = ND.with_borrow(|d| {
                let n = d.as_ref()?;
                Some((hit(x, y, n.scale)?, n.version.clone()))
            });
            if let Some((id, ver)) = action {
                match id {
                    ID_NOT_NOW => { DestroyWindow(hwnd); }
                    ID_UPDATE_NOW => {
                        launch_update(&ver);
                        DestroyWindow(hwnd);
                    }
                    _ => {}
                }
            }
            0
        }
        WM_DESTROY => { PostQuitMessage(0); 0 }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

pub(super) fn show_custom_popup(version: &str) {
    let s = ui::scale();
    ND.set(Some(NotifyData { version: version.to_string(), scale: s, hover: None }));
    unsafe {
        let (mut token, mut input): (usize, GdiplusStartupInput) = (0, zeroed());
        input.GdiplusVersion = 1;
        GdiplusStartup(&mut token, &input, null_mut());
        let hi = GetModuleHandleW(null());
        let cls = wide("WinRustUpdateNotify");
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(wndproc), hInstance: hi, hCursor: LoadCursorW(null_mut(), IDC_ARROW), lpszClassName: cls.as_ptr(), ..zeroed() });

        let (w, h) = (spx(s, NW), spx(s, NH));
        let mut wa = RECT::default();
        SystemParametersInfoW(SPI_GETWORKAREA, 0, (&mut wa as *mut RECT).cast(), 0);
        let x = wa.right - w - spx(s, 14.0);
        let mut y = wa.bottom - h - spx(s, 14.0);
        // Keep the popup clear of a bottom-docked bar/taskbar (e.g. floating topbar) if it sits inside the work area.
        let tray = FindWindowW(wide("Shell_TrayWnd").as_ptr(), null());
        if !tray.is_null() && IsWindowVisible(tray) != 0 {
            let mut tr = RECT::default();
            if GetWindowRect(tray, &mut tr) != 0 && tr.top > wa.top + h && tr.top < y + h {
                y = tr.top - h - spx(s, 12.0);
            }
        }
        let ex = WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        let hwnd = CreateWindowExW(ex, cls.as_ptr(), wide("WinRust Update").as_ptr(), WS_POPUP | WS_VISIBLE, x, y, w, h, null_mut(), null_mut(), hi, null());
        let corner: i32 = 2; // DWMWCP_ROUND on Win11 (harmlessly ignored on Win10)
        DwmSetWindowAttribute(hwnd, 33, (&corner as *const i32).cast(), 4);
        SetTimer(hwnd, TIMER_DISMISS, 20_000, None);
        let mut m: MSG = zeroed();
        while winrust_common::msg::next(&mut m) {
            TranslateMessage(&m);
            DispatchMessageW(&m);
        }
    }
}
