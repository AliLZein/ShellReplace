use crate::{desktop, pins, win, DesktopEntry, DesktopGrid, NewMenuItem};
use slint::{ComponentHandle, Image, Model, ModelRc, PhysicalPosition, PhysicalSize, VecModel};
use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
    fs,
    path::{Path, PathBuf},
    process::Command,
    rc::Rc,
    sync::atomic::{AtomicBool, Ordering},
    time::SystemTime,
};
use windows::{
    core::{w, PCWSTR},
    Win32::{
        System::Registry::{
            RegCloseKey, RegEnumKeyExW, RegGetValueW, RegOpenKeyExW, HKEY, HKEY_CLASSES_ROOT,
            HKEY_CURRENT_USER, KEY_READ, RRF_RT_REG_BINARY, RRF_RT_REG_EXPAND_SZ, RRF_RT_REG_SZ,
        },
        UI::WindowsAndMessaging::{
            FindWindowExW, GetWindowThreadProcessId, SetWindowPos, HWND_BOTTOM, SWP_NOACTIVATE,
            SWP_NOMOVE, SWP_NOSIZE,
        },
    },
};
use windows_sys::Win32::{
    Foundation::RECT,
    Graphics::Gdi::{EnumDisplayMonitors, GetMonitorInfoW, HDC, HMONITOR, MONITORINFO},
    Storage::FileSystem::{FILE_ATTRIBUTE_DIRECTORY, FILE_ATTRIBUTE_NORMAL},
    UI::Shell::{SHGetFileInfoW, SHFILEINFOW, SHGFI_TYPENAME, SHGFI_USEFILEATTRIBUTES},
};

const MONITORINFOF_PRIMARY: u32 = 1;
const RECYCLE_BIN_PATH: &str = r"::{645FF040-5081-101B-9F08-00AA002F954E}";
const EMPTY_ZIP: &[u8] = &[
    0x50, 0x4b, 0x05, 0x06, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
];

static DESKTOP_DIRTY: AtomicBool = AtomicBool::new(false);
static WATCHER_STARTED: AtomicBool = AtomicBool::new(false);

#[derive(Clone)]
enum NewTemplate {
    Folder,
    Empty,
    Bytes(Vec<u8>),
    File(PathBuf),
}

#[derive(Clone)]
struct NewItemDef {
    label: String,
    base_name: String,
    ext: String,
    is_folder: bool,
    separator_after: bool,
    template: NewTemplate,
}

#[derive(Clone)]
struct EntryMeta {
    name: String,
    path: String,
    icon: Image,
    is_special: bool,
    is_dir: bool,
    size: u64,
    ext: String,
    modified: SystemTime,
}

#[derive(Clone)]
pub struct DesktopState {
    entries: Vec<EntryMeta>,
    entry_model: Rc<VecModel<DesktopEntry>>,
    selected: HashSet<String>,
    last_selected_idx: Option<usize>,
    show_icons: bool,
    auto_arrange: bool,
    icon_size_mode: i32,
    sort_mode: i32,
    sort_desc: bool,
    positions: HashMap<String, (i32, i32)>,
}

impl DesktopState {
    fn load() -> Self {
        let mut s = Self {
            entries: Vec::new(),
            entry_model: Rc::new(VecModel::from(Vec::new())),
            selected: HashSet::new(),
            last_selected_idx: None,
            show_icons: true,
            auto_arrange: false,
            icon_size_mode: 1,
            sort_mode: 0,
            sort_desc: false,
            positions: HashMap::new(),
        };
        if let Ok(txt) = fs::read_to_string(prefs_file()) {
            for line in txt.lines() {
                if let Some((k, v)) = line.split_once('=') {
                    match k {
                        "show_icons" => s.show_icons = v != "0",
                        "auto_arrange" => s.auto_arrange = v != "0",
                        "icon_size" => s.icon_size_mode = v.parse().unwrap_or(1).clamp(0, 2),
                        "sort_mode" => s.sort_mode = v.parse().unwrap_or(0).clamp(0, 3),
                        "sort_desc" => s.sort_desc = v == "1",
                        _ => {}
                    }
                }
            }
        }
        if let Ok(txt) = fs::read_to_string(positions_file()) {
            for line in txt.lines() {
                let mut parts = line.rsplitn(3, '|');
                if let (Some(r), Some(c), Some(p)) = (parts.next(), parts.next(), parts.next()) {
                    if let (Ok(col), Ok(row)) = (c.parse::<i32>(), r.parse::<i32>()) {
                        s.positions.insert(p.to_string(), (col.max(0), row.max(0)));
                    }
                }
            }
        }
        s
    }

    fn save_prefs(&self) {
        let txt = format!(
            "show_icons={}\nauto_arrange={}\nicon_size={}\nsort_mode={}\nsort_desc={}\n",
            if self.show_icons { 1 } else { 0 },
            if self.auto_arrange { 1 } else { 0 },
            self.icon_size_mode,
            self.sort_mode,
            if self.sort_desc { 1 } else { 0 },
        );
        let _ = fs::write(prefs_file(), txt);
    }

    fn save_positions(&self) {
        let lines: Vec<String> = self
            .positions
            .iter()
            .map(|(p, (c, r))| format!("{p}|{c}|{r}"))
            .collect();
        let _ = fs::write(positions_file(), lines.join("\n"));
    }

