//! The right-click menu of a row of the list or a box of the picture: the commands of the Action menu that fit it.
use super::{HEADS, ROWS, list_h, ops::erasable};
use crate::gui::*;

/// What was clicked.
enum Target {
    Disk,
    Letterless,
    Kept, // the system drive, or the one this program runs from
    Volume,
}

/// Command ids of the Action menu; 0 = separator.
fn commands(target: Target) -> &'static [usize] {
    match target {
        Target::Disk => &[8],
        Target::Letterless => &[2, 3],
        Target::Kept => &[1, 0, 2],
        Target::Volume => &[1, 0, 2, 3, 0, 6, 7, 0, 9],
    }
}

/// `lp`: the screen point, or -1 from the keyboard (the selected row then). A partition Windows keeps for itself has no menu.
pub(super) fn open(h: HWND, lp: LPARAM) {
    let Some(row) = selected(list_h()) else { return };
    let volume = ROWS.with_borrow(|r| r.get(row).cloned().flatten());
    let target = match volume {
        Some(v) if v.mount.is_empty() => Target::Letterless,
        Some(v) if erasable(&v).is_some() => Target::Volume,
        Some(_) => Target::Kept,
        None if HEADS.with_borrow(|d| d.iter().any(|d| d.0 == row)) => Target::Disk,
        None => return,
    };
    let cmd = popup(h, commands(target), menu_point(list_h(), lp));
    if cmd != 0 {
        send(h, WM_COMMAND, cmd, 0);
    }
}

#[cfg(test)]
mod tests {
    use super::{Target, commands};

    #[test]
    fn nothing_that_destroys_is_offered_for_a_drive_that_is_kept() {
        for target in [Target::Disk, Target::Letterless, Target::Kept] {
            assert!(!commands(target).iter().any(|id| [6, 7, 9].contains(id)));
        }
        assert!([1, 2, 3, 6, 7, 9].iter().all(|id| commands(Target::Volume).contains(id)));
        assert_eq!(commands(Target::Disk), [8]);
    }
}
