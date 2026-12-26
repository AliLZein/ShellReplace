use std::{mem, ptr::null_mut};
use windows_sys::Win32::{
    Foundation::RECT,
    Globalization::*,
    Graphics::Gdi::*,
    System::Power::*,
    UI::Controls::*,
    UI::Input::KeyboardAndMouse::*,
    UI::Shell::*,
    UI::WindowsAndMessaging::*,
};

/// Screen width, and the bottom of the area above the Windows taskbar.
pub fn screen() -> (i32, i32) {
    unsafe {
        let mut r: RECT = mem::zeroed();
        SystemParametersInfoW(SPI_GETWORKAREA, 0, &mut r as *mut _ as _, 0);
        (GetSystemMetrics(SM_CXSCREEN), r.bottom)
    }
}

pub fn active_title() -> String {
    let mut buf = [0u16; 256];
    let len = unsafe { GetWindowTextW(GetForegroundWindow(), buf.as_mut_ptr(), 256) };
    let title = String::from_utf16_lossy(&buf[..len.max(0) as usize]);
    if title.chars().count() > 48 {
        title.chars().take(47).chain(Some('…')).collect()
    } else {
        title
    }
}

/// The keyboard language, such as ENG - US.
pub fn language() -> String {
    unsafe {
        let thread = GetWindowThreadProcessId(GetForegroundWindow(), null_mut());
        let locale = GetKeyboardLayout(thread) as usize as u32 & 0xFFFF;
        let read = |what| {
            let mut buf = [0u16; 9];
            let n = GetLocaleInfoW(locale, what, buf.as_mut_ptr(), 9);
            if n <= 1 {
                return String::new();
            }
            String::from_utf16_lossy(&buf[..(n as usize - 1)]).to_uppercase()
        };
        format!(
            "{} - {}",
            read(LOCALE_SISO639LANGNAME2),
            read(LOCALE_SISO3166CTRYNAME)
        )
    }
}

fn power() -> SYSTEM_POWER_STATUS {
    unsafe {
        let mut status: SYSTEM_POWER_STATUS = mem::zeroed();
        GetSystemPowerStatus(&mut status);
        status
    }
}

pub fn charging() -> bool {
    power().ACLineStatus == 1
}

pub fn battery_icon() -> String {
    let percent: u32 = battery().trim_end_matches('%').parse().unwrap_or(100);
    // Plugged in shows the bolt versions, on battery the plain ones
    let code = match (charging(), percent >= 95) {
        (true, true) => 0xEA93,
        (true, false) => 0xE85A + percent / 10,
        (false, true) => 0xE83F,
        (false, false) => 0xE850 + percent / 10,
    };
    char::from_u32(code).unwrap_or(' ').to_string()
}

pub fn battery() -> String {
    unsafe {
        let mut status: SYSTEM_POWER_STATUS = mem::zeroed();
        if GetSystemPowerStatus(&mut status) == 0 || status.BatteryLifePercent > 100 {
            return String::new();
        }
        format!("{}%", status.BatteryLifePercent)
    }
}

/// Target resolution for cached app and desktop icons.
/// Extracting at 256px and downsampling cleanly to 128px gives an exact 2:1 mip
/// that stays razor sharp on both high-DPI monitors and the software renderer.
const ICON_EXTRACT_SIZE: i32 = 256;
const ICON_CACHE_SIZE: u32 = 128;

/// Reads a program's own high-resolution icon (cached by path).
pub fn icon(path: &str) -> Option<slint::Image> {
    thread_local! {
        static APP_ICONS: std::cell::RefCell<std::collections::HashMap<String, Option<slint::Image>>> =
            Default::default();
    }
    APP_ICONS.with_borrow_mut(|cache| {
        cache
            .entry(path.to_string())
            .or_insert_with(|| {
                let name = wide_vec(path);
                let extracted = unsafe {
                    let mut handle: HICON = null_mut();
                    PrivateExtractIconsW(
                        name.as_ptr(),
                        0,
                        ICON_EXTRACT_SIZE,
                        ICON_EXTRACT_SIZE,
                        &mut handle,
                        null_mut(),
                        1,
                        0,
                    );
                    hicon_to_image(handle)
                };
                extracted.or_else(|| load_file_icon(path))
            })
            .clone()
    })
}

/// The high-resolution icon Windows shows for a file, folder, or shortcut (without shortcut arrow).
pub fn file_icon(path: &str) -> Option<slint::Image> {
    thread_local! {
        static SEEN: std::cell::RefCell<std::collections::HashMap<String, Option<slint::Image>>> =
            Default::default();
    }
    SEEN.with_borrow_mut(|seen| {
        seen.entry(path.to_string())
            .or_insert_with(|| load_file_icon(path))
            .clone()
    })
}

/// Launcher tiles are 36px wide; keeping their cached icons at 64px avoids retaining full desktop-sized bitmaps.
pub fn launcher_icon(path: &str) -> Option<slint::Image> {
    thread_local! {
        static LAUNCHER_ICONS: std::cell::RefCell<std::collections::HashMap<String, Option<slint::Image>>> =
            Default::default();
    }
    LAUNCHER_ICONS.with_borrow_mut(|icons| {
        icons
            .entry(path.to_string())
            .or_insert_with(|| load_file_icon_sized(path, 64))
            .clone()
    })
}

/// The high-resolution icon Windows associates with a file extension or folder attributes.
pub fn file_icon_for_ext(ext: &str, attrs: u32) -> Option<slint::Image> {
    thread_local! {
        static EXT_ICONS: std::cell::RefCell<std::collections::HashMap<(String, u32), Option<slint::Image>>> =
            Default::default();
    }
    let key = (ext.to_lowercase(), attrs);
    EXT_ICONS.with_borrow_mut(|seen| {
        seen.entry(key)
            .or_insert_with(|| {
                let dummy = if ext.is_empty() {
                    "folder".to_string()
                } else {
                    format!("file{ext}")
                };
                load_imagelist_icon_attrs(&dummy, attrs, 4)
                    .or_else(|| load_imagelist_icon_attrs(&dummy, attrs, 2))
                    .or_else(|| load_imagelist_icon_attrs(&dummy, attrs, 0))
            })
            .clone()
    })
}

fn load_file_icon(path: &str) -> Option<slint::Image> {
    load_file_icon_sized(path, ICON_CACHE_SIZE)
}

fn load_file_icon_sized(path: &str, cache_size: u32) -> Option<slint::Image> {
    load_shell_item_image(path, ICON_EXTRACT_SIZE, cache_size)
        .or_else(|| load_imagelist_icon(path, 4, cache_size)) // SHIL_JUMBO (256x256)
        .or_else(|| load_imagelist_icon(path, 2, cache_size)) // SHIL_EXTRALARGE (48x48)
        .or_else(|| load_imagelist_icon(path, 0, cache_size)) // SHIL_LARGE (32x32)
}

