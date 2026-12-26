//! Built-in file manager window ("Files").
//!
//! Runs as `topbar.exe --files [path]` in its own process so every folder opens
//! in a normal top-level window that the dock and Alt+Tab track like any app.
//! Folders, drives, This PC and the Recycle Bin all open here instead of
//! explorer.exe.

use crate::{win, FileRow, FilesWindow, MenuEntry, SideBarItem};
use slint::{ComponentHandle, Model, ModelRc, PhysicalPosition, SharedString, VecModel};
use std::{
    cell::RefCell,
    cmp::Ordering,
    collections::{HashMap, HashSet},
    fs, io,
    path::{Path, PathBuf},
    rc::Rc,
    time::SystemTime,
};
use windows_sys::Win32::{
    Storage::FileSystem::{
        GetDiskFreeSpaceExW, GetDriveTypeW, GetFileAttributesW, GetLogicalDrives,
        GetVolumeInformationW, FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_HIDDEN,
        FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_SYSTEM, INVALID_FILE_ATTRIBUTES,
    },
    UI::Shell::{
        SHGetFileInfoW, SHGetKnownFolderPath, FOLDERID_Desktop, FOLDERID_Documents,
        FOLDERID_Downloads, FOLDERID_Music, FOLDERID_Pictures, FOLDERID_Profile, FOLDERID_Videos,
        SHFILEINFOW, SHGFI_TYPENAME, SHGFI_USEFILEATTRIBUTES,
    },
    UI::WindowsAndMessaging::{MessageBoxW, IDYES, MB_DEFBUTTON2, MB_ICONWARNING, MB_YESNO},
};

pub const THIS_PC: &str = "shell:MyComputerFolder";
pub const RECYCLE_BIN: &str = "shell:RecycleBinFolder";

const DRIVE_REMOVABLE: u32 = 2;
const DRIVE_FIXED: u32 = 3;
const DRIVE_REMOTE: u32 = 4;
const DRIVE_CDROM: u32 = 5;
const DRIVE_RAMDISK: u32 = 6;

// ---------------------------------------------------------------------------
// Entry points used by the shell itself
// ---------------------------------------------------------------------------

/// Opens `target` in a new Files window (a separate process).
pub fn launch(target: &str) {
    let target = target.trim();
    let arg = if target.is_empty() { THIS_PC } else { target };
    if let Ok(exe) = std::env::current_exe() {
        let _ = std::process::Command::new(exe)
            .arg("--files")
            .arg(arg)
            .spawn();
    }
}

/// True when `path` should open in the built-in file manager instead of ShellExecute.
pub fn open_if_folder(path: &str) -> bool {
    if path.trim().is_empty() {
        return false;
    }
    let Some(location) = parse_location(path) else {
        return false;
    };
    launch(&location.target());
    true
}

// ---------------------------------------------------------------------------
// Locations, known folders and target parsing
// ---------------------------------------------------------------------------

#[derive(Clone, PartialEq, Eq)]
enum Location {
    Folder(PathBuf),
    ThisPc,
    Recycle,
}

impl Location {
    fn target(&self) -> String {
        match self {
            Location::Folder(path) => path.to_string_lossy().into_owned(),
            Location::ThisPc => THIS_PC.to_string(),
            Location::Recycle => RECYCLE_BIN.to_string(),
        }
    }

    fn same(&self, other: &Location) -> bool {
        match (self, other) {
            (Location::Folder(a), Location::Folder(b)) => same_path(a, b),
            (Location::ThisPc, Location::ThisPc) | (Location::Recycle, Location::Recycle) => true,
            _ => false,
        }
    }

    fn display_name(&self) -> String {
        match self {
            Location::Folder(path) => path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| {
                    let s = path.to_string_lossy();
                    let trimmed = s.trim_end_matches('\\');
                    if trimmed.is_empty() {
                        s.into_owned()
                    } else {
                        trimmed.to_string()
                    }
                }),
            Location::ThisPc => "This PC".to_string(),
            Location::Recycle => "Recycle Bin".to_string(),
        }
    }

    fn address(&self) -> String {
        match self {
            Location::Folder(path) => path.to_string_lossy().into_owned(),
            Location::ThisPc => "This PC".to_string(),
            Location::Recycle => "Recycle Bin".to_string(),
        }
    }
}

fn same_path(a: &Path, b: &Path) -> bool {
    let key = |p: &Path| {
        let mut s = p.to_string_lossy().replace('/', "\\").to_ascii_lowercase();
        while s.len() > 3 && s.ends_with('\\') {
            s.pop();
        }
        s
    };
    key(a) == key(b)
}

fn same_path_str(a: &str, b: &str) -> bool {
    same_path(Path::new(a), Path::new(b))
}

fn home_dir() -> Option<PathBuf> {
    known_folder(&FOLDERID_Profile).or_else(|| std::env::var_os("USERPROFILE").map(PathBuf::from))
}

fn known_folder(id: &windows_sys::core::GUID) -> Option<PathBuf> {
    #[link(name = "ole32")]
    extern "system" {
        fn CoTaskMemFree(pv: *const core::ffi::c_void);
    }
    unsafe {
        let mut ptr: *mut u16 = std::ptr::null_mut();
        if SHGetKnownFolderPath(id, 0, std::ptr::null_mut(), &mut ptr) < 0 || ptr.is_null() {
            return None;
        }
        let mut len = 0usize;
        while *ptr.add(len) != 0 {
            len += 1;
        }
        let value = String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len));
        CoTaskMemFree(ptr as *const core::ffi::c_void);
        (!value.is_empty()).then(|| PathBuf::from(value))
    }
}

fn known_shell_folder(id: &windows_sys::core::GUID, fallback_sub: &str) -> Option<PathBuf> {
    known_folder(id)
        .filter(|p| p.is_dir())
        .or_else(|| home_dir().map(|h| h.join(fallback_sub)).filter(|p| p.is_dir()))
}

/// The standard user folders shown in the sidebar and in This PC.
fn user_folders() -> Vec<(&'static str, &'static str, PathBuf)> {
    let defs: [(&str, &str, &windows_sys::core::GUID, &str); 6] = [
        ("Desktop", "\u{e8b7}", &FOLDERID_Desktop, "Desktop"),
        ("Downloads", "\u{e896}", &FOLDERID_Downloads, "Downloads"),
        ("Documents", "\u{e8a5}", &FOLDERID_Documents, "Documents"),
        ("Pictures", "\u{e8b9}", &FOLDERID_Pictures, "Pictures"),
        ("Music", "\u{e8d6}", &FOLDERID_Music, "Music"),
        ("Videos", "\u{e714}", &FOLDERID_Videos, "Videos"),
    ];
    defs.into_iter()
        .filter_map(|(label, icon, id, sub)| {
            known_shell_folder(id, sub).map(|path| (label, icon, path))
        })
        .collect()
}

fn expand_env(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        if let Some(end) = after.find('%') {
            let name = &after[..end];
            if !name.is_empty()
                && name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '(' || c == ')')
            {
                if let Ok(value) = std::env::var(name) {
                    out.push_str(&value);
                    rest = &after[end + 1..];
                    continue;
                }
            }
        }
        out.push('%');
        rest = after;
    }
    out.push_str(rest);
    out
}

fn clean_target(raw: &str) -> String {
    let mut t = raw.trim();
    if t.len() >= 2 && t.starts_with('"') && t.ends_with('"') {
        t = &t[1..t.len() - 1];
    }
    let expanded = expand_env(t);
    let t = expanded.trim().to_string();
    let bytes = t.as_bytes();
    if bytes.len() == 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic() {
        return format!("{}\\", t);
    }
    t
}

fn shell_alias(target: &str) -> Option<Location> {
    let t = target.trim().trim_end_matches('\\');
    let lower = t.to_ascii_lowercase();
    match lower.as_str() {
        "shell:recyclebinfolder" | "::{645ff040-5081-101b-9f08-00aa002f954e}" | "recycle bin" => {
            return Some(Location::Recycle);
        }
        "shell:mycomputerfolder"
        | "::{20d04fe0-3aea-1069-a2d8-08002b30309d}"
        | "shell:drivefolder"
        | "this pc" => {
            return Some(Location::ThisPc);
        }
        _ => {}
    }
    let folder = match lower.as_str() {
        "shell:profile" | "shell:usersfilesfolder" => home_dir(),
        "shell:desktop" => known_shell_folder(&FOLDERID_Desktop, "Desktop"),
        "shell:personal" | "shell:mydocuments" | "shell:documents" => {
            known_shell_folder(&FOLDERID_Documents, "Documents")
        }
        "shell:downloads" => known_shell_folder(&FOLDERID_Downloads, "Downloads"),
        "shell:my pictures" | "shell:mypictures" | "shell:pictures" => {
            known_shell_folder(&FOLDERID_Pictures, "Pictures")
        }
        "shell:my music" | "shell:mymusic" | "shell:music" => {
            known_shell_folder(&FOLDERID_Music, "Music")
        }
        "shell:my video" | "shell:myvideos" | "shell:videos" => {
            known_shell_folder(&FOLDERID_Videos, "Videos")
        }
        _ => None,
    };
    folder.map(Location::Folder)
}

fn parse_location(raw: &str) -> Option<Location> {
    let target = clean_target(raw);
    if target.is_empty() {
        return None;
    }
    if let Some(location) = shell_alias(&target) {
        return Some(location);
    }
    let path = PathBuf::from(&target);
    let absolute = if path.is_absolute() {
        path
    } else {
        std::env::current_dir().ok()?.join(path)
    };
    absolute.is_dir().then_some(Location::Folder(absolute))
}

// ---------------------------------------------------------------------------
// Entry model and filesystem/browse listing
// ---------------------------------------------------------------------------

