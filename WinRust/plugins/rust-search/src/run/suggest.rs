use super::*;

pub(super) fn same_name(a: &str, b: &str) -> bool {
    if a.is_ascii() && b.is_ascii() { a.eq_ignore_ascii_case(b) } else { a.to_lowercase() == b.to_lowercase() }
}

/// Only a whole, unambiguous display name may stand in for a missing command.
pub fn app_row(line: &str, apps: &[winrust_common::apps::App]) -> Option<String> {
    let line = line.trim();
    if line.is_empty() || line.contains(['\\', '/', ':', '"']) { return None; }
    let mut matches = apps.iter().filter(|a| same_name(&a.name, line));
    let app = matches.next()?;
    matches.next().is_none().then(|| app.row.clone())
}

/// Read just the alias, without following it or enumerating installed packages.
pub fn alias_row(path: &str) -> Option<String> {
    use std::os::windows::{fs::{MetadataExt, OpenOptionsExt}, io::AsRawHandle};
    use windows_sys::Win32::{Storage::FileSystem::*, System::{IO::DeviceIoControl, Ioctl::FSCTL_GET_REPARSE_POINT}};
    if !path.as_bytes().last_chunk::<4>()?.eq_ignore_ascii_case(b".exe")
        || std::fs::symlink_metadata(path).ok()?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0 { return None; }
    let file = std::fs::File::options().access_mode(0).custom_flags(FILE_FLAG_OPEN_REPARSE_POINT).open(path).ok()?;
    let mut buf = [0u16; MAXIMUM_REPARSE_DATA_BUFFER_SIZE as usize / 2];
    let mut n = 0;
    unsafe {
        if DeviceIoControl(file.as_raw_handle(), FSCTL_GET_REPARSE_POINT, std::ptr::null(), 0,
            buf.as_mut_ptr().cast(), MAXIMUM_REPARSE_DATA_BUFFER_SIZE, &mut n, std::ptr::null_mut()) == 0 { return None; }
    }
    alias_target(&buf[..n as usize / 2])
}

pub(super) fn alias_target(data: &[u16]) -> Option<String> {
    use windows_sys::Win32::System::SystemServices::IO_REPARSE_TAG_APPEXECLINK;
    // Reparse header (8 bytes), version (4), then NUL-terminated package family and app id.
    let strings = data.get(6..)?;
    if u32::from(data[0]) | (u32::from(data[1]) << 16) != IO_REPARSE_TAG_APPEXECLINK { return None; }
    let mut fields = strings.split(|&c| c == 0);
    let family = fields.next()?;
    let id = fields.next()?;
    let app = id.strip_prefix(family)?.strip_prefix(&[u16::from(b'!')])?;
    if family.is_empty() || app.is_empty() || fields.next().is_none() { return None; }
    Some(format!("{}{}", winrust_common::apps::ROW_PREFIX, String::from_utf16(id).ok()?))
}

/// Program names from PATH and App Paths (without ".exe"), and installed app names from Start.
/// Sorted, no duplicates.
pub fn programs() -> Vec<String> {
    let mut v: Vec<String> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
        .unwrap_or_default()
        .iter()
        .filter_map(|d| std::fs::read_dir(d).ok())
        .flatten()
        .flatten()
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .chain(app_paths())
        .filter_map(|mut n| {
            if !n.as_bytes().last_chunk::<4>()?.eq_ignore_ascii_case(b".exe") { return None; }
            n.truncate(n.len() - 4);
            Some(n)
        })
        .chain(winrust_common::apps::catalog().iter().map(|a| a.name.clone()))
        .collect();
    v.sort_by_cached_key(|s| s.to_lowercase());
    v.dedup_by(|a, b| same_name(a, b));
    v
}

fn app_paths() -> Vec<String> {
    use windows_sys::Win32::System::Registry::{HKEY, HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, RegCloseKey, RegEnumKeyExW, RegOpenKeyExW};
    let sub: Vec<u16> = "Software\\Microsoft\\Windows\\CurrentVersion\\App Paths\0".encode_utf16().collect();
    let mut out = vec![];
    for root in [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER] {
        let mut k: HKEY = std::ptr::null_mut();
        if unsafe { RegOpenKeyExW(root, sub.as_ptr(), 0, KEY_READ, &mut k) } != 0 {
            continue;
        }
        for i in 0.. {
            let (mut buf, mut n) = ([0u16; 260], 260u32);
            if unsafe { RegEnumKeyExW(k, i, buf.as_mut_ptr(), &mut n, std::ptr::null(), std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut()) } != 0 {
                break;
            }
            out.push(String::from_utf16_lossy(&buf[..n as usize]));
        }
        unsafe { RegCloseKey(k) };
    }
    out
}