#[repr(C)]
struct ShellItemImageFactoryVtbl {
    query_interface: usize,
    add_ref: usize,
    release: unsafe extern "system" fn(*mut core::ffi::c_void) -> u32,
    get_image: unsafe extern "system" fn(
        *mut core::ffi::c_void,
        windows_sys::Win32::Foundation::SIZE,
        u32,
        *mut HBITMAP,
    ) -> i32,
}

#[link(name = "shell32")]
extern "system" {
    fn SHCreateItemFromParsingName(
        psz_path: *const u16,
        pbc: *mut core::ffi::c_void,
        riid: *const windows_sys::core::GUID,
        ppv: *mut *mut core::ffi::c_void,
    ) -> i32;
}

#[repr(C)]
struct ShellItemVtbl {
    query_interface: unsafe extern "system" fn(
        *mut core::ffi::c_void,
        *const windows_sys::core::GUID,
        *mut *mut core::ffi::c_void,
    ) -> i32,
    add_ref: usize,
    release: unsafe extern "system" fn(*mut core::ffi::c_void) -> u32,
    bind_to_handler: unsafe extern "system" fn(
        *mut core::ffi::c_void,
        *mut core::ffi::c_void,
        *const windows_sys::core::GUID,
        *const windows_sys::core::GUID,
        *mut *mut core::ffi::c_void,
    ) -> i32,
    get_parent: usize,
    get_display_name: unsafe extern "system" fn(
        *mut core::ffi::c_void,
        u32,
        *mut *mut u16,
    ) -> i32,
}

#[repr(C)]
struct EnumShellItemsVtbl {
    query_interface: usize,
    add_ref: usize,
    release: unsafe extern "system" fn(*mut core::ffi::c_void) -> u32,
    next: unsafe extern "system" fn(
        *mut core::ffi::c_void,
        u32,
        *mut *mut core::ffi::c_void,
        *mut u32,
    ) -> i32,
}

#[repr(C)]
struct AppActivationManagerVtbl {
    query_interface: usize,
    add_ref: usize,
    release: unsafe extern "system" fn(*mut core::ffi::c_void) -> u32,
    activate_application: unsafe extern "system" fn(
        *mut core::ffi::c_void,
        *const u16,
        *const u16,
        u32,
        *mut u32,
    ) -> i32,
}

const IID_ISHELL_ITEM: windows_sys::core::GUID = windows_sys::core::GUID {
    data1: 0x43826d1e,
    data2: 0xe718,
    data3: 0x42ee,
    data4: [0xbc, 0x55, 0xa1, 0xe2, 0x61, 0xc3, 0x7b, 0xfe],
};
const IID_IENUM_SHELL_ITEMS: windows_sys::core::GUID = windows_sys::core::GUID {
    data1: 0x70629033,
    data2: 0xe363,
    data3: 0x4a28,
    data4: [0xa5, 0x67, 0x0d, 0xb7, 0x80, 0x06, 0xe6, 0xd7],
};
const BHID_ENUM_ITEMS: windows_sys::core::GUID = windows_sys::core::GUID {
    data1: 0x94f60519,
    data2: 0x2850,
    data3: 0x4924,
    data4: [0xaa, 0x5a, 0xd1, 0x5e, 0x84, 0x86, 0x80, 0x39],
};
const IID_ISHELL_ITEM_IMAGE_FACTORY: windows_sys::core::GUID = windows_sys::core::GUID {
    data1: 0xbcc18b79,
    data2: 0xba16,
    data3: 0x442f,
    data4: [0x80, 0xc4, 0x8a, 0x59, 0xc3, 0x0c, 0x46, 0x3b],
};

unsafe fn com_string_to_rust(ptr: *mut u16) -> String {
    if ptr.is_null() {
        return String::new();
    }
    let mut len = 0usize;
    while *ptr.add(len) != 0 {
        len += 1;
    }
    let s = String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len));
    windows::Win32::System::Com::CoTaskMemFree(Some(ptr as *const _));
    s
}

unsafe fn shell_item_icon(
    item: *mut core::ffi::c_void,
    extract_size: i32,
    cache_size: u32,
) -> Option<slint::Image> {
    const SIIGBF_BIGGERSIZEOK: u32 = 0x01;
    const SIIGBF_ICONONLY: u32 = 0x04;
    let si_vtbl = &*(*(item as *const *const ShellItemVtbl));
    let mut factory: *mut core::ffi::c_void = null_mut();
    let hr = (si_vtbl.query_interface)(item, &IID_ISHELL_ITEM_IMAGE_FACTORY, &mut factory);
    if hr < 0 || factory.is_null() {
        return None;
    }
    let vtbl = &*(*(factory as *const *const ShellItemImageFactoryVtbl));
    let mut hbm: HBITMAP = null_mut();
    let sz = windows_sys::Win32::Foundation::SIZE {
        cx: extract_size,
        cy: extract_size,
    };
    let img_hr = (vtbl.get_image)(factory, sz, SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK, &mut hbm);
    (vtbl.release)(factory);
    if img_hr < 0 || hbm.is_null() {
        return None;
    }
    let out = hbitmap_to_image_sized(hbm, true, false, cache_size);
    DeleteObject(hbm as _);
    out
}

/// Enumerates all installed apps from `shell:AppsFolder` (Win32, Start Menu, UWP/Store, MSIX, PWAs).
/// Returns `(display_name, launch_path, icon)` with icons sized to `max_icon_size`.
pub fn shell_apps(max_icon_size: u32) -> Vec<(String, String, slint::Image)> {
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
    const SIGDN_NORMALDISPLAY: u32 = 0;
    const SIGDN_PARENTRELATIVEPARSING: u32 = 0x8001_8001;

    let mut out = Vec::new();
    let folder_name = wide_vec("shell:AppsFolder");
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let mut folder: *mut core::ffi::c_void = null_mut();
        let hr = SHCreateItemFromParsingName(
            folder_name.as_ptr(),
            null_mut(),
            &IID_ISHELL_ITEM,
            &mut folder,
        );
        if hr < 0 || folder.is_null() {
            return out;
        }
        let folder_vtbl = &*(*(folder as *const *const ShellItemVtbl));
        let mut enumerator: *mut core::ffi::c_void = null_mut();
        let bind_hr = (folder_vtbl.bind_to_handler)(
            folder,
            null_mut(),
            &BHID_ENUM_ITEMS,
            &IID_IENUM_SHELL_ITEMS,
            &mut enumerator,
        );
        (folder_vtbl.release)(folder);
        if bind_hr < 0 || enumerator.is_null() {
            return out;
        }

        let enum_vtbl = &*(*(enumerator as *const *const EnumShellItemsVtbl));
        loop {
            let mut item: *mut core::ffi::c_void = null_mut();
            let mut fetched = 0u32;
            let next_hr = (enum_vtbl.next)(enumerator, 1, &mut item, &mut fetched);
            if next_hr != 0 || fetched == 0 || item.is_null() {
                break;
            }
            let si_vtbl = &*(*(item as *const *const ShellItemVtbl));
            let mut name_ptr: *mut u16 = null_mut();
            let mut id_ptr: *mut u16 = null_mut();
            let name_ok = (si_vtbl.get_display_name)(item, SIGDN_NORMALDISPLAY, &mut name_ptr) >= 0;
            let id_ok =
                (si_vtbl.get_display_name)(item, SIGDN_PARENTRELATIVEPARSING, &mut id_ptr) >= 0;
            let name = if name_ok {
                com_string_to_rust(name_ptr).trim().to_string()
            } else {
                String::new()
            };
            let id = if id_ok {
                com_string_to_rust(id_ptr).trim().to_string()
            } else {
                String::new()
            };
            if !name.is_empty() && !id.is_empty() {
                let launch = if id.contains("://") {
                    id
                } else {
                    format!(r"shell:AppsFolder\{id}")
                };
                let extract = (max_icon_size as i32).max(64).min(ICON_EXTRACT_SIZE);
                let icon = shell_item_icon(item, extract, max_icon_size).unwrap_or_default();
                out.push((name, launch, icon));
            }
            (si_vtbl.release)(item);
        }
        (enum_vtbl.release)(enumerator);
    }
    out
}