#[derive(Clone)]
struct Entry {
    name: String,
    /// Primary key / target path of the item (filesystem path, or shell parsing name).
    path: String,
    fs_path: Option<String>,
    parsing: Option<String>,
    is_dir: bool,
    size: u64,
    modified: Option<SystemTime>,
    kind: String,
    group: u8,
    size_text: String,
    modified_text: String,
    icon: slint::Image,
}

fn extension_of(name: &str) -> String {
    Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .filter(|e| !e.is_empty())
        .map(|e| format!(".{}", e))
        .unwrap_or_default()
}

fn shell_type_name(ext: &str) -> Option<String> {
    thread_local! {
        static CACHE: RefCell<HashMap<String, Option<String>>> = RefCell::new(HashMap::new());
    }
    let key = ext.to_ascii_lowercase();
    CACHE.with(|cache| {
        cache
            .borrow_mut()
            .entry(key)
            .or_insert_with(|| {
                let dummy = format!("file{}", ext);
                let wide: Vec<u16> = dummy.encode_utf16().chain(Some(0)).collect();
                unsafe {
                    let mut info: SHFILEINFOW = std::mem::zeroed();
                    let res = SHGetFileInfoW(
                        wide.as_ptr(),
                        FILE_ATTRIBUTE_NORMAL,
                        &mut info,
                        std::mem::size_of::<SHFILEINFOW>() as u32,
                        SHGFI_TYPENAME | SHGFI_USEFILEATTRIBUTES,
                    );
                    if res == 0 {
                        return None;
                    }
                    let len = info
                        .szTypeName
                        .iter()
                        .position(|&c| c == 0)
                        .unwrap_or(info.szTypeName.len());
                    let name = String::from_utf16_lossy(&info.szTypeName[..len])
                        .trim()
                        .to_string();
                    (!name.is_empty()).then_some(name)
                }
            })
            .clone()
    })
}

fn kind_name(ext: &str) -> String {
    let lower = ext.to_ascii_lowercase();
    let known = match lower.as_str() {
        "" => Some("File"),
        ".exe" | ".com" => Some("Application"),
        ".lnk" => Some("Shortcut"),
        ".url" => Some("Internet Shortcut"),
        ".ico" => Some("Icon"),
        ".txt" => Some("Text Document"),
        ".pdf" => Some("PDF File"),
        ".zip" => Some("Compressed (zipped) Folder"),
        ".rar" => Some("RAR File"),
        ".7z" => Some("7z File"),
        ".png" => Some("PNG File"),
        ".jpg" | ".jpeg" => Some("JPEG Image"),
        ".gif" => Some("GIF Image"),
        ".bmp" => Some("BMP Image"),
        ".webp" => Some("WebP Image"),
        ".svg" => Some("SVG File"),
        ".mp3" => Some("MP3 File"),
        ".wav" => Some("Wave Sound"),
        ".flac" => Some("FLAC File"),
        ".mp4" => Some("MP4 File"),
        ".mkv" => Some("MKV File"),
        ".avi" => Some("AVI File"),
        ".doc" | ".docx" => Some("Microsoft Word Document"),
        ".xls" | ".xlsx" => Some("Microsoft Excel Worksheet"),
        ".ppt" | ".pptx" => Some("Microsoft PowerPoint Presentation"),
        ".dll" => Some("Application Extension"),
        ".sys" => Some("System File"),
        ".ini" => Some("Configuration Settings"),
        ".bat" | ".cmd" => Some("Windows Command Script"),
        ".ps1" => Some("PowerShell Script"),
        ".msi" => Some("Windows Installer Package"),
        ".iso" => Some("Disc Image File"),
        ".rs" => Some("Rust Source File"),
        _ => None,
    };
    if let Some(name) = known {
        return name.to_string();
    }
    if lower.is_empty() {
        return "File".to_string();
    }
    shell_type_name(&lower).unwrap_or_else(|| {
        format!("{} File", lower.trim_start_matches('.').to_ascii_uppercase())
    })
}

fn format_time(time: SystemTime) -> String {
    let dt: chrono::DateTime<chrono::Local> = time.into();
    dt.format("%-m/%-d/%Y %-I:%M %p").to_string()
}

fn format_size(bytes: u64) -> String {
    if bytes < 1024 {
        return format!("{} B", bytes);
    }
    let units = ["KB", "MB", "GB", "TB", "PB"];
    let mut value = bytes as f64 / 1024.0;
    let mut idx = 0usize;
    while value >= 1024.0 && idx + 1 < units.len() {
        value /= 1024.0;
        idx += 1;
    }
    if value >= 100.0 {
        format!("{:.0} {}", value, units[idx])
    } else if value >= 10.0 {
        format!("{:.1} {}", value, units[idx])
    } else {
        format!("{:.2} {}", value, units[idx])
    }
}

fn icon_for_file(path: &str, ext: &str, is_dir: bool) -> slint::Image {
    if is_dir {
        return win::file_icon(path)
            .or_else(|| win::file_icon_for_ext("", FILE_ATTRIBUTE_DIRECTORY))
            .unwrap_or_default();
    }
    let lower = ext.to_ascii_lowercase();
    if ext.is_empty() {
        return win::file_icon(path).unwrap_or_default();
    }
    if matches!(lower.as_str(), ".exe" | ".lnk" | ".ico" | ".cur" | ".msi" | ".scr") {
        if let Some(image) = win::file_icon(path) {
            return image;
        }
    }
    win::file_icon_for_ext(ext, FILE_ATTRIBUTE_NORMAL)
        .or_else(|| win::file_icon(path))
        .unwrap_or_default()
}

fn list_folder(dir: &Path, show_hidden: bool) -> Result<Vec<Entry>, String> {
    let rd = fs::read_dir(dir).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for entry in rd.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.is_empty() {
            continue;
        }
        let path = entry.path();
        let path_str = path.to_string_lossy().into_owned();
        let wide: Vec<u16> = path_str.encode_utf16().chain(Some(0)).collect();
        let attrs = unsafe { GetFileAttributesW(wide.as_ptr()) };
        let hidden = attrs != INVALID_FILE_ATTRIBUTES
            && (attrs & (FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM)) != 0;
        if hidden && !show_hidden {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        let is_dir = meta.is_dir();
        let ext = extension_of(&name);
        let kind = if is_dir {
            "File folder".to_string()
        } else {
            kind_name(&ext)
        };
        let modified = meta.modified().ok();
        let modified_text = modified.map(format_time).unwrap_or_default();
        let size = if is_dir { 0 } else { meta.len() };
        let size_text = if is_dir { String::new() } else { format_size(size) };
        let icon = icon_for_file(&path_str, &ext, is_dir);
        out.push(Entry {
            name,
            path: path_str.clone(),
            fs_path: Some(path_str),
            parsing: None,
            is_dir,
            size,
            modified,
            kind,
            group: 0,
            size_text,
            modified_text,
            icon,
        });
    }
    Ok(out)
}

struct DriveInfo {
    root: String,
    display: String,
    kind: String,
    size_text: String,
    free: u64,
}

fn drives() -> Vec<DriveInfo> {
    let mask = unsafe { GetLogicalDrives() };
    let mut out = Vec::new();
    for i in 0..26u32 {
        if mask & (1 << i) == 0 {
            continue;
        }
        let letter = (b'A' + i as u8) as char;
        let root = format!("{}:\\", letter);
        let wide: Vec<u16> = root.encode_utf16().chain(Some(0)).collect();
        let dtype = unsafe { GetDriveTypeW(wide.as_ptr()) };
        let kind = match dtype {
            DRIVE_REMOVABLE => "Removable Disk",
            DRIVE_FIXED => "Local Disk",
            DRIVE_REMOTE => "Network Drive",
            DRIVE_CDROM => "CD Drive",
            DRIVE_RAMDISK => "RAM Disk",
            _ => continue,
        };
        let mut volume = [0u16; 261];
        let mut fsname = [0u16; 32];
        let has_volume = unsafe {
            GetVolumeInformationW(
                wide.as_ptr(),
                volume.as_mut_ptr(),
                volume.len() as u32,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                fsname.as_mut_ptr(),
                fsname.len() as u32,
            )
        } != 0;
        let label = if has_volume {
            let len = volume
                .iter()
                .position(|&c| c == 0)
                .unwrap_or(volume.len());
            String::from_utf16_lossy(&volume[..len])
                .trim()
                .to_string()
        } else {
            String::new()
        };
        let colon = format!("{}:", letter);
        let display = if label.is_empty() {
            format!("{} ({})", kind, colon)
        } else {
            format!("{} ({})", label, colon)
        };
        let mut free_avail = 0u64;
        let mut total = 0u64;
        let mut free = 0u64;
        let size_ok = unsafe {
            GetDiskFreeSpaceExW(wide.as_ptr(), &mut free_avail, &mut total, &mut free)
        } != 0;
        let (size_text, free) = if size_ok && total > 0 {
            (
                format!("{} free of {}", format_size(free), format_size(total)),
                free,
            )
        } else {
            (String::new(), 0)
        };
        out.push(DriveInfo {
            root,
            display,
            kind: kind.to_string(),
            size_text,
            free,
        });
    }
    out
}

fn list_this_pc() -> Vec<Entry> {
    let mut out = Vec::new();
    for (label, _, path) in user_folders() {
        let path_str = path.to_string_lossy().into_owned();
        let icon = icon_for_file(&path_str, "", true);
        out.push(Entry {
            name: label.to_string(),
            path: path_str.clone(),
            fs_path: Some(path_str),
            parsing: None,
            is_dir: true,
            size: 0,
            modified: None,
            kind: "File folder".to_string(),
            group: 0,
            size_text: String::new(),
            modified_text: String::new(),
            icon,
        });
    }
    for drive in drives() {
        let icon = icon_for_file(&drive.root, "", true);
        out.push(Entry {
            name: drive.display,
            path: drive.root.clone(),
            fs_path: Some(drive.root),
            parsing: None,
            is_dir: true,
            size: drive.free,
            modified: None,
            kind: drive.kind,
            group: 1,
            size_text: drive.size_text,
            modified_text: String::new(),
            icon,
        });
    }
    out
}

