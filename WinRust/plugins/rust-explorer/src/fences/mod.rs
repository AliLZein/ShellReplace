//! Desktop fences (收纳格): panels on the desktop that group desktop icons into sheets (pages), can mirror a folder
//! live, and show their items as icons or as a list with an icon-size setting. Sheets of items hide their names from
//! the open desktop (the listing asks `fenced_names`); a folder sheet only shows what the folder holds. Everything
//! lives here; the upstream files keep three hooks: the background menu's "New fence", the listing filter and the
//! startup call that shows the saved fences. State persists in %APPDATA%\WinRust\fences.txt.

use super::*;
use crate::ui::{sc, ui_face};
use std::sync::Mutex;
use winrust_common::{style, t};
use windows_sys::Win32::Graphics::Gdi::*;

/// The title bar height: the label font plus its padding, so the tab text never clips (a fixed 30 DIP cut taller UI fonts).
fn title_h() -> i32 { unsafe { desk_alpha::label_font_px() }.round() as i32 + sc(16) }
const EDGE: i32 = 6; // the resize grip along each edge, DIP
const PAD: i32 = 8; // the gap around the items, DIP
const ROW: i32 = 22; // a list row, DIP
const TITLE_INSET: i32 = 6; // the gap before the first tab and after the last title control, DIP
const TAB_GAP: i32 = 2; // the gap between title controls, DIP
const PLUS_W: i32 = 22; // the "+" button width, DIP
/// Extra blank title-bar width after the "+" at the minimum fence width, equal to one "+" button. It is not a
/// control: it is grabbable move space so a fence packed with tabs can still be dragged without hitting a tab or "+".
const PLUS_TRAILING_GAP: i32 = PLUS_W;
const RENAME_PAD: i32 = 10; // horizontal text inset in the inline sheet-name box, DIP
const RENAME_RADIUS: i32 = 8; // corner radius of the inline sheet-name box, DIP
const MAX_SHEETS: usize = 32; // a sane cap per fence, like the pins'
const FILE: &str = "fences.txt";
const WM_RENAME_TAB: u32 = crate::wm::WM_FENCE_RENAME; // the menu's "Rename this sheet": open the inline name box
const WM_EDIT_KILL: u32 = crate::wm::WM_FENCE_EDIT_KILL; // the name box lost the focus: commit on the next message-loop turn
const PROP_OLD_PROC: &str = "WinRustFenceEditOldProc";
// the inline sheet-name box: the EDIT popup and the window procedure it replaced (the window procedure of the control)
static TAB_EDIT: Mutex<(isize, isize, isize)> = Mutex::new((0, 0, 0)); // (edit hwnd, old wndproc, fence index)
thread_local! { static EDIT_BRUSH: std::cell::Cell<HBRUSH> = const { std::cell::Cell::new(ptr::null_mut()) }; } // the name box's background, deleted with the box
thread_local! { static EDIT_FONT: std::cell::Cell<isize> = const { std::cell::Cell::new(0) }; } // the name box's HFONT, deleted with the box

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum View { Icons, List }

pub(crate) struct Sheet {
    title: String,
    /// A sheet of items: the names of desktop files that the fence holds. A folder sheet lists what the folder holds.
    items: Vec<String>,
    folder: Option<PathBuf>,
    view: View,
    scale: u32, // the icon size as a desktop size preset in percent (75/85/100/125): the same steps as the desktop's
}

impl Sheet {
    fn new(title: &str) -> Sheet { Sheet { title: title.into(), items: vec![], folder: None, view: View::Icons, scale: desktop::desktop_scale() } }
    fn dir(&self) -> Option<&PathBuf> { self.folder.as_ref() }
    /// The icon size in DIP: the desktop's own icon size for the sheet's preset (a new fence starts at the desktop's).
    fn px(&self) -> i32 { crate::desk_metrics::desktop_metrics(self.scale).0 }
}

/// Multi-selection of the active sheet's items (runtime only). `items` is sorted and unique; `anchor` remembers the
/// item a Shift-click range extends from. Empty means no highlight at all.
#[derive(Default, Debug)]
pub(crate) struct Selection {
    items: Vec<usize>,
    anchor: Option<usize>,
}

