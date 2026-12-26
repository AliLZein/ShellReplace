//! A menu in the bar's colours: square, with a dot before what is on and a second menu behind a row, like the one of View Bar
//! Spotify beside the lyrics. Also the list that a choice in the settings window opens.
use crate::bar::{self, Area};
use crate::draw::{Canvas, Font, Mask};
use std::cell::RefCell;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromPoint};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::w;
use winrust_common::{fg, msg, style};

// logical pixels
const EDGE: i32 = 5; // around the rows
const ROW: i32 = 28;
const LINE: i32 = 9; // a line between two rows
const DOT: i32 = 6;
const TEXT: i32 = 27; // from the left edge to the text
const AFTER: i32 = 21; // from the text to the right edge
const ARROW: i32 = 16; // more of that in a menu with others behind it
const FONT: i32 = 12;
const OVER: i32 = 3; // the second menu lies over the first one

#[derive(Default)]
pub struct Row {
    pub text: String, // empty: a line
    pub id: usize, // what `ask` gives back, not 0
    pub on: bool,
    pub dim: bool,
    pub sub: Vec<Row>,
}

struct Pane {
    hwnd: HWND,
    rows: Vec<Row>,
    masks: Vec<Mask>,
    at: (i32, i32),
    size: (i32, i32),
    hot: Option<usize>,
    open: Option<usize>, // the row with the second menu
}

struct Menu {
    panes: [Pane; 2],
    dpi: i32,
    screen: Area,
    pressed: bool, // a button went down on the menu: only then its release counts
    picked: usize,
    closed: bool,
}

thread_local!(static MENU: RefCell<Option<Menu>> = const { RefCell::new(None) });

fn menu<R: Default>(f: impl FnOnce(&mut Menu) -> R) -> R {
    MENU.with(|m| m.try_borrow_mut().ok().and_then(|mut m| m.as_mut().map(f)).unwrap_or_default())
}

/// Whether `ask` still runs. A click elsewhere has closed the menu by the time the window below hears of it.
pub fn is_here() -> bool {
    MENU.with(|m| m.try_borrow().map_or(true, |m| m.is_some()))
}

fn high(r: &Row) -> i32 {
    if r.text.is_empty() { LINE } else { ROW }
}

/// The row at this height (logical, from the top of the menu). None: a line, or the edge.
fn row_at(rows: &[Row], y: i32) -> Option<usize> {
    let mut top = EDGE;
    rows.iter().position(|r| {
        let here = (top..top + high(r)).contains(&y);
        top += high(r);
        here
    }).filter(|&i| !rows[i].text.is_empty())
}

/// Where a key goes from here: to the next of `n` that `fits` in this direction, and from the last one on to the other end.
pub fn step(n: usize, from: Option<usize>, down: bool, fits: impl Fn(usize) -> bool) -> Option<usize> {
    let first = from.unwrap_or(if down { n.wrapping_sub(1) } else { 0 });
    (1..=n).map(|k| if down { (first + k) % n } else { (first + n - k) % n }).find(|&i| fits(i))
}

/// Where a menu of this size goes: above what it belongs to, or below it if so asked, on the other side without room there.
fn beside(of: Area, (w, h): (i32, i32), below: bool, screen: Area) -> (i32, i32) {
    let (up, down) = (of.y - h, of.y + of.h);
    let y = if if below { down + h <= screen.y + screen.h || up < screen.y } else { up < screen.y } { down } else { up };
    (of.x.min(screen.x + screen.w - w).max(screen.x), y.min(screen.y + screen.h - h).max(screen.y))
}

impl Pane {
    fn new(active: bool) -> Pane {
        let ex = WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_TOPMOST | if active { 0 } else { WS_EX_NOACTIVATE };
        let hwnd = unsafe { CreateWindowExW(ex, w!("rusty-lyrics-menu"), null(), WS_POPUP, 0, 0, 1, 1, null_mut(), null_mut(), GetModuleHandleW(null()), null()) };
        Pane { hwnd, rows: vec![], masks: vec![], at: (0, 0), size: (0, 0), hot: None, open: None }
    }

    fn step(&self, down: bool) -> Option<usize> {
        step(self.rows.len(), self.hot, down, |i| !self.rows[i].text.is_empty())
    }

    fn fill(&mut self, rows: Vec<Row>, dpi: i32, wide: i32) {
        let px = |v: i32| v * dpi / 96;
        let font = Font { face: style::ui_face(), px: px(FONT), weight: 400 };
        self.masks = rows.iter().map(|r| Mask::line(&r.text, &font, px(500), px(ROW))).collect();
        let more = if rows.iter().any(|r| !r.sub.is_empty()) { ARROW } else { 0 };
        let text = self.masks.iter().map(|m| m.w).max().unwrap_or(0);
        self.size = ((text + px(TEXT + AFTER + more)).max(wide), px(rows.iter().map(high).sum::<i32>() + 2 * EDGE));
        (self.rows, self.hot, self.open) = (rows, None, None);
    }

