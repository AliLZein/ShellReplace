//! Wire-level shared-memory and Common Controls v6 image-list decoding for ITaskbarList3 thumbnail toolbars.

use super::OwnedIcon;
use crate::*;
use std::rc::Rc;
use std::sync::OnceLock;
use windows::core::Interface;
use windows_sys::Win32::System::Memory::{MEMORY_BASIC_INFORMATION, VirtualQuery};

const MAX_IMAGELIST_BYTES: usize = 64 * 1024 * 1024;
const MAX_IMAGES: usize = 256;
const ILD_TRANSPARENT: u32 = 1;
const ACTCTX_FLAG_RESOURCE_NAME_VALID: u32 = 0x008;
const ACTCTX_FLAG_HMODULE_VALID: u32 = 0x080;
const SHELL32_COMCTL6_MANIFEST_ID: usize = 124;

#[repr(C)]
struct ActCtxW {
    cb_size: u32,
    dw_flags: u32,
    lp_source: *const u16,
    w_processor_architecture: u16,
    w_lang_id: u16,
    lp_assembly_directory: *const u16,
    lp_resource_name: *const u16,
    lp_application_name: *const u16,
    h_module: HMODULE,
}

unsafe extern "system" {
    fn CreateActCtxW(p_act_ctx: *const ActCtxW) -> HANDLE;
    fn ActivateActCtx(h_act_ctx: HANDLE, lp_cookie: *mut usize) -> i32;
    fn DeactivateActCtx(dw_flags: u32, ul_cookie: usize) -> i32;
    fn ReleaseActCtx(h_act_ctx: HANDLE);
}

struct Shlwapi {
    lock: unsafe extern "system" fn(HANDLE, u32) -> *mut core::ffi::c_void,
    unlock: unsafe extern "system" fn(*mut core::ffi::c_void) -> i32,
}

struct Comctl32 {
    read: unsafe extern "system" fn(*mut core::ffi::c_void) -> HANDLE,
    get_count: unsafe extern "system" fn(HANDLE) -> i32,
    get_icon: unsafe extern "system" fn(HANDLE, i32, u32) -> HICON,
    destroy: unsafe extern "system" fn(HANDLE) -> i32,
}

fn shlwapi() -> Option<&'static Shlwapi> {
    static API: OnceLock<Option<Shlwapi>> = OnceLock::new();
    API.get_or_init(|| unsafe {
        let lib = LoadLibraryW(wide("shlwapi.dll").as_ptr());
        if lib.is_null() {
            return None;
        }
        let (lock, unlock) = (
            GetProcAddress(lib, c"SHLockShared".as_ptr().cast())?,
            GetProcAddress(lib, c"SHUnlockShared".as_ptr().cast())?,
        );
        Some(Shlwapi { lock: std::mem::transmute(lock), unlock: std::mem::transmute(unlock) })
    })
    .as_ref()
}

/// Loads Common Controls v6 `comctl32.dll` using shell32's embedded v6 manifest (#124).
/// Without a v6 activation context, unmanifested processes resolve `comctl32.dll` to v5.82, whose
/// `ImageList_Read` rejects the v6 (`0x0620`) image-list streams serialized by `shell32.dll`.
unsafe fn load_comctl32_v6() -> HMODULE {
    let shell32 = LoadLibraryW(wide("shell32.dll").as_ptr());
    let mut act_ctx = INVALID_HANDLE_VALUE;
    let mut cookie = 0usize;
    let mut activated = false;
    if !shell32.is_null() {
        let info = ActCtxW {
            cb_size: size_of::<ActCtxW>() as u32,
            dw_flags: ACTCTX_FLAG_RESOURCE_NAME_VALID | ACTCTX_FLAG_HMODULE_VALID,
            lp_source: null(),
            w_processor_architecture: 0,
            w_lang_id: 0,
            lp_assembly_directory: null(),
            lp_resource_name: SHELL32_COMCTL6_MANIFEST_ID as *const u16,
            lp_application_name: null(),
            h_module: shell32,
        };
        act_ctx = CreateActCtxW(&info);
        if act_ctx != INVALID_HANDLE_VALUE {
            activated = ActivateActCtx(act_ctx, &mut cookie) != 0;
        }
    }
    let lib = LoadLibraryW(wide("comctl32.dll").as_ptr());
    if activated {
        DeactivateActCtx(0, cookie);
    }
    if act_ctx != INVALID_HANDLE_VALUE {
        ReleaseActCtx(act_ctx);
    }
    lib
}