    fn sort_entries(&mut self) {
        let mode = self.sort_mode;
        let desc = self.sort_desc;
        self.entries.sort_by(|a, b| {
            // Recycle Bin always stays at top unless manually arranged.
            let ord = match (a.is_special, b.is_special) {
                (true, false) => return std::cmp::Ordering::Less,
                (false, true) => return std::cmp::Ordering::Greater,
                _ => match (a.is_dir, b.is_dir) {
                    (true, false) => std::cmp::Ordering::Less,
                    (false, true) => std::cmp::Ordering::Greater,
                    _ => match mode {
                        1 => a.size.cmp(&b.size),
                        2 => a.ext.cmp(&b.ext).then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase())),
                        3 => a.modified.cmp(&b.modified),
                        _ => a.name.to_lowercase().cmp(&b.name.to_lowercase()),
                    },
                },
            };
            if desc { ord.reverse() } else { ord }
        });
    }

    fn assign_missing_positions(&mut self, rows: i32) {
        let rows = rows.max(1);
        let mut occupied: HashSet<(i32, i32)> = self.positions.values().copied().collect();
        for e in &self.entries {
            if !self.positions.contains_key(&e.path) {
                let mut col = 0;
                let mut row = 0;
                while occupied.contains(&(col, row)) {
                    row += 1;
                    if row >= rows {
                        row = 0;
                        col += 1;
                    }
                }
                self.positions.insert(e.path.clone(), (col, row));
                occupied.insert((col, row));
            }
        }
    }

    fn to_models(&self, rows: i32) -> Vec<DesktopEntry> {
        let rows = rows.max(1);
        self.entries
            .iter()
            .enumerate()
            .map(|(i, e)| {
                let (col, row) = if self.auto_arrange {
                    (i as i32 / rows, i as i32 % rows)
                } else {
                    self.positions
                        .get(&e.path)
                        .copied()
                        .unwrap_or((i as i32 / rows, i as i32 % rows))
                };
                DesktopEntry {
                    name: e.name.clone().into(),
                    path: e.path.clone().into(),
                    icon: e.icon.clone(),
                    selected: self.selected.contains(&e.path),
                    is_special: e.is_special,
                    is_dir: e.is_dir,
                    col,
                    row,
                }
            })
            .collect()
    }

    fn update_selection(&self, grid: &DesktopGrid) {
        let rows = self.to_models(grid.get_rows());
        for (index, entry) in rows.into_iter().enumerate() {
            self.entry_model.set_row_data(index, entry);
        }
    }

    fn push_to_grid(&mut self, grid: &DesktopGrid) {
        let rows = grid.get_rows().max(1);
        if !self.auto_arrange {
            self.assign_missing_positions(rows);
        }
        grid.set_show_icons(self.show_icons);
        grid.set_auto_arrange(self.auto_arrange);
        grid.set_icon_size_mode(self.icon_size_mode);
        grid.set_sort_mode(self.sort_mode);
        grid.set_sort_desc(self.sort_desc);
        grid.set_can_paste(win::clipboard_has_files());
        self.entry_model.set_vec(self.to_models(rows));
        grid.set_entries(ModelRc::from(self.entry_model.clone()));
    }

    fn selected_paths(&self) -> Vec<String> {
        self.entries
            .iter()
            .filter(|e| !e.is_special && self.selected.contains(&e.path))
            .map(|e| e.path.clone())
            .collect()
    }
}

fn appdata_path(name: &str) -> PathBuf {
    Path::new(&std::env::var("APPDATA").unwrap_or_default()).join(name)
}
fn prefs_file() -> PathBuf {
    appdata_path("topbar_desktop_prefs.txt")
}
fn positions_file() -> PathBuf {
    appdata_path("topbar_desktop_pos.txt")
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct MonitorRect {
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
    is_primary: bool,
}

fn apply_monitor_bounds(grid: &DesktopGrid, m: MonitorRect) {
    let phys_w = (m.right - m.left).max(1) as u32;
    let phys_h = (m.bottom - m.top).max(1) as u32;
    let pos = PhysicalPosition::new(m.left, m.top);
    let size = PhysicalSize::new(phys_w, phys_h);

    if grid.window().position() != pos {
        grid.window().set_position(pos);
    }
    if grid.window().size() != size {
        grid.window().set_size(size);
    }
}

pub struct WallpaperManager {
    monitors: Vec<MonitorRect>,
    extra_grids: Vec<DesktopGrid>,
    wallpaper: Option<Image>,
    has_wallpaper: bool,
}

impl WallpaperManager {
    pub fn new() -> Self {
        Self {
            monitors: Vec::new(),
            extra_grids: Vec::new(),
            wallpaper: None,
            has_wallpaper: false,
        }
    }

    pub fn set_wallpaper_cache(&mut self, img: Option<Image>, has_wallpaper: bool) {
        self.wallpaper = img;
        self.has_wallpaper = has_wallpaper;
        for g in &self.extra_grids {
            g.set_has_wallpaper(has_wallpaper);
            if let Some(ref image) = self.wallpaper {
                g.set_wallpaper(image.clone());
            }
        }
    }

    pub fn sync(&mut self, primary_grid: &DesktopGrid) {
        let current = enumerate_monitors();
        let layout_changed = current != self.monitors;
        self.monitors = current.clone();

        desktop::hide_icons(true);

        if let Some(&first) = current.first() {
            if !primary_grid.window().is_visible() {
                let _ = primary_grid.show();
            }
            apply_monitor_bounds(primary_grid, first);
            // Update icon rows dynamically based on monitor logical height.
            let scale = primary_grid.window().scale_factor().max(0.5);
            let logical_h = (first.bottom - first.top) as f32 / scale;
            let cell_h = match primary_grid.get_icon_size_mode() {
                0 => 84.0,
                2 => 122.0,
                _ => 102.0,
            };
            let new_rows = ((logical_h - 120.0) / cell_h).floor().max(3.0) as i32;
            if primary_grid.get_rows() != new_rows {
                primary_grid.set_rows(new_rows);
            }
        }

        if layout_changed {
            // Explicitly hide every secondary grid BEFORE dropping so no ghost window flashes
            // in a corner when switching from 2 monitors down to 1.
            for extra in self.extra_grids.drain(..) {
                let _ = extra.hide();
            }
            for &m in current.iter().skip(1) {
                if let Ok(extra) = DesktopGrid::new() {
                    extra.set_entries(ModelRc::from(Rc::new(VecModel::from(Vec::new()))));
                    extra.set_show_icons(false);
                    extra.set_has_wallpaper(self.has_wallpaper);
                    if let Some(ref image) = self.wallpaper {
                        extra.set_wallpaper(image.clone());
                    }
                    let _ = extra.show();
                    apply_monitor_bounds(&extra, m);
                    self.extra_grids.push(extra);
                }
            }
        } else {
            for (extra, &m) in self.extra_grids.iter().zip(current.iter().skip(1)) {
                if !extra.window().is_visible() {
                    let _ = extra.show();
                }
                apply_monitor_bounds(extra, m);
            }
        }

        self.send_extras_to_bottom();
    }

    pub fn send_extras_to_bottom(&self) {
        send_to_bottom();
    }
}

unsafe extern "system" fn monitor_enum_proc(
    hmonitor: HMONITOR,
    _hdc: HDC,
    _lprc: *mut RECT,
    ldata: isize,
) -> i32 {
    let list = &mut *(ldata as *mut Vec<MonitorRect>);
    let mut info: MONITORINFO = std::mem::zeroed();
    info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(hmonitor, &mut info as *mut _ as *mut _) != 0 {
        list.push(MonitorRect {
            left: info.rcMonitor.left,
            top: info.rcMonitor.top,
            right: info.rcMonitor.right,
            bottom: info.rcMonitor.bottom,
            is_primary: (info.dwFlags & MONITORINFOF_PRIMARY) != 0,
        });
    }
    1
}

fn enumerate_monitors() -> Vec<MonitorRect> {
    let mut monitors: Vec<MonitorRect> = Vec::new();
    unsafe {
        EnumDisplayMonitors(
            std::ptr::null_mut(),
            std::ptr::null(),
            Some(monitor_enum_proc),
            &mut monitors as *mut _ as isize,
        );
    }
    monitors.sort_by_key(|m| (!m.is_primary, m.left, m.top, m.right, m.bottom));
    monitors
}

fn desktop_dirs() -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Ok(profile) = std::env::var("USERPROFILE") {
        dirs.push(PathBuf::from(profile).join("Desktop"));
    }
    if let Ok(public) = std::env::var("PUBLIC") {
        dirs.push(PathBuf::from(public).join("Desktop"));
    }
    dirs
}

