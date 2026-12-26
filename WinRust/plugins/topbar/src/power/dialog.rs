//! A modal Win32 dialog with native keyboard navigation and WinRust-painted buttons.
use super::*;
use windows_sys::Win32::UI::{
    Controls::{DRAWITEMSTRUCT, ODS_FOCUS, ODS_SELECTED},
    HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI, SetThreadDpiAwarenessContext},
};

const ACTION: i32 = 101;

/// A button of the dialog: what `ask_choice` returns for it, its text, and its fill and ink (None: a plain one).
pub(crate) struct Button {
    pub id: i32,
    pub label: &'static str,
    pub color: Option<(u32, u32)>,
}

struct Prompt<'a> {
    icon: (&'static str, u32), // the glyph and its colour
    brand: &'static str, // the small line over the text
    text: &'a str,
    buttons: &'a [Button], // the first one has the focus
    dpi: i32,
    work: RECT,
}

impl Prompt<'_> {
    fn px(&self, n: i32) -> i32 {
        (n * self.dpi + 48) / 96
    }

    unsafe fn label(&self, dc: HDC, title: &str, mut r: RECT, color: u32, font: (&str, i32, i32), flags: u32) -> i32 {
        let (face, size, weight) = font;
        let font = CreateFontW(-self.px(size), 0, 0, 0, weight, 0, 0, 0, 1, 0, 0, 5, 0, wide(face).as_ptr());
        let old = SelectObject(dc, font);
        SetBkMode(dc, TRANSPARENT as i32);
        SetTextColor(dc, color);
        let h = DrawTextW(dc, wide(title).as_ptr(), -1, &mut r, flags | DT_NOPREFIX);
        SelectObject(dc, old);
        DeleteObject(font);
        h
    }

    unsafe fn question(&self, dc: HDC, width: i32, measure: bool) -> i32 {
        let r = RECT { left: self.px(92), top: self.px(45), right: width - self.px(22), bottom: self.px(1000) };
        self.label(dc, self.text, r, pal().text, (ui_face(), 19, 600), DT_WORDBREAK | if measure { DT_CALCRECT } else { 0 })
    }

    unsafe fn init(&self, h: HWND) -> bool {
        let px = |n| self.px(n);
        let w = px(if self.buttons.len() > 2 { 460 } else { 396 }).min(self.work.right - self.work.left);
        let dc = GetDC(h);
        let title_h = self.question(dc, w, true);
        ReleaseDC(h, dc);
        let row = px(45) + title_h.max(px(32)) + px(23);
        let height = row + px(64);
        let x = self.work.left + (self.work.right - self.work.left - w) / 2;
        let y = self.work.top + (self.work.bottom - self.work.top - height) / 2;
        SetWindowTextW(h, wide(&format!("WinRust — {}", self.text.lines().next().unwrap_or_default())).as_ptr());
        if title_h == 0 || SetWindowPos(h, HWND_TOPMOST, x, y, w, height, SWP_NOACTIVATE) == 0 {
            return false;
        }
        let corner: i32 = if style().square() { 1 } else { 2 };
        if DwmSetWindowAttribute(h, 33, &corner as *const i32 as _, 4) != 0 && !style().square() {
            let region = CreateRoundRectRgn(0, 0, w + 1, height + 1, px(24), px(24));
            if SetWindowRgn(h, region, 1) == 0 {
                DeleteObject(region);
            }
        }
        let border = pal().line;
        DwmSetWindowAttribute(h, 34, &border as *const u32 as _, 4);
        let n = self.buttons.len() as i32;
        let bw = (w - px(40) - px(12) * (n - 1)) / n;
        for (i, button) in self.buttons.iter().enumerate() {
            let left = if i as i32 == n - 1 { w - px(20) - bw } else { px(20) + (bw + px(12)) * i as i32 };
            let b = CreateWindowExW(0, wide("BUTTON").as_ptr(), wide(button.label).as_ptr(),
                WS_TABSTOP | WS_CHILD | WS_VISIBLE | BS_OWNERDRAW as u32, left, row, bw, px(42),
                h, button.id as HMENU, GetModuleHandleW(null()), null());
            if b.is_null() {
                return false;
            }
        }
        SetFocus(GetDlgItem(h, self.buttons[0].id));
        SetForegroundWindow(h);
        true
    }

    unsafe fn header(&self, h: HWND) {
        let mut ps = zeroed();
        let dc = BeginPaint(h, &mut ps);
        let mut r = zeroed();
        GetClientRect(h, &mut r);
        fill(dc, r, pal().bg, 0);
        let px = |n| self.px(n);
        let badge = RECT { left: px(22), top: px(24), right: px(76), bottom: px(78) };
        let (glyph, tint) = self.icon;
        fill(dc, badge, mix(pal().bg, tint, 0.14), px(54));
        self.label(dc, glyph, badge, mix(tint, pal().text, 0.18),
            (i18n::style::icon_face(), 26, 400), DT_SINGLELINE | DT_VCENTER | DT_CENTER);
        let brand = RECT { left: px(92), top: px(22), right: r.right, bottom: px(42) };
        self.label(dc, self.brand, brand, pal().dim, (ui_face(), 13, 600), DT_SINGLELINE | DT_VCENTER);
        self.question(dc, r.right, false);
        EndPaint(h, &ps);
    }

    unsafe fn button(&self, d: &DRAWITEMSTRUCT) {
        let dc = d.hDC;
        let r = d.rcItem;
        let Some(button) = self.buttons.iter().find(|b| b.id as u32 == d.CtlID) else { return };
        let action = button.color.is_some();
        let (base, ink) = button.color.unwrap_or((card(), pal().text));
        let pressed = d.itemState & ODS_SELECTED != 0;
        let focused = d.itemState & ODS_FOCUS != 0;
        let inset = if focused { self.px(2) } else { 1 };
        let inner = RECT { left: inset, top: inset, right: r.right - inset, bottom: r.bottom - inset };
        fill(dc, r, pal().bg, 0);
        let focus = if action { pal().text } else { pal().accent };
        fill(dc, r, if focused { focus } else if action { base } else { pal().line }, self.px(18));
        fill(dc, inner, if pressed { mix(base, ink, 0.16) } else { base }, self.px(18) - 2 * inset);
        self.label(dc, button.label, inner, ink, (ui_face(), 14, 600), DT_SINGLELINE | DT_CENTER | DT_VCENTER);
    }
}

