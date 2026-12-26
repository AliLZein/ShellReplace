//! topbar: fills the Alt+Tab grid. Icons and previews come one card per message: a slow one (a busy window, a Store icon
//! not loaded yet) then holds up neither the next Tab nor the release of Alt, which used to wait for every card.

use super::*;

pub(super) const SW_LOAD: u32 = WM_APP + 54; // fill card wp of the layout lp

thread_local! {
    static SW_ERA: Cell<(isize, u64)> = const { Cell::new((0, 0)) }; // number of the layout being filled, and since when
}

/// The cards were laid out anew: fill them from the first.
pub(super) unsafe fn start(sw: HWND) {
    let era = SW_ERA.get().0 + 1;
    SW_ERA.set((era, now_ms()));
    PostMessageW(sw, SW_LOAD, 0, era);
}

/// The grid closed: what is still on its way belongs to no card.
pub(super) fn stop() { SW_ERA.set((SW_ERA.get().0 + 1, 0)); }

pub(super) unsafe fn card(sw: HWND, k: usize, era: isize) {
    let current = || SW_ERA.get().0 == era;
    let Some(w) = SW.with_borrow(|(v, _)| v.get(k).copied()).filter(|_| current()) else { return };
    let Some(r) = SW_CARDS.with_borrow(|(r, _)| r.get(k).copied()) else { return };
    let Some(thumb) = thumbs::next_card(sw, w, &r, current) else { return };
    SW_CARDS.with_borrow_mut(|(_, ids)| ids[k] = thumb);
    invalidate_sw_cards(sw, &[Some(k)]);
    if now_ms().saturating_sub(SW_ERA.get().1) > 50 { UpdateWindow(sw); } // slow: show what there is, a paint would wait for the last card
    PostMessageW(sw, SW_LOAD, k + 1, era);
}
