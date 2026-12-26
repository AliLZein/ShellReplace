//! Windows' virtual desktops: is a window on another one?
use std::ffi::c_void;
use winapi::shared::{guiddef::GUID, windef::HWND};

#[link(name = "ole32")]
unsafe extern "system" {
    fn CoInitializeEx(reserved: *const c_void, model: u32) -> i32;
    fn CoUninitialize();
    fn CoIncrementMTAUsage(cookie: *mut usize) -> i32;
    fn CoCreateInstance(class: *const GUID, outer: *mut c_void, context: u32, iid: *const GUID, out: *mut *mut Manager) -> i32;
}

/// IVirtualDesktopManager, as far as it is used here.
#[repr(C)]
struct Manager {
    vtbl: *const Vtbl,
}

#[repr(C)]
struct Vtbl {
    query: usize,
    add_ref: usize,
    release: unsafe extern "system" fn(*mut Manager) -> u32,
    is_on_current: unsafe extern "system" fn(*mut Manager, HWND, *mut i32) -> i32,
}

const CLASS: GUID = GUID { Data1: 0xaa509086, Data2: 0x5ca9, Data3: 0x4c25, Data4: [0x8f, 0x95, 0x58, 0x9d, 0x3c, 0x07, 0xb4, 0x8a] };
const IID: GUID = GUID { Data1: 0xa5cd92ff, Data2: 0x29be, Data3: 0x454c, Data4: [0x8d, 0x04, 0xd8, 0x28, 0x79, 0xfb, 0x3f, 0x1b] };

/// Asks Windows about one window after another. COM starts with the first question only: starting and stopping it takes
/// longer than everything else the list of windows needs, and there can be a dozen Store apps.
#[derive(Default)]
pub(super) struct Desktops(Option<(*mut Manager, bool)>);

impl Desktops {
    /// false also when Windows does not say: without Explorer as the shell there are no virtual desktops.
    pub(super) fn on_another(&mut self, h: HWND) -> bool {
        static KEEP: std::sync::Once = std::sync::Once::new();
        let m = self.0.get_or_insert_with(|| unsafe {
            // each reading has a thread of its own, and COM would load everything again for it
            KEEP.call_once(|| _ = CoIncrementMTAUsage(&mut 0));
            let com = CoInitializeEx(std::ptr::null(), 0 /*COINIT_MULTITHREADED*/) >= 0;
            let mut m: *mut Manager = std::ptr::null_mut();
            if CoCreateInstance(&CLASS, std::ptr::null_mut(), 1 /*CLSCTX_INPROC_SERVER*/, &IID, &mut m) < 0 {
                m = std::ptr::null_mut();
            }
            (m, com)
        }).0;
        let mut here = 1;
        !m.is_null() && unsafe { ((*(*m).vtbl).is_on_current)(m, h, &mut here) } >= 0 && here == 0
    }
}

impl Drop for Desktops {
    fn drop(&mut self) {
        let Some((m, com)) = self.0.take() else { return };
        unsafe {
            if !m.is_null() {
                ((*(*m).vtbl).release)(m);
            }
            if com {
                CoUninitialize();
            }
        }
    }
}