impl Selection {
    fn clear(&mut self) { self.items.clear(); self.anchor = None; }
    fn contains(&self, k: usize) -> bool { self.items.contains(&k) }
    fn select_only(&mut self, k: usize) { self.items.clear(); self.items.push(k); self.anchor = Some(k); }
    fn toggle(&mut self, k: usize) {
        if let Some(p) = self.items.iter().position(|&v| v == k) { self.items.remove(p); } else { self.items.push(k); self.items.sort_unstable(); }
        self.anchor = Some(k);
    }
    fn extend_to(&mut self, k: usize) {
        let anchor = self.anchor.unwrap_or(k);
        self.items = (anchor.min(k)..=anchor.max(k)).collect();
        self.anchor = Some(anchor);
    }
    fn select_all(&mut self, n: usize) { self.items = (0..n).collect(); self.anchor = (n > 0).then_some(0); }
    fn retain(&mut self, n: usize) {
        self.items.retain(|&k| k < n);
        if self.anchor.is_some_and(|a| a >= n) { self.anchor = None; }
    }
}

pub(crate) struct Fence {
    sheets: Vec<Sheet>,
    active: usize,
    x: i32, y: i32, w: i32, h: i32, // the place in the desktop window's client coordinates
    hwnd: std::cell::Cell<isize>,
    sel: std::cell::RefCell<Selection>, // selected items of the active sheet, runtime only
}

static FENCES: Mutex<Vec<Fence>> = Mutex::new(Vec::new());
static LOADED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static CLASS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
static IN_MOVE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false); // a fence drag is applying SetWindowPos right now
static ICONS: Mutex<Vec<(String, i32)>> = Mutex::new(Vec::new()); // file path -> system image-list index, kept while the session runs
pub(crate) const WM_PROBE: u32 = crate::wm::WM_FENCE_PROBE; // watchdog -> chrome: "are you still pumping messages?"
pub(crate) static PROBE_DONE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The UI-thread hang watchdog: posts a probe to the chrome every 500 ms; if the chrome does not answer within 1.5 s
/// the UI thread is stuck. The watchdog thread is independent of the UI thread, so it survives the hang and writes a
/// minidump (stacks + modules) of the whole process once per hang, for post-mortem analysis.
pub(super) fn start_hang_watchdog(chrome: isize) {
    std::thread::spawn(move || unsafe {
        let chrome = chrome as *mut std::ffi::c_void;
        let pid = std::process::id() as u32;
        let mut dumped = 0usize;
        loop {
            windows_sys::Win32::System::Threading::Sleep(500);
            PROBE_DONE.store(false, Relaxed);
            PostMessageW(chrome, WM_PROBE, 0, 0);
            let mut hung = true;
            for _ in 0..6 {
                windows_sys::Win32::System::Threading::Sleep(250);
                if PROBE_DONE.swap(false, Relaxed) { hung = false; break; }
            }
            if !hung { continue; }
            trace(&format!("UI THREAD UNRESPONSIVE >1.5s (probe #{})", dumped + 1));
            if dumped >= 3 { continue; } // three dumps per instance are plenty
            dumped += 1;
            let Some(dir) = env::var_os("APPDATA") else { continue };
            let path = PathBuf::from(dir).join(format!(r"WinRust\selfhang-{}.dmp", dumped));
            use windows::Win32::Storage::FileSystem::{CreateFileW, FILE_FLAG_WRITE_THROUGH};
            let hfile = CreateFileW(windows::core::PCWSTR(w(&path.to_string_lossy()).as_ptr()), 0x40000000, windows::Win32::Storage::FileSystem::FILE_SHARE_READ, None, windows::Win32::Storage::FileSystem::CREATE_ALWAYS, FILE_FLAG_WRITE_THROUGH, None);
            match hfile {
                Ok(hf) => {
                    let dump = windows::Win32::System::Diagnostics::Debug::MiniDumpWriteDump(
                        windows::Win32::Foundation::HANDLE(windows_sys::Win32::System::Threading::GetCurrentProcess() as *mut _), pid, hf,
                        windows::Win32::System::Diagnostics::Debug::MINIDUMP_TYPE(0),
                        None, None, None,
                    );
                    let _ = windows::Win32::Foundation::CloseHandle(hf);
                    trace(&format!("self minidump ok={} -> {}", dump.is_ok() as u8, path.display()));
                }
                Err(e) => trace(&format!("self minidump create failed: {e}")),
            }
        }
    });
}

