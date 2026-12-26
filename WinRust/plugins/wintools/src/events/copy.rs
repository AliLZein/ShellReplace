//! An event on the clipboard: what its row says, one line per column, then the text of the lower box.
use super::{channel, ctl_h};
use crate::gui::*;

/// The title of column `col`, or its text in `row`.
fn cell(row: Option<usize>, col: usize) -> String {
    let mut b = [0u16; 512];
    match row {
        None => {
            let mut c: LVCOLUMNW = unsafe { std::mem::zeroed() };
            (c.mask, c.pszText, c.cchTextMax) = (LVCF_TEXT, b.as_mut_ptr(), b.len() as i32);
            send(ctl_h(1), LVM_GETCOLUMNW, col, &mut c as *mut _ as isize);
        }
        Some(row) => {
            let mut it: LVITEMW = unsafe { std::mem::zeroed() };
            (it.iSubItem, it.pszText, it.cchTextMax) = (col as i32, b.as_mut_ptr(), b.len() as i32);
            send(ctl_h(1), LVM_GETITEMTEXTW, row, &mut it as *mut _ as isize);
        }
    }
    from_w(&b)
}

fn joined(log: &str, cells: &[(String, String)], text: &str) -> String {
    let mut s = format!("{log}\r\n");
    for (title, value) in cells {
        s += &format!("{title}: {value}\r\n");
    }
    s + "\r\n" + text
}

/// Copies the selected event.
pub(super) fn copy(h: HWND) {
    let Some(row) = selected(ctl_h(1)) else { return };
    let cells: Vec<_> = (0..4).map(|col| (cell(None, col), cell(Some(row), col))).collect();
    copy_text(h, &joined(&channel(), &cells, &text(ctl_h(2))));
}

/// The right-click menu of an event. `lp`: the screen point, or -1 from the keyboard.
pub(super) fn menu(h: HWND, lp: LPARAM) {
    if selected(ctl_h(1)).is_some() && popup(h, &[8], menu_point(ctl_h(1), lp)) != 0 {
        copy(h);
    }
}

#[cfg(test)]
mod tests {
    use super::joined;

    #[test]
    fn a_copied_event_starts_with_its_log_and_ends_with_its_text() {
        let cells = [("Level", "Error"), ("ID", "7036")].map(|(a, b)| (a.to_string(), b.to_string()));
        assert_eq!(joined("System", &cells, "The service stopped.\r\n<Event/>"), "System\r\nLevel: Error\r\nID: 7036\r\n\r\nThe service stopped.\r\n<Event/>");
    }
}