/// Activates a UWP/MSIX app by its AppUserModelID without relying on `explorer.exe`.
fn activate_uwp_app(aumid: &str) -> bool {
    use windows::{
        core::GUID,
        Win32::System::Com::{CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_APARTMENTTHREADED},
    };
    const CLSID_APP_ACTIVATION_MANAGER: GUID =
        GUID::from_u128(0x45ba127d_10a8_46ea_8ab7_56ea9078943c);
    const IID_APP_ACTIVATION_MANAGER: GUID =
        GUID::from_u128(0x2e941141_7f97_4756_ba1d_9decde894a3d);

    let wide = wide_vec(aumid);
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let Ok(unk): Result<windows::core::IUnknown, _> =
            CoCreateInstance(&CLSID_APP_ACTIVATION_MANAGER, None, CLSCTX_ALL)
        else {
            return false;
        };
        let mut raw: *mut core::ffi::c_void = null_mut();
        let hr = (windows::core::Interface::vtable(&unk).QueryInterface)(
            windows::core::Interface::as_raw(&unk),
            &IID_APP_ACTIVATION_MANAGER,
            &mut raw,
        );
        if hr.is_err() || raw.is_null() {
            return false;
        }
        let vtbl = &*(*(raw as *const *const AppActivationManagerVtbl));
        let mut pid = 0u32;
        let act_hr = (vtbl.activate_application)(raw, wide.as_ptr(), std::ptr::null(), 0, &mut pid);
        (vtbl.release)(raw);
        act_hr >= 0
    }
}

fn load_shell_item_image(path: &str, size: i32, cache_size: u32) -> Option<slint::Image> {
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
    const SIIGBF_BIGGERSIZEOK: u32 = 0x01;
    const SIIGBF_ICONONLY: u32 = 0x04;

    let name = wide_vec(path);
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let mut factory: *mut core::ffi::c_void = null_mut();
        let hr = SHCreateItemFromParsingName(
            name.as_ptr(),
            null_mut(),
            &IID_ISHELL_ITEM_IMAGE_FACTORY,
            &mut factory,
        );
        if hr < 0 || factory.is_null() {
            return None;
        }
        let vtbl = &*(*(factory as *const *const ShellItemImageFactoryVtbl));
        let mut hbm: HBITMAP = null_mut();
        let sz = windows_sys::Win32::Foundation::SIZE { cx: size, cy: size };
        let img_hr = (vtbl.get_image)(
            factory,
            sz,
            SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK,
            &mut hbm,
        );
        (vtbl.release)(factory);
        if img_hr < 0 || hbm.is_null() {
            return None;
        }
        let out = hbitmap_to_image_sized(hbm, true, false, cache_size);
        DeleteObject(hbm as _);
        out
    }
}

fn load_imagelist_icon(path: &str, shil: i32, cache_size: u32) -> Option<slint::Image> {
    load_imagelist_icon_inner(path, 0, false, shil, cache_size)
}

fn load_imagelist_icon_attrs(name: &str, attrs: u32, shil: i32) -> Option<slint::Image> {
    load_imagelist_icon_inner(name, attrs, true, shil, ICON_CACHE_SIZE)
}

fn load_imagelist_icon_inner(
    path: &str,
    attrs: u32,
    use_attrs: bool,
    shil: i32,
    cache_size: u32,
) -> Option<slint::Image> {
    const IID_IIMAGE_LIST: windows_sys::core::GUID = windows_sys::core::GUID {
        data1: 0x46eb5926,
        data2: 0x582e,
        data3: 0x4017,
        data4: [0x9f, 0xdf, 0xe8, 0x99, 0x8d, 0xaa, 0x09, 0x50],
    };

    let name = wide_vec(path);
    unsafe {
        let mut info: SHFILEINFOW = mem::zeroed();
        let mut flags = SHGFI_SYSICONINDEX | SHGFI_LARGEICON;
        if use_attrs {
            flags |= SHGFI_USEFILEATTRIBUTES;
        }
        // Taking it from the system image list leaves off the shortcut arrow
        let res = SHGetFileInfoW(
            name.as_ptr(),
            attrs,
            &mut info,
            mem::size_of::<SHFILEINFOW>() as u32,
            flags,
        );
        if res == 0 {
            return None;
        }
        let mut img_list: *mut core::ffi::c_void = null_mut();
        let hr = SHGetImageList(shil, &IID_IIMAGE_LIST, &mut img_list);
        if hr < 0 || img_list.is_null() {
            return None;
        }
        let hicon = ImageList_GetIcon(img_list as _, info.iIcon, ILD_TRANSPARENT);
        let release_vtbl = *(*(img_list as *const *const [usize; 3]));
        let release: unsafe extern "system" fn(*mut core::ffi::c_void) -> u32 =
            mem::transmute(release_vtbl[2]);
        release(img_list);
        // For SHIL_JUMBO (256x256), Windows parks small icons in the top-left corner.
        hicon_to_image_checked_sized(hicon, shil == 4, cache_size)
    }
}

pub fn key(code: u8) {
    unsafe {
        keybd_event(code, 0, 0, 0);
        keybd_event(code, 0, KEYEVENTF_KEYUP, 0);
    }
}

pub fn open(path: &str) {
    let _ = open_checked(path);
}