    fn picture(&self, dpi: i32) -> Option<Canvas> {
        let px = |v: i32| v * dpi / 96;
        let (w, h) = self.size;
        let mut c = Canvas::new(w, h)?;
        let p = style::pal();
        c.frame(Area { x: 0, y: 0, w, h }, 0, p.line, p.bg, 1.0);
        let mut top = EDGE;
        for (i, (r, text)) in self.rows.iter().zip(&self.masks).enumerate() {
            let y = px(top);
            top += high(r);
            if r.text.is_empty() {
                c.round(Area { x: px(EDGE + 4), y: y + px(LINE / 2), w: w - 2 * px(EDGE + 4), h: 1 }, 0.0, p.line, 1.0);
                continue;
            }
            if self.hot == Some(i) || self.open == Some(i) { c.round(Area { x: px(EDGE), y, w: w - 2 * px(EDGE), h: px(ROW) }, 0.0, p.hover, 1.0); }
            if r.on { c.round(Area { x: px(13), y: y + px((ROW - DOT) / 2), w: px(DOT), h: px(DOT) }, px(DOT) as f32 / 2.0, p.accent, 1.0); }
            c.put(text, px(TEXT) as f32, y as f32, p.text, |_, _| if r.dim { 0.7 } else { 1.0 });
            if !r.sub.is_empty() {
                let arrow = Mask::line("\u{E76C}", &Font { face: style::icon_face(), px: px(9), weight: 400 }, px(ROW), px(ROW));
                c.put(&arrow, (w - px(EDGE + 10) - arrow.w) as f32, y as f32, p.dim, |_, _| 1.0);
            }
        }
        Some(c)
    }

    fn draw(&self, dpi: i32) {
        if let Some(c) = self.picture(dpi) { c.show(self.hwnd, self.at.0, self.at.1, 1.0); }
    }

    fn show(&mut self, at: (i32, i32), dpi: i32) {
        self.at = at;
        self.draw(dpi);
        unsafe { SetWindowPos(self.hwnd, HWND_TOPMOST, 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW) };
    }
}

impl Menu {
    /// The mouse or a key goes to this row of the first or the second menu.
    fn go(&mut self, pane: usize, hot: Option<usize>) {
        if self.panes[pane].hot == hot { return; }
        self.panes[pane].hot = hot;
        if let (0, Some(i)) = (pane, hot) && self.panes[0].open != hot { self.open(i); }
        self.panes[pane].draw(self.dpi);
    }

    /// Opens what is behind this row, and closes what was open.
    fn open(&mut self, i: usize) {
        let [first, second] = &mut self.panes;
        if let Some(old) = first.open.take() { first.rows[old].sub = std::mem::take(&mut second.rows); }
        unsafe { ShowWindow(second.hwnd, SW_HIDE) };
        second.hot = None;
        if first.rows[i].sub.is_empty() { return; }
        first.open = Some(i);
        second.fill(std::mem::take(&mut first.rows[i].sub), self.dpi, 0);
        let px = |v: i32| v * self.dpi / 96;
        let (s, (w, h)) = (self.screen, second.size);
        let right = first.at.0 + first.size.0 - px(OVER);
        let x = if right + w > s.x + s.w { first.at.0 - w + px(OVER) } else { right };
        let y = first.at.1 + px(first.rows[..i].iter().map(high).sum());
        second.show((x, y.min(s.y + s.h - h)), self.dpi);
    }

    fn pick(&mut self, pane: usize, i: usize) {
        let id = self.panes[pane].rows[i].id;
        if id > 0 { (self.picked, self.closed) = (id, true); }
    }

    fn key(&mut self, key: u16) {
        let pane = usize::from(self.panes[1].hot.is_some());
        let hot = self.panes[pane].hot;
        match key {
            VK_ESCAPE => self.closed = true,
            VK_UP | VK_DOWN => self.go(pane, self.panes[pane].step(key == VK_DOWN)),
            VK_LEFT => self.go(1, None),
            VK_RIGHT | VK_RETURN | VK_SPACE if pane == 0 && self.panes[0].open.is_some() => self.go(1, self.panes[1].step(true)),
            VK_RETURN | VK_SPACE => if let Some(i) = hot { self.pick(pane, i); },
            _ => {}
        }
    }

    fn message(&mut self, hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) {
        let pane = usize::from(hwnd == self.panes[1].hwnd);
        let row = |m: &Menu| row_at(&m.panes[pane].rows, (lp >> 16) as i16 as i32 * 96 / m.dpi);
        match msg {
            WM_MOUSEMOVE => {
                let hot = row(self);
                if hot.is_some() || pane == 1 { self.go(pane, hot); }
            }
            WM_LBUTTONDOWN => self.pressed = true,
            WM_LBUTTONUP if std::mem::take(&mut self.pressed) => if let Some(i) = row(self) { self.pick(pane, i); },
            WM_KEYDOWN => self.key(wp as u16),
            WM_ACTIVATE if pane == 0 && wp & 0xFFFF == WA_INACTIVE as usize => self.closed = true,
            WM_CLOSE => self.closed = true,
            // the bar does not take the focus away when it is clicked, so that has to be looked for
            WM_TIMER => unsafe {
                let down = [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON].map(|b| GetAsyncKeyState(b as i32) != 0).contains(&true);
                let under = WindowFromPoint(bar::mouse());
                if down && !self.panes.iter().any(|p| p.hwnd == under) { self.closed = true; }
            },
            _ => {}
        }
    }
}