fn list_recycle() -> Vec<Entry> {
    let mut out = Vec::new();
    for item in win::recycle_bin_items() {
        let meta = item
            .fs_path
            .as_deref()
            .and_then(|p| fs::metadata(p).ok());
        let is_dir = meta.as_ref().map(|m| m.is_dir()).unwrap_or(false);
        let ext = extension_of(&item.name);
        let kind = if is_dir {
            "File folder".to_string()
        } else {
            kind_name(&ext)
        };
        let modified = meta.as_ref().and_then(|m| m.modified().ok());
        let modified_text = modified.map(format_time).unwrap_or_default();
        let size = if is_dir {
            0
        } else {
            meta.as_ref().map(|m| m.len()).unwrap_or(0)
        };
        let size_text = if meta.is_some() && !is_dir {
            format_size(size)
        } else {
            String::new()
        };
        let icon_path = item
            .fs_path
            .as_deref()
            .unwrap_or(&item.parsing)
            .to_string();
        let icon = icon_for_file(&icon_path, &ext, is_dir);
        out.push(Entry {
            name: item.name,
            path: item.parsing.clone(),
            fs_path: item.fs_path,
            parsing: Some(item.parsing),
            is_dir,
            size,
            modified,
            kind,
            group: 0,
            size_text,
            modified_text,
            icon,
        });
    }
    out
}

fn load_entries(location: &Location, show_hidden: bool) -> Result<Vec<Entry>, String> {
    match location {
        Location::Folder(path) => list_folder(path, show_hidden),
        Location::ThisPc => Ok(list_this_pc()),
        Location::Recycle => Ok(list_recycle()),
    }
}

// ---------------------------------------------------------------------------
// UI state
// ---------------------------------------------------------------------------

struct State {
    location: Location,
    history: Vec<Location>,
    index: usize,
    all: Vec<Entry>,
    /// Indices into `all`, after search filter and sort, in display order.
    shown: Vec<usize>,
    selected: HashSet<String>,
    cursor: Option<usize>,
    anchor: Option<usize>,
    sort_column: i32,
    sort_desc: bool,
    show_hidden: bool,
    search: String,
    rename_target: Option<Entry>,
    note: String,
    busy: bool,
}

#[derive(Clone)]
struct Ctx {
    ui: slint::Weak<FilesWindow>,
    state: Rc<RefCell<State>>,
    rows: Rc<VecModel<FileRow>>,
    sidebar: Rc<VecModel<SideBarItem>>,
    menu: Rc<VecModel<MenuEntry>>,
    /// Background completions polled on the UI thread by a persistent timer.
    pending: Rc<RefCell<Vec<Box<dyn FnMut() -> Option<Box<dyn FnOnce(&Ctx)>>>>>>,
}

impl Ctx {
    fn ui(&self) -> Option<FilesWindow> {
        self.ui.upgrade()
    }
}

fn make_row(e: &Entry, selected: bool) -> FileRow {
    FileRow {
        name: e.name.clone().into(),
        path: e.path.clone().into(),
        icon: e.icon.clone(),
        is_dir: e.is_dir,
        size: e.size_text.clone().into(),
        modified: e.modified_text.clone().into(),
        kind: e.kind.clone().into(),
        selected,
    }
}

fn natural_cmp_ci(a: &str, b: &str) -> Ordering {
    let av: Vec<char> = a.to_lowercase().chars().collect();
    let bv: Vec<char> = b.to_lowercase().chars().collect();
    let (mut i, mut j) = (0usize, 0usize);
    while i < av.len() && j < bv.len() {
        let ca = av[i];
        let cb = bv[j];
        if ca.is_ascii_digit() && cb.is_ascii_digit() {
            let si = i;
            while i < av.len() && av[i].is_ascii_digit() {
                i += 1;
            }
            let sj = j;
            while j < bv.len() && bv[j].is_ascii_digit() {
                j += 1;
            }
            let na: String = av[si..i].iter().collect();
            let nb: String = bv[sj..j].iter().collect();
            let ta = na.trim_start_matches('0');
            let tb = nb.trim_start_matches('0');
            let o = ta
                .len()
                .cmp(&tb.len())
                .then_with(|| ta.cmp(tb))
                .then_with(|| na.len().cmp(&nb.len()));
            if o != Ordering::Equal {
                return o;
            }
        } else {
            let o = ca.cmp(&cb);
            if o != Ordering::Equal {
                return o;
            }
            i += 1;
            j += 1;
        }
    }
    av.len().cmp(&bv.len())
}

fn cmp_column(a: &Entry, b: &Entry, column: i32, desc: bool) -> Ordering {
    let rev = |o: Ordering| if desc { o.reverse() } else { o };
    match column {
        0 => rev(natural_cmp_ci(&a.name, &b.name))
            .then_with(|| a.path.cmp(&b.path)),
        1 => {
            let primary = match (&a.modified, &b.modified) {
                (Some(ta), Some(tb)) => rev(ta.cmp(tb)),
                (Some(_), None) => Ordering::Less,
                (None, Some(_)) => Ordering::Greater,
                (None, None) => Ordering::Equal,
            };
            primary.then_with(|| natural_cmp_ci(&a.name, &b.name))
        }
        2 => rev(natural_cmp_ci(&a.kind, &b.kind)).then_with(|| natural_cmp_ci(&a.name, &b.name)),
        3 => rev(a.size.cmp(&b.size)).then_with(|| natural_cmp_ci(&a.name, &b.name)),
        _ => natural_cmp_ci(&a.name, &b.name),
    }
}

fn rebuild_shown(st: &mut State) {
    let query = st.search.trim().to_lowercase();
    let col = st.sort_column;
    let desc = st.sort_desc;
    let mut idxs: Vec<usize> = st
        .all
        .iter()
        .enumerate()
        .filter(|(_, e)| query.is_empty() || e.name.to_lowercase().contains(&query))
        .map(|(i, _)| i)
        .collect();
    idxs.sort_by(|&ia, &ib| {
        let a = &st.all[ia];
        let b = &st.all[ib];
        a.group
            .cmp(&b.group)
            .then_with(|| (!a.is_dir).cmp(&(!b.is_dir)))
            .then_with(|| cmp_column(a, b, col, desc))
    });
    st.shown = idxs;
}

fn rebuild_rows(st: &State, rows: &VecModel<FileRow>) {
    let data: Vec<FileRow> = st
        .shown
        .iter()
        .map(|&ei| {
            let e = &st.all[ei];
            make_row(e, st.selected.contains(&e.path))
        })
        .collect();
    rows.set_vec(data);
}

fn selected_entries(st: &State) -> Vec<Entry> {
    st.shown
        .iter()
        .filter_map(|&ei| {
            let e = &st.all[ei];
            st.selected.contains(&e.path).then(|| e.clone())
        })
        .collect()
}

fn first_selected_shown(st: &State) -> Option<usize> {
    st.shown
        .iter()
        .position(|&ei| st.selected.contains(&st.all[ei].path))
}

fn rebuild_sidebar(st: &State, sidebar: &VecModel<SideBarItem>) {
    let mut items: Vec<SideBarItem> = Vec::new();
    let active_of = |target: &str| -> bool {
        parse_location(target)
            .map(|loc| loc.same(&st.location))
            .unwrap_or(false)
    };
    let mut push = |label: &str, icon: &str, target: String| {
        let active = active_of(&target);
        items.push(SideBarItem {
            label: label.into(),
            icon: icon.into(),
            target: target.into(),
            active,
        });
    };
    if let Some(home) = home_dir().filter(|p| p.is_dir()) {
        push("Home", "\u{e80f}", home.to_string_lossy().into_owned());
    }
    for (label, icon, path) in user_folders() {
        push(label, icon, path.to_string_lossy().into_owned());
    }
    push("This PC", "\u{e7f4}", THIS_PC.to_string());
    push("Recycle Bin", "\u{e74d}", RECYCLE_BIN.to_string());
    sidebar.set_vec(items);
}

fn update_status(ui: &FilesWindow, st: &State) {
    let total = st.shown.len();
    let selected = st
        .shown
        .iter()
        .filter(|&&ei| st.selected.contains(&st.all[ei].path))
        .count();
    let mut text = format!("{} item{}", total, if total == 1 { "" } else { "s" });
    if selected > 0 {
        text.push_str(&format!("  |  {} selected", selected));
    }
    if !st.note.is_empty() {
        text.push_str("  |  ");
        text.push_str(&st.note);
    }
    ui.set_status(text.into());
}

fn sync_chrome(ui: &FilesWindow, st: &State) {
    ui.set_address(st.location.address().into());
    ui.set_window_title(format!("Files — {}", st.location.display_name()).into());
    ui.set_can_back(st.index > 0);
    ui.set_can_forward(st.index + 1 < st.history.len());
    ui.set_can_up(!matches!(&st.location, Location::ThisPc));
    ui.set_can_paste(matches!(&st.location, Location::Folder(_)) && win::clipboard_has_files());
    ui.set_show_hidden(st.show_hidden);
    ui.set_is_recycle(matches!(&st.location, Location::Recycle));
    ui.set_sort_column(st.sort_column);
    ui.set_sort_desc(st.sort_desc);
    ui.set_busy(st.busy);
    let empty = if !st.search.trim().is_empty() {
        "No items match your search."
    } else {
        match &st.location {
            Location::Recycle => "Recycle Bin is empty",
            Location::ThisPc => "No drives found",
            Location::Folder(_) => "This folder is empty",
        }
    };
    ui.set_empty_message(empty.into());
}

fn apply_selection(ui: &FilesWindow, st: &State, rows: &VecModel<FileRow>) {
    for (i, &ei) in st.shown.iter().enumerate() {
        let e = &st.all[ei];
        rows.set_row_data(i, make_row(e, st.selected.contains(&e.path)));
    }
    update_status(ui, st);
}

