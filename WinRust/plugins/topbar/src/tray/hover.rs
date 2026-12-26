//! One active hover across all bars and the overflow grid.
use super::*;
use super::order::post_icon_at;
use super::proc::{client_bounds, screen_bounds};
#[cfg(test)]
use super::order::packed_position;

pub(crate) const TIMER: usize = 88;
const OPEN: u32 = WM_USER + 6; // NIN_POPUPOPEN
const CLOSE: u32 = WM_USER + 7; // NIN_POPUPCLOSE

// The callback and GetRect use the drawn icon. Our own tip clears the whole
// bar / overflow surface, independently of where the pointer entered a cell.
#[derive(Clone, Copy)]
pub(crate) struct Anchor {
    icon: RECT,
    avoid: RECT,
    vertical: bool,
}

impl Anchor {
    fn new(icon: RECT, surface: RECT, vertical: bool, gap: i32) -> Self {
        let avoid = RECT { left: surface.left - gap, top: surface.top - gap,
            right: surface.right + gap, bottom: surface.bottom + gap };
        Self { icon, avoid, vertical }
    }

    pub(crate) fn center(self) -> POINT {
        let r = self.icon;
        POINT { x: r.left + (r.right-r.left)/2, y: r.top + (r.bottom-r.top)/2 }
    }