/// Where a suggestion row comes from (it decides the row's subtitle).
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Src {
    Typed,
    History,
    Folder,
    Known(usize), // index into KNOWN
    Program,      // from `programs()`
}

/// Rows for the typed text, best first: the text itself (Enter runs the selected row); history lines, known commands
/// and programs that start with it; history lines and known commands whose text or description contains it; the
/// entries of a typed folder (`C:\Us` → `C:\Users\`), read before by `read_folder`. Empty text: the recent history, topped
/// up with common commands.
pub fn suggest(text: &str, history: &[String], programs: &[String], folder: Option<&Folder>) -> Vec<(String, Src)> {
    let t = text.trim();
    let add = |s: &str, src: Src, out: &mut Vec<(String, Src)>| {
        if out.len() < 30 && !out.iter().any(|o| o.0.eq_ignore_ascii_case(s)) {
            out.push((s.to_string(), src));
        }
    };
    if t.is_empty() {
        let mut out = vec![];
        for h in history.iter().take(20) {
            add(h, Src::History, &mut out);
        }
        for (i, k) in KNOWN.iter().enumerate().take(POPULAR) {
            if out.len() < 7 {
                add(k.0, Src::Known(i), &mut out); // a new user sees what Run can do instead of a blank prompt
            }
        }
        return out;
    }
    let low = t.to_lowercase();
    let mut out = vec![(t.to_string(), Src::Typed)];
    for h in history.iter().filter(|h| h.to_lowercase().starts_with(&low)) {
        add(h, Src::History, &mut out);
    }
    for (i, k) in KNOWN.iter().enumerate().filter(|(_, k)| k.0.starts_with(&low)) {
        add(k.0, Src::Known(i), &mut out);
    }
    for p in programs.iter().filter(|p| {
        if p.is_ascii() { p.as_bytes().get(..low.len()).is_some_and(|s| s.eq_ignore_ascii_case(low.as_bytes())) }
        else { p.to_lowercase().starts_with(&low) }
    }).take(8) {
        add(p, Src::Program, &mut out);
    }
    for h in history.iter().filter(|h| h.to_lowercase().contains(&low)) {
        add(h, Src::History, &mut out);
    }
    if low.chars().count() >= 3 {
        // by what it does: "реестр" → regedit (short text would match half the list)
        for (i, k) in KNOWN.iter().enumerate().filter(|(_, k)| k.0.contains(&low) || k.1.to_lowercase().contains(&low) || k.2.to_lowercase().contains(&low) || k.3.to_lowercase().contains(&low) || k.4.to_lowercase().contains(&low) || k.5.to_lowercase().contains(&low) || k.6.to_lowercase().contains(&low) || winrust_common::tables::extra(k.2, k.2).to_lowercase().contains(&low)) {
            add(k.0, Src::Known(i), &mut out);
        }
    }
    if let (Some((dir, prefix)), Some(f)) = (typed_folder(t), folder) {
        let pl = prefix.to_lowercase();
        for n in f.names.iter().filter(|n| f.dir == dir && n.to_lowercase().starts_with(&pl)) {
            add(&format!("{dir}\\{n}"), Src::Folder, &mut out);
        }
    }
    out
}

/// The entries of a folder typed into Run: folders first, with a `\` at the end.
#[derive(Default)]
pub struct Folder {
    pub dir: String, // as typed
    pub names: Vec<String>,
}

/// The folder in a typed path, as typed, and the start of the name after it.
pub fn typed_folder(text: &str) -> Option<(&str, &str)> {
    text.trim().trim_start_matches('"').rsplit_once('\\')
}

/// Can take long (a sleeping disk, a server that does not answer): never on the card's thread.
pub fn read_folder(dir: String) -> Folder {
    let mut v: Vec<(bool, String, String)> = std::fs::read_dir(expand(&format!("{dir}\\"))).into_iter().flatten().flatten()
        .map(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            let d = e.file_type().is_ok_and(|t| t.is_dir());
            (!d, n.to_lowercase(), if d { n + "\\" } else { n })
        })
        .collect();
    v.sort();
    Folder { dir, names: v.into_iter().map(|x| x.2).collect() }
}