fn user_desktop_dir() -> Option<PathBuf> {
    let dir = std::env::var("USERPROFILE")
        .ok()
        .map(|p| PathBuf::from(p).join("Desktop"))?;
    let _ = fs::create_dir_all(&dir);
    Some(dir)
}

fn start_desktop_watcher() {
    if WATCHER_STARTED.swap(true, Ordering::SeqCst) {
        return;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn FindFirstChangeNotificationW(
            lp_path_name: *const u16,
            b_watch_subtree: i32,
            dw_notify_filter: u32,
        ) -> windows_sys::Win32::Foundation::HANDLE;
        fn FindNextChangeNotification(h: windows_sys::Win32::Foundation::HANDLE) -> i32;
        fn WaitForMultipleObjects(
            n_count: u32,
            lp_handles: *const windows_sys::Win32::Foundation::HANDLE,
            b_wait_all: i32,
            dw_ms: u32,
        ) -> u32;
    }
    const FILTER: u32 = 0x01 | 0x02 | 0x08 | 0x10; // FILE_NAME | DIR_NAME | SIZE | LAST_WRITE
    const INFINITE: u32 = 0xFFFF_FFFF;

    std::thread::spawn(|| unsafe {
        let mut handles = Vec::new();
        for dir in desktop_dirs() {
            let wide: Vec<u16> = dir
                .to_string_lossy()
                .encode_utf16()
                .chain(std::iter::once(0))
                .collect();
            let h = FindFirstChangeNotificationW(wide.as_ptr(), 0, FILTER);
            if !h.is_null() && h as isize != -1 {
                handles.push(h);
            }
        }
        if handles.is_empty() {
            return;
        }
        loop {
            let res = WaitForMultipleObjects(handles.len() as u32, handles.as_ptr(), 0, INFINITE);
            if (res as usize) < handles.len() {
                DESKTOP_DIRTY.store(true, Ordering::SeqCst);
                let _ = FindNextChangeNotification(handles[res as usize]);
                std::thread::sleep(std::time::Duration::from_millis(250));
            } else {
                std::thread::sleep(std::time::Duration::from_secs(2));
            }
        }
    });
}

/// Returns true if the Desktop watcher saw files created, deleted, or modified.
pub fn take_dirty() -> bool {
    DESKTOP_DIRTY.swap(false, Ordering::SeqCst)
}

fn read_wallpaper_path() -> Option<PathBuf> {
    unsafe {
        let mut buf = [0u16; 512];
        let mut size = (buf.len() * 2) as u32;
        let status = RegGetValueW(
            HKEY_CURRENT_USER,
            w!("Control Panel\\Desktop"),
            w!("WallPaper"),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as *mut _),
            Some(&mut size),
        );
        if status.is_ok() {
            let len = (size as usize / 2).saturating_sub(1);
            let s = String::from_utf16_lossy(&buf[..len]);
            let p = PathBuf::from(s.trim());
            if p.exists() {
                return Some(p);
            }
        }
    }
    None
}

fn load_wallpaper(grid: &DesktopGrid, mgr: &Rc<RefCell<WallpaperManager>>) {
    let mut candidates = Vec::new();
    if let Some(p) = read_wallpaper_path() {
        candidates.push(p);
    }
    if let Ok(appdata) = std::env::var("APPDATA") {
        let transcoded =
            PathBuf::from(appdata).join("Microsoft\\Windows\\Themes\\TranscodedWallpaper");
        if transcoded.exists() {
            candidates.push(transcoded);
        }
    }

    let monitors = enumerate_monitors();
    let max_w = monitors
        .iter()
        .map(|m| (m.right - m.left).max(1) as u32)
        .max()
        .unwrap_or(1920);
    let max_h = monitors
        .iter()
        .map(|m| (m.bottom - m.top).max(1) as u32)
        .max()
        .unwrap_or(1080);

    for path in candidates {
        if let Ok(bytes) = fs::read(&path) {
            if let Ok(dyn_img) = image::load_from_memory(&bytes) {
                drop(bytes);
                let rgba = if dyn_img.width() > max_w || dyn_img.height() > max_h {
                    dyn_img
                        .resize_to_fill(max_w, max_h, image::imageops::FilterType::Triangle)
                        .into_rgba8()
                } else {
                    dyn_img.into_rgba8()
                };
                let (w, h) = rgba.dimensions();
                let raw = rgba.into_raw();
                let buf =
                    slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(&raw, w, h);
                drop(raw);
                let img = Image::from_rgba8(buf);
                grid.set_wallpaper(img.clone());
                grid.set_has_wallpaper(true);
                mgr.borrow_mut().set_wallpaper_cache(Some(img), true);
                return;
            }
        }
    }
    grid.set_has_wallpaper(false);
    mgr.borrow_mut().set_wallpaper_cache(None, false);
}

