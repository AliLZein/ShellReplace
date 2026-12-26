//! Learns from the shell under which name a renamed item ended up: a taken name can become "name (2)".

use std::{cell::RefCell, path::{Path, PathBuf}, rc::Rc};
use windows::{core::*, Win32::UI::Shell::*};
use super::{Outcome, failed, portable::name_of};

/// What the shell reported about the item: its result and its new path (None when it has none, e.g. on a phone).
pub(super) type Report = Rc<RefCell<Option<(HRESULT, Option<PathBuf>)>>>;

/// The outcome of a rename and the name the item has now. No name after `Done`: a folder was merged into another one.
pub(super) fn result(outcome: Outcome, new: &str, report: Option<(HRESULT, Option<PathBuf>)>) -> (Outcome, Option<String>) {
    match (outcome, report) {
        // PerformOperations can return S_OK for an item that was skipped or failed
        (Outcome::Done, Some((COPYENGINE_S_USER_IGNORED, _))) => (Outcome::Cancelled, None),
        (Outcome::Done, Some((hr, _))) if hr.is_err() => (failed(Error::from_hresult(hr)), None),
        (Outcome::Done, None | Some((COPYENGINE_S_MERGE, _))) => (Outcome::Done, None),
        (Outcome::Done, Some((_, path))) => {
            let name = path.as_deref().and_then(Path::file_name).map(|n| n.to_string_lossy().into_owned());
            (Outcome::Done, Some(name.unwrap_or_else(|| new.to_string())))
        }
        (outcome, _) => (outcome, None),
    }
}

#[implement(IFileOperationProgressSink)]
pub(super) struct RenameSink(pub(super) Report);

impl IFileOperationProgressSink_Impl for RenameSink_Impl {
    fn PostRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR, hr: HRESULT, new: Ref<IShellItem>) -> Result<()> {
        let path = new.ok().ok().and_then(|it| unsafe { name_of(it, SIGDN_FILESYSPATH) });
        *self.0.borrow_mut() = Some((hr, path.map(PathBuf::from)));
        Ok(())
    }
    fn StartOperations(&self) -> Result<()> { Ok(()) }
    fn FinishOperations(&self, _: HRESULT) -> Result<()> { Ok(()) }
    fn PreRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> { Ok(()) }
    fn PreMoveItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> { Ok(()) }
    fn PostMoveItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR, _: HRESULT, _: Ref<IShellItem>) -> Result<()> { Ok(()) }
    fn PreCopyItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> { Ok(()) }
    fn PostCopyItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR, _: HRESULT, _: Ref<IShellItem>) -> Result<()> { Ok(()) }
    fn PreDeleteItem(&self, _: u32, _: Ref<IShellItem>) -> Result<()> { Ok(()) }
    fn PostDeleteItem(&self, _: u32, _: Ref<IShellItem>, _: HRESULT, _: Ref<IShellItem>) -> Result<()> { Ok(()) }
    fn PreNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> { Ok(()) }
    fn PostNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR, _: &PCWSTR, _: u32, _: HRESULT, _: Ref<IShellItem>) -> Result<()> { Ok(()) }
    fn UpdateProgress(&self, _: u32, _: u32) -> Result<()> { Ok(()) }
    fn ResetTimer(&self) -> Result<()> { Ok(()) }
    fn PauseTimer(&self) -> Result<()> { Ok(()) }
    fn ResumeTimer(&self) -> Result<()> { Ok(()) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use super::super::fileop::rename_with;
    use std::fs;
    use windows::Win32::System::Ole::{OleInitialize, OleUninitialize};

    #[test]
    fn a_rename_reports_the_name_the_item_really_got() {
        unsafe { OleInitialize(None).unwrap() };
        let d = std::env::temp_dir().join(format!("rx-rename-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(d.join("one")).unwrap();
        fs::create_dir_all(d.join("two")).unwrap();
        for n in ["a.txt", "b.txt", "two/kept"] { fs::write(d.join(n), n).unwrap(); }
        let run = |from: &str, new: &str, flags| rename_with(std::ptr::null_mut(), &d.join(from), new, FOF_NO_UI | flags);
        let done = |name: &str| (Outcome::Done, Some(name.to_string()));
        // as if the user said yes to Windows' offer of another name
        assert_eq!(run("b.txt", "a.txt", FOF_RENAMEONCOLLISION), done("a (2).txt"));
        assert_eq!(fs::read_to_string(d.join("a.txt")).unwrap(), "a.txt");
        assert_eq!(fs::read_to_string(d.join("a (2).txt")).unwrap(), "b.txt");
        assert_eq!(run("a.txt", "A.txt", FOF_RENAMEONCOLLISION), done("A.txt"), "only the case changes: the name is its own");
        assert_eq!(run("A.txt", "c.txt", FOF_RENAMEONCOLLISION), done("c.txt"));
        // as if the user agreed to merge the folders: "two" was there before, so the item has no name of its own
        assert_eq!(run("one", "two", FILEOPERATION_FLAGS(0)), (Outcome::Done, None));
        assert!(d.join("two/kept").exists() && !d.join("one").exists());
        assert!(matches!(run("gone.txt", "x.txt", FILEOPERATION_FLAGS(0)), (Outcome::Failed(_), None)));
        let _ = fs::remove_dir_all(&d);
        unsafe { OleUninitialize() };
    }

    #[test]
    fn a_skipped_rename_is_not_done() {
        assert_eq!(result(Outcome::Done, "a.txt", Some((COPYENGINE_S_USER_IGNORED, None))), (Outcome::Cancelled, None));
        assert_eq!(result(Outcome::Done, "a.txt", Some((COPYENGINE_E_USER_CANCELLED, None))), (Outcome::Cancelled, None));
        assert_eq!(result(Outcome::Cancelled, "a.txt", None), (Outcome::Cancelled, None));
    }
}