// ---------------------------------------------------------------------------
// Navigation and reloading
// ---------------------------------------------------------------------------

fn go(ctx: &Ctx, loc: Location) {
    let Some(ui) = ctx.ui() else { return };
    let mut st = ctx.state.borrow_mut();
    let same = st.location.same(&loc);
    match load_entries(&loc, st.show_hidden) {
        Ok(entries) => {
            if !same {
                let keep = st.index + 1;
                st.history.truncate(keep);
                st.history.push(loc.clone());
                st.index = st.history.len() - 1;
                st.location = loc;
            }
            st.all = entries;
            st.selected.clear();
            st.cursor = None;
            st.anchor = None;
            st.search.clear();
            st.rename_target = None;
            st.note.clear();
            ui.set_search_text(SharedString::new());
            ui.set_rename_active(false);
            rebuild_shown(&mut st);
            rebuild_rows(&st, &ctx.rows);
            rebuild_sidebar(&st, &ctx.sidebar);
            sync_chrome(&ui, &st);
            ui.set_address_edit(st.location.address().into());
            update_status(&ui, &st);
        }
        Err(e) => {
            st.note = format!("Can't open: {}", e);
            sync_chrome(&ui, &st);
            ui.set_address_edit(st.location.address().into());
            update_status(&ui, &st);
        }
    }
}

fn history_go(ctx: &Ctx, delta: isize) {
    let Some(ui) = ctx.ui() else { return };
    let mut st = ctx.state.borrow_mut();
    let target = st.index as isize + delta;
    if target < 0 || target as usize >= st.history.len() {
        return;
    }
    let target = target as usize;
    let loc = st.history[target].clone();
    match load_entries(&loc, st.show_hidden) {
        Ok(entries) => {
            st.index = target;
            st.location = loc;
            st.all = entries;
            st.selected.clear();
            st.cursor = None;
            st.anchor = None;
            st.search.clear();
            st.rename_target = None;
            st.note.clear();
            ui.set_search_text(SharedString::new());
            ui.set_rename_active(false);
            rebuild_shown(&mut st);
            rebuild_rows(&st, &ctx.rows);
            rebuild_sidebar(&st, &ctx.sidebar);
            sync_chrome(&ui, &st);
            ui.set_address_edit(st.location.address().into());
            update_status(&ui, &st);
        }
        Err(e) => {
            st.note = format!("Can't open: {}", e);
            sync_chrome(&ui, &st);
            update_status(&ui, &st);
        }
    }
}

fn go_up(ctx: &Ctx) {
    let parent = {
        let st = ctx.state.borrow();
        match &st.location {
            Location::Folder(p) => {
                let pstr = p.to_string_lossy();
                let trimmed = pstr.trim_end_matches('\\');
                let is_drive_root = trimmed.len() == 2
                    && trimmed.as_bytes()[1] == b':'
                    && trimmed.as_bytes()[0].is_ascii_alphabetic();
                if is_drive_root {
                    Some(Location::ThisPc)
                } else {
                    match p.parent() {
                        Some(par) if !same_path(par, p) => Some(Location::Folder(par.to_path_buf())),
                        _ => Some(Location::ThisPc),
                    }
                }
            }
            Location::Recycle => Some(Location::ThisPc),
            Location::ThisPc => None,
        }
    };
    if let Some(loc) = parent {
        go(ctx, loc);
    }
}

/// Reloads the current location. `select` replaces the selection (filtered to
/// items that exist); `None` preserves the current selection. `note` replaces
/// the status note; `None` clears it.
fn reload_view(ctx: &Ctx, select: Option<&[String]>, note: Option<&str>) {
    let Some(ui) = ctx.ui() else { return };
    let mut st = ctx.state.borrow_mut();
    match load_entries(&st.location, st.show_hidden) {
        Ok(entries) => {
            st.all = entries;
            if let Some(paths) = select {
                st.selected = paths.iter().cloned().collect();
            }
            let valid: HashSet<String> = st.all.iter().map(|e| e.path.clone()).collect();
            if select.is_some() {
                st.selected.retain(|p| valid.contains(p));
            }
            st.note = note.unwrap_or("").to_string();
            rebuild_shown(&mut st);
            let sel_paths: HashSet<String> = st.selected.clone();
            let cur = st
                .shown
                .iter()
                .position(|&ei| sel_paths.contains(&st.all[ei].path));
            st.cursor = cur;
            st.anchor = cur;
            rebuild_rows(&st, &ctx.rows);
            rebuild_sidebar(&st, &ctx.sidebar);
            sync_chrome(&ui, &st);
            ui.set_address_edit(st.location.address().into());
            update_status(&ui, &st);
            if let Some(c) = cur {
                if select.is_some() {
                    ui.invoke_scroll_to_row(c as i32);
                }
            }
        }
        Err(e) => {
            st.note = format!("Can't open: {}", e);
            sync_chrome(&ui, &st);
            update_status(&ui, &st);
        }
    }
}

fn toggle_hidden(ctx: &Ctx) {
    let Some(ui) = ctx.ui() else { return };
    let mut st = ctx.state.borrow_mut();
    let new_val = !st.show_hidden;
    match load_entries(&st.location, new_val) {
        Ok(entries) => {
            st.show_hidden = new_val;
            st.all = entries;
            let valid: HashSet<String> = st.all.iter().map(|e| e.path.clone()).collect();
            st.selected.retain(|p| valid.contains(p));
            st.note.clear();
            rebuild_shown(&mut st);
            let sel_paths: HashSet<String> = st.selected.clone();
            let cur = st
                .shown
                .iter()
                .position(|&ei| sel_paths.contains(&st.all[ei].path));
            st.cursor = cur;
            st.anchor = cur;
            rebuild_rows(&st, &ctx.rows);
            rebuild_sidebar(&st, &ctx.sidebar);
            sync_chrome(&ui, &st);
            update_status(&ui, &st);
        }
        Err(e) => {
            st.note = format!("Can't open: {}", e);
            update_status(&ui, &st);
        }
    }
}

// ---------------------------------------------------------------------------
// Selection, sorting, search and address bar
// ---------------------------------------------------------------------------

fn select_row(ctx: &Ctx, idx: i32, ctrl: bool, shift: bool) {
    if idx < 0 {
        return;
    }
    let Some(ui) = ctx.ui() else { return };
    let mut st = ctx.state.borrow_mut();
    let idx = idx as usize;
    if idx >= st.shown.len() {
        return;
    }
    let path = st.all[st.shown[idx]].path.clone();
    if shift {
        let len = st.shown.len();
        let anchor = st
            .anchor
            .filter(|a| *a < len)
            .or_else(|| st.cursor.filter(|c| *c < len))
            .unwrap_or(idx);
        let (lo, hi) = if anchor <= idx { (anchor, idx) } else { (idx, anchor) };
        if !ctrl {
            st.selected.clear();
        }
        for i in lo..=hi {
            let p = st.all[st.shown[i]].path.clone();
            st.selected.insert(p);
        }
        st.cursor = Some(idx);
        st.anchor = Some(anchor);
    } else if ctrl {
        if !st.selected.remove(&path) {
            st.selected.insert(path);
        }
        st.cursor = Some(idx);
        st.anchor = Some(idx);
    } else {
        st.selected.clear();
        st.selected.insert(path);
        st.cursor = Some(idx);
        st.anchor = Some(idx);
    }
    st.note.clear();
    apply_selection(&ui, &st, &ctx.rows);
}

fn move_selection(ctx: &Ctx, delta: i32, extend: bool) {
    let Some(ui) = ctx.ui() else { return };
    let mut st = ctx.state.borrow_mut();
    let len = st.shown.len();
    if len == 0 {
        return;
    }
    let target: usize = match st.cursor.filter(|c| *c < len) {
        Some(c) => ((c as isize + delta as isize).clamp(0, len as isize - 1)) as usize,
        None => {
            if delta > 0 {
                ((delta as usize).saturating_sub(1)).min(len - 1)
            } else {
                len.saturating_sub((-delta) as usize).min(len - 1)
            }
        }
    };
    if extend {
        let anchor = st
            .anchor
            .filter(|a| *a < len)
            .or_else(|| st.cursor.filter(|c| *c < len))
            .unwrap_or(target);
        let (lo, hi) = if anchor <= target { (anchor, target) } else { (target, anchor) };
        st.selected.clear();
        for i in lo..=hi {
            let p = st.all[st.shown[i]].path.clone();
            st.selected.insert(p);
        }
        st.cursor = Some(target);
        st.anchor = Some(anchor);
    } else {
        st.selected.clear();
        let p = st.all[st.shown[target]].path.clone();
        st.selected.insert(p);
        st.cursor = Some(target);
        st.anchor = Some(target);
    }
    st.note.clear();
    apply_selection(&ui, &st, &ctx.rows);
    ui.invoke_scroll_to_row(target as i32);
}

fn sort_by(ctx: &Ctx, column: i32) {
    let Some(ui) = ctx.ui() else { return };
    let mut st = ctx.state.borrow_mut();
    if column == st.sort_column {
        st.sort_desc = !st.sort_desc;
    } else {
        st.sort_column = column;
        st.sort_desc = false;
    }
    let cur_path = st
        .cursor
        .and_then(|c| st.shown.get(c))
        .map(|&ei| st.all[ei].path.clone());
    rebuild_shown(&mut st);
    let cur = cur_path.and_then(|p| st.shown.iter().position(|&ei| st.all[ei].path == p));
    st.cursor = cur;
    st.anchor = cur;
    st.note.clear();
    rebuild_rows(&st, &ctx.rows);
    sync_chrome(&ui, &st);
    update_status(&ui, &st);
}

