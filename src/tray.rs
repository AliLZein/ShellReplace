// Minimal system tray server (`Shell_TrayWnd`) active ONLY when `explorer.exe` is not running.
// Captures Shell_NotifyIconW (`NIM_ADD`/`NIM_MODIFY`/`NIM_DELETE`) calls so background apps
// like Steam, Discord, and Spotify still expose tray icons inside the Island.
use std::{
    ffi::c_void,
    mem,
    ptr::{null, null_mut},
    sync::Mutex,
};
use windows_sys::Win32::{
    Foundation::*,
    System::LibraryLoader::GetModuleHandleW,
    UI::WindowsAndMessaging::*,
};

const WM_COPYDATA: u32 = 0x004A;
const NIM_ADD: u32 = 0;
const NIM_MODIFY: u32 = 1;
const NIM_DELETE: u32 = 2;
const NIF_MESSAGE: u32 = 0x01;
const NIF_ICON: u32 = 0x02;
const NIF_TIP: u32 = 0x04;

#[repr(C)]
struct CopyDataStruct {
    dw_data: usize,
    cb_data: u32,
    lp_data: *mut c_void,
}

#[repr(C)]
struct NotifyIconDataW {
    cb_size: u32,
    hwnd: u32, // Always 32-bit wire handle inside Shell_NotifyIcon COPYDATA
    uid: u32,
    u_flags: u32,
    u_callback_message: u32,
    h_icon: u32,
    sz_tip: [u16; 128],
}

#[derive(Clone)]
pub struct TrayIconEntry {
    pub owner_hwnd: isize,
    pub uid: u32,
    pub callback_msg: u32,
    pub tip: String,
    pub icon_raw: isize,
}

static TRAY_ITEMS: Mutex<Vec<TrayIconEntry>> = Mutex::new(Vec::new());
static STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

pub fn list() -> Vec<TrayIconEntry> {
    let mut items = TRAY_ITEMS.lock().unwrap();
    // Prune dead owner windows automatically.
    items.retain(|e| unsafe { IsWindow(e.owner_hwnd as HWND) != 0 });
    items.clone()
}

pub fn activate(owner_hwnd: isize, uid: u32, callback_msg: u32, right_click: bool) {
    if callback_msg == 0 {
        return;
    }
    let hwnd = owner_hwnd as HWND;
    unsafe {
        if IsWindow(hwnd) == 0 {
            return;
        }
        SetForegroundWindow(hwnd);
        let msg = if right_click {
            WM_RBUTTONUP
        } else {
            WM_LBUTTONUP
        };
        PostMessageW(hwnd, callback_msg, uid as WPARAM, msg as LPARAM);
    }
}

unsafe extern "system" fn tray_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    if msg == WM_COPYDATA && lparam != 0 {
        let cds = &*(lparam as *const CopyDataStruct);
        // dw_data == 1 is SH_NOTIFYICONDATA
        if cds.dw_data == 1 && !cds.lp_data.is_null() && cds.cb_data as usize >= 24 {
            let base = cds.lp_data as *const u8;
            let nim = *(base as *const u32);
            let nid = &*(base.add(8) as *const NotifyIconDataW);
            let owner = nid.hwnd as isize;
            let uid = nid.uid;
            let mut items = TRAY_ITEMS.lock().unwrap();
            match nim {
                NIM_DELETE => {
                    items.retain(|e| !(e.owner_hwnd == owner && e.uid == uid));
                }
                NIM_ADD | NIM_MODIFY => {
                    let tip = if (nid.u_flags & NIF_TIP) != 0
                        && cds.cb_data as usize >= 8 + mem::size_of::<NotifyIconDataW>()
                    {
                        let end = nid
                            .sz_tip
                            .iter()
                            .position(|&c| c == 0)
                            .unwrap_or(nid.sz_tip.len());
                        String::from_utf16_lossy(&nid.sz_tip[..end])
                    } else {
                        String::new()
                    };
                    if let Some(existing) = items
                        .iter_mut()
                        .find(|e| e.owner_hwnd == owner && e.uid == uid)
                    {
                        if (nid.u_flags & NIF_MESSAGE) != 0 {
                            existing.callback_msg = nid.u_callback_message;
                        }
                        if (nid.u_flags & NIF_ICON) != 0 && nid.h_icon != 0 {
                            existing.icon_raw = nid.h_icon as isize;
                        }
                        if (nid.u_flags & NIF_TIP) != 0 && !tip.is_empty() {
                            existing.tip = tip;
                        }
                    } else {
                        items.push(TrayIconEntry {
                            owner_hwnd: owner,
                            uid,
                            callback_msg: if (nid.u_flags & NIF_MESSAGE) != 0 {
                                nid.u_callback_message
                            } else {
                                0
                            },
                            tip,
                            icon_raw: if (nid.u_flags & NIF_ICON) != 0 {
                                nid.h_icon as isize
                            } else {
                                0
                            },
                        });
                    }
                }
                _ => {}
            }
            return 1;
        }
    }
    DefWindowProcW(hwnd, msg, wparam, lparam)
}

/// Starts the hidden `Shell_TrayWnd` message receiver if Explorer is not running.
pub fn start_if_needed() {
    if STARTED.swap(true, std::sync::atomic::Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(|| unsafe {
        let existing = FindWindowW(wide("Shell_TrayWnd").as_ptr(), null());
        if !existing.is_null() {
            return;
        }
        let hinst = GetModuleHandleW(null());
        let cls = wide("Shell_TrayWnd");
        let wc = WNDCLASSW {
            style: 0,
            lpfnWndProc: Some(tray_wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: hinst,
            hIcon: null_mut(),
            hCursor: null_mut(),
            hbrBackground: null_mut(),
            lpszMenuName: null(),
            lpszClassName: cls.as_ptr(),
        };
        RegisterClassW(&wc);
        let hwnd = CreateWindowExW(
            WS_EX_TOOLWINDOW,
            cls.as_ptr(),
            wide("").as_ptr(),
            WS_POPUP,
            0,
            0,
            0,
            0,
            null_mut(),
            null_mut(),
            hinst,
            null(),
        );
        if hwnd.is_null() {
            return;
        }
        let mut msg: MSG = mem::zeroed();
        while GetMessageW(&mut msg, null_mut(), 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    });
}
