//! Is the program of an app entry uninstalled? Some uninstallers leave the Start Menu shortcut behind (#2092).

/// `file` (a full path) is certainly not there any more: its drive is a fixed one that is present, and says so. A file on an
/// unplugged, removable or network drive, or one that cannot be asked about, is not gone. Asks the disk: not on a window thread.
pub fn is_gone(file: &str) -> bool {
    const DRIVE_FIXED: u32 = 3;
    let fixed = |root: &str| {
        let root: Vec<u16> = root.encode_utf16().chain([0]).collect();
        unsafe { windows_sys::Win32::Storage::FileSystem::GetDriveTypeW(root.as_ptr()) == DRIVE_FIXED }
    };
    let link = |dir: &str| std::fs::symlink_metadata(dir).is_ok_and(|m| m.file_type().is_symlink());
    gone_by(file, fixed, |p| std::path::Path::new(p).try_exists().ok(), link)
}

/// The rule of [`is_gone`]. `fixed`: the drive ("C:\") is a fixed one, `exists`: None = no answer, `link`: the folder is a
/// junction or a symbolic link.
fn gone_by(file: &str, fixed: impl Fn(&str) -> bool, exists: impl Fn(&str) -> Option<bool>, link: impl Fn(&str) -> bool) -> bool {
    let b = file.as_bytes();
    if b.len() < 4 || !b[0].is_ascii_alphabetic() || b[1..3] != *b":\\" || !fixed(&file[..3]) {
        return false;
    }
    // Windows Installer's shortcuts name an icon in here, not the program
    if file.to_lowercase().contains(r"\windows\installer\") || exists(file) != Some(false) {
        return false;
    }
    // a shortcut made by a 32-bit installer can say %ProgramFiles%, which is the other folder for us
    const PF: &str = r"Program Files\";
    let other = file.get(3..3 + PF.len()).filter(|d| d.eq_ignore_ascii_case(PF)).map(|_| format!(r"{}Program Files (x86)\{}", &file[..3], &file[3 + PF.len()..]));
    if other.is_some_and(|p| exists(&p) != Some(false)) {
        return false;
    }
    // a folder on the way may lead to a drive that is unplugged
    !file.match_indices('\\').skip(1).any(|(i, _)| link(&file[..i]))
}

#[cfg(test)]
mod tests {
    use super::gone_by;

    #[test]
    fn only_a_missing_file_on_a_present_fixed_drive_is_gone() {
        let there = [r"C:\Program Files\HandBrake\HandBrake.exe", r"C:\Program Files (x86)\Old\old.exe"];
        let gone = |p: &str| gone_by(p, |d| d == r"C:\", |p| if p.contains("Locked") { None } else { Some(there.contains(&p)) }, |d| d == r"C:\Games");
        assert!(!gone(there[0]));
        assert!(gone(r"C:\Program Files\Other\other.exe"));
        assert!(!gone(r"C:\Program Files\Old\old.exe"), "it is in Program Files (x86)");
        assert!(!gone(r"E:\Tools\tool.exe"), "an unplugged, removable or network drive");
        assert!(!gone(r"\\server\share\tool.exe"));
        assert!(!gone(r"C:\Locked\tool.exe"), "no answer");
        assert!(!gone(r"C:\Games\Quake\quake.exe"), "below a junction");
        assert!(!gone(r"C:\Windows\Installer\{A1B2}\app.ico"));
        for odd in ["", "C:", r"C:\", "tool.exe", r"%ProgramFiles%\a.exe", "é:\\a.exe"] {
            assert!(!gone(odd), "{odd:?}");
        }
    }
}