fn search_change(ctx: &Ctx, text: &str) {
    let Some(ui) = ctx.ui() else { return };
    let mut st = ctx.state.borrow_mut();
    st.search = text.to_string();
    st.cursor = None;
    st.anchor = None;
    st.note.clear();
    rebuild_shown(&mut st);
    rebuild_rows(&st, &ctx.rows);
    sync_chrome(&ui, &st);
    update_status(&ui, &st);
}

fn resolve_address(current: &Location, raw: &str) -> Option<Location> {
    let t = clean_target(raw);
    if t.is_empty() {
        return None;
    }
    if let Some(loc) = shell_alias(&t) {
        return Some(loc);
    }
    let p = PathBuf::from(&t);
    if p.is_absolute() {
        return p.is_dir().then_some(Location::Folder(p));
    }
    if t.contains("://") || t.starts_with("mailto:") || t.starts_with("ms-") {
        return None;
    }
    let base = match current {
        Location::Folder(dir) => dir.clone(),
        _ => home_dir().or_else(|| std::env::current_dir().ok())?,
    };
    let joined = base.join(p);
    joined.is_dir().then_some(Location::Folder(joined))
}

fn address_commit(ctx: &Ctx, raw: &str) {
    let Some(ui) = ctx.ui() else { return };
    let text = raw.trim().to_string();
    let (location, current_addr, base) = {
        let st = ctx.state.borrow();
        (
            st.location.clone(),
            st.location.address(),
            match &st.location {
                Location::Folder(p) => p.clone(),
                _ => home_dir()
                    .or_else(|| std::env::current_dir().ok())
                    .unwrap_or_default(),
            },
        )
    };
    if text.is_empty() {
        ui.set_address_edit(current_addr.into());
        return;
    }
    if let Some(loc) = resolve_address(&location, &text) {
        go(ctx, loc);
        return;
    }
    let cleaned = clean_target(&text);
    let candidate = {
        let p = PathBuf::from(&cleaned);
        if p.is_absolute() {
            p
        } else {
            base.join(p)
        }
    };
    if candidate.is_file() {
        let path_s = candidate.to_string_lossy().into_owned();
        ui.set_address_edit(current_addr.into());
        if win::open_checked(&path_s) {
            return;
        }
        let mut st = ctx.state.borrow_mut();
        st.note = format!("Couldn't open \"{}\".", text);
        update_status(&ui, &st);
        return;
    }
    if cleaned.contains("://")
        || cleaned.starts_with("mailto:")
        || cleaned.starts_with("ms-")
        || cleaned.starts_with("shell:")
    {
        ui.set_address_edit(current_addr.into());
        if win::open_checked(&cleaned) {
            return;
        }
    }
    let mut st = ctx.state.borrow_mut();
    st.note = format!(
        "Windows can't find \"{}\". Check the spelling and try again.",
        text
    );
    ui.set_address_edit(st.location.address().into());
    update_status(&ui, &st);
}

fn go_target(ctx: &Ctx, target: &str) {
    if let Some(loc) = parse_location(target) {
        go(ctx, loc);
    } else if let Some(ui) = ctx.ui() {
        let mut st = ctx.state.borrow_mut();
        st.note = format!(
            "Windows can't find \"{}\". Check the spelling and try again.",
            target.trim()
        );
        update_status(&ui, &st);
        ui.set_address_edit(st.location.address().into());
    }
}

// ---------------------------------------------------------------------------
// Opening items
// ---------------------------------------------------------------------------

fn open_file_path(ctx: &Ctx, path: &str) {
    let Some(ui) = ctx.ui() else { return };
    if win::open_checked(path) {
        return;
    }
    let name = Path::new(path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string());
    let mut st = ctx.state.borrow_mut();
    st.note = format!("Couldn't open \"{}\".", name);
    update_status(&ui, &st);
}

fn open_entry(ctx: &Ctx, idx: i32, new_window: bool) {
    if idx < 0 {
        return;
    }
    let Some(ui) = ctx.ui() else { return };
    let (entry, recycle) = {
        let st = ctx.state.borrow();
        let Some(&ei) = st.shown.get(idx as usize) else {
            return;
        };
        (
            st.all[ei].clone(),
            matches!(&st.location, Location::Recycle),
        )
    };
    if recycle {
        if entry.is_dir {
            if let Some(p) = entry.fs_path.as_deref() {
                if Path::new(p).is_dir() {
                    if new_window {
                        launch(p);
                    } else {
                        go(ctx, Location::Folder(PathBuf::from(p)));
                    }
                    return;
                }
            }
        }
        let opened = win::open_checked(&entry.path)
            || entry
                .fs_path
                .as_deref()
                .map(win::open_checked)
                .unwrap_or(false);
        if !opened {
            let mut st = ctx.state.borrow_mut();
            st.note = format!("Couldn't open \"{}\".", entry.name);
            update_status(&ui, &st);
        }
        return;
    }
    if entry.is_dir {
        if new_window {
            launch(&entry.path);
        } else {
            go(ctx, Location::Folder(PathBuf::from(&entry.path)));
        }
        return;
    }
    if entry.path.to_ascii_lowercase().ends_with(".lnk") {
        if let Some(target) = win::resolve_shortcut_target(&entry.path) {
            if Path::new(&target).is_dir() {
                if new_window {
                    launch(&target);
                } else {
                    go(ctx, Location::Folder(PathBuf::from(target)));
                }
                return;
            }
        }
    }
    open_file_path(ctx, &entry.path);
}

// ---------------------------------------------------------------------------
// Clipboard, paste, background tasks
// ---------------------------------------------------------------------------

fn copy_or_cut(ctx: &Ctx, cut: bool) {
    let Some(ui) = ctx.ui() else { return };
    let mut st = ctx.state.borrow_mut();
    if !matches!(&st.location, Location::Folder(_)) {
        st.note = "Copy and cut are available inside folders.".into();
        update_status(&ui, &st);
        return;
    }
    let entries = selected_entries(&st);
    let paths: Vec<String> = entries
        .iter()
        .map(|e| e.fs_path.clone().unwrap_or_else(|| e.path.clone()))
        .collect();
    if paths.is_empty() {
        st.note = "Select an item first.".into();
        update_status(&ui, &st);
        return;
    }
    let n = paths.len();
    let ok = win::clipboard_set_files(&paths, cut);
    st.note = if ok {
        format!(
            "{} {} item{} to the clipboard.",
            if cut { "Cut" } else { "Copied" },
            n,
            if n == 1 { "" } else { "s" }
        )
    } else {
        "Couldn't access the clipboard.".into()
    };
    sync_chrome(&ui, &st);
    update_status(&ui, &st);
}

struct PasteOutcome {
    created: Vec<String>,
    error: Option<String>,
}

fn copy_recursive(src: &Path, dst: &Path) -> io::Result<()> {
    let meta = fs::metadata(src)?;
    if meta.is_dir() {
        fs::create_dir_all(dst)?;
        for entry in fs::read_dir(src)? {
            let entry = entry?;
            let from = entry.path();
            let to = dst.join(entry.file_name());
            copy_recursive(&from, &to)?;
        }
        Ok(())
    } else {
        if let Some(parent) = dst.parent() {
            fs::create_dir_all(parent)?;
        }
        fs::copy(src, dst)?;
        Ok(())
    }
}

fn is_inside(path: &Path, ancestor: &Path) -> bool {
    let norm = |p: &Path| {
        p.to_string_lossy()
            .replace('/', "\\")
            .trim_end_matches('\\')
            .to_ascii_lowercase()
    };
    let p = norm(path);
    let a = norm(ancestor);
    p.len() > a.len() && p.starts_with(&a) && p.as_bytes().get(a.len()) == Some(&b'\\')
}

fn split_name(name: &str, is_dir: bool) -> (String, String) {
    if is_dir {
        return (name.to_string(), String::new());
    }
    let p = Path::new(name);
    let stem = p
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| name.to_string());
    let ext = p
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    (stem, ext)
}

fn unique_target(dest: &Path, src: &Path, name: &str, moving: bool) -> PathBuf {
    let direct = dest.join(name);
    if !direct.exists() {
        return direct;
    }
    let (stem, ext) = split_name(name, src.is_dir());
    if moving {
        let mut n = 2u32;
        loop {
            let cand = dest.join(format!("{} ({}){}", stem, n, ext));
            if !cand.exists() {
                return cand;
            }
            n += 1;
        }
    } else {
        let cand = dest.join(format!("{} - Copy{}", stem, ext));
        if !cand.exists() {
            return cand;
        }
        let mut n = 2u32;
        loop {
            let cand = dest.join(format!("{} - Copy ({}){}", stem, n, ext));
            if !cand.exists() {
                return cand;
            }
            n += 1;
        }
    }
}

fn paste_paths(sources: &[String], dest: &Path, is_cut: bool) -> PasteOutcome {
    let mut out = PasteOutcome {
        created: Vec::new(),
        error: None,
    };
    for src in sources {
        let s = Path::new(src);
        if !s.exists() {
            continue;
        }
        let Some(name) = s.file_name().map(|n| n.to_string_lossy().into_owned()) else {
            continue;
        };
        if let Some(parent) = s.parent() {
            if same_path(parent, dest) {
                // Already in the destination folder: cut/paste is a no-op.
                continue;
            }
        }
        if s.is_dir() && (same_path(dest, s) || is_inside(dest, s)) {
            out.error = Some(format!(
                "Can't {} \"{}\" into itself.",
                if is_cut { "move" } else { "copy" },
                name
            ));
            break;
        }
        let target = unique_target(dest, s, &name, is_cut);
        let res = if is_cut {
            match fs::rename(s, &target) {
                Ok(()) => Ok(()),
                // Moving across drives: copy first, then remove the source.
                Err(e) if e.raw_os_error() == Some(17) => copy_recursive(s, &target).and_then(|_| {
                    if s.is_dir() {
                        fs::remove_dir_all(s)
                    } else {
                        fs::remove_file(s)
                    }
                }),
                Err(e) => Err(e),
            }
        } else {
            copy_recursive(s, &target)
        };
        match res {
            Ok(()) => out.created.push(target.to_string_lossy().into_owned()),
            Err(e) => {
                out.error = Some(format!("{}: {}", name, e));
                break;
            }
        }
    }
    out
}

