//! What the Network page shows, read in a thread: adapters, the radio, the networks and VPNs take 30-70 ms together.

use crate::{MAIN, ext, net, wifi};
use std::sync::{Mutex, atomic::{AtomicBool, Ordering::Relaxed}};
use windows_sys::Win32::{Foundation::HWND, UI::WindowsAndMessaging::PostMessageW};

pub(crate) const WM_NET: u32 = 0x8000 + 7; // WM_APP + 7: a new `Data` is here

#[derive(Clone)]
pub(crate) struct Data {
    pub adapters: Vec<net::Adapter>,
    pub radio: Option<(bool, bool)>,
    pub networks: Vec<wifi::Net>,
    pub vpns: Vec<ext::Vpn>,
}

static DATA: Mutex<Option<Data>> = Mutex::new(None);
static BUSY: AtomicBool = AtomicBool::new(false);
static AGAIN: AtomicBool = AtomicBool::new(false);

/// The last read; None before the first one has finished.
pub(crate) fn get() -> Option<Data> {
    DATA.lock().ok()?.clone()
}

/// Reads again in a thread, then posts `WM_NET`. Asked while reading, it reads once more: the state may have just changed.
pub(crate) fn read() {
    if BUSY.swap(true, Relaxed) {
        AGAIN.store(true, Relaxed);
        return;
    }
    std::thread::spawn(|| {
        unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED).ok().ok() };
        loop {
            let data = Data { adapters: net::adapters(), radio: wifi::radio(), networks: wifi::list(), vpns: ext::vpns() };
            if let Ok(mut d) = DATA.lock() {
                *d = Some(data);
            }
            unsafe { PostMessageW(MAIN.load(Relaxed) as HWND, WM_NET, 0, 0) };
            if !AGAIN.swap(false, Relaxed) {
                break;
            }
        }
        BUSY.store(false, Relaxed);
    });
}