/// Crash/diagnosis trace for the fence windows: one line per tracked event into %APPDATA%\WinRust\fence-trace.log.
pub(crate) fn trace(msg: &str) {
    let ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
    let line = format!("{ms} {msg}\n");
    if let Some(dir) = env::var_os("APPDATA") {
        if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(PathBuf::from(dir).join(r"WinRust\fence-trace.log")) {
            use std::io::Write as _;
            let _ = f.write_all(line.as_bytes());
        }
    }
}
// a title-bar move or an edge resize in progress: (fence window, mode, start point, start rect)
static TRACK: Mutex<Option<(isize, u8, i32, i32, i32, i32, i32)>> = Mutex::new(None); // mode 0 move, 1 size

/// Where a dragged sheet would land on release: another slot of a fence, or on the bare desktop as its own fence.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum SheetDrop { Fence { fence: usize, slot: usize }, Detach }

/// A sheet tab pressed on: a click only switches the sheet; once the pointer passes the drag threshold it becomes
/// a drag, with `target` updated on every move for the insertion marker. `grab_x` / `grab_y` are the pointer's
/// offset inside the dragged tab, so a detached fence can be placed with that tab still under the pointer.
#[derive(Clone, Copy, Debug)]
pub(crate) struct SheetDrag {
    fence: usize,
    from: usize,
    start_x: i32,
    start_y: i32,
    grab_x: i32,
    grab_y: i32,
    dragging: bool,
    target: Option<SheetDrop>,
}
static SHEET_DRAG: Mutex<Option<SheetDrag>> = Mutex::new(None);

/// A left press on a selected item of an items sheet. It stays a click until the pointer passes the drag threshold;
/// then the whole selection can be dragged off all fences and dropped on the bare desktop to release its membership.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ItemDrag {
    fence: usize,
    item: usize,
    start_x: i32,
    start_y: i32,
    dragging: bool,
    collapse_on_up: bool, // plain click on one item of a multi-selection collapses to that item if no drag starts
    target: Option<usize>, // destination cell within the same sheet while dragging; None outside or over the selection
}
static ITEM_DRAG: Mutex<Option<ItemDrag>> = Mutex::new(None);

/// Rubber-band selection started on a fence's blank client area. `start`/`current` are fence-client pixels; the live
/// selection is recomputed as item cells intersect the rectangle.
#[derive(Clone, Copy)]
pub(crate) struct Marquee { fence: usize, start: POINT, current: POINT }
static MARQUEE: Mutex<Option<Marquee>> = Mutex::new(None);

/// What `move_sheet` changed: the destination's final index, the moved sheet's new active slot there, and the window
/// handle of a source fence that became empty and must be destroyed outside the state lock.
#[derive(Debug, PartialEq)]
pub(crate) struct SheetMove { target: usize, at: usize, removed_hwnd: isize }

mod persist;
mod selection;
mod lifecycle;
mod layout;
mod mirror;
mod surface;
mod painting;
mod text;
mod sheet_menu;
mod merging;
mod rename;
mod commands;
mod drag;
mod item_drag;
mod window;
mod drop_choice;
mod ole_drop;
#[cfg(test)]
mod tests;
pub(crate) use persist::*;
pub(crate) use selection::*;
pub(crate) use lifecycle::*;
pub(crate) use layout::*;
pub(crate) use mirror::*;
pub(crate) use surface::*;
pub(crate) use painting::*;
pub(crate) use text::*;
pub(crate) use merging::*;
pub(crate) use rename::*;
pub(crate) use commands::*;
pub(crate) use drag::*;
pub(crate) use item_drag::*;
pub(crate) use window::*;
pub(crate) use drop_choice::*;
pub(crate) use ole_drop::*;