pub fn open_checked(path: &str) -> bool {
    if let Some(aumid) = path.strip_prefix(r"shell:AppsFolder\") {
        if aumid.contains('!') && activate_uwp_app(aumid) {
            return true;
        }
    }
    // Folders, drives, This PC and the Recycle Bin open in the built-in Files window
    // so browsing never falls back to explorer.exe.
    if crate::files::open_if_folder(path) {
        return true;
    }
    let verb: [u16; 5] = [111, 112, 101, 110, 0]; // "open"
    let wide = wide_vec(path);
    let res = unsafe {
        ShellExecuteW(
            null_mut(),
            verb.as_ptr(),
            wide.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    (res as isize) > 32
}

/// Launches the Windows Snipping Tool screen-clip overlay (works without explorer.exe).
pub fn snip() {
    if open_checked("ms-screenclip:") {
        return;
    }
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        let exe = std::path::PathBuf::from(local).join(r"Microsoft\WindowsApps\SnippingTool.exe");
        if exe.exists() {
            let _ = std::process::Command::new(exe).arg("/clip").spawn();
            return;
        }
    }
    let _ = std::process::Command::new("SnippingTool.exe")
        .arg("/clip")
        .spawn();
}

fn wide_vec(path: &str) -> Vec<u16> {
    path.encode_utf16().chain(Some(0)).collect()
}

fn hicon_to_image(handle: HICON) -> Option<slint::Image> {
    hicon_to_image_checked(handle, false)
}

/// Converts a borrowed HICON (e.g. from system tray `Shell_NotifyIcon`) without destroying it.
pub fn hicon_borrowed_to_image(raw: isize) -> Option<slint::Image> {
    let handle = raw as HICON;
    unsafe {
        if handle.is_null() {
            return None;
        }
        let mut info: ICONINFO = mem::zeroed();
        if GetIconInfo(handle, &mut info) == 0 {
            return None;
        }
        let out = if !info.hbmColor.is_null() {
            hbitmap_to_image_sized(info.hbmColor, false, false, 32)
        } else {
            None
        };
        if !info.hbmColor.is_null() {
            DeleteObject(info.hbmColor as _);
        }
        if !info.hbmMask.is_null() {
            DeleteObject(info.hbmMask as _);
        }
        out
    }
}

fn hicon_to_image_checked(handle: HICON, reject_tiny_corner: bool) -> Option<slint::Image> {
    hicon_to_image_checked_sized(handle, reject_tiny_corner, ICON_CACHE_SIZE)
}

fn hicon_to_image_checked_sized(
    handle: HICON,
    reject_tiny_corner: bool,
    cache_size: u32,
) -> Option<slint::Image> {
    unsafe {
        if handle.is_null() {
            return None;
        }
        let mut info: ICONINFO = mem::zeroed();
        if GetIconInfo(handle, &mut info) == 0 {
            DestroyIcon(handle);
            return None;
        }
        let out = if !info.hbmColor.is_null() {
            hbitmap_to_image_sized(info.hbmColor, false, reject_tiny_corner, cache_size)
        } else {
            None
        };
        if !info.hbmColor.is_null() {
            DeleteObject(info.hbmColor as _);
        }
        if !info.hbmMask.is_null() {
            DeleteObject(info.hbmMask as _);
        }
        DestroyIcon(handle);
        out
    }
}

fn hbitmap_to_image_sized(
    hbm: HBITMAP,
    is_premultiplied: bool,
    reject_tiny_corner: bool,
    max_size: u32,
) -> Option<slint::Image> {
    unsafe {
        let mut bmp: BITMAP = mem::zeroed();
        if GetObjectW(
            hbm as _,
            mem::size_of::<BITMAP>() as i32,
            &mut bmp as *mut _ as *mut _,
        ) == 0
        {
            return None;
        }
        let w = bmp.bmWidth;
        let h = bmp.bmHeight.abs();
        if w <= 0 || h <= 0 {
            return None;
        }
        let mut bmi: BITMAPINFO = mem::zeroed();
        bmi.bmiHeader.biSize = mem::size_of::<BITMAPINFOHEADER>() as u32;
        bmi.bmiHeader.biWidth = w;
        bmi.bmiHeader.biHeight = -h; // top-down
        bmi.bmiHeader.biPlanes = 1;
        bmi.bmiHeader.biBitCount = 32;
        bmi.bmiHeader.biCompression = BI_RGB;
        let mut pixels = vec![0u8; (w as usize) * (h as usize) * 4];
        let dc = GetDC(null_mut());
        let lines = GetDIBits(
            dc,
            hbm,
            0,
            h as u32,
            pixels.as_mut_ptr() as _,
            &mut bmi,
            DIB_RGB_COLORS,
        );
        ReleaseDC(null_mut(), dc);
        if lines == 0 {
            return None;
        }

        let opaque = pixels.chunks(4).all(|p| p[3] == 0);
        for p in pixels.chunks_mut(4) {
            p.swap(0, 2); // BGRA -> RGBA
            if opaque {
                p[3] = 255;
            } else if !is_premultiplied && p[3] < 255 {
                let a = p[3] as u32;
                p[0] = ((p[0] as u32 * a + 127) / 255) as u8;
                p[1] = ((p[1] as u32 * a + 127) / 255) as u8;
                p[2] = ((p[2] as u32 * a + 127) / 255) as u8;
            }
        }

        // Detect Windows SHIL_JUMBO fallback where a tiny 32/48px icon sits in the top-left corner.
        if reject_tiny_corner && w >= 128 && h >= 128 {
            let mut has_outside = false;
            'outer: for y in 0..h as usize {
                let row = y * (w as usize);
                for x in 0..w as usize {
                    if (x >= 64 || y >= 64) && pixels[(row + x) * 4 + 3] > 0 {
                        has_outside = true;
                        break 'outer;
                    }
                }
            }
            if !has_outside {
                return None;
            }
        }

        let (final_w, final_h, final_pixels) =
            if (w as u32) > max_size || (h as u32) > max_size {
                let img = image::RgbaImage::from_raw(w as u32, h as u32, pixels)?;
                let mut resized = image::imageops::resize(
                    &img,
                    max_size,
                    max_size,
                    image::imageops::FilterType::Lanczos3,
                );
                // Clamp Lanczos ringing so premultiplied RGB never exceeds alpha.
                for p in resized.pixels_mut() {
                    let a = p[3];
                    if p[0] > a {
                        p[0] = a;
                    }
                    if p[1] > a {
                        p[1] = a;
                    }
                    if p[2] > a {
                        p[2] = a;
                    }
                }
                (max_size, max_size, resized.into_raw())
            } else {
                (w as u32, h as u32, pixels)
            };

        let buffer = slint::SharedPixelBuffer::<slint::Rgba8Pixel>::clone_from_slice(
            &final_pixels,
            final_w,
            final_h,
        );
        Some(slint::Image::from_rgba8_premultiplied(buffer))
    }
}

unsafe extern "system" fn found(
    monitor: HMONITOR,
    _: HDC,
    _: *mut windows_sys::Win32::Foundation::RECT,
    list: isize,
) -> i32 {
    let mut info: MONITORINFO = mem::zeroed();
    info.cbSize = mem::size_of::<MONITORINFO>() as u32;
    if GetMonitorInfoW(monitor, &mut info) != 0 {
        let r = info.rcMonitor;
        // Filter by MONITORINFOF_PRIMARY rather than (0,0) so display switches always work cleanly.
        if (info.dwFlags & 1) == 0 {
            (*(list as *mut Vec<(i32, i32)>)).push(((r.left + r.right) / 2, (r.top + r.bottom) / 2));
        }
    }
    1
}

