use super::{wide, Path};

// Skip just the extension confirmation. A conflict or access error still goes to IFileOperation.
pub(super) fn change_extension(from: &Path, new: &str) -> bool {
    use windows_sys::Win32::Storage::FileSystem::MoveFileW;
    let name = Path::new(new);
    // Never turn a shell display name, path or device alias into a raw Win32 move.
    if name.file_name() != Some(name.as_os_str()) || new.contains([':', '\0']) || new.ends_with(['.', ' '])
        || from.extension() == name.extension() || !from.is_absolute() { return false; }
    let stem = new.split('.').next().unwrap_or("").trim_end().to_ascii_uppercase();
    if matches!(stem.as_str(), "CON" | "NUL" | "PRN" | "AUX" | "CONIN$" | "CONOUT$")
        || stem.strip_prefix("COM").or_else(|| stem.strip_prefix("LPT"))
            .is_some_and(|s| s.chars().count() == 1 && "0123456789¹²³".contains(s)) { return false; }
    use std::os::windows::fs::MetadataExt;
    let Ok(meta) = std::fs::symlink_metadata(from) else { return false };
    if !meta.is_file() || meta.file_attributes() & 0x400 != 0 { return false; }
    unsafe { MoveFileW(wide(&from.to_path_buf()).as_ptr(), wide(&from.with_file_name(new)).as_ptr()) != 0 }
}

#[test]
fn port_rename_collision() {
    let dir = std::env::temp_dir().join(format!("wr-ext-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let file = dir.join("a.txt");
    std::fs::write(&file, "first").unwrap();
    std::fs::write(dir.join("a.md"), "other").unwrap();
    assert!(!change_extension(&file, "a.md"));
    assert!(!change_extension(&file, "../a.rs"));
    for invalid in ["./a.csv", "x:stream.rs", "b.txt", "a.txt.", "NUL.xml", "com1.rs", "x\0.csv"] {
        assert!(!change_extension(&file, invalid), "{invalid}");
    }
    assert!(!change_extension(&dir, "folder.csv"));
    assert!(change_extension(&file, "тест.rs"));
    assert!(change_extension(&dir.join("тест.rs"), "a.md2"));
    assert!(change_extension(&dir.join("a.md2"), "a.rs"));
    assert_eq!(std::fs::read_to_string(dir.join("a.rs")).unwrap(), "first");
    assert_eq!(std::fs::read_to_string(dir.join("a.md")).unwrap(), "other");
    std::fs::remove_dir_all(dir).unwrap();
}