fn reg_read_string(key: HKEY, value: &str) -> Option<String> {
    let wide_val: Vec<u16> = value.encode_utf16().chain(Some(0)).collect();
    let mut size: u32 = 0;
    let flags = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ;
    let ok = unsafe {
        RegGetValueW(
            key,
            None,
            PCWSTR(wide_val.as_ptr()),
            flags,
            None,
            None,
            Some(&mut size),
        )
    };
    if ok.is_err() || size < 2 {
        return None;
    }
    let mut buf = vec![0u16; (size as usize).div_ceil(2)];
    let ok = unsafe {
        RegGetValueW(
            key,
            None,
            PCWSTR(wide_val.as_ptr()),
            flags,
            None,
            Some(buf.as_mut_ptr() as *mut _),
            Some(&mut size),
        )
    };
    if ok.is_err() {
        return None;
    }
    let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    Some(String::from_utf16_lossy(&buf[..len]))
}

fn reg_read_bytes(key: HKEY, value: &str) -> Option<Vec<u8>> {
    let wide_val: Vec<u16> = value.encode_utf16().chain(Some(0)).collect();
    let mut size: u32 = 0;
    let ok = unsafe {
        RegGetValueW(
            key,
            None,
            PCWSTR(wide_val.as_ptr()),
            RRF_RT_REG_BINARY,
            None,
            None,
            Some(&mut size),
        )
    };
    if ok.is_err() || size == 0 {
        return None;
    }
    let mut buf = vec![0u8; size as usize];
    let ok = unsafe {
        RegGetValueW(
            key,
            None,
            PCWSTR(wide_val.as_ptr()),
            RRF_RT_REG_BINARY,
            None,
            Some(buf.as_mut_ptr() as *mut _),
            Some(&mut size),
        )
    };
    ok.is_ok().then(|| {
        buf.truncate(size as usize);
        buf
    })
}

fn shell_type_name(ext: &str) -> Option<String> {
    let dummy = format!("file{ext}");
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
}

fn resolve_template_file(name: &str) -> Option<PathBuf> {
    let p = PathBuf::from(name);
    if p.is_absolute() && p.exists() {
        return Some(p);
    }
    let mut dirs = Vec::new();
    if let Ok(win_dir) = std::env::var("SystemRoot") {
        dirs.push(PathBuf::from(win_dir).join("ShellNew"));
    }
    if let Ok(pd) = std::env::var("ProgramData") {
        dirs.push(PathBuf::from(pd).join(r"Microsoft\Windows\Templates"));
    }
    if let Ok(ad) = std::env::var("APPDATA") {
        dirs.push(PathBuf::from(ad).join(r"Microsoft\Windows\Templates"));
    }
    for dir in dirs {
        let candidate = dir.join(name);
        if candidate.exists() {
            return Some(candidate);
        }
    }
    None
}

fn scan_shell_new_templates() -> Vec<NewItemDef> {
    let mut out = Vec::new();
    let mut seen_exts = HashSet::new();

    unsafe {
        let mut idx = 0u32;
        let mut name_buf = [0u16; 128];
        loop {
            let mut name_len = name_buf.len() as u32;
            let status = RegEnumKeyExW(
                HKEY_CLASSES_ROOT,
                idx,
                Some(windows::core::PWSTR(name_buf.as_mut_ptr())),
                &mut name_len,
                None,
                None,
                None,
                None,
            );
            if status.is_err() {
                break;
            }
            idx += 1;
            let ext = String::from_utf16_lossy(&name_buf[..name_len as usize]);
            if !ext.starts_with('.')
                || ext.eq_ignore_ascii_case(".lnk")
                || ext.eq_ignore_ascii_case(".library-ms")
            {
                continue;
            }
            let ext_lower = ext.to_lowercase();
            if seen_exts.contains(&ext_lower) {
                continue;
            }
            let subkey = format!(r"{ext}\ShellNew");
            let subkey_wide: Vec<u16> = subkey.encode_utf16().chain(Some(0)).collect();
            let mut sn_key = HKEY::default();
            if RegOpenKeyExW(
                HKEY_CLASSES_ROOT,
                PCWSTR(subkey_wide.as_ptr()),
                Some(0),
                KEY_READ,
                &mut sn_key,
            )
            .is_err()
            {
                continue;
            }
            let template = if let Some(fname) = reg_read_string(sn_key, "FileName") {
                resolve_template_file(&fname)
                    .map(NewTemplate::File)
                    .or_else(|| reg_read_bytes(sn_key, "Data").map(NewTemplate::Bytes))
            } else if let Some(bytes) = reg_read_bytes(sn_key, "Data") {
                Some(NewTemplate::Bytes(bytes))
            } else if reg_read_string(sn_key, "NullFile").is_some() {
                Some(NewTemplate::Empty)
            } else {
                None
            };
            let _ = RegCloseKey(sn_key);

            let Some(template) = template else { continue };
            let Some(label) = shell_type_name(&ext_lower) else {
                continue;
            };
            if label.to_uppercase().ends_with(" FILE")
                && !matches!(
                    ext_lower.as_str(),
                    ".txt" | ".bmp" | ".rtf" | ".zip" | ".docx" | ".xlsx" | ".pptx" | ".md"
                )
            {
                continue;
            }
            seen_exts.insert(ext_lower.clone());
            out.push(NewItemDef {
                base_name: format!("New {label}"),
                label,
                ext: ext_lower,
                is_folder: false,
                separator_after: false,
                template,
            });
        }
    }
    out
}