/// The centre of every monitor except the main one.
pub fn other_monitors() -> Vec<(i32, i32)> {
    let mut list: Vec<(i32, i32)> = Vec::new();
    unsafe {
        EnumDisplayMonitors(
            null_mut(),
            std::ptr::null(),
            Some(found),
            &mut list as *mut _ as isize,
        )
    };
    list
}

/// (left, top, width, height, work-area bottom) of the monitor holding this point.
pub fn monitor_at((x, y): (i32, i32)) -> (i32, i32, i32, i32, i32) {
    unsafe {
        let at = windows_sys::Win32::Foundation::POINT { x, y };
        let mut info: MONITORINFO = mem::zeroed();
        info.cbSize = mem::size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(MonitorFromPoint(at, MONITOR_DEFAULTTONEAREST), &mut info);
        let r = info.rcMonitor;
        (r.left, r.top, r.right - r.left, r.bottom - r.top, info.rcWork.bottom)
    }
}

/// The main monitor, where the main drop-down and dock live.
pub fn monitor() -> (i32, i32, i32, i32, i32) {
    unsafe {
        let at = windows_sys::Win32::Foundation::POINT { x: 0, y: 0 };
        let mut info: MONITORINFO = mem::zeroed();
        info.cbSize = mem::size_of::<MONITORINFO>() as u32;
        GetMonitorInfoW(MonitorFromPoint(at, MONITOR_DEFAULTTOPRIMARY), &mut info);
        let r = info.rcMonitor;
        (r.left, r.top, r.right - r.left, r.bottom - r.top, info.rcWork.bottom)
    }
}

/// Opens the native Windows Properties dialog for a file or folder.
pub fn show_properties(path: &str) {
    #[repr(C)]
    struct ShellExecuteInfoW {
        cb_size: u32,
        f_mask: u32,
        hwnd: windows_sys::Win32::Foundation::HWND,
        lp_verb: *const u16,
        lp_file: *const u16,
        lp_parameters: *const u16,
        lp_directory: *const u16,
        n_show: i32,
        h_inst_app: windows_sys::Win32::Foundation::HINSTANCE,
        lp_id_list: *mut core::ffi::c_void,
        lp_class: *const u16,
        hkey_class: *mut core::ffi::c_void,
        dw_hot_key: u32,
        h_icon_or_monitor: *mut core::ffi::c_void,
        h_process: windows_sys::Win32::Foundation::HANDLE,
    }
    #[link(name = "shell32")]
    extern "system" {
        fn ShellExecuteExW(info: *mut ShellExecuteInfoW) -> i32;
    }
    const SEE_MASK_INVOKEIDLIST: u32 = 0x0C;
    let verb = wide_vec("properties");
    let file = wide_vec(path);
    unsafe {
        let mut sei: ShellExecuteInfoW = mem::zeroed();
        sei.cb_size = mem::size_of::<ShellExecuteInfoW>() as u32;
        sei.f_mask = SEE_MASK_INVOKEIDLIST;
        sei.lp_verb = verb.as_ptr();
        sei.lp_file = file.as_ptr();
        sei.n_show = SW_SHOWNORMAL;
        ShellExecuteExW(&mut sei);
    }
}

/// Launches a file or executable with a custom verb (e.g. "runas").
pub fn open_verb(path: &str, verb: &str) -> bool {
    let v = wide_vec(verb);
    let f = wide_vec(path);
    let res = unsafe {
        ShellExecuteW(
            null_mut(),
            v.as_ptr(),
            f.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            SW_SHOWNORMAL,
        )
    };
    (res as isize) > 32
}

/// Opens the native Windows "Open with..." dialog for a file.
pub fn open_with(path: &str) {
    let _ = std::process::Command::new("rundll32.exe")
        .args(["shell32.dll,OpenAs_RunDLL", path])
        .spawn();
}

/// Opens the folder containing a file (resolving `.lnk` targets first).
pub fn open_file_location(path: &str) {
    let target = if path.to_lowercase().ends_with(".lnk") {
        resolve_shortcut_target(path).unwrap_or_else(|| path.to_string())
    } else {
        path.to_string()
    };
    if let Some(parent) = std::path::Path::new(&target).parent() {
        open(&parent.to_string_lossy());
    }
}

/// Resolves a `.lnk` shortcut's target path if available.
pub fn resolve_shortcut_target(path: &str) -> Option<String> {
    use windows::core::{Interface, HSTRING};
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, IPersistFile, CLSCTX_INPROC_SERVER,
        COINIT_APARTMENTTHREADED, STGM_READ,
    };
    use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        link.cast::<IPersistFile>()
            .ok()?
            .Load(&HSTRING::from(path), STGM_READ)
            .ok()?;
        let mut buf = [0u16; 520];
        link.GetPath(&mut buf, std::ptr::null_mut(), 0).ok()?;
        let end = buf.iter().position(|c| *c == 0)?;
        let found = String::from_utf16_lossy(&buf[..end]);
        (!found.is_empty()).then_some(found)
    }
}

/// Sets the Windows desktop wallpaper path via SystemParametersInfoW.
pub fn set_wallpaper_file(path: &str) -> bool {
    let w = wide_vec(path);
    unsafe {
        SystemParametersInfoW(
            SPI_SETDESKWALLPAPER,
            0,
            w.as_ptr() as *mut _,
            SPIF_UPDATEINIFILE | SPIF_SENDCHANGE,
        ) != 0
    }
}

/// Opens a native Windows file picker for image files (zero resident memory).
pub fn pick_image_file() -> Option<String> {
    #[repr(C)]
    struct OpenFileNameW {
        l_struct_size: u32,
        hwnd_owner: windows_sys::Win32::Foundation::HWND,
        h_instance: windows_sys::Win32::Foundation::HINSTANCE,
        lpstr_filter: *const u16,
        lpstr_custom_filter: *mut u16,
        n_max_cust_filter: u32,
        n_filter_index: u32,
        lpstr_file: *mut u16,
        n_max_file: u32,
        lpstr_file_title: *mut u16,
        n_max_file_title: u32,
        lpstr_initial_dir: *const u16,
        lpstr_title: *const u16,
        flags: u32,
        n_file_offset: u16,
        n_file_extension: u16,
        lpstr_def_ext: *const u16,
        l_cust_data: isize,
        lpfn_hook: usize,
        lp_template_name: *const u16,
        pv_reserved: *mut core::ffi::c_void,
        dw_reserved: u32,
        flags_ex: u32,
    }
    #[link(name = "comdlg32")]
    extern "system" {
        fn GetOpenFileNameW(ofn: *mut OpenFileNameW) -> i32;
    }
    const OFN_FILEMUSTEXIST: u32 = 0x0000_1000;
    const OFN_PATHMUSTEXIST: u32 = 0x0000_0800;
    const OFN_NOCHANGEDIR: u32 = 0x0000_0008;
    let filter: Vec<u16> = "Images (*.jpg;*.jpeg;*.png;*.bmp;*.webp)\0*.jpg;*.jpeg;*.png;*.bmp;*.webp\0All Files (*.*)\0*.*\0\0"
        .encode_utf16()
        .collect();
    let title = wide_vec("Choose desktop wallpaper");
    let mut file_buf = vec![0u16; 520];
    unsafe {
        let mut ofn: OpenFileNameW = mem::zeroed();
        ofn.l_struct_size = mem::size_of::<OpenFileNameW>() as u32;
        ofn.lpstr_filter = filter.as_ptr();
        ofn.lpstr_file = file_buf.as_mut_ptr();
        ofn.n_max_file = file_buf.len() as u32;
        ofn.lpstr_title = title.as_ptr();
        ofn.flags = OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR;
        if GetOpenFileNameW(&mut ofn) != 0 {
            let end = file_buf.iter().position(|&c| c == 0).unwrap_or(file_buf.len());
            Some(String::from_utf16_lossy(&file_buf[..end]))
        } else {
            None
        }
    }
}