// The dialog manager can send IDOK for Enter even without an OK button: it means the focused button (0: none).
fn answer(id: i32, focused: i32) -> i32 {
    if id != IDOK { id } else if focused != 0 { focused } else { IDCANCEL }
}

unsafe extern "system" fn dialog_proc(h: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> isize {
    if msg == WM_INITDIALOG {
        SetWindowLongPtrW(h, GWLP_USERDATA, lp);
        if !(*(lp as *const Prompt)).init(h) {
            EndDialog(h, IDCANCEL as isize);
        }
        return 0; // init assigned focus explicitly
    }
    let Some(prompt) = (GetWindowLongPtrW(h, GWLP_USERDATA) as *const Prompt).as_ref() else { return 0 };
    match msg {
        WM_ERASEBKGND => return 1,
        WM_PAINT => prompt.header(h),
        WM_DRAWITEM if lp != 0 => prompt.button(&*(lp as *const DRAWITEMSTRUCT)),
        WM_CLOSE => { EndDialog(h, IDCANCEL as isize); }
        WM_COMMAND if wp >> 16 == 0 => {
            EndDialog(h, answer(wp as i32, GetDlgCtrlID(GetFocus())) as isize);
        }
        _ => return 0,
    }
    1
}

/// Asks `question` with Cancel focused and a `verb` button. True = the button was chosen.
pub(crate) unsafe fn confirm(icon: &'static str, question: String, verb: &'static str, danger: bool) -> bool {
    let buttons = [
        Button { id: IDCANCEL, label: power_cancel(), color: None },
        Button { id: ACTION, label: verb, color: Some(if danger { (rgb(196, 48, 58), rgb(255, 255, 255)) } else { (pal().accent, on_accent()) }) },
    ];
    let icon = (icon, if danger { BAD } else { pal().accent });
    ask_choice(BAR.load(Relaxed) as HWND, icon, "WinRust", &question, &buttons) == ACTION
}

/// Asks with this dialog on the screen of the pointer and waits: the id of the button, or IDCANCEL (Esc, or no dialog).
pub(crate) unsafe fn ask_choice(owner: HWND, icon: (&'static str, u32), brand: &'static str, text: &str, buttons: &[Button]) -> i32 {
    let ctx = SetThreadDpiAwarenessContext(-4isize as _);
    let mut point = zeroed();
    GetCursorPos(&mut point);
    let monitor = MonitorFromPoint(point, MONITOR_DEFAULTTONEAREST);
    let mut info: MONITORINFO = zeroed();
    info.cbSize = size_of::<MONITORINFO>() as u32;
    let (mut dx, mut dy) = (96, 96);
    GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dx, &mut dy);
    let id = if GetMonitorInfoW(monitor, &mut info) != 0 {
        let prompt = Prompt { icon, brand, text, buttons, dpi: dx as i32, work: info.rcWork };
        // DWORD-aligned empty DLGTEMPLATE, followed by zero menu, class and title words.
        // The modal call owns the message loop and returns before prompt leaves scope.
        let template = [WS_POPUP | WS_CLIPCHILDREN, WS_EX_TOPMOST | WS_EX_TOOLWINDOW, 0, 0, 0, 0];
        DialogBoxIndirectParamW(GetModuleHandleW(null()), template.as_ptr().cast(), owner,
            Some(dialog_proc), &prompt as *const Prompt as isize) as i32
    } else { IDCANCEL };
    SetThreadDpiAwarenessContext(ctx);
    id
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn enter_requires_explicit_action_focus() {
        assert_eq!(answer(IDOK, 0), IDCANCEL);
        assert_eq!(answer(IDOK, IDCANCEL), IDCANCEL);
        assert_eq!(answer(IDOK, ACTION), ACTION);
        assert_eq!(answer(ACTION, 0), ACTION);
        assert_eq!(answer(IDCANCEL, ACTION), IDCANCEL);
    }
}
