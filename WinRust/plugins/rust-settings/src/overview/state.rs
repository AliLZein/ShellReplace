//! What the overview shows: the selected display, and a `Snap` of everything slower to read.

use super::layout::segments;
use super::*;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering::Relaxed},
};

/// What the selected display shows and can do.
#[derive(Default, Clone)]
pub(super) struct Disp {
    pub(super) name: String,
    pub(super) cur: Option<display::Mode>,
    pub(super) rates: Vec<u32>,
    pub(super) segs: Vec<usize>,
    pub(super) best: Option<(u32, u32)>,
    pub(super) scale: String,
    pub(super) night: bool,
}

#[derive(Default, Clone, PartialEq)]
pub(super) struct Net {
    pub(super) wifi: bool,
    pub(super) name: String,
    pub(super) good: bool,
}

/// The state of the other cards.
#[derive(Default, Clone, PartialEq)]
pub(super) struct Snap {
    pub(super) net: Option<Net>, // the connection in use
    pub(super) disk: Option<(char, u64, u64)>, // the system drive: letter, free, total
    pub(super) power: String,
    pub(super) volume: Option<f32>,
    pub(super) out: String,
    pub(super) secure: Option<bool>,
    pub(super) shortcuts: usize,
    pub(super) checked: Option<String>, // the day Windows last looked for updates
}

thread_local! {
    pub(super) static DISP: RefCell<Disp> = RefCell::new(Disp::default());
    pub(super) static SNAP: RefCell<Arc<Snap>> = RefCell::new(Arc::default());
}
static NEW: Mutex<Option<Snap>> = Mutex::new(None);
static BUSY: AtomicBool = AtomicBool::new(false);

impl Snap {
    fn read() -> Snap {
        let up = net::adapters().into_iter().filter(|a| a.up).min_by_key(|a| a.internet != Some(true)); // the one that is online, not a virtual one
        let net = up.map(|a| Net {
            wifi: a.wifi,
            name: if a.wifi { wifi::list().into_iter().find(|n| n.connected).map(|n| n.ssid) } else { None }.unwrap_or_else(|| a.status()),
            good: a.internet != Some(false),
        });
        let sys = std::env::var("SystemDrive").ok().and_then(|s| s.chars().next()).filter(char::is_ascii_alphabetic).map(|c| c.to_ascii_uppercase()).unwrap_or('C');
        let drives = power::drives();
        let disk = drives.iter().find(|d| d.0 == sys).or(drives.first()).copied();
        Snap {
            net,
            disk,
            power: [power::percent().map(|p| format!("{p}%")), Some(power::plan_text())].into_iter().flatten().collect::<Vec<_>>().join(" • "),
            volume: audio::volume(audio::Src::Out),
            out: audio::default_name(false),
            secure: security::all_good(),
            shortcuts: {
                use winrust_common::shortcuts as sc;
                let tools: Vec<_> = sc::TOOLS.into_iter().filter(|t| t.is_installed()).collect();
                sc::ALL.iter().filter(|a| tools.contains(&a.tool()) && !sc::get(**a).is_none()).count()
            },
            checked: wu::last_check(),
        }
    }
}

/// Reads the cards' state again in a thread; `WM_SNAP` brings it to the window when something changed.
pub(crate) fn refresh() {
    if BUSY.swap(true, Relaxed) {
        return;
    }
    let old = SNAP.with_borrow(Arc::clone);
    std::thread::spawn(move || {
        unsafe { windows::Win32::System::Com::CoInitializeEx(None, windows::Win32::System::Com::COINIT_MULTITHREADED).ok().ok() };
        let s = Snap::read();
        BUSY.store(false, Relaxed);
        if s != *old {
            if let Ok(mut n) = NEW.lock() {
                *n = Some(s);
            }
            unsafe { PostMessageW(MAIN.load(Relaxed) as HWND, WM_SNAP, 0, 0) };
        }
    });
}

/// WM_SNAP: what the thread read becomes what is shown; a volume being dragged stays under the pointer.
pub(crate) fn take(dragging: bool) {
    let Some(mut s) = NEW.lock().ok().and_then(|mut n| n.take()) else { return };
    SNAP.with_borrow_mut(|cur| {
        if dragging {
            s.volume = cur.volume;
        }
        *cur = Arc::new(s);
    });
}

/// Shows a volume that was just set.
pub(crate) fn set_volume(v: f32) {
    SNAP.with_borrow_mut(|s| Arc::make_mut(s).volume = Some(v));
}

/// Reads the selected display again: on opening the view and after a change of its mode.
pub(crate) fn read_display() {
    let cur = display::current();
    let rates = cur.map_or(vec![], |c| display::rates_at(&display::modes(), c));
    let segs = segments(&rates, cur.map_or(0, |c| c.hz));
    let d = Disp { name: display::monitor_info().map_or(String::new(), |m| m.2), cur, rates, segs, best: display::preferred(), scale: scale_text(), night: ext::night_kelvin() > 0 };
    DISP.set(d);
}

/// What the sidebar shows at the right of a page.
pub(crate) enum Badge {
    Good(String),
    Plain(String),
    Ok,
    Warn,
}

pub(crate) fn badge(page: usize) -> Option<Badge> {
    match page {
        NET_PAGE => SNAP.with_borrow(|s| s.net.as_ref().map(|n| if n.good { Badge::Good(connected_text().into()) } else { Badge::Warn })),
        BT_PAGE => {
            let n = bt::state().paired.iter().filter(|d| d.connected).count();
            (n > 0).then(|| Badge::Plain(n.to_string()))
        }
        WU_PAGE => {
            let found = wu::state().found?;
            Some(match wu::available(&found) {
                0 => Badge::Ok,
                n => Badge::Plain(n.to_string()),
            })
        }
        SECURITY_PAGE => SNAP.with_borrow(|s| s.secure).map(|ok| if ok { Badge::Ok } else { Badge::Warn }),
        _ => None,
    }
}