/// Queries whether the Recycle Bin contains items (`(count, total_bytes)`).
pub fn recycle_bin_info() -> (i64, i64) {
    #[repr(C)]
    struct ShQueryRbInfo {
        cb_size: u32,
        i64_size: i64,
        i64_num_items: i64,
    }
    #[link(name = "shell32")]
    extern "system" {
        fn SHQueryRecycleBinW(psz_root_path: *const u16, info: *mut ShQueryRbInfo) -> i32;
    }
    unsafe {
        let mut info = ShQueryRbInfo {
            cb_size: mem::size_of::<ShQueryRbInfo>() as u32,
            i64_size: 0,
            i64_num_items: 0,
        };
        if SHQueryRecycleBinW(std::ptr::null(), &mut info) >= 0 {
            (info.i64_num_items, info.i64_size)
        } else {
            (0, 0)
        }
    }
}

/// One item inside the Recycle Bin, identified by its shell parsing name.
pub struct RecycleItem {
    pub name: String,
    pub parsing: String,
    pub fs_path: Option<String>,
}

/// Enumerates every item currently in the Recycle Bin via shell COM.
pub fn recycle_bin_items() -> Vec<RecycleItem> {
    use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
    const SIGDN_NORMALDISPLAY: u32 = 0;
    const SIGDN_PARENTRELATIVEPARSING: u32 = 0x8001_8001;
    const SIGDN_DESKTOPABSOLUTEPARSING: u32 = 0x8002_8000;
    const SIGDN_FILESYSPATH: u32 = 0x8005_8000;

    let mut out = Vec::new();
    let folder_name = wide_vec("shell:RecycleBinFolder");
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let mut folder: *mut core::ffi::c_void = null_mut();
        let hr = SHCreateItemFromParsingName(
            folder_name.as_ptr(),
            null_mut(),
            &IID_ISHELL_ITEM,
            &mut folder,
        );
        if hr < 0 || folder.is_null() {
            return out;
        }
        let folder_vtbl = &*(*(folder as *const *const ShellItemVtbl));
        let mut enumerator: *mut core::ffi::c_void = null_mut();
        let bind_hr = (folder_vtbl.bind_to_handler)(
            folder,
            null_mut(),
            &BHID_ENUM_ITEMS,
            &IID_IENUM_SHELL_ITEMS,
            &mut enumerator,
        );
        (folder_vtbl.release)(folder);
        if bind_hr < 0 || enumerator.is_null() {
            return out;
        }

        let enum_vtbl = &*(*(enumerator as *const *const EnumShellItemsVtbl));
        loop {
            let mut item: *mut core::ffi::c_void = null_mut();
            let mut fetched = 0u32;
            let next_hr = (enum_vtbl.next)(enumerator, 1, &mut item, &mut fetched);
            if next_hr != 0 || fetched == 0 || item.is_null() {
                break;
            }
            let si_vtbl = &*(*(item as *const *const ShellItemVtbl));
            let get = |flags: u32| -> String {
                let mut ptr: *mut u16 = null_mut();
                if (si_vtbl.get_display_name)(item, flags, &mut ptr) >= 0 {
                    com_string_to_rust(ptr).trim().to_string()
                } else {
                    String::new()
                }
            };
            let name = get(SIGDN_NORMALDISPLAY);
            let mut parsing = get(SIGDN_DESKTOPABSOLUTEPARSING);
            if parsing.is_empty() {
                parsing = get(SIGDN_PARENTRELATIVEPARSING);
            }
            let fs_path = get(SIGDN_FILESYSPATH);
            if !name.is_empty() && !parsing.is_empty() {
                out.push(RecycleItem {
                    name,
                    parsing,
                    fs_path: (!fs_path.is_empty()).then_some(fs_path),
                });
            }
            (si_vtbl.release)(item);
        }
        (enum_vtbl.release)(enumerator);
    }
    out
}

/// Permanently removes items from the Recycle Bin using IFileOperation.
pub fn recycle_bin_delete(parsing_paths: &[String]) -> bool {
    use windows::core::HSTRING;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CLSCTX_ALL, COINIT_APARTMENTTHREADED,
    };
    use windows::Win32::UI::Shell::{
        FileOperation, IFileOperation, IShellItem, SHCreateItemFromParsingName, FOF_NO_UI,
    };
    if parsing_paths.is_empty() {
        return false;
    }
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let Ok(op): Result<IFileOperation, _> =
            CoCreateInstance(&FileOperation, None, CLSCTX_ALL)
        else {
            return false;
        };
        if op.SetOperationFlags(FOF_NO_UI).is_err() {
            return false;
        }
        let mut queued = 0usize;
        for path in parsing_paths {
            let Ok(item): Result<IShellItem, _> =
                SHCreateItemFromParsingName(&HSTRING::from(path.as_str()), None)
            else {
                continue;
            };
            if op.DeleteItem(&item, None).is_ok() {
                queued += 1;
            }
        }
        if queued == 0 || op.PerformOperations().is_err() {
            return false;
        }
        match op.GetAnyOperationsAborted() {
            Ok(aborted) => !aborted.as_bool(),
            Err(_) => false,
        }
    }
}

/// Empties the Windows Recycle Bin; returns false if cancelled or failed.
pub fn empty_recycle_bin() -> bool {
    #[link(name = "shell32")]
    extern "system" {
        fn SHEmptyRecycleBinW(
            hwnd: windows_sys::Win32::Foundation::HWND,
            psz_root_path: *const u16,
            dw_flags: u32,
        ) -> i32;
    }
    unsafe { SHEmptyRecycleBinW(null_mut(), std::ptr::null(), 0) >= 0 }
}

