//! topbar flyouts: the arrows, Home and End in the open menu. They light a row like the pointer does; Enter picks the lit one.

use super::*;

/// The row `vk` goes to from `now` among the `rows` that can be picked, round at both ends. None: not a key for the menu.
fn step(rows: &[u8], now: Option<u8>, vk: VIRTUAL_KEY) -> Option<u8> {
    let last = rows.len().checked_sub(1)?;
    let at = now.and_then(|n| rows.iter().position(|&r| r == n));
    Some(rows[match (vk, at) {
        (VK_HOME, _) | (VK_DOWN, None) => 0,
        (VK_END, _) | (VK_UP, None | Some(0)) => last,
        (VK_DOWN, Some(i)) => if i == last { 0 } else { i + 1 },
        (VK_UP, Some(i)) => i - 1,
        _ => return None,
    }])
}

fn lit() -> Option<u8> {
    if let Some(Act::Menu(i) | Act::MenuClose(i)) = OVER.get() { Some(i) } else { None }
}

/// true: the key moved the lit row.
pub(super) fn menu_key(vk: VIRTUAL_KEY) -> bool {
    let rows: Vec<u8> = rects(Kind::Menu).into_iter().filter_map(|(_, a)| if let Act::Menu(i) = a { Some(i) } else { None }).collect();
    let to = step(&rows, lit(), vk);
    if let Some(i) = to { OVER.set(Some(Act::Menu(i))); }
    to.is_some()
}

/// Enter: picks the lit row, if there is one.
pub(super) fn menu_enter() {
    if let Some(i) = lit() { pick_menu(i as usize); }
}

#[test]
fn keys_walk_the_rows_and_go_round() {
    let rows = [0, 2, 3]; // 1 is a caption
    let to = |vk, now| step(&rows, now, vk);
    assert_eq!([None, Some(0), Some(2), Some(3)].map(|n| to(VK_DOWN, n)), [0, 2, 3, 0].map(Some));
    assert_eq!([None, Some(0), Some(2), Some(3)].map(|n| to(VK_UP, n)), [3, 3, 0, 2].map(Some));
    assert_eq!((to(VK_HOME, Some(3)), to(VK_END, None), to(VK_LEFT, Some(2))), (Some(0), Some(3), None));
    assert_eq!(step(&[], None, VK_DOWN), None);
}
