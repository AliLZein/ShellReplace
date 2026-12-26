//! rust-explorer: a new item where only an administrator may write, such as C:\Windows (#2926).

use super::*;

/// The item is made in a temp folder first and the shell copies it into place: it asks for administrator rights the way
/// Explorer does, and a copy takes the access rights of its new folder. Ok(false): the user said no, or the shell has
/// shown its own message.
pub(super) fn create(path: &Path, folder: bool, fill: &mut impl FnMut(&mut fs::File) -> std::io::Result<()>) -> Result<bool, String> {
    let owner = unsafe { GetParent(ST.with_borrow(|st| st.list)) };
    create_with(path, folder, fill, |from, to| sh::copy_as(owner, from, to))
}

fn create_with(path: &Path, folder: bool, fill: &mut impl FnMut(&mut fs::File) -> std::io::Result<()>, copy: impl FnOnce(&Path, &Path) -> sh::Outcome) -> Result<bool, String> {
    static N: AtomicUsize = AtomicUsize::new(0);
    let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |t| t.as_nanos());
    let temp = env::temp_dir().join(format!("winrust-new-{}-{}-{stamp}", std::process::id(), N.fetch_add(1, Relaxed)));
    let staged = temp.join(path.file_name().unwrap_or_default());
    let made = fs::create_dir(&temp).and_then(|()| if folder { fs::create_dir(&staged) } else { fs::File::create_new(&staged).and_then(|mut f| fill(&mut f)) });
    let result = match made {
        Ok(()) => match copy(&staged, path) {
            // "Skip" in the shell's box counts as done there, with nothing made
            sh::Outcome::Done => Ok(fs::symlink_metadata(path).is_ok()),
            sh::Outcome::Cancelled => Ok(false),
            sh::Outcome::Failed(e) => Err(e),
        },
        Err(e) => Err(e.to_string()),
    };
    let _ = fs::remove_dir_all(&temp);
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn an_item_is_staged_copied_and_cleaned_up() {
        let d = env::temp_dir().join(format!("rx-as-admin-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir(&d).unwrap();
        let mut staged = PathBuf::new();
        let file = d.join("New.rtf");
        let made = create_with(&file, false, &mut |f| f.write_all(b"template"), |from, to| {
            staged = from.to_path_buf();
            assert_eq!(from.file_name(), to.file_name());
            fs::copy(from, to).unwrap();
            sh::Outcome::Done
        });
        assert_eq!((made, fs::read(&file).unwrap().as_slice()), (Ok(true), b"template".as_slice()));
        assert!(!staged.parent().unwrap().exists());

        let folder = d.join("New folder");
        let mut nothing = |_: &mut fs::File| Ok(());
        assert_eq!(create_with(&folder, true, &mut nothing, |from, to| { assert!(from.is_dir()); fs::create_dir(to).unwrap(); sh::Outcome::Done }), Ok(true));
        let gone = d.join("Not made");
        assert_eq!(create_with(&gone, true, &mut nothing, |_, _| sh::Outcome::Cancelled), Ok(false));
        assert_eq!(create_with(&gone, true, &mut nothing, |_, _| sh::Outcome::Done), Ok(false), "skipped");
        assert_eq!(create_with(&gone, true, &mut nothing, |_, _| sh::Outcome::Failed("why".into())), Err("why".into()));
        assert!(create_with(&gone, false, &mut |_| Err(std::io::ErrorKind::StorageFull.into()), |_, _| unreachable!()).is_err());
        fs::remove_dir_all(&d).unwrap();
    }
}