/// Sends files/folders to the Recycle Bin (or permanently deletes if `permanent` is true).
pub fn delete_paths(paths: &[String], permanent: bool) -> bool {
    if paths.is_empty() {
        return false;
    }
    #[repr(C, packed(1))]
    #[cfg(target_pointer_width = "32")]
    struct ShFileOpStructW {
        hwnd: windows_sys::Win32::Foundation::HWND,
        w_func: u32,
        p_from: *const u16,
        p_to: *const u16,
        f_flags: u16,
        f_any_operations_aborted: i32,
        h_name_mappings: *mut core::ffi::c_void,
        lpsz_progress_title: *const u16,
    }
    #[repr(C)]
    #[cfg(target_pointer_width = "64")]
    struct ShFileOpStructW {
        hwnd: windows_sys::Win32::Foundation::HWND,
        w_func: u32,
        p_from: *const u16,
        p_to: *const u16,
        f_flags: u16,
        f_any_operations_aborted: i32,
        h_name_mappings: *mut core::ffi::c_void,
        lpsz_progress_title: *const u16,
    }
    #[link(name = "shell32")]
    extern "system" {
        fn SHFileOperationW(op: *mut ShFileOpStructW) -> i32;
    }
    const FO_DELETE: u32 = 3;
    const FOF_ALLOWUNDO: u16 = 0x0040;
    const FOF_NOCONFIRMATION: u16 = 0x0010;
    let mut from: Vec<u16> = Vec::new();
    for p in paths {
        from.extend(p.encode_utf16());
        from.push(0);
    }
    from.push(0); // double-null terminated list
    unsafe {
        let mut op: ShFileOpStructW = mem::zeroed();
        op.w_func = FO_DELETE;
        op.p_from = from.as_ptr();
        op.f_flags = if permanent {
            0
        } else {
            FOF_ALLOWUNDO | FOF_NOCONFIRMATION
        };
        SHFileOperationW(&mut op) == 0 && op.f_any_operations_aborted == 0
    }
}

/// Copies or cuts file paths onto the real Windows CF_HDROP clipboard.
pub fn clipboard_set_files(paths: &[String], is_cut: bool) -> bool {
    if paths.is_empty() {
        return false;
    }
    #[repr(C)]
    struct DropFiles {
        p_files: u32,
        pt_x: i32,
        pt_y: i32,
        f_nc: i32,
        f_wide: i32,
    }
    #[link(name = "user32")]
    extern "system" {
        fn OpenClipboard(hwnd: windows_sys::Win32::Foundation::HWND) -> i32;
        fn CloseClipboard() -> i32;
        fn EmptyClipboard() -> i32;
        fn SetClipboardData(fmt: u32, mem: *mut core::ffi::c_void) -> *mut core::ffi::c_void;
        fn RegisterClipboardFormatW(name: *const u16) -> u32;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GlobalAlloc(flags: u32, bytes: usize) -> *mut core::ffi::c_void;
        fn GlobalLock(mem: *mut core::ffi::c_void) -> *mut core::ffi::c_void;
        fn GlobalUnlock(mem: *mut core::ffi::c_void) -> i32;
        fn GlobalFree(mem: *mut core::ffi::c_void) -> *mut core::ffi::c_void;
    }
    const CF_HDROP: u32 = 15;
    const GMEM_MOVEABLE: u32 = 0x0002;
    const GMEM_ZEROINIT: u32 = 0x0040;
    const DROPEFFECT_COPY: u32 = 1;
    const DROPEFFECT_MOVE: u32 = 2;

    let mut list: Vec<u16> = Vec::new();
    for p in paths {
        list.extend(p.encode_utf16());
        list.push(0);
    }
    list.push(0);

    unsafe {
        if OpenClipboard(null_mut()) == 0 {
            return false;
        }
        EmptyClipboard();

        let total = mem::size_of::<DropFiles>() + list.len() * 2;
        let hmem = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, total);
        if hmem.is_null() {
            CloseClipboard();
            return false;
        }
        let ptr = GlobalLock(hmem) as *mut u8;
        if ptr.is_null() {
            GlobalFree(hmem);
            CloseClipboard();
            return false;
        }
        let df = DropFiles {
            p_files: mem::size_of::<DropFiles>() as u32,
            pt_x: 0,
            pt_y: 0,
            f_nc: 0,
            f_wide: 1,
        };
        std::ptr::copy_nonoverlapping(&df as *const _ as *const u8, ptr, mem::size_of::<DropFiles>());
        std::ptr::copy_nonoverlapping(
            list.as_ptr() as *const u8,
            ptr.add(mem::size_of::<DropFiles>()),
            list.len() * 2,
        );
        GlobalUnlock(hmem);
        SetClipboardData(CF_HDROP, hmem);

        // Preferred DropEffect tells Windows Explorer / our Desktop whether it's Cut or Copy.
        let fmt_name = wide_vec("Preferred DropEffect");
        let fmt = RegisterClipboardFormatW(fmt_name.as_ptr());
        if fmt != 0 {
            let eff_mem = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, 4);
            if !eff_mem.is_null() {
                let eff_ptr = GlobalLock(eff_mem) as *mut u32;
                if !eff_ptr.is_null() {
                    *eff_ptr = if is_cut { DROPEFFECT_MOVE } else { DROPEFFECT_COPY };
                    GlobalUnlock(eff_mem);
                    SetClipboardData(fmt, eff_mem);
                } else {
                    GlobalFree(eff_mem);
                }
            }
        }
        CloseClipboard();
        true
    }
}

/// Reads file paths and cut flag (`(paths, is_cut)`) from the Windows CF_HDROP clipboard.
pub fn clipboard_get_files() -> (Vec<String>, bool) {
    #[link(name = "user32")]
    extern "system" {
        fn OpenClipboard(hwnd: windows_sys::Win32::Foundation::HWND) -> i32;
        fn CloseClipboard() -> i32;
        fn GetClipboardData(fmt: u32) -> *mut core::ffi::c_void;
        fn IsClipboardFormatAvailable(fmt: u32) -> i32;
        fn RegisterClipboardFormatW(name: *const u16) -> u32;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GlobalLock(mem: *mut core::ffi::c_void) -> *mut core::ffi::c_void;
        fn GlobalUnlock(mem: *mut core::ffi::c_void) -> i32;
    }
    #[link(name = "shell32")]
    extern "system" {
        fn DragQueryFileW(hdrop: *mut core::ffi::c_void, idx: u32, buf: *mut u16, cch: u32) -> u32;
    }
    const CF_HDROP: u32 = 15;
    const DROPEFFECT_MOVE: u32 = 2;

    let mut out = Vec::new();
    let mut is_cut = false;
    unsafe {
        if IsClipboardFormatAvailable(CF_HDROP) == 0 || OpenClipboard(null_mut()) == 0 {
            return (out, is_cut);
        }
        let hdrop = GetClipboardData(CF_HDROP);
        if !hdrop.is_null() {
            let count = DragQueryFileW(hdrop, u32::MAX, std::ptr::null_mut(), 0);
            for i in 0..count {
                let len = DragQueryFileW(hdrop, i, std::ptr::null_mut(), 0);
                if len > 0 {
                    let mut buf = vec![0u16; (len + 1) as usize];
                    DragQueryFileW(hdrop, i, buf.as_mut_ptr(), len + 1);
                    out.push(String::from_utf16_lossy(&buf[..len as usize]));
                }
            }
        }
        let fmt_name = wide_vec("Preferred DropEffect");
        let fmt = RegisterClipboardFormatW(fmt_name.as_ptr());
        if fmt != 0 && IsClipboardFormatAvailable(fmt) != 0 {
            let eff_mem = GetClipboardData(fmt);
            if !eff_mem.is_null() {
                let eff_ptr = GlobalLock(eff_mem) as *const u32;
                if !eff_ptr.is_null() {
                    is_cut = (*eff_ptr & DROPEFFECT_MOVE) != 0;
                    GlobalUnlock(eff_mem);
                }
            }
        }
        CloseClipboard();
    }
    (out, is_cut)
}