unsafe extern "system" fn proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_MOUSEMOVE | WM_LBUTTONDOWN | WM_LBUTTONUP | WM_KEYDOWN | WM_ACTIVATE | WM_CLOSE | WM_TIMER => {
            menu(|m| m.message(hwnd, msg, wp, lp));
            0
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
}

/// Opens the menu above `of` (or below it, then at least as wide as that, on the row that is on) and waits for the user: the id of
/// the row they picked. Messages are still handled meanwhile.
pub fn ask(rows: Vec<Row>, of: Area, dpi: i32, below: bool) -> Option<usize> {
    unsafe {
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hInstance: GetModuleHandleW(null()), hCursor: LoadCursorW(null_mut(), IDC_ARROW), lpszClassName: w!("rusty-lyrics-menu"), ..std::mem::zeroed() });
        let screen = bar::monitor(MonitorFromPoint(POINT { x: of.x + of.w / 2, y: of.y + of.h / 2 }, MONITOR_DEFAULTTONEAREST)).0;
        let mut panes = [Pane::new(true), Pane::new(false)];
        let windows = [panes[0].hwnd, panes[1].hwnd];
        let on = rows.iter().position(|r| r.on).filter(|_| below);
        panes[0].fill(rows, dpi, if below { of.w } else { 0 });
        panes[0].hot = on;
        let at = beside(of, panes[0].size, below, screen);
        panes[0].show(at, dpi);
        for b in [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON] { GetAsyncKeyState(b as i32); } // forget the click that opened it
        MENU.set(Some(Menu { panes, dpi, screen, pressed: false, picked: 0, closed: false }));
        let front = GetForegroundWindow();
        fg::force(windows[0]); // the keys, and so that it closes when the user goes elsewhere
        SetTimer(windows[0], 1, 30, None);
        let mut m = MSG::default();
        while menu(|m| !m.closed) {
            if !msg::next(&mut m) {
                PostQuitMessage(0); // not ours to swallow
                break;
            }
            DispatchMessageW(&m);
        }
        let picked = MENU.take().map_or(0, |m| m.picked);
        if GetForegroundWindow() == windows[0] { SetForegroundWindow(front); } // typing goes on where it was
        for h in windows { DestroyWindow(h); }
        (picked > 0).then_some(picked)
    }
}

/// How a menu with these rows looks, with the mouse on one of them.
#[cfg(test)]
pub fn picture(rows: Vec<Row>, dpi: i32, hot: usize) -> Canvas {
    let mut p = Pane { hwnd: null_mut(), rows: vec![], masks: vec![], at: (0, 0), size: (0, 0), hot: None, open: None };
    p.fill(rows, dpi, 0);
    p.hot = Some(hot);
    p.picture(dpi).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows() -> Vec<Row> {
        ["a", "", "b", "c", ""].map(|t| Row { text: t.into(), ..Default::default() }).into()
    }

    #[test]
    fn the_mouse_finds_rows_but_no_lines() {
        let r = rows();
        let at = [0, 5, 32, 33, 41, 42, 69, 70, 97, 98, 200].map(|y| row_at(&r, y));
        assert_eq!(at, [None, Some(0), Some(0), None, None, Some(2), Some(2), Some(3), Some(3), None, None]);
    }

    #[test]
    fn the_keys_go_around_and_over_the_lines() {
        let r = rows();
        let step = |r: &[Row], from, down| super::step(r.len(), from, down, |i| !r[i].text.is_empty());
        assert_eq!([None, Some(0), Some(2), Some(3)].map(|i| step(&r, i, true)), [Some(0), Some(2), Some(3), Some(0)]);
        assert_eq!([None, Some(0), Some(2), Some(3)].map(|i| step(&r, i, false)), [Some(3), Some(3), Some(0), Some(2)]);
        assert_eq!((step(&[], None, true), step(&r[1..2], None, false)), (None, None));
    }

    #[test]
    fn it_opens_where_there_is_room_and_never_leaves_the_screen() {
        let screen = Area { x: -1920, y: 0, w: 1920, h: 1080 };
        let bar = Area { x: -300, y: 1032, w: 200, h: 48 };
        assert_eq!(beside(bar, (250, 400), false, screen), (-300, 632));
        assert_eq!(beside(bar, (350, 400), false, screen), (-350, 632)); // moved in from the right edge
        assert_eq!(beside(Area { y: 0, ..bar }, (250, 400), false, screen), (-300, 48)); // a bar at the top
        assert_eq!(beside(Area { y: 500, h: 30, ..bar }, (250, 400), true, screen), (-300, 530));
        assert_eq!(beside(Area { y: 900, h: 30, ..bar }, (250, 400), true, screen), (-300, 500)); // no room below
    }
}
