//! What a plain text field of Windows (`EDIT`) does not do by itself.

use windows_sys::Win32::{
    Foundation::HWND,
    UI::WindowsAndMessaging::{GetWindowTextLengthW, GetWindowTextW, SendMessageW},
};

/// What Ctrl+Backspace arrives as, in a WM_CHAR. Without an answer of ours the field types it, as a small box.
pub const CTRL_BACKSPACE: usize = 0x7F;

/// Where the word before `caret` starts; the spaces after it belong to it.
fn word_start(text: &[u16], caret: usize) -> usize {
    let mut i = caret.min(text.len());
    while i > 0 && text[i - 1] == b' ' as u16 { i -= 1; }
    while i > 0 && text[i - 1] != b' ' as u16 { i -= 1; }
    i
}

/// Ctrl+Backspace in the field `h`: deletes the selection, or back to the start of the previous word.
///
/// # Safety
/// `h` must be an EDIT control of this thread.
pub unsafe fn delete_word(h: HWND) {
    const EM_GETSEL: u32 = 0x00B0; // here and not from Win32_UI_Controls, a feature nothing else of this crate needs
    const EM_SETSEL: u32 = 0x00B1;
    const EM_REPLACESEL: u32 = 0x00C2;
    unsafe {
        let (mut a, mut b) = (0u32, 0u32);
        SendMessageW(h, EM_GETSEL, &mut a as *mut u32 as usize, &mut b as *mut u32 as isize);
        if a == b {
            let mut buf = vec![0u16; GetWindowTextLengthW(h).max(0) as usize + 1];
            let n = GetWindowTextW(h, buf.as_mut_ptr(), buf.len() as i32).max(0) as usize;
            SendMessageW(h, EM_SETSEL, word_start(&buf[..n], a as usize), a as isize);
            buf.fill(0); // it may be a password
        }
        SendMessageW(h, EM_REPLACESEL, 1, [0u16].as_ptr() as isize);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_word_goes_with_the_spaces_after_it() {
        let text: Vec<u16> = "one two  ".encode_utf16().collect();
        for (caret, start) in [(9, 4), (7, 4), (5, 4), (4, 0), (2, 0), (0, 0), (99, 4)] {
            assert_eq!(word_start(&text, caret), start, "{caret}");
        }
    }

    #[test]
    fn ctrl_backspace_in_a_real_field() {
        use windows_sys::Win32::UI::WindowsAndMessaging::{CreateWindowExW, DestroyWindow, HWND_MESSAGE, SetWindowTextW, WS_CHILD};
        let w = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
        unsafe {
            let h = CreateWindowExW(0, w("EDIT").as_ptr(), std::ptr::null(), WS_CHILD, 0, 0, 100, 20, HWND_MESSAGE, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null());
            assert!(!h.is_null());
            let after = |a: usize, b: isize| {
                SetWindowTextW(h, w("one two three").as_ptr());
                SendMessageW(h, 0x00B1, a, b);
                delete_word(h);
                let mut buf = [0u16; 32];
                let n = GetWindowTextW(h, buf.as_mut_ptr(), 32) as usize;
                String::from_utf16_lossy(&buf[..n])
            };
            assert_eq!(after(13, 13), "one two ");
            assert_eq!(after(4, 4), "two three");
            assert_eq!(after(0, 8), "three", "only the selection");
            assert_eq!(after(0, 0), "one two three");
            DestroyWindow(h);
        }
    }
}