/// Returns true if CF_HDROP files are currently on the clipboard.
pub fn clipboard_has_files() -> bool {
    #[link(name = "user32")]
    extern "system" {
        fn IsClipboardFormatAvailable(fmt: u32) -> i32;
    }
    unsafe { IsClipboardFormatAvailable(15) != 0 }
}

/// Empties the Windows clipboard (used after a Cut + Paste move completes).
pub fn clipboard_clear() {
    #[link(name = "user32")]
    extern "system" {
        fn OpenClipboard(hwnd: windows_sys::Win32::Foundation::HWND) -> i32;
        fn CloseClipboard() -> i32;
        fn EmptyClipboard() -> i32;
    }
    unsafe {
        if OpenClipboard(null_mut()) != 0 {
            EmptyClipboard();
            CloseClipboard();
        }
    }
}

/// Copies plain text to the Windows clipboard (used for "Copy as path").
pub fn clipboard_set_text(text: &str) -> bool {
    #[link(name = "user32")]
    extern "system" {
        fn OpenClipboard(hwnd: windows_sys::Win32::Foundation::HWND) -> i32;
        fn CloseClipboard() -> i32;
        fn EmptyClipboard() -> i32;
        fn SetClipboardData(fmt: u32, mem: *mut core::ffi::c_void) -> *mut core::ffi::c_void;
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GlobalAlloc(flags: u32, bytes: usize) -> *mut core::ffi::c_void;
        fn GlobalLock(mem: *mut core::ffi::c_void) -> *mut core::ffi::c_void;
        fn GlobalUnlock(mem: *mut core::ffi::c_void) -> i32;
        fn GlobalFree(mem: *mut core::ffi::c_void) -> *mut core::ffi::c_void;
    }
    const CF_UNICODETEXT: u32 = 13;
    const GMEM_MOVEABLE: u32 = 0x0002;
    let wide = wide_vec(text);
    unsafe {
        if OpenClipboard(null_mut()) == 0 {
            return false;
        }
        EmptyClipboard();
        let bytes = wide.len() * 2;
        let hmem = GlobalAlloc(GMEM_MOVEABLE, bytes);
        if hmem.is_null() {
            CloseClipboard();
            return false;
        }
        let ptr = GlobalLock(hmem) as *mut u16;
        if ptr.is_null() {
            GlobalFree(hmem);
            CloseClipboard();
            return false;
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), ptr, wide.len());
        GlobalUnlock(hmem);
        SetClipboardData(CF_UNICODETEXT, hmem);
        CloseClipboard();
        true
    }
}

/// Gets or sets the primary physical monitor's brightness (0..=100) via dxva2.
pub fn get_brightness() -> Option<u32> {
    monitor_brightness(None)
}

pub fn set_brightness(level: u32) -> bool {
    monitor_brightness(Some(level.min(100))).is_some()
}

fn monitor_brightness(set_to: Option<u32>) -> Option<u32> {
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct PhysicalMonitor {
        h_physical: windows_sys::Win32::Foundation::HANDLE,
        sz_desc: [u16; 128],
    }
    #[link(name = "dxva2")]
    extern "system" {
        fn GetNumberOfPhysicalMonitorsFromHMONITOR(hm: HMONITOR, count: *mut u32) -> i32;
        fn GetPhysicalMonitorsFromHMONITOR(
            hm: HMONITOR,
            count: u32,
            arr: *mut PhysicalMonitor,
        ) -> i32;
        fn GetMonitorBrightness(
            hm: windows_sys::Win32::Foundation::HANDLE,
            min: *mut u32,
            cur: *mut u32,
            max: *mut u32,
        ) -> i32;
        fn SetMonitorBrightness(hm: windows_sys::Win32::Foundation::HANDLE, new: u32) -> i32;
        fn DestroyPhysicalMonitors(count: u32, arr: *const PhysicalMonitor) -> i32;
    }
    unsafe {
        let hm = MonitorFromPoint(
            windows_sys::Win32::Foundation::POINT { x: 0, y: 0 },
            MONITOR_DEFAULTTOPRIMARY,
        );
        let mut count = 0u32;
        if GetNumberOfPhysicalMonitorsFromHMONITOR(hm, &mut count) == 0 || count == 0 {
            return None;
        }
        let mut mons = vec![
            PhysicalMonitor {
                h_physical: null_mut(),
                sz_desc: [0u16; 128],
            };
            count as usize
        ];
        if GetPhysicalMonitorsFromHMONITOR(hm, count, mons.as_mut_ptr()) == 0 {
            return None;
        }
        let mut result = None;
        if let Some(target) = set_to {
            let mut min = 0u32;
            let mut cur = 0u32;
            let mut max = 100u32;
            if GetMonitorBrightness(mons[0].h_physical, &mut min, &mut cur, &mut max) != 0
                && max > min
            {
                let scaled = min + ((max - min) * target) / 100;
                if SetMonitorBrightness(mons[0].h_physical, scaled) != 0 {
                    result = Some(target);
                }
            }
        } else {
            let mut min = 0u32;
            let mut cur = 0u32;
            let mut max = 100u32;
            if GetMonitorBrightness(mons[0].h_physical, &mut min, &mut cur, &mut max) != 0
                && max > min
            {
                result = Some(((cur.saturating_sub(min)) * 100) / (max - min));
            }
        }
        DestroyPhysicalMonitors(count, mons.as_ptr());
        result
    }
}

/// Gets the Windows Recycle Bin icon (empty or full) via Shell.
pub fn recycle_bin_icon(full: bool) -> Option<slint::Image> {
    let clsid = if full {
        r"::{645FF040-5081-101B-9F08-00AA002F954E}"
    } else {
        r"::{645FF040-5081-101B-9F08-00AA002F954E}"
    };
    let _ = full;
    load_shell_item_image(clsid, ICON_EXTRACT_SIZE, ICON_CACHE_SIZE)
}

pub fn title_of(window: isize) -> String {
    let mut buf = [0u16; 512];
    let len = unsafe { GetWindowTextW(window as _, buf.as_mut_ptr(), 512) };
    String::from_utf16_lossy(&buf[..len.max(0) as usize])
}