/// Runs `work` off the UI thread and delivers the result back on the UI thread
/// via a small timer poller (Slint event-loop callbacks may not hold `Rc`s
/// across threads).
fn spawn_task<T: Send + 'static>(
    ctx: &Ctx,
    work: impl FnOnce() -> T + Send + 'static,
    done: impl FnOnce(&Ctx, T) + 'static,
) {
    {
        let mut st = ctx.state.borrow_mut();
        st.busy = true;
        st.note = "Working…".to_string();
        if let Some(ui) = ctx.ui() {
            ui.set_busy(true);
            ui.set_status("Working…".into());
        }
    }
    let (tx, rx) = std::sync::mpsc::channel::<T>();
    std::thread::spawn(move || {
        let result = work();
        let _ = tx.send(result);
    });
    let done = std::cell::RefCell::new(Some(done));
    let poll: Box<dyn FnMut() -> Option<Box<dyn FnOnce(&Ctx)>>> = Box::new(move || {
        let result = match rx.try_recv() {
            Ok(r) => r,
            Err(std::sync::mpsc::TryRecvError::Empty) => return None,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                let _ = done.borrow_mut().take();
                return Some(Box::new(|ctx: &Ctx| {
                    if let Some(ui) = ctx.ui() {
                        let mut st = ctx.state.borrow_mut();
                        st.busy = false;
                        ui.set_busy(false);
                    }
                }));
            }
        };
        let Some(done) = done.borrow_mut().take() else {
            return None;
        };
        Some(Box::new(move |ctx: &Ctx| {
            if let Some(ui) = ctx.ui() {
                let mut st = ctx.state.borrow_mut();
                st.busy = false;
                ui.set_busy(false);
            }
            done(ctx, result);
        }))
    });
    ctx.pending.borrow_mut().push(poll);
}

fn do_paste(ctx: &Ctx) {
    let Some(ui) = ctx.ui() else { return };
    let dest_opt = {
        let st = ctx.state.borrow();
        match &st.location {
            Location::Folder(p) => Some(p.clone()),
            _ => None,
        }
    };
    let Some(dest) = dest_opt else {
        let mut st = ctx.state.borrow_mut();
        st.note = "Paste is only available inside folders.".into();
        update_status(&ui, &st);
        return;
    };
    let (sources, is_cut) = win::clipboard_get_files();
    if sources.is_empty() {
        let mut st = ctx.state.borrow_mut();
        st.note = "There is nothing to paste.".into();
        sync_chrome(&ui, &st);
        update_status(&ui, &st);
        return;
    }
    let dest_work = dest.clone();
    spawn_task(
        ctx,
        move || paste_paths(&sources, &dest_work, is_cut),
        move |ctx, outcome| {
            if is_cut && !outcome.created.is_empty() {
                win::clipboard_clear();
            }
            let note = if let Some(err) = &outcome.error {
                format!("Paste failed: {}", err)
            } else if outcome.created.is_empty() {
                if is_cut {
                    "Nothing was moved.".to_string()
                } else {
                    "Nothing was pasted.".to_string()
                }
            } else {
                let n = outcome.created.len();
                format!(
                    "{} {} item{}.",
                    if is_cut { "Moved" } else { "Pasted" },
                    n,
                    if n == 1 { "" } else { "s" }
                )
            };
            let same_dest = {
                let st = ctx.state.borrow();
                matches!(&st.location, Location::Folder(p) if same_path(p, &dest))
            };
            let select = if same_dest && !outcome.created.is_empty() {
                Some(outcome.created.as_slice())
            } else {
                None
            };
            reload_view(ctx, select, Some(&note));
        },
    );
}

// ---------------------------------------------------------------------------
// Delete, restore, properties, copy path, select all, empty Recycle Bin
// ---------------------------------------------------------------------------

fn confirm_dialog(title: &str, text: &str) -> bool {
    let text_w: Vec<u16> = text.encode_utf16().chain(Some(0)).collect();
    let cap_w: Vec<u16> = title.encode_utf16().chain(Some(0)).collect();
    const MB_TOPMOST_FOREGROUND: u32 = 0x0004_0000 | 0x0001_0000;
    let res = unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text_w.as_ptr(),
            cap_w.as_ptr(),
            MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2 | MB_TOPMOST_FOREGROUND,
        )
    };
    res == IDYES
}

fn do_delete(ctx: &Ctx, permanent: bool) {
    let Some(ui) = ctx.ui() else { return };
    let recycle = matches!(&ctx.state.borrow().location, Location::Recycle);
    if recycle {
        let parsing: Vec<String> = {
            let st = ctx.state.borrow();
            selected_entries(&st)
                .iter()
                .map(|e| e.parsing.clone().unwrap_or_else(|| e.path.clone()))
                .collect()
        };
        if parsing.is_empty() {
            let mut st = ctx.state.borrow_mut();
            st.note = "Select an item first.".into();
            update_status(&ui, &st);
            return;
        }
        let n = parsing.len();
        let msg = format!(
            "Are you sure you want to permanently delete {} item{}?",
            n,
            if n == 1 { "" } else { "s" }
        );
        if !confirm_dialog("Delete File", &msg) {
            return;
        }
        spawn_task(
            ctx,
            move || win::recycle_bin_delete(&parsing),
            move |ctx, ok| {
                let note = if ok {
                    "Deleted the selected items permanently."
                } else {
                    "Couldn't delete the selected items."
                };
                reload_view(ctx, None, Some(note));
            },
        );
        return;
    }
    let (in_folder, paths) = {
        let st = ctx.state.borrow();
        let folder = matches!(&st.location, Location::Folder(_));
        let paths: Vec<String> = if folder {
            selected_entries(&st)
                .iter()
                .map(|e| e.fs_path.clone().unwrap_or_else(|| e.path.clone()))
                .collect()
        } else {
            Vec::new()
        };
        (folder, paths)
    };
    if !in_folder {
        let mut st = ctx.state.borrow_mut();
        st.note = "Delete is only available inside folders.".into();
        update_status(&ui, &st);
        return;
    }
    if paths.is_empty() {
        let mut st = ctx.state.borrow_mut();
        st.note = "Select an item first.".into();
        update_status(&ui, &st);
        return;
    }
    let n = paths.len();
    spawn_task(
        ctx,
        move || win::delete_paths(&paths, permanent),
        move |ctx, ok| {
            let note = if ok {
                if permanent {
                    format!(
                        "Deleted {} item{} permanently.",
                        n,
                        if n == 1 { "" } else { "s" }
                    )
                } else {
                    format!(
                        "Deleted {} item{} to the Recycle Bin.",
                        n,
                        if n == 1 { "" } else { "s" }
                    )
                }
            } else {
                "Delete was cancelled or failed.".to_string()
            };
            reload_view(ctx, None, Some(&note));
        },
    );
}

