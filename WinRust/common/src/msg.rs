//! The message loop: `while winrust_common::msg::next(&mut m) { .. }`.
use std::{ptr::null_mut, thread::sleep, time::Duration};
use windows_sys::Win32::UI::WindowsAndMessaging::{GetMessageW, MSG};

/// GetMessageW for a loop: false on WM_QUIT. A UAC prompt can make one call fail with -1 (error 1400), and `> 0` took
/// that for WM_QUIT: the program ended (#1533). After about 10 s of nothing but errors it is false too, so that
/// rs-shell can start a bar that does not recover again.
pub fn next(m: &mut MSG) -> bool {
    wait(|| unsafe { GetMessageW(m, null_mut(), 0, 0) }, || sleep(Duration::from_millis(10)))
}

fn wait(mut get: impl FnMut() -> i32, mut pause: impl FnMut()) -> bool {
    for _ in 0..1000 {
        match get() {
            0 => return false,
            -1 => pause(),
            _ => return true,
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_error_is_not_the_end_but_endless_errors_are() {
        let run = |answers: &[i32]| {
            let (mut i, mut pauses) = (0, 0);
            let more = wait(|| { i += 1; answers[(i - 1).min(answers.len() - 1)] }, || pauses += 1);
            (more, pauses)
        };
        assert_eq!(run(&[1]), (true, 0));
        assert_eq!(run(&[0]), (false, 0), "WM_QUIT");
        assert_eq!(run(&[-1, 1]), (true, 1), "one failed call at a UAC prompt");
        assert_eq!(run(&[-1, 0]), (false, 1), "WM_QUIT right after an error");
        assert_eq!(run(&[-1]), (false, 1000), "never recovers");
    }
}