fn build_new_items() -> Vec<NewItemDef> {
    let mut defaults = vec![
        NewItemDef {
            label: "Text Document".into(),
            base_name: "New Text Document".into(),
            ext: ".txt".into(),
            is_folder: false,
            separator_after: false,
            template: NewTemplate::Empty,
        },
        NewItemDef {
            label: "Bitmap image".into(),
            base_name: "New Bitmap image".into(),
            ext: ".bmp".into(),
            is_folder: false,
            separator_after: false,
            template: NewTemplate::Empty,
        },
        NewItemDef {
            label: "Rich Text Document".into(),
            base_name: "New Rich Text Document".into(),
            ext: ".rtf".into(),
            is_folder: false,
            separator_after: false,
            template: NewTemplate::Bytes(b"{\\rtf1}".to_vec()),
        },
        NewItemDef {
            label: "Compressed (zipped) Folder".into(),
            base_name: "New Compressed (zipped) Folder".into(),
            ext: ".zip".into(),
            is_folder: false,
            separator_after: false,
            template: NewTemplate::Bytes(EMPTY_ZIP.to_vec()),
        },
    ];
    for reg_item in scan_shell_new_templates() {
        if let Some(existing) = defaults
            .iter_mut()
            .find(|d| d.ext.eq_ignore_ascii_case(&reg_item.ext))
        {
            if matches!(
                reg_item.template,
                NewTemplate::File(_) | NewTemplate::Bytes(_)
            ) {
                existing.template = reg_item.template;
            }
            existing.label = reg_item.label;
            existing.base_name = reg_item.base_name;
        } else {
            defaults.push(reg_item);
        }
    }
    defaults.sort_by(|a, b| a.label.to_lowercase().cmp(&b.label.to_lowercase()));
    defaults.truncate(16);

    let mut items = vec![NewItemDef {
        label: "Folder".into(),
        base_name: "New folder".into(),
        ext: String::new(),
        is_folder: true,
        separator_after: true,
        template: NewTemplate::Folder,
    }];
    items.extend(defaults);
    items
}

fn new_menu_models(defs: &[NewItemDef]) -> ModelRc<NewMenuItem> {
    let models: Vec<NewMenuItem> = defs
        .iter()
        .map(|d| {
            let icon = if d.is_folder {
                win::file_icon_for_ext("", FILE_ATTRIBUTE_DIRECTORY)
            } else {
                win::file_icon_for_ext(&d.ext, FILE_ATTRIBUTE_NORMAL)
            }
            .unwrap_or_default();
            NewMenuItem {
                label: d.label.clone().into(),
                icon,
                separator_after: d.separator_after,
            }
        })
        .collect();
    ModelRc::from(Rc::new(VecModel::from(models)))
}

fn create_new_item(def: &NewItemDef) -> Option<PathBuf> {
    let dir = user_desktop_dir()?;
    let mut target = dir.join(format!("{}{}", def.base_name, def.ext));
    let mut n = 2u32;
    while target.exists() && n < 1000 {
        target = dir.join(format!("{} ({n}){}", def.base_name, def.ext));
        n += 1;
    }
    let ok = match &def.template {
        NewTemplate::Folder => fs::create_dir(&target).is_ok(),
        NewTemplate::Empty => fs::write(&target, b"").is_ok(),
        NewTemplate::Bytes(bytes) => fs::write(&target, bytes).is_ok(),
        NewTemplate::File(src) => fs::copy(src, &target)
            .map(|_| ())
            .or_else(|_| fs::write(&target, b""))
            .is_ok(),
    };
    ok.then_some(target)
}

fn copy_dir_recursive(src: &Path, dst: &Path) -> std::io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let ty = entry.file_type()?;
        let to = dst.join(entry.file_name());
        if ty.is_dir() {
            copy_dir_recursive(&entry.path(), &to)?;
        } else {
            fs::copy(entry.path(), to)?;
        }
    }
    Ok(())
}

fn paste_clipboard_to_desktop() -> bool {
    let (paths, is_cut) = win::clipboard_get_files();
    if paths.is_empty() {
        return false;
    }
    let Some(dir) = user_desktop_dir() else {
        return false;
    };
    let mut any_ok = false;
    for p in paths {
        let src = Path::new(&p);
        if !src.exists() {
            continue;
        }
        let fname = src
            .file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        if fname.is_empty() {
            continue;
        }
        let mut target = dir.join(&fname);
        if is_cut && target == src {
            continue;
        }
        if target.exists() {
            let stem = src
                .file_stem()
                .map(|s| s.to_string_lossy().into_owned())
                .unwrap_or_else(|| fname.clone());
            let ext = src
                .extension()
                .map(|s| format!(".{}", s.to_string_lossy()))
                .unwrap_or_default();
            let mut n = 1u32;
            while target.exists() && n < 500 {
                let suffix = if n == 1 {
                    " - Copy".to_string()
                } else {
                    format!(" - Copy ({n})")
                };
                target = dir.join(format!("{stem}{suffix}{ext}"));
                n += 1;
            }
        }
        let ok = if is_cut {
            fs::rename(src, &target).is_ok() || {
                let copied = if src.is_dir() {
                    copy_dir_recursive(src, &target).is_ok()
                } else {
                    fs::copy(src, &target).is_ok()
                };
                if copied {
                    let _ = if src.is_dir() {
                        fs::remove_dir_all(src)
                    } else {
                        fs::remove_file(src)
                    };
                }
                copied
            }
        } else if src.is_dir() {
            copy_dir_recursive(src, &target).is_ok()
        } else {
            fs::copy(src, &target).is_ok()
        };
        if ok {
            any_ok = true;
        }
    }
    any_ok
}

