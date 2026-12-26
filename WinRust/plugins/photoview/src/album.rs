use std::{ffi::OsStr, os::windows::ffi::OsStrExt, path::{Path, PathBuf}};
use winrust_common::files::name_key;

pub(super) fn pictures(dir: &Path) -> Vec<PathBuf> {
    use std::os::windows::fs::FileTypeExt;

    let entries = std::fs::read_dir(dir).into_iter().flatten().flatten();
    sorted(entries.filter_map(|entry| {
        let kind = entry.file_type().ok()?;
        let path = entry.path();
        ((kind.is_file() || kind.is_symlink_file()) && crate::is_pic(&path)).then_some(path)
    }))
}

fn sorted(files: impl Iterator<Item = PathBuf>) -> Vec<PathBuf> {
    let mut keyed: Vec<_> = files.map(|p| (p.file_name().map(|n| name_key(&n.to_string_lossy())), p)).collect();
    // Compare exact filename UTF-16 only when the Windows keys tie.
    keyed.sort_unstable_by(|(ka, a), (kb, b)| ka.cmp(kb).then_with(|| a.file_name().unwrap_or_default().encode_wide().cmp(b.file_name().unwrap_or_default().encode_wide())));
    keyed.into_iter().map(|(_, p)| p).collect()
}

pub(super) fn index_of(files: &[PathBuf], path: &OsStr) -> Option<usize> {
    // Case-sensitive folders can contain two names Windows sorts as equal.
    files.iter().position(|p| p.as_os_str() == path)
        .or_else(|| files.iter().position(|p| p.as_os_str().eq_ignore_ascii_case(path)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_album_skips_folders_named_like_pictures() {
        let dir = std::env::temp_dir().join(format!("photoview-album-{}", std::process::id()));
        std::fs::create_dir(&dir).unwrap();
        std::fs::create_dir(dir.join("2.jpg")).unwrap();
        for name in ["10.PNG", "1.jpg", "notes.txt"] {
            std::fs::write(dir.join(name), []).unwrap();
        }
        let files = pictures(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(files, [dir.join("1.jpg"), dir.join("10.PNG")]);
    }

    #[test]
    fn navigation_uses_the_folders_natural_name_order() {
        for expected in [["1.png", "2.png", "10.png"], ["été 02.jpg", "été 2.jpg", "été 10.jpg"]] {
            let files = sorted([expected[2], expected[0], expected[1]].into_iter().map(PathBuf::from));
            assert_eq!(files, expected.map(PathBuf::from));
        }

        let equal_keys = sorted(["photo2.JPG", "Photo2.jpg"].into_iter().map(PathBuf::from));
        assert_eq!(equal_keys, ["Photo2.jpg", "photo2.JPG"].map(PathBuf::from));
        assert_eq!(index_of(&equal_keys, OsStr::new("photo2.JPG")), Some(1));
        assert_eq!(index_of(&equal_keys, OsStr::new("PHOTO2.jpg")), Some(0));
    }
}
