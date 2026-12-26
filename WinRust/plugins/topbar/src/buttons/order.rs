//! Keep the user's window order across refreshes. Previews and separate buttons append in opposite directions.
use std::collections::HashSet;
use std::hash::Hash;

pub(super) fn refresh<'a, T: Copy + Eq + Hash + 'a>(order: &mut Vec<T>, live: &[T], append: impl Iterator<Item = &'a T>) {
    // Short contiguous scans are cheaper than building a hash table for typical desktops.
    if live.len() < 192 {
        order.retain(|w| live.contains(w));
        for &w in append {
            if !order.contains(&w) { order.push(w); }
        }
        return;
    }
    // Removing survivors leaves just the handles to append, in the caller's traversal order.
    let mut new: HashSet<_> = live.iter().copied().collect();
    order.retain(|w| new.remove(w));
    if !new.is_empty() {
        order.extend(append.copied().filter(|w| new.remove(w)));
    }
}

#[cfg(test)]
#[test]
fn refresh_preserves_drag_order_and_appends_new_handles_in_either_direction() {
    for n in [0, 8, 191, 192, 256] {
        let live: Vec<_> = (0..n).collect();
        let old: Vec<_> = (0..n + 5).rev().filter(|w| w % 2 == 0).collect();
        let mut buttons = old.clone();
        let mut previews = old;
        refresh(&mut buttons, &live, live.iter());
        refresh(&mut previews, &live, live.iter().rev());
        let kept = (0..n).rev().filter(|w| w % 2 == 0);
        let added = (0..n).filter(|w| w % 2 != 0);
        assert_eq!(buttons, kept.clone().chain(added.clone()).collect::<Vec<_>>());
        assert_eq!(previews, kept.chain(added.rev()).collect::<Vec<_>>());
        let unchanged = buttons.clone();
        refresh(&mut buttons, &live, live.iter().rev());
        assert_eq!(buttons, unchanged);
    }
}