fn rename_desktop_item(old_path: &str, new_name: &str) -> Option<PathBuf> {
    let old = Path::new(old_path);
    if !old.exists() {
        return None;
    }
    let trimmed = new_name.trim();
    if trimmed.is_empty()
        || trimmed
            .chars()
            .any(|c| matches!(c, '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
    {
        return None;
    }
    let parent = old.parent()?;
    let file_name = if old.is_dir() {
        trimmed.to_string()
    } else if let Some(ext) = old.extension().and_then(|e| e.to_str()) {
        let suffix = format!(".{ext}");
        if trimmed.to_lowercase().ends_with(&suffix.to_lowercase()) {
            trimmed.to_string()
        } else {
            format!("{trimmed}{suffix}")
        }
    } else {
        trimmed.to_string()
    };
    let target = parent.join(file_name);
    if target == old {
        return Some(target);
    }
    if target.exists() && !target.to_string_lossy().eq_ignore_ascii_case(old_path) {
        return None;
    }
    fs::rename(old, &target).ok()?;
    Some(target)
}

fn entry_label(path: &Path) -> String {
    if path.is_dir() {
        path.file_name()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default()
    } else {
        path.file_stem()
            .or_else(|| path.file_name())
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default()
    }
}

fn scan_entries() -> Vec<EntryMeta> {
    let mut out = Vec::new();
    let (rb_count, _) = win::recycle_bin_info();
    out.push(EntryMeta {
        name: "Recycle Bin".into(),
        path: RECYCLE_BIN_PATH.into(),
        icon: win::recycle_bin_icon(rb_count > 0).unwrap_or_default(),
        is_special: true,
        is_dir: false,
        size: 0,
        ext: String::new(),
        modified: SystemTime::UNIX_EPOCH,
    });

    for dir in desktop_dirs() {
        let Ok(read) = fs::read_dir(dir) else { continue };
        for item in read.flatten() {
            let path = item.path();
            let file_name = item.file_name().to_string_lossy().into_owned();
            if file_name.eq_ignore_ascii_case("desktop.ini") || file_name.starts_with('.') {
                continue;
            }
            let is_dir = path.is_dir();
            let meta = item.metadata().ok();
            let size = meta.as_ref().map(|m| if is_dir { 0 } else { m.len() }).unwrap_or(0);
            let modified = meta
                .and_then(|m| m.modified().ok())
                .unwrap_or(SystemTime::UNIX_EPOCH);
            let ext = if is_dir {
                String::new()
            } else {
                path.extension()
                    .map(|e| e.to_string_lossy().to_lowercase())
                    .unwrap_or_default()
            };
            let full = path.to_string_lossy().into_owned();
            let label = entry_label(&path);
            let icon = win::file_icon(&full)
                .or_else(|| win::icon(&full))
                .unwrap_or_default();

            out.push(EntryMeta {
                name: label,
                path: full,
                icon,
                is_special: false,
                is_dir,
                size,
                ext,
                modified,
            });
        }
    }
    out
}

fn launch_sibling_or(exe_name: &str, fallback: &str) {
    if let Ok(current) = std::env::current_exe() {
        if let Some(dir) = current.parent() {
            let candidate = dir.join(exe_name);
            if candidate.exists() {
                let _ = Command::new(candidate).spawn();
                return;
            }
        }
    }
    let _ = Command::new(fallback).spawn();
}

/// Every monitor has its own wallpaper window: push all of them behind the apps.
pub fn send_to_bottom() {
    unsafe {
        let mut last = None;
        while let Ok(hwnd) = FindWindowExW(None, last, None, w!("DesktopGrid")) {
            if hwnd.0.is_null() {
                break;
            }
            last = Some(hwnd);
            let mut id = 0;
            GetWindowThreadProcessId(hwnd, Some(&mut id));
            if id == std::process::id() {
                let _ = SetWindowPos(
                    hwnd,
                    Some(HWND_BOTTOM),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
        }
    }
}

pub fn refresh_entries(grid: &DesktopGrid, state: &Rc<RefCell<DesktopState>>) {
    let mut st = state.borrow_mut();
    st.entries = scan_entries();
    st.sort_entries();
    let valid: HashSet<String> = st.entries.iter().map(|e| e.path.clone()).collect();
    st.selected.retain(|p| valid.contains(p));
    st.push_to_grid(grid);
}

pub fn setup() -> Result<
    (
        DesktopGrid,
        Rc<RefCell<WallpaperManager>>,
        Rc<RefCell<DesktopState>>,
    ),
    slint::PlatformError,
> {
    start_desktop_watcher();
    let grid = DesktopGrid::new()?;
    let mgr = Rc::new(RefCell::new(WallpaperManager::new()));
    let state = Rc::new(RefCell::new(DesktopState::load()));

    load_wallpaper(&grid, &mgr);
    let new_defs = Rc::new(build_new_items());
    grid.set_new_items(new_menu_models(&new_defs));

    let _ = grid.show();
    mgr.borrow_mut().sync(&grid);
    refresh_entries(&grid, &state);
    send_to_bottom();

    grid.on_open(|path| {
        if path.as_str() == RECYCLE_BIN_PATH {
            win::open("shell:RecycleBinFolder");
        } else {
            win::open(&path);
        }
    });

    // Clear selection
    {
        let w = grid.as_weak();
        let st = state.clone();
        grid.on_clear_selection(move || {
            let Some(g) = w.upgrade() else { return };
            let mut s = st.borrow_mut();
            if !s.selected.is_empty() || g.get_selected_idx() >= 0 {
                s.selected.clear();
                s.last_selected_idx = None;
                g.set_selected_idx(-1);
                s.update_selection(&g);
            }
        });
    }

    // Select all (Ctrl+A)
    {
        let w = grid.as_weak();
        let st = state.clone();
        grid.on_select_all(move || {
            let Some(g) = w.upgrade() else { return };
            let mut s = st.borrow_mut();
            s.selected = s.entries.iter().map(|e| e.path.clone()).collect();
            s.update_selection(&g);
        });
    }

    // Single / Ctrl / Shift selection
    {
        let w = grid.as_weak();
        let st = state.clone();
        grid.on_select_item(move |idx, ctrl, shift| {
            let Some(g) = w.upgrade() else { return };
            let i = idx as usize;
            let mut s = st.borrow_mut();
            let Some(target_path) = s.entries.get(i).map(|e| e.path.clone()) else {
                return;
            };
            if shift {
                if let Some(anchor) = s.last_selected_idx {
                    let lo = anchor.min(i);
                    let hi = anchor.max(i);
                    if !ctrl {
                        s.selected.clear();
                    }
                    let paths: Vec<String> = (lo..=hi)
                        .filter_map(|j| s.entries.get(j).map(|e| e.path.clone()))
                        .collect();
                    s.selected.extend(paths);
                } else {
                    s.selected.clear();
                    s.selected.insert(target_path);
                    s.last_selected_idx = Some(i);
                }
            } else if ctrl {
                if !s.selected.remove(&target_path) {
                    s.selected.insert(target_path);
                }
                s.last_selected_idx = Some(i);
            } else {
                s.selected.clear();
                s.selected.insert(target_path);
                s.last_selected_idx = Some(i);
            }
            g.set_selected_idx(idx);
            s.update_selection(&g);
        });
    }

    // Rubber-band marquee selection
    {
        let w = grid.as_weak();
        let st = state.clone();
        grid.on_select_rect(move |rx, ry, rw, rh| {
            let Some(g) = w.upgrade() else { return };
            let mut s = st.borrow_mut();
            let rows = g.get_rows().max(1);
            let (cell_w, cell_h, tile_w, tile_h) = match s.icon_size_mode {
                0 => (84.0, 84.0, 74.0, 76.0),
                2 => (112.0, 122.0, 102.0, 114.0),
                _ => (96.0, 102.0, 86.0, 94.0),
            };
            s.selected.clear();
            let mut picked = Vec::new();
            for (i, e) in s.entries.iter().enumerate() {
                let (col, row) = if s.auto_arrange {
                    (i as i32 / rows, i as i32 % rows)
                } else {
                    s.positions
                        .get(&e.path)
                        .copied()
                        .unwrap_or((i as i32 / rows, i as i32 % rows))
                };
                let ex = 16.0 + col as f32 * cell_w;
                let ey = 48.0 + row as f32 * cell_h;
                let hit = ex < rx + rw && ex + tile_w > rx && ey < ry + rh && ey + tile_h > ry;
                if hit {
                    picked.push(e.path.clone());
                }
            }
            s.selected.extend(picked);
            g.set_selected_idx(-1);
            s.update_selection(&g);
        });
    }

    // Drag & drop icon reposition
    {
        let w = grid.as_weak();
        let st = state.clone();
        grid.on_move_item(move |idx, col, row| {
            let Some(g) = w.upgrade() else { return };
            let mut s = st.borrow_mut();
            if s.auto_arrange {
                s.auto_arrange = false;
                s.assign_missing_positions(g.get_rows());
                s.save_prefs();
            }
            let Some(path) = s.entries.get(idx as usize).map(|e| e.path.clone()) else {
                return;
            };
            // Swap if another icon already occupies target cell.
            let old_pos = s.positions.get(&path).copied();
            let occupant = s
                .positions
                .iter()
                .find(|(p, &(c, r))| c == col && r == row && *p != &path)
                .map(|(p, _)| p.clone());
            s.positions.insert(path, (col.max(0), row.max(0)));
            if let (Some(occ), Some(old)) = (occupant, old_pos) {
                s.positions.insert(occ, old);
            }
            s.save_positions();
            s.push_to_grid(&g);
        });
    }

    // Refresh
    {
        let w = grid.as_weak();
        let mgr_r = mgr.clone();
        let st = state.clone();
        grid.on_refresh(move || {
            if let Some(g) = w.upgrade() {
                g.set_selected_idx(-1);
                load_wallpaper(&g, &mgr_r);
                mgr_r.borrow_mut().sync(&g);
                refresh_entries(&g, &st);
            }
        });
    }

    // View › submenu
    {
        let w = grid.as_weak();
        let st = state.clone();
        grid.on_view_action(move |id| {
            let Some(g) = w.upgrade() else { return };
            let mut s = st.borrow_mut();
            match id {
                0 => s.icon_size_mode = 2,
                1 => s.icon_size_mode = 1,
                2 => s.icon_size_mode = 0,
                3 => {
                    s.auto_arrange = !s.auto_arrange;
                    if !s.auto_arrange {
                        s.assign_missing_positions(g.get_rows());
                    }
                }
                4 => s.show_icons = !s.show_icons,
                _ => {}
            }
            s.save_prefs();
            s.push_to_grid(&g);
        });
    }

    // Sort by › submenu
    {
        let w = grid.as_weak();
        let st = state.clone();
        grid.on_sort_action(move |id| {
            let Some(g) = w.upgrade() else { return };
            let mut s = st.borrow_mut();
            if s.sort_mode == id {
                s.sort_desc = !s.sort_desc;
            } else {
                s.sort_mode = id;
                s.sort_desc = false;
            }
            s.auto_arrange = true;
            s.sort_entries();
            s.save_prefs();
            s.push_to_grid(&g);
        });
    }

    // New › item creation + inline rename
    {
        let w = grid.as_weak();
        let defs_ref = new_defs.clone();
        let st = state.clone();
        grid.on_create_new(move |idx| {
            let Some(def) = defs_ref.get(idx as usize) else {
                return;
            };
            let Some(created_path) = create_new_item(def) else {
                return;
            };
            let Some(g) = w.upgrade() else { return };
            let mut s = st.borrow_mut();
            s.entries = scan_entries();
            s.sort_entries();
            let created_str = created_path.to_string_lossy().into_owned();
            s.selected.clear();
            s.selected.insert(created_str.clone());
            let created_idx = s
                .entries
                .iter()
                .position(|e| e.path.eq_ignore_ascii_case(&created_str));
            s.push_to_grid(&g);
            if let Some(i) = created_idx {
                let label = entry_label(&created_path);
                g.set_selected_idx(i as i32);
                g.set_rename_path(created_str.into());
                g.set_rename_text(label.into());
                g.set_rename_idx(i as i32);
                g.invoke_focus_rename();
            }
        });
    }

    // Commit / Cancel inline rename
    {
        let w = grid.as_weak();
        let st = state.clone();
        grid.on_commit_rename(move |old_path, new_name| {
            let Some(g) = w.upgrade() else { return };
            g.set_rename_idx(-1);
            g.set_rename_path("".into());
            g.set_rename_text("".into());
            if let Some(new_path) = rename_desktop_item(&old_path, &new_name) {
                let new_str = new_path.to_string_lossy().into_owned();
                let mut s = st.borrow_mut();
                if let Some(pos) = s.positions.remove(old_path.as_str()) {
                    s.positions.insert(new_str.clone(), pos);
                    s.save_positions();
                }
                s.entries = scan_entries();
                s.sort_entries();
                s.selected.clear();
                s.selected.insert(new_str);
                s.push_to_grid(&g);
            }
        });
    }
    {
        let w = grid.as_weak();
        grid.on_cancel_rename(move || {
            if let Some(g) = w.upgrade() {
                g.set_rename_idx(-1);
                g.set_rename_path("".into());
                g.set_rename_text("".into());
            }
        });
    }

    // Icon context menu actions
    {
        let w = grid.as_weak();
        let st = state.clone();
        grid.on_item_action(move |action, path| {
            let Some(g) = w.upgrade() else { return };
            let target_path = path.to_string();
            let paths = {
                let s = st.borrow();
                let sel = s.selected_paths();
                if sel.is_empty() && target_path != RECYCLE_BIN_PATH {
                    vec![target_path.clone()]
                } else {
                    sel
                }
            };
            match action {
                0 => {
                    if target_path == RECYCLE_BIN_PATH {
                        win::open("shell:RecycleBinFolder");
                    } else {
                        for p in paths {
                            win::open(&p);
                        }
                    }
                }
                1 => {
                    win::open_verb(&target_path, "runas");
                }
                2 => win::open_file_location(&target_path),
                3 => win::open_with(&target_path),
                4 => pins::toggle(&target_path),
                5 => {
                    win::clipboard_set_files(&paths, true);
                    g.set_can_paste(true);
                }
                6 => {
                    win::clipboard_set_files(&paths, false);
                    g.set_can_paste(true);
                }
                7 => {
                    let quoted: Vec<String> = paths.iter().map(|p| format!("\"{p}\"")).collect();
                    win::clipboard_set_text(&quoted.join("\r\n"));
                }
                8 => {
                    let s = st.borrow();
                    if let Some((i, e)) = s
                        .entries
                        .iter()
                        .enumerate()
                        .find(|(_, e)| e.path == target_path && !e.is_special)
                    {
                        g.set_rename_path(e.path.clone().into());
                        g.set_rename_text(e.name.clone().into());
                        g.set_rename_idx(i as i32);
                        g.invoke_focus_rename();
                    }
                }
                9 => {
                    let del_paths = paths.clone();
                    std::thread::spawn(move || {
                        if win::delete_paths(&del_paths, false) {
                            DESKTOP_DIRTY.store(true, Ordering::SeqCst);
                        }
                    });
                }
                10 => win::show_properties(&target_path),
                11 => {
                    std::thread::spawn(move || {
                        win::empty_recycle_bin();
                        DESKTOP_DIRTY.store(true, Ordering::SeqCst);
                    });
                }
                _ => {}
            }
        });
    }

    // Keyboard shortcuts on Desktop
    {
        let w = grid.as_weak();
        let st = state.clone();
        let mgr_r = mgr.clone();
        grid.on_key_action(move |code, _| {
            let Some(g) = w.upgrade() else { return };
            let sel = st.borrow().selected_paths();
            match code {
                0 => {
                    if let Some(p) = sel.first() {
                        win::open(p);
                    } else if st
                        .borrow()
                        .selected
                        .contains(RECYCLE_BIN_PATH)
                    {
                        win::open("shell:RecycleBinFolder");
                    }
                }
                1 | 2 => {
                    if !sel.is_empty() {
                        let perm = code == 2;
                        std::thread::spawn(move || {
                            if win::delete_paths(&sel, perm) {
                                DESKTOP_DIRTY.store(true, Ordering::SeqCst);
                            }
                        });
                    }
                }
                3 => {
                    if let Some(first) = sel.first() {
                        g.invoke_item_action(8, first.clone().into());
                    }
                }
                4 => {
                    load_wallpaper(&g, &mgr_r);
                    refresh_entries(&g, &st);
                }
                5 => {
                    win::clipboard_set_files(&sel, false);
                    g.set_can_paste(win::clipboard_has_files());
                }
                6 => {
                    win::clipboard_set_files(&sel, true);
                    g.set_can_paste(win::clipboard_has_files());
                }
                7 => {
                    if paste_clipboard_to_desktop() {
                        refresh_entries(&g, &st);
                    }
                }
                8 => {
                    let quoted: Vec<String> = sel.iter().map(|p| format!("\"{p}\"")).collect();
                    win::clipboard_set_text(&quoted.join("\r\n"));
                }
                9 => {
                    if let Some(p) = sel.first() {
                        win::show_properties(p);
                    }
                }
                10 => g.invoke_select_all(),
                _ => {}
            }
        });
    }

    // Empty desktop context actions
    {
        let w = grid.as_weak();
        let mgr_r = mgr.clone();
        let st = state.clone();
        grid.on_context_action(move |idx| match idx {
            0 => crate::files::launch(crate::files::THIS_PC),
            1 => {
                if let Some(g) = w.upgrade() {
                    g.set_selected_idx(-1);
                    load_wallpaper(&g, &mgr_r);
                    mgr_r.borrow_mut().sync(&g);
                    refresh_entries(&g, &st);
                }
            }
            2 => {
                let _ = Command::new("powershell.exe").spawn();
            }
            3 => launch_sibling_or("rust-settings.exe", "ms-settings:"),
            4 => launch_sibling_or("rtaskmgr-win32.exe", "taskmgr.exe"),
            5 => {
                if paste_clipboard_to_desktop() {
                    if let Some(g) = w.upgrade() {
                        refresh_entries(&g, &st);
                    }
                }
            }
            6 => {
                let w2 = w.clone();
                std::thread::spawn(move || {
                    if let Some(chosen) = win::pick_image_file() {
                        win::set_wallpaper_file(&chosen);
                        let _ = w2.upgrade_in_event_loop(move |g| {
                            g.invoke_refresh();
                        });
                    }
                });
            }
            _ => {}
        });
    }

    Ok((grid, mgr, state))
}
