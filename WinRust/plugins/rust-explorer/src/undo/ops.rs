use crate::*;
use crate::exact as fs;
use super::{HistoryEvent, UndoAction, record, record_unsupported};

fn paste_plan(paths: &[PathBuf], dir: &Path, clash: bool) -> Vec<(PathBuf, PathBuf)> {
    if clash {
        return Vec::new();
    }
    let mut seen = std::collections::HashSet::with_capacity(paths.len());
    let mut plan = Vec::with_capacity(paths.len());
    for p in paths {
        let Some(n) = p.file_name() else { continue };
        if !seen.insert(n.to_string_lossy().to_lowercase()) {
            return Vec::new();
        }
        plan.push((p.clone(), dir.join(n)));
    }
    plan
}

pub(crate) fn shell_paste(h: HWND, cut: bool, paths: &[PathBuf], dir: &Path) -> bool {
    let clash = dir.starts_with(sh::PORTABLE) || jobs::clashes(paths, dir);
    let selected;
    let paths = if !cut && clash && dir.is_absolute() {
        if let Some(taken) = copy_conflicts::local(paths, dir) {
            match copy_conflicts::prompt(h, paths, dir, &taken) {
                Ok(Some(keep)) if !keep.is_empty() => {
                    selected = keep.into_iter().map(|i| paths[i].clone()).collect::<Vec<_>>();
                    // Windows may rename or skip a late collision. Keep the original batch's conservative Undo behavior.
                    &selected[..]
                }
                Ok(_) => return false,
                Err(e) => { warn(h, &e); return false; }
            }
        } else { paths } // a mixed tree or unknown metadata: keep Windows' original conflict/recovery UI
    } else { paths };
    let plan = paste_plan(paths, dir, clash);
    let outcome = sh::fileop(h, if cut { sh::Op::Move } else { sh::Op::Copy }, paths, &dir.to_path_buf());
    let done = matches!(outcome, sh::Outcome::Done);
    match outcome {
        sh::Outcome::Done => {
            if plan.len() == paths.len() && plan.iter().all(|(src, dst)| !pins::same_path(src, dst) && fs::symlink_metadata(dst).is_ok()) {
                let action = if cut { UndoAction::Move(plan) } else { UndoAction::Copy(plan) };
                arrived(&action);
                record(action);
            } else {
                record_unsupported();
            }
        }
        sh::Outcome::Cancelled | sh::Outcome::Failed(_) => {
            // A failed or cancelled operation may have completed part of the batch before it stopped.
            if plan.iter().any(|(src, dst)| fs::symlink_metadata(dst).is_ok() || (cut && fs::symlink_metadata(src).is_err())) {
                record_unsupported();
            }
        }
    }
    done
}

/// Moves items into a folder through the shell and records the undo (drag onto a folder icon, a tab, ...).
pub(crate) fn move_to(h: HWND, paths: &[PathBuf], dir: &Path) {
    shell_paste(h, true, paths, dir);
}

/// Delete to the Recycle Bin through the shell. The progress sink reports the recycle-bin items created by this
/// operation, so there is no full "scan every drive before and after" on the UI thread.
/// true = all of it was deleted; false = the shell failed or the user cancelled. Blocks: only for a drop, which has to
/// tell its source what happened; everything else uses `delete_in_background`.
pub(crate) fn delete_to_bin(h: HWND, paths: &[PathBuf], _dir: &Path) -> bool {
    let Some(asked) = ask_delete::confirm(h, paths) else { return false };
    let (done, history) = recycle_paths(h, paths, asked);
    match history {
        Some(HistoryEvent::Action(action)) => record(action),
        Some(HistoryEvent::Unsupported) => record_unsupported(),
        None => {}
    }
    done
}

/// Return the actual result to the drag source while retaining partial successes for Undo.
fn recycle_paths(h: HWND, paths: &[PathBuf], asked: bool) -> (bool, Option<HistoryEvent>) {
    let r = jobs::recycle_modal(h as isize, paths, asked);
    if let sh::Outcome::Failed(e) = &r.outcome { warn(h, e); }
    let history = if !r.fresh.is_empty() {
        Some(HistoryEvent::Action(UndoAction::Recycle(r.fresh)))
    } else if !r.deleted.is_empty() || (matches!(r.outcome, sh::Outcome::Done) && paths.iter().any(|p| fs::symlink_metadata(p).is_err())) {
        Some(HistoryEvent::Unsupported) // went somewhere we cannot put back (a phone, a permanent delete)
    } else {
        None
    };
    (matches!(r.outcome, sh::Outcome::Done), history)
}

/// Delete to the Recycle Bin on a background thread with the progress dialog: pause, resume and cancel reach the
/// shell through the operation's progress sink; WM_JOB records the undo and reloads.
pub(crate) fn delete_in_background(h: HWND, paths: &[PathBuf]) {
    let Some(asked) = ask_delete::confirm(h, paths) else { return };
    if !jobs::recycle_delete(h as isize, paths.to_vec(), asked) { super::run::warn_busy(h); }
}

/// The last window closed while files are still being deleted: the process stays until they are done.
pub(crate) fn wait_for_deletes() {
    jobs::set_paused(false);
    while jobs::busy() {
        // The message loop has exited. A new conflict can no longer get a reply.
        if jobs::progress().is_some_and(|p| p.notice.is_some()) { jobs::cancel(); }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duplicate_filenames_produce_an_empty_paste_plan() {
        let d = std::env::temp_dir().join(format!("rx-undo-paste-plan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        let (a, b, c, target) = (d.join("a"), d.join("b"), d.join("c"), d.join("target"));
        for dir in [&a, &b, &c, &target] { std::fs::create_dir_all(dir).unwrap(); }
        let (a_notes, b_notes, c_upper) = (a.join("notes.txt"), b.join("notes.txt"), c.join("NOTES.TXT"));
        let (a_umlaut, b_umlaut, b_other) = (a.join("ä.txt"), b.join("Ä.txt"), b.join("other.txt"));
        for p in [&a_notes, &b_notes, &c_upper, &a_umlaut, &b_umlaut, &b_other] { std::fs::write(p, "x").unwrap(); }

        for colliding in [
            [a_notes.clone(), b_notes.clone()],
            [a_notes.clone(), c_upper.clone()],
            [a_umlaut.clone(), b_umlaut.clone()],
        ] {
            assert!(jobs::clashes(&colliding, &target), "colliding batch into empty target must clash");
            assert!(paste_plan(&colliding, &target, true).is_empty());
            assert!(paste_plan(&colliding, &target, false).is_empty(), "plan builder itself refuses duplicate destinations");
        }

        let distinct = [a_notes.clone(), b_other.clone()];
        assert!(!jobs::clashes(&distinct, &target));
        assert_eq!(
            paste_plan(&distinct, &target, false),
            vec![(a_notes, target.join("notes.txt")), (b_other, target.join("other.txt"))]
        );
        let _ = std::fs::remove_dir_all(&d);
    }
}

