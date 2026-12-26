use super::{Progress, archive::zip_now, copy::{copy_now, remove_entry}, walk::walk_in};
use crate::exact::*;
use std::{ffi::OsString, fs, io, os::windows::ffi::OsStringExt, path::{Path, PathBuf}};

struct Dir(PathBuf);
impl Drop for Dir {
    fn drop(&mut self) { let _ = fs::remove_dir_all(format!(r"\\?\{}", self.0.display())); }
}
fn dir(n: &str) -> Dir {
    let d = std::env::temp_dir().join(format!("winrust-exact-{n}-{}", std::process::id()));
    fs::create_dir_all(&d).unwrap();
    Dir(d)
}
fn put(p: &Path, text: &str) { fs::write(exact(p), text).unwrap(); }
fn text(p: &Path) -> Option<String> { read(p).ok().map(|b| String::from_utf8(b).unwrap()) }

#[test]
fn only_names_windows_would_change_get_the_literal_form() {
    for (p, want) in [(r"C:\a\foo.", r"\\?\C:\a\foo."), (r"C:\a \b", r"\\?\C:\a \b"), (r"C:/a/nul", r"\\?\C:\a\nul"), (r"\\s\d\x.", r"\\?\UNC\s\d\x."),
        (r"C:\a\Aux.h", r"\\?\C:\a\Aux.h"), (r"C:\a\b.txt", r"C:\a\b.txt"), (r"C:\..\x.", r"C:\..\x."), (r"foo.", "foo."), (r"C:\", r"C:\"), (r"C:\null", r"C:\null")] {
        assert_eq!(exact(Path::new(p)), Path::new(want));
    }
}

#[test]
fn deleting_foo_dot_leaves_foo() {
    let d = dir("del");
    let (plain, dot) = (d.0.join("foo"), d.0.join("foo."));
    put(&plain, "plain");
    put(&dot, "dot");
    remove_entry(&dot, false).unwrap();
    assert_eq!((text(&plain).as_deref(), text(&dot)), (Some("plain"), None));
    // a folder: the walk stays in it too
    create_dir_all(d.0.join("proj")).unwrap();
    create_dir_all(d.0.join("proj.")).unwrap();
    put(&d.0.join("proj").join("thesis.txt"), "years");
    let mut found = vec![];
    walk_in(&d.0.join("proj."), PathBuf::new(), &mut found, None, true).unwrap();
    assert_eq!(found.len(), 1);
}

#[test]
fn a_tree_is_copied_and_packed_with_both_names() {
    let d = dir("copy");
    let (src, to) = (d.0.join("src"), d.0.join("to"));
    create_dir_all(src.join("sub.")).unwrap();
    create_dir_all(&to).unwrap();
    for (n, t) in [("a", "one"), ("a.", "two"), ("a ", "three"), ("sub./x", "four")] { put(&src.join(n), t); }
    assert!(copy_now(&[src.clone(), src.join("a.")], &to, false, &Progress::new(String::new())).is_ok());
    for (n, t) in [("src/a", "one"), ("src/a.", "two"), ("src/a ", "three"), ("src/sub./x", "four"), ("a.", "two")] {
        assert_eq!(text(&to.join(n)).as_deref(), Some(t), "{n}");
    }
    assert!(copy_now(&[src.join("a.")], &to.join("src").join("sub."), true, &Progress::new(String::new())).is_ok());
    assert_eq!((text(&src.join("a")).as_deref(), text(&src.join("a."))), (Some("one"), None), "a move takes the file it copied");
    let zip = d.0.join("o.zip");
    zip_now(&[to.join("src")], &zip, &Progress::new(String::new())).unwrap();
    let mut z = zip::ZipArchive::new(File::open(&zip).unwrap()).unwrap();
    for (n, t) in [("src/a", "one"), ("src/a.", "two")] {
        assert_eq!(io::read_to_string(z.by_name(n).unwrap()).unwrap(), t, "{n}");
    }
}

#[test]
fn delete_walk_counts_each_file_by_its_own_size() {
    let d = dir("delsize");
    create_dir_all(d.0.join("sub")).unwrap();
    put(&d.0.join("a.txt"), "hello");
    put(&d.0.join("sub/b.bin"), &"x".repeat(1000));
    let mut found = vec![];
    walk_in(&d.0, PathBuf::new(), &mut found, None, true).unwrap();
    let files: Vec<_> = found.iter().filter(|e| e.2.is_some()).collect();
    assert_eq!(files.len(), 2);
    for (p, _, size) in &files {
        assert_eq!(*size, Some(symlink_metadata(p).unwrap().len()), "{}", p.display());
    }
    assert_eq!(found.iter().filter(|e| e.2.is_none()).count(), 2, "the root and its subfolder");
}

#[test]
fn a_broken_name_is_never_taken_for_its_neighbour() {
    let d = dir("half");
    let bad = d.0.join(OsString::from_wide(&[b'a' as u16, 0xD83D]));
    let shown = show_name(bad.file_name().unwrap());
    assert_eq!(shown, "a\u{FFFD}D83D");
    put(&bad, "bad");
    put(&d.0.join("a\u{FFFD}"), "neighbour");
    assert_eq!(row_path(&d.0, &shown), bad);
    assert_eq!(row_path(&d.0, "a\u{FFFD}"), d.0.join("a\u{FFFD}"));
    put(&d.0.join(&shown), "looks the same");
    assert!(symlink_metadata(row_path(&d.0, &shown)).is_err(), "not known which one: neither");
}

#[test]
fn the_shell_is_not_asked_about_a_name_it_would_change() {
    let d = dir("shell");
    put(&d.0.join("foo"), "plain");
    put(&d.0.join("foo."), "dot");
    let _ = unsafe { windows::Win32::System::Ole::OleInitialize(None) };
    let r = crate::sh::fileop(std::ptr::null_mut(), crate::sh::Op::Erase, &[d.0.join("foo.")], &d.0);
    assert!(matches!(r, crate::sh::Outcome::Failed(e) if e.contains("Shift+Delete")));
    assert_eq!(rename_in_place(&d.0.join("foo."), "foo").unwrap_err().raw_os_error(), Some(183));
    assert!([r"..\x", r"sub\x", "", "..", "C:x"].iter().all(|n| rename_in_place(&d.0.join("foo."), n).is_err()));
    assert_eq!(rename_in_place(&d.0.join("foo."), "bar. ").unwrap(), "bar");
    assert_eq!((text(&d.0.join("foo")).as_deref(), text(&d.0.join("bar")).as_deref()), (Some("plain"), Some("dot")));
}
