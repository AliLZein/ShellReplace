//! The keys of an open list: the arrows, Home, End, Page Up and Page Down move, a letter goes to the next value that starts
//! with it, Enter chooses, Esc closes.

use super::*;

/// The value `k` goes to from `hover` in a list of `n`; None for a key that does not move.
fn step(k: VIRTUAL_KEY, hover: Option<usize>, n: usize) -> Option<usize> {
    let last = n.checked_sub(1)?;
    let (h, page) = (hover.unwrap_or(0), PICK_MAX - 1);
    Some(match k {
        VK_HOME => 0,
        VK_END => last,
        VK_UP => h.saturating_sub(1),
        VK_PRIOR => h.saturating_sub(page),
        VK_DOWN => hover.map_or(0, |h| (h + 1).min(last)),
        VK_NEXT => (h + page).min(last),
        _ => return None,
    })
}

/// The next value after `hover` that starts with `c`, from the top again after the last one.
fn starting_with(items: &[String], hover: Option<usize>, c: char) -> Option<usize> {
    let from = hover.map_or(0, |h| h + 1);
    let is = |i: &usize| items[*i].chars().next().is_some_and(|f| f.to_lowercase().eq(c.to_lowercase()));
    (from..items.len()).chain(0..from.min(items.len())).find(is)
}

fn go(pk: &mut Pick, h: usize) {
    pk.hover = Some(h);
    pk.top = pk.top.min(h).max((h + 1).saturating_sub(PICK_MAX));
}

/// A key while a list is open; false when it means nothing there.
pub(super) unsafe fn press(hwnd: HWND, k: VIRTUAL_KEY) -> bool {
    let chosen = APP.with_borrow_mut(|a| {
        let pk = a.pick.as_mut()?;
        if let Some(h) = step(k, pk.hover, pk.items.len()) {
            go(pk, h);
            return Some(None);
        }
        match k {
            VK_RETURN => a.pick.take().map(|pk| pk.hover.map(|h| (pk.op, h))),
            VK_ESCAPE => { a.pick = None; Some(None) }
            _ => None,
        }
    });
    if let Some(Some((op, i))) = chosen {
        unsafe { choose(hwnd, op, i) };
    }
    unsafe { InvalidateRect(hwnd, null(), 0) };
    chosen.is_some()
}

/// A letter typed while a list is open.
pub(super) unsafe fn letter(hwnd: HWND, wp: WPARAM) {
    let Some(c) = char::from_u32(wp as u32).filter(|c| c.is_alphanumeric()) else { return };
    APP.with_borrow_mut(|a| {
        if let Some(pk) = a.pick.as_mut() {
            if let Some(i) = starting_with(&pk.items, pk.hover, c) { go(pk, i); }
        }
    });
    unsafe { InvalidateRect(hwnd, null(), 0) };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_stay_inside_the_list() {
        let to = |k, h| step(k, h, 12);
        assert_eq!([VK_HOME, VK_END, VK_UP, VK_DOWN, VK_PRIOR, VK_NEXT].map(|k| to(k, Some(4))), [0, 11, 3, 5, 0, 11].map(Some));
        assert_eq!([VK_UP, VK_DOWN].map(|k| to(k, None)), [Some(0); 2]); // nothing picked yet: the first one
        assert_eq!((to(VK_DOWN, Some(11)), to(VK_NEXT, Some(2)), to(VK_TAB, Some(2))), (Some(11), Some(9), None));
        assert_eq!(step(VK_END, None, 0), None);
    }

    #[test]
    fn a_letter_goes_round_the_values_that_start_with_it() {
        let items = ["Deutsch", "English", "Español", "Українська"].map(String::from);
        let to = |h, c| starting_with(&items, h, c);
        assert_eq!((to(None, 'e'), to(Some(1), 'E'), to(Some(2), 'e')), (Some(1), Some(2), Some(1)));
        assert_eq!((to(Some(0), 'у'), to(Some(3), 'd'), to(Some(0), 'x')), (Some(3), Some(0), None));
        assert_eq!(starting_with(&[], None, 'a'), None);
    }
}
