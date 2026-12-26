use super::*;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum MergeAttempt { NoTarget, Merged, Full }

/// A move that ended with the pointer over another fence merges this one into it. The merge is all-or-nothing: if
/// appending every source sheet would exceed `MAX_SHEETS`, the source is put back at its pre-drag screen origin and
/// both fences keep their sheets, active tabs and handles. A successful merge deletes the dragged fence; the target
/// shows its new last sheet. `origin` is the dragged window's screen origin before the move started.
pub(crate) fn merge_if_over(h: HWND, i: usize, origin: (i32, i32)) -> MergeAttempt {
    let mut pt = POINT { x: 0, y: 0 };
    unsafe { GetCursorPos(&mut pt) };
    let target = FENCES.lock().ok().and_then(|f| {
        f.iter().enumerate().filter(|(k, _)| *k != i).find_map(|(k, f)| {
            let hw = f.hwnd.get();
            if hw == 0 { return None; }
            let mut rc = RECT { left: 0, top: 0, right: 0, bottom: 0 };
            unsafe { GetWindowRect(hw as *mut _, &mut rc); }
            (pt.x >= rc.left && pt.x < rc.right && pt.y >= rc.top && pt.y < rc.bottom).then_some(k)
        })
    });
    let Some(t) = target else { return MergeAttempt::NoTarget };
    let mut target_hwnd = 0isize;
    let outcome = FENCES.lock().ok().map(|mut f| {
        if t >= f.len() || i >= f.len() || f[i].hwnd.get() == 0 || f[t].hwnd.get() == 0 { return MergeAttempt::NoTarget; }
        if !merge_all_sheets(&mut f, i, t) { return MergeAttempt::Full; }
        target_hwnd = f[t].hwnd.get();
        MergeAttempt::Merged
    }).unwrap_or(MergeAttempt::NoTarget);
    match outcome {
        MergeAttempt::Merged => {
            delete(h, i);
            // delete() re-indexes the fences behind the removed one: the target's new slot is one lower when it sat after it
            fit_min_width(target_hwnd as *mut _, if i < t { t - 1 } else { t });
            save();
            unsafe { InvalidateRect(target_hwnd as *mut _, ptr::null(), 0); reload_desktop(target_hwnd as *mut _); }
            trace(&format!("fence{i} merged into fence{t}"));
            MergeAttempt::Merged
        }
        MergeAttempt::Full => {
            // Nothing was moved in memory. Put the dragged window and its stored geometry back where the gesture began.
            unsafe { SetWindowPos(h, ptr::null_mut(), origin.0, origin.1, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE); }
            if let Ok(mut f) = FENCES.lock() {
                if let Some(f) = f.get_mut(i) { f.x = origin.0; f.y = origin.1; }
            }
            unsafe { InvalidateRect(h, ptr::null(), 0); }
            trace(&format!("fence{i} merge into fence{t} rejected: sheet limit {MAX_SHEETS} would be exceeded"));
            MergeAttempt::Full
        }
        MergeAttempt::NoTarget => MergeAttempt::NoTarget,
    }
}