fn comctl32() -> Option<&'static Comctl32> {
    static API: OnceLock<Option<Comctl32>> = OnceLock::new();
    API.get_or_init(|| unsafe {
        let lib = load_comctl32_v6();
        if lib.is_null() {
            return None;
        }
        let (read, get_count, get_icon, destroy) = (
            GetProcAddress(lib, c"ImageList_Read".as_ptr().cast())?,
            GetProcAddress(lib, c"ImageList_GetImageCount".as_ptr().cast())?,
            GetProcAddress(lib, c"ImageList_GetIcon".as_ptr().cast())?,
            GetProcAddress(lib, c"ImageList_Destroy".as_ptr().cast())?,
        );
        Some(Comctl32 {
            read: std::mem::transmute(read),
            get_count: std::mem::transmute(get_count),
            get_icon: std::mem::transmute(get_icon),
            destroy: std::mem::transmute(destroy),
        })
    })
    .as_ref()
}

/// Maps `shell32`'s shared-memory handle for `pid`, passes the readable slice to `f`, and unlocks it.
pub(super) unsafe fn with_shared_bytes<T>(h: LPARAM, pid: u32, f: impl FnOnce(&[u8]) -> T) -> Option<T> {
    let api = shlwapi()?;
    let p = (api.lock)(h as HANDLE, pid);
    if p.is_null() {
        return None;
    }
    let base = p as *const u8;
    let mut mbi: MEMORY_BASIC_INFORMATION = zeroed();
    let avail = if VirtualQuery(base.cast(), &mut mbi, size_of::<MEMORY_BASIC_INFORMATION>()) == 0 {
        0
    } else {
        (mbi.BaseAddress as usize + mbi.RegionSize).saturating_sub(base as usize)
    };
    let out = f(std::slice::from_raw_parts(base, avail));
    (api.unlock)(p);
    Some(out)
}

/// Extracts the length-prefixed `ImageList_Write` stream payload from a `WM_USER + 78` shared block.
pub(super) fn imagelist_stream(block: &[u8]) -> Option<&[u8]> {
    if block.len() < 4 {
        return None;
    }
    let len = u32::from_le_bytes(block[0..4].try_into().unwrap()) as usize;
    if len == 0 || len > MAX_IMAGELIST_BYTES || len > block.len() - 4 {
        return None;
    }
    Some(&block[4..4 + len])
}

/// Deserializes a `comctl32` image-list stream into owned `HICON` copies and frees the temporary `HIMAGELIST`.
pub(super) unsafe fn decode_imagelist(stream_bytes: &[u8]) -> Option<Vec<Option<Rc<OwnedIcon>>>> {
    let api = comctl32()?;
    let stream = windows::Win32::UI::Shell::SHCreateMemStream(Some(stream_bytes))?;
    let himl = (api.read)(stream.as_raw());
    if himl.is_null() {
        return None;
    }
    let count = (api.get_count)(himl).clamp(0, MAX_IMAGES as i32) as usize;
    let mut icons = Vec::with_capacity(count);
    for i in 0..count {
        icons.push(OwnedIcon::from_owned((api.get_icon)(himl, i as i32, ILD_TRANSPARENT)));
    }
    (api.destroy)(himl);
    Some(icons)
}

#[cfg(test)]
pub(super) unsafe fn load_comctl32_for_test() -> HMODULE {
    load_comctl32_v6()
}