    pub(crate) fn position(self, screen: RECT, w: i32, h: i32) -> (i32, i32) {
        let c = self.center();
        let r = self.avoid;
        let (x, y) = if self.vertical {
            (if r.left - w >= screen.left + 4 { r.left - w } else { r.right }, c.y - h / 2)
        } else {
            (c.x - w / 2, if r.top - h >= screen.top + 4 { r.top - h } else { r.bottom })
        };
        let fit = |v: i32, start: i32, end: i32| v.clamp(start + 4, (end - 4).max(start + 4));
        (fit(x, screen.left, screen.right - w), fit(y, screen.top, screen.bottom - h))
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Owner { hwnd: HWND, uid: u32, guid: [u8; 16], cb: u32, ver: u32, custom: bool }
impl Owner {
    fn of(i: &TIcon) -> Self {
        Self { hwnd: i.hwnd, uid: i.uid, guid: i.guid, cb: i.cb, ver: i.ver, custom: use_popup(i.ver, i.cb, i.standard_tip) }
    }

    unsafe fn post(self, event: u32, anchor: Anchor) {
        if self.cb != 0 { post_icon_at(self.hwnd, self.uid, self.cb, self.ver, event, anchor.center()); }
    }

    fn events(self, entering: bool, mut send: impl FnMut(u32)) {
        if entering {
            send(WM_MOUSEMOVE);
            if self.custom { send(OPEN); }
        } else {
            send(if self.ver >= 4 { CLOSE } else { WM_MOUSELEAVE });
        }
    }

    unsafe fn notify(self, entering: bool, anchor: Anchor) {
        self.events(entering, |event| self.post(event, anchor));
    }
}

#[derive(Clone, Copy)]
struct Hover { window: HWND, owner: Option<Owner>, system: i32, anchor: Anchor, visible: bool }
thread_local! { static ACTIVE: Cell<Option<Hover>> = const { Cell::new(None) }; }

pub(crate) fn color() -> u32 { mix(pal().hover, pal().text, 0.14) }

pub(super) fn icon_rect(index: usize) -> Option<RECT> {
    let active = ACTIVE.get()?;
    let owner = active.owner?;
    TAPPS.with_borrow(|icons| (icons.get(index).map(Owner::of) == Some(owner)).then_some(active.anchor.icon))
}

fn use_popup(version: u32, cb: u32, standard: bool) -> bool { version >= 4 && cb != 0 && !standard }

pub(crate) unsafe fn primary(hwnd: HWND, key: i32) {
    let Some(client) = client_bounds(hwnd) else { return };
    let layout = bar_layout(hwnd);
    if (TAPP+1..TAPP+100).contains(&key) {
        let n = (key - TAPP - 1) as usize;
        if let Some(&index) = bar_idx().get(n) {
            let along = layout.apps.0 + sc(24) * tray_slot(n, chevron_shown()) as i32;
            start(hwnd, Some(index), NONE, main_icon_bounds(client, along));
        }
    } else {
        let along = tip_cx(&layout, key) - if vert() { crate::barmon::top() } else { bar_x_w().0 };
        let icon = if vert() { RECT { top: along, bottom: along, ..client } }
            else { RECT { left: along, right: along, ..client } };
        start(hwnd, None, key, icon);
    }
}

pub(crate) unsafe fn start(window: HWND, index: Option<usize>, system: i32, icon: RECT) {
    if let Some(old) = ACTIVE.get() { leave(old.window); }
    let Some(icon) = screen_bounds(window, icon) else { return };
    let mut panel = RECT::default();
    if GetWindowRect(window, &mut panel) == 0 { return; }
    let bar = BAR.load(Relaxed) as HWND;
    let anchor = Anchor::new(icon, panel, (window == bar || second::is_bar(window)) && vert(), sc(6));
    let owner = index.and_then(|i| TAPPS.with_borrow(|icons| icons.get(i).map(Owner::of)));
    if owner.is_none() && system == NONE { return; }
    ACTIVE.set(Some(Hover { window, owner, system, anchor, visible: false }));
    if let Some(app) = owner {
        app.notify(true, anchor);
        SetTimer(bar, TIMER, 700, None); // keepalive only, never a delay before opening
    }
    present(bar);
}

pub(crate) unsafe fn leave(window: HWND) {
    let Some(active) = ACTIVE.get().filter(|v| v.window == window) else { return };
    ACTIVE.set(None);
    if let Some(app) = active.owner { app.notify(false, active.anchor); }
    let bar = BAR.load(Relaxed) as HWND;
    KillTimer(bar, TIMER);
    if active.visible { hide_tip(bar); }
}

pub(crate) unsafe fn moved(window: HWND) {
    if let Some(active) = ACTIVE.get().filter(|v| v.window == window) {
        if let Some(app) = active.owner { app.post(WM_MOUSEMOVE, active.anchor); }
    }
}

fn has_text(tip: &str, key: &str) -> bool {
    !tip.trim().is_empty() && !tip.trim().eq_ignore_ascii_case(key)
}

// NIM_MODIFY during blinking must not restart the hover or reopen a client's popup.
pub(crate) unsafe fn refresh() {
    let Some(mut active) = ACTIVE.get() else { return };
    let Some(old) = active.owner else { return };
    let info = TAPPS.with_borrow(|icons| icons.iter().find(|i| !i.hidden && i.hwnd == old.hwnd && i.uid == old.uid && i.guid == old.guid)
        .map(|i| (Owner::of(i), has_text(&i.tip, &i.key))));
    let Some((owner, text)) = info else { leave(active.window); return };
    if old != owner { old.notify(false, active.anchor); }
    if active.visible && (owner.custom || !text || old != owner) {
        hide_tip(BAR.load(Relaxed) as HWND);
        active.visible = false;
    }
    active.owner = Some(owner);
    ACTIVE.set(Some(active));
    if old != owner {
        owner.notify(true, active.anchor);
        present(BAR.load(Relaxed) as HWND);
    }
}

// A legacy client can show its own preview even without opting into V4.
unsafe fn preview_at(pid: u32, pt: POINT) -> bool {
    let gap = sc(42);
    [(0,-gap),(0,gap),(-gap,0),(gap,0)].into_iter().any(|(dx,dy)| {
        let w = WindowFromPoint(POINT {x:pt.x+dx,y:pt.y+dy});
        !w.is_null() && window_pid(w) == pid
    })
}

pub(crate) unsafe fn show(bar: HWND) {
    let Some(active) = ACTIVE.get() else { KillTimer(bar, TIMER); return };
    let mut pt = POINT::default();
    let mut r = RECT::default();
    GetCursorPos(&mut pt); // only to detect a missed leave
    if IsWindowVisible(active.window) == 0 || GetWindowRect(active.window, &mut r) == 0 || PtInRect(&r, pt) == 0 {
        leave(active.window);
        return;
    }
    moved(active.window);
    present(bar);
}

unsafe fn present(bar: HWND) {
    let Some(mut active) = ACTIVE.get() else { return };
    let center = active.anchor.center();
    let text = if let Some(app) = active.owner {
        if app.custom { return; }
        let info = TAPPS.with_borrow(|icons| icons.iter().find(|i| !i.hidden && Owner::of(i) == app)
            .map(|i| (i.tip.clone(), i.key.clone(), i.pid)));
        let Some((tip, key, pid)) = info else { leave(active.window); return };
        if !has_text(&tip, &key) || preview_at(pid, center) {
            if active.visible { hide_tip(bar); active.visible = false; }
            ACTIVE.set(Some(active));
            return;
        }
        tip
    } else { tip_text(active.system) };
    if !active.visible {
        active.visible = crate::popups::show_tip_at(text, center.x, false, Some(active.anchor));
    }
    ACTIVE.set(Some(active));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_and_bounds() {
        assert!(!has_text("","app.exe"));
        assert!(!has_text(" APP.EXE ","app.exe"));
        assert!(has_text("2 unread","app.exe"));
        assert!(use_popup(4, 1050, false));
        assert!(!use_popup(4, 1050, true));
        assert!(!use_popup(3, 1050, false));
    }

    #[test]
    fn slots_use_the_same_edge_and_match_the_v4_anchor_on_negative_monitors() {
        let screen = RECT { left: -1600, top: -200, right: 0, bottom: 800 };
        let panel = RECT { top: 752, ..screen };
        let slot = RECT { left: -120, top: 768, right: -104, bottom: 784 };
        let a = Anchor::new(slot, panel, false, 6);
        let b = Anchor::new(RECT { left: -96, right: -80, ..slot }, panel, false, 6);
        assert_eq!(a.position(screen, 120, 40), (-172, 706));
        assert_eq!(b.position(screen, 120, 60), (-148, 686));
        let wp = packed_position(a.center());
        assert_eq!((wp as i16, (wp >> 16) as i16), (-112, 776));
        let fly = RECT { left: -300, top: 500, right: -8, bottom: 740 };
        for top in [520, 560] {
            let icon = RECT { left: -26, right: -10, top, bottom: top+16 };
            assert_eq!(Anchor::new(icon, fly, false, 6).position(screen, 120, 40), (-124, 454));
        }
        let upper = RECT { bottom: -152, ..screen };
        assert_eq!(Anchor::new(slot, upper, false, 6).position(screen, 120, 40).1, -146);

        // Vertical Left and Right bars place tooltips beside the bar, clamped inside the monitor
        let left_bar = RECT { right: -1540, ..screen };
        let left_slot = RECT { left: -1578, top: 600, right: -1562, bottom: 616 };
        assert_eq!(Anchor::new(left_slot, left_bar, true, 6).position(screen, 120, 40), (-1534, 588));
        let right_bar = RECT { left: -60, ..screen };
        let right_slot = RECT { left: -38, top: 600, right: -22, bottom: 616 };
        assert_eq!(Anchor::new(right_slot, right_bar, true, 6).position(screen, 120, 40), (-186, 588));
    }

    #[test]
    fn switching_closes_the_old_popup_before_entering_the_next() {
        let a = Owner { hwnd: null_mut(), uid: 1, guid: [0; 16], cb: 42, ver: 4, custom: true };
        let b = Owner { uid: 2, ..a };
        let mut events = Vec::new();
        for (icon, entering) in [(a,false), (b,true)] {
            icon.events(entering, |event| events.push((icon.uid, event)));
        }
        assert_eq!(events, [(1, CLOSE), (2, WM_MOUSEMOVE), (2, OPEN)]);
        let legacy = Owner { ver: 3, custom: false, ..a };
        let mut v = Vec::new();
        legacy.events(true, |ev| v.push(ev));
        legacy.events(false, |ev| v.push(ev));
        assert_eq!(v, [WM_MOUSEMOVE, WM_MOUSELEAVE]);
    }
}