fn do_restore(ctx: &Ctx) {
    let Some(ui) = ctx.ui() else { return };
    let (is_recycle, parsing) = {
        let st = ctx.state.borrow();
        let r = matches!(&st.location, Location::Recycle);
        let p: Vec<String> = if r {
            selected_entries(&st)
                .iter()
                .map(|e| e.parsing.clone().unwrap_or_else(|| e.path.clone()))
                .collect()
        } else {
            Vec::new()
        };
        (r, p)
    };
    if !is_recycle {
        let mut st = ctx.state.borrow_mut();
        st.note = "Restore is only available in the Recycle Bin.".into();
        update_status(&ui, &st);
        return;
    }
    if parsing.is_empty() {
        let mut st = ctx.state.borrow_mut();
        st.note = "Select an item first.".into();
        update_status(&ui, &st);
        return;
    }
    let n = parsing.len();
    spawn_task(
        ctx,
        move || {
            let mut restored = 0usize;
            for p in &parsing {
                if win::open_verb(p, "undelete") || win::open_verb(p, "restore") {
                    restored += 1;
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(250));
            restored
        },
        move |ctx, restored| {
            let note = if restored > 0 {
                format!(
                    "Restored {} item{}.",
                    restored,
                    if restored == 1 { "" } else { "s" }
                )
            } else {
                format!(
                    "Couldn't restore the selected item{}.",
                    if n == 1 { "" } else { "s" }
                )
            };
            reload_view(ctx, None, Some(&note));
        },
    );
}

fn do_properties(ctx: &Ctx, background: bool) {
    let path = {
        let st = ctx.state.borrow();
        if background {
            match &st.location {
                Location::Folder(p) => p.to_string_lossy().into_owned(),
                Location::ThisPc => "::{20D04FE0-3AEA-1069-A2D8-08002B30309D}".to_string(),
                Location::Recycle => "::{645FF040-5081-101B-9F08-00AA002F954E}".to_string(),
            }
        } else {
            let entries = selected_entries(&st);
            let Some(e) = entries.first() else { return };
            if matches!(&st.location, Location::Recycle) {
                e.parsing.clone().unwrap_or_else(|| e.path.clone())
            } else {
                e.path.clone()
            }
        }
    };
    win::show_properties(&path);
}

fn do_copy_path(ctx: &Ctx, background: bool) {
    let Some(ui) = ctx.ui() else { return };
    let text = {
        let st = ctx.state.borrow();
        if background {
            match &st.location {
                Location::Folder(p) => format!("\"{}\"", p.to_string_lossy()),
                _ => return,
            }
        } else {
            let entries = selected_entries(&st);
            let lines: Vec<String> = entries.iter().map(|e| format!("\"{}\"", e.path)).collect();
            if lines.is_empty() {
                drop(st);
                let mut st = ctx.state.borrow_mut();
                st.note = "Select an item first.".into();
                update_status(&ui, &st);
                return;
            }
            lines.join("\r\n")
        }
    };
    let mut st = ctx.state.borrow_mut();
    st.note = if win::clipboard_set_text(&text) {
        "Copied the path to the clipboard.".into()
    } else {
        "Couldn't access the clipboard.".into()
    };
    update_status(&ui, &st);
}

fn do_select_all(ctx: &Ctx) {
    let Some(ui) = ctx.ui() else { return };
    let mut st = ctx.state.borrow_mut();
    if st.shown.is_empty() {
        return;
    }
    let paths: Vec<String> = st.shown.iter().map(|&ei| st.all[ei].path.clone()).collect();
    st.selected = paths.into_iter().collect();
    let cur = st.shown.first().copied();
    st.cursor = cur;
    st.anchor = cur;
    st.note.clear();
    apply_selection(&ui, &st, &ctx.rows);
}

fn do_empty_recycle(ctx: &Ctx) {
    spawn_task(
        ctx,
        || win::empty_recycle_bin(),
        |ctx, ok| {
            let note = if ok {
                "Recycle Bin emptied."
            } else {
                "Recycle Bin was not emptied."
            };
            reload_view(ctx, None, Some(note));
        },
    );
}

// ---------------------------------------------------------------------------
// New folder and rename dialog
// ---------------------------------------------------------------------------

fn do_new_folder(ctx: &Ctx) {
    let Some(ui) = ctx.ui() else { return };
    let dir = {
        let st = ctx.state.borrow();
        match &st.location {
            Location::Folder(p) => Some(p.clone()),
            _ => None,
        }
    };
    let Some(dir) = dir else {
        let mut st = ctx.state.borrow_mut();
        st.note = "New folder is only available inside folders.".into();
        update_status(&ui, &st);
        return;
    };
    let mut n = 1u32;
    let name = loop {
        let cand = if n == 1 {
            "New folder".to_string()
        } else {
            format!("New folder ({})", n)
        };
        if !dir.join(&cand).exists() {
            break cand;
        }
        n += 1;
    };
    let path = dir.join(&name);
    if let Err(e) = fs::create_dir(&path) {
        let mut st = ctx.state.borrow_mut();
        st.note = format!("Couldn't create the folder: {}", e);
        update_status(&ui, &st);
        return;
    }
    let new_s = path.to_string_lossy().into_owned();
    reload_view(ctx, Some(std::slice::from_ref(&new_s)), None);
    let mut st = ctx.state.borrow_mut();
    if let Some(e) = st
        .all
        .iter()
        .find(|e| same_path_str(&e.path, &new_s))
        .cloned()
    {
        st.rename_target = Some(e);
        ui.set_rename_title("Rename".into());
        ui.set_rename_text(name.into());
        ui.set_rename_active(true);
    }
}

fn begin_rename(ctx: &Ctx, shown_idx: usize) {
    let Some(ui) = ctx.ui() else { return };
    let mut st = ctx.state.borrow_mut();
    if !matches!(&st.location, Location::Folder(_)) {
        st.note = "Rename is only available inside folders.".into();
        update_status(&ui, &st);
        return;
    }
    let Some(entry) = st
        .shown
        .get(shown_idx)
        .and_then(|&ei| st.all.get(ei))
        .cloned()
    else {
        return;
    };
    if !st.selected.contains(&entry.path) {
        st.selected.clear();
        st.selected.insert(entry.path.clone());
        apply_selection(&ui, &st, &ctx.rows);
    }
    st.rename_target = Some(entry.clone());
    ui.set_rename_title("Rename".into());
    ui.set_rename_text(entry.name.into());
    ui.set_rename_active(true);
}

fn cancel_rename(ctx: &Ctx) {
    let Some(ui) = ctx.ui() else { return };
    {
        let mut st = ctx.state.borrow_mut();
        st.rename_target = None;
    }
    ui.set_rename_active(false);
    ui.set_rename_text(SharedString::new());
    ui.invoke_focus_main();
}

fn commit_rename(ctx: &Ctx, raw: &str) {
    let Some(ui) = ctx.ui() else { return };
    let mut st = ctx.state.borrow_mut();
    let Some(target) = st.rename_target.clone() else {
        ui.set_rename_active(false);
        ui.invoke_focus_main();
        return;
    };
    let name = raw.trim().to_string();
    let invalid = name.is_empty()
        || name == "."
        || name == ".."
        || name.ends_with(' ')
        || name.ends_with('.')
        || name
            .chars()
            .any(|c| matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*'));
    if invalid {
        st.note = "A file name can't contain any of the following characters: \\ / : * ? \" < > | and can't end with a space or period, and can't be empty.".into();
        update_status(&ui, &st);
        return;
    }
    if name == target.name {
        st.rename_target = None;
        ui.set_rename_active(false);
        ui.set_rename_text(SharedString::new());
        ui.invoke_focus_main();
        return;
    }
    let old_path = PathBuf::from(target.fs_path.clone().unwrap_or_else(|| target.path.clone()));
    let Some(parent) = old_path.parent().map(|p| p.to_path_buf()) else {
        st.note = "Couldn't rename this item.".into();
        update_status(&ui, &st);
        return;
    };
    let new_path = parent.join(&name);
    if new_path.exists() && !same_path(&old_path, &new_path) {
        st.note = format!("A file or folder named \"{}\" already exists.", name);
        update_status(&ui, &st);
        return;
    }
    match fs::rename(&old_path, &new_path) {
        Ok(()) => {
            st.rename_target = None;
            ui.set_rename_active(false);
            ui.set_rename_text(SharedString::new());
            ui.invoke_focus_main();
            drop(st);
            let new_s = new_path.to_string_lossy().into_owned();
            reload_view(ctx, Some(std::slice::from_ref(&new_s)), Some("Renamed."));
        }
        Err(e) => {
            st.note = format!("Couldn't rename: {}", e);
            update_status(&ui, &st);
        }
    }
}

// ---------------------------------------------------------------------------
// Context menu
// ---------------------------------------------------------------------------

fn m(id: i32, label: &str, shortcut: &str, disabled: bool) -> MenuEntry {
    MenuEntry {
        id,
        label: label.into(),
        shortcut: shortcut.into(),
        disabled,
        checked: false,
        separator: false,
    }
}

fn mchecked(id: i32, label: &str, checked: bool) -> MenuEntry {
    MenuEntry {
        id,
        label: label.into(),
        shortcut: "".into(),
        disabled: false,
        checked,
        separator: false,
    }
}

fn msep() -> MenuEntry {
    MenuEntry {
        id: -1,
        label: "".into(),
        shortcut: "".into(),
        disabled: false,
        checked: false,
        separator: true,
    }
}

fn menu_height(items: &[MenuEntry]) -> f32 {
    let mut h = 12.0f32;
    for (i, e) in items.iter().enumerate() {
        if i > 0 {
            h += 2.0;
        }
        h += if e.separator { 9.0 } else { 30.0 };
    }
    h
}

fn request_menu(ctx: &Ctx, idx: i32, x: f32, y: f32) {
    let Some(ui) = ctx.ui() else { return };
    let items: Vec<MenuEntry> = {
        let st = ctx.state.borrow();
        if idx < 0 {
            let has_clip = win::clipboard_has_files();
            match &st.location {
                Location::Folder(_) => vec![
                    m(20, "Refresh", "F5", false),
                    m(9, "Paste", "Ctrl+V", !has_clip),
                    msep(),
                    m(21, "New folder", "Ctrl+Shift+N", false),
                    msep(),
                    mchecked(22, "Show hidden items", st.show_hidden),
                    msep(),
                    m(7, "Select all", "Ctrl+A", st.shown.is_empty()),
                    m(23, "Copy folder path", "", false),
                    msep(),
                    m(24, "Properties", "Alt+Enter", false),
                ],
                Location::ThisPc => vec![
                    m(20, "Refresh", "F5", false),
                    msep(),
                    mchecked(22, "Show hidden items", st.show_hidden),
                    msep(),
                    m(7, "Select all", "Ctrl+A", st.shown.is_empty()),
                    msep(),
                    m(24, "Properties", "Alt+Enter", false),
                ],
                Location::Recycle => vec![
                    m(20, "Refresh", "F5", false),
                    msep(),
                    m(25, "Empty Recycle Bin", "", st.all.is_empty()),
                    msep(),
                    m(7, "Select all", "Ctrl+A", st.shown.is_empty()),
                    msep(),
                    m(24, "Properties", "Alt+Enter", false),
                ],
            }
        } else {
            let Some(&ei) = st.shown.get(idx as usize) else {
                return;
            };
            let e = &st.all[ei];
            let count = st
                .shown
                .iter()
                .filter(|&&i| st.selected.contains(&st.all[i].path))
                .count();
            let single = count == 1;
            match &st.location {
                Location::Recycle => vec![
                    m(26, "Restore", "", false),
                    msep(),
                    m(2, "Delete", "Del", false),
                    msep(),
                    m(6, "Properties", "Alt+Enter", !single),
                ],
                Location::ThisPc => vec![
                    m(0, "Open", "", !single),
                    m(10, "Open in new window", "", !single || !e.is_dir),
                    msep(),
                    m(8, "Copy as path", "Ctrl+Shift+C", false),
                    msep(),
                    m(6, "Properties", "Alt+Enter", !single),
                ],
                Location::Folder(_) => {
                    let mut items = vec![
                        m(0, "Open", "", !single),
                        m(10, "Open in new window", "", !single || !e.is_dir),
                    ];
                    if single && !e.is_dir {
                        items.push(m(11, "Open file location", "", false));
                    }
                    items.push(msep());
                    items.push(m(5, "Cut", "Ctrl+X", false));
                    items.push(m(4, "Copy", "Ctrl+C", false));
                    items.push(m(8, "Copy as path", "Ctrl+Shift+C", false));
                    items.push(msep());
                    items.push(m(3, "Rename", "F2", !single));
                    items.push(msep());
                    items.push(m(1, "Delete", "Del", false));
                    items.push(m(2, "Delete permanently", "Shift+Del", false));
                    items.push(msep());
                    items.push(m(6, "Properties", "Alt+Enter", !single));
                    items
                }
            }
        }
    };
    let height = menu_height(&items);
    ctx.menu.set_vec(items);
    ui.set_menu_height(height);
    ui.set_menu_x(x);
    ui.set_menu_y(y);
    ui.set_menu_open(true);
    ui.invoke_focus_main();
}

fn selected_shown_index(ctx: &Ctx) -> Option<usize> {
    let st = ctx.state.borrow();
    first_selected_shown(&st)
}

fn context_action(ctx: &Ctx, id: i32) {
    match id {
        0 => {
            if let Some(pos) = selected_shown_index(ctx) {
                open_entry(ctx, pos as i32, false);
            }
        }
        1 => do_delete(ctx, false),
        2 => do_delete(ctx, true),
        3 => {
            let single = {
                let st = ctx.state.borrow();
                selected_entries(&st).len() == 1
            };
            if single {
                if let Some(pos) = selected_shown_index(ctx) {
                    begin_rename(ctx, pos);
                }
            }
        }
        4 => copy_or_cut(ctx, false),
        5 => copy_or_cut(ctx, true),
        6 => do_properties(ctx, false),
        7 => do_select_all(ctx),
        8 => do_copy_path(ctx, false),
        9 => do_paste(ctx),
        10 => {
            if let Some(pos) = selected_shown_index(ctx) {
                open_entry(ctx, pos as i32, true);
            }
        }
        11 => {
            let path = {
                let st = ctx.state.borrow();
                first_selected_shown(&st).and_then(|pos| {
                    let ei = st.shown[pos];
                    let e = &st.all[ei];
                    (!e.is_dir).then(|| e.path.clone())
                })
            };
            if let Some(path) = path {
                win::open_file_location(&path);
            }
        }
        20 => reload_view(ctx, None, None),
        21 => do_new_folder(ctx),
        22 => toggle_hidden(ctx),
        23 => do_copy_path(ctx, true),
        24 => do_properties(ctx, true),
        25 => do_empty_recycle(ctx),
        26 => do_restore(ctx),
        _ => {}
    }
}

fn key_action(ctx: &Ctx, id: i32) {
    match id {
        0 => {
            let pos = {
                let mut st = ctx.state.borrow_mut();
                let len = st.shown.len();
                let pos = first_selected_shown(&st).or_else(|| st.cursor.filter(|c| *c < len));
                if let Some(p) = pos {
                    st.cursor = Some(p);
                }
                pos
            };
            if let Some(p) = pos {
                open_entry(ctx, p as i32, false);
            }
        }
        1 => do_delete(ctx, false),
        2 => do_delete(ctx, true),
        3 => {
            let pos = {
                let mut st = ctx.state.borrow_mut();
                let len = st.shown.len();
                let single = selected_entries(&st).len() == 1;
                let pos = if single {
                    first_selected_shown(&st)
                } else {
                    st.cursor.filter(|c| *c < len)
                };
                if let Some(p) = pos {
                    st.cursor = Some(p);
                }
                pos
            };
            if let Some(p) = pos {
                begin_rename(ctx, p);
            }
        }
        4 => copy_or_cut(ctx, false),
        5 => copy_or_cut(ctx, true),
        6 => do_properties(ctx, false),
        7 => do_select_all(ctx),
        8 => do_copy_path(ctx, false),
        9 => do_paste(ctx),
        _ => {}
    }
}

fn close_menu(ctx: &Ctx) {
    if let Some(ui) = ctx.ui() {
        ui.set_menu_open(false);
        ui.invoke_focus_main();
    }
}

// ---------------------------------------------------------------------------
// Window startup
// ---------------------------------------------------------------------------

fn initial_location(raw: Option<&str>) -> Location {
    if let Some(raw) = raw.filter(|s| !s.trim().is_empty()) {
        if let Some(loc) = parse_location(raw) {
            return loc;
        }
        let cleaned = clean_target(raw);
        let p = PathBuf::from(&cleaned);
        let p = if p.is_absolute() {
            p
        } else {
            std::env::current_dir().unwrap_or_default().join(p)
        };
        if p.is_file() {
            if let Some(parent) = p.parent() {
                return Location::Folder(parent.to_path_buf());
            }
        }
        return Location::ThisPc;
    }
    home_dir()
        .filter(|p| p.is_dir())
        .map(Location::Folder)
        .unwrap_or(Location::ThisPc)
}

pub fn run(initial: Option<String>) -> Result<(), slint::PlatformError> {
    let ui = FilesWindow::new()?;
    let start = initial_location(initial.as_deref());

    let rows = Rc::new(VecModel::from(Vec::<FileRow>::new()));
    let sidebar = Rc::new(VecModel::from(Vec::<SideBarItem>::new()));
    let menu = Rc::new(VecModel::from(Vec::<MenuEntry>::new()));
    let pending: Rc<RefCell<Vec<Box<dyn FnMut() -> Option<Box<dyn FnOnce(&Ctx)>>>>>> =
        Rc::new(RefCell::new(Vec::new()));

    ui.set_rows(ModelRc::from(rows.clone()));
    ui.set_sidebar(ModelRc::from(sidebar.clone()));
    ui.set_menu_items(ModelRc::from(menu.clone()));
    ui.set_rename_active(false);
    ui.set_menu_open(false);

    let entries = load_entries(&start, false).unwrap_or_default();
    let mut state = State {
        location: start.clone(),
        history: vec![start],
        index: 0,
        all: entries,
        shown: Vec::new(),
        selected: HashSet::new(),
        cursor: None,
        anchor: None,
        sort_column: 0,
        sort_desc: false,
        show_hidden: false,
        search: String::new(),
        rename_target: None,
        note: String::new(),
        busy: false,
    };
    rebuild_shown(&mut state);
    rebuild_rows(&state, &rows);
    rebuild_sidebar(&state, &sidebar);
    sync_chrome(&ui, &state);
    ui.set_address_edit(state.location.address().into());
    ui.set_search_text(SharedString::new());
    update_status(&ui, &state);

    let ctx = Ctx {
        ui: ui.as_weak(),
        state: Rc::new(RefCell::new(state)),
        rows,
        sidebar,
        menu,
        pending,
    };

    {
        let c = ctx.clone();
        ui.on_go(move |target| go_target(&c, target.as_str()));
    }
    {
        let c = ctx.clone();
        ui.on_back(move || history_go(&c, -1));
    }
    {
        let c = ctx.clone();
        ui.on_forward(move || history_go(&c, 1));
    }
    {
        let c = ctx.clone();
        ui.on_up(move || go_up(&c));
    }
    {
        let c = ctx.clone();
        ui.on_refresh(move || reload_view(&c, None, None));
    }
    {
        let c = ctx.clone();
        ui.on_select(move |i, ctrl, shift| select_row(&c, i, ctrl, shift));
    }
    {
        let c = ctx.clone();
        ui.on_open(move |i, new_window| open_entry(&c, i, new_window));
    }
    {
        let c = ctx.clone();
        ui.on_sort_by(move |col| sort_by(&c, col));
    }
    {
        let c = ctx.clone();
        ui.on_move_selection(move |delta, extend| move_selection(&c, delta, extend));
    }
    {
        let c = ctx.clone();
        ui.on_key_action(move |id| key_action(&c, id));
    }
    {
        let c = ctx.clone();
        ui.on_request_menu(move |idx, x, y| request_menu(&c, idx, x, y));
    }
    {
        let c = ctx.clone();
        ui.on_context_action(move |id| context_action(&c, id));
    }
    {
        let c = ctx.clone();
        ui.on_search_change(move |text| search_change(&c, text.as_str()));
    }
    {
        let c = ctx.clone();
        ui.on_address_commit(move |text| address_commit(&c, text.as_str()));
    }
    {
        let c = ctx.clone();
        ui.on_toggle_hidden(move || toggle_hidden(&c));
    }
    {
        let c = ctx.clone();
        ui.on_new_folder(move || do_new_folder(&c));
    }
    {
        let c = ctx.clone();
        ui.on_commit_rename(move |name| commit_rename(&c, name.as_str()));
    }
    {
        let c = ctx.clone();
        ui.on_cancel_rename(move || cancel_rename(&c));
    }
    {
        let c = ctx.clone();
        ui.on_close_menu(move || close_menu(&c));
    }

    // Background task completions are polled and executed here on the UI thread.
    let poll_ctx = ctx.clone();
    let poll_timer = slint::Timer::default();
    poll_timer.start(
        slint::TimerMode::Repeated,
        std::time::Duration::from_millis(40),
        move || {
            let jobs: Vec<Box<dyn FnOnce(&Ctx)>> = {
                let mut queue = poll_ctx.pending.borrow_mut();
                let mut jobs: Vec<Box<dyn FnOnce(&Ctx)>> = Vec::new();
                let mut i = 0;
                while i < queue.len() {
                    if let Some(job) = queue[i]() {
                        jobs.push(job);
                        let _ = queue.remove(i);
                    } else {
                        i += 1;
                    }
                }
                jobs
            };
            for job in jobs {
                job(&poll_ctx);
            }
        },
    );

    ui.show()?;
    ui.invoke_focus_main();
    let (mx, my, mw, mh, _) = win::monitor_at(crate::apps::cursor());
    let w = 1060i32;
    let h = 680i32;
    ui.window().set_position(PhysicalPosition::new(
        mx + (mw - w).max(0) / 2,
        my + (mh - h).max(0) / 2,
    ));
    let result = slint::run_event_loop();
    drop(poll_timer);
    result
}
