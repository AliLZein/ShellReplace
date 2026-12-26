//! The details pane on the right of the file list: the selected item's icon, name and details (type, size, location and
//! date modified), with a Properties button at the bottom, like Windows Explorer's details pane. Pictures and icons show
//! their own image fitted into a wide preview area (its width follows the pane) and their pixel size instead of the type
//! icon. The name wraps to its full length and the fields follow it; the location wraps to as many lines as the path
//! needs; folders have no size field. Text can be selected with the mouse and copied (Ctrl+C / Ctrl+A), captions
//! excluded; overflowing content
//! scrolls with the wheel. Toggled from the toolbar (ui.rs `SIDE`); its state is remembered in
//! %APPDATA%\rust-explorer\details-pane. The left edge is a drag grip that resizes the pane like the navigation pane's
//! splitter.
#![allow(unsafe_op_in_unsafe_fn)]
use super::*;
use super::ui::sc;
use std::{cell::Cell, path::Path, sync::{Mutex, OnceLock, atomic::{AtomicU64, Ordering as Ord}, mpsc}};
use windows_sys::Win32::Graphics::Gdi::*;

const PROP_KEY: i32 = 7100; // hover / press easing key of the Properties button
const GRIP_KEY: i32 = 7200; // hover easing key of the left-edge drag grip (its own window's hover map)
const WM_MOUSELEAVE: u32 = 0x02A3; // not exported under the enabled features
const TIMER_DRAG: usize = 1; // coalesces pointer moves into one layout step per screen frame while the grip is dragged
use crate::wm::WM_PREVIEW;

const W_DIP: i32 = 300; // default pane width
const MIN_W_DIP: i32 = 220; // narrowest the pane gets before the window is too narrow to show it
const MAX_W_DIP: i32 = 480; // widest a drag can make it (same as the navigation pane)
const LIST_MIN_DIP: i32 = 220; // the file list keeps at least this much width
const GRIP_DIP: i32 = 6; // left-edge drag zone in DIP
const BTN_W_DIP: i32 = 120; // the Properties button keeps this width whatever the pane width is
const ICON_DIP: i32 = 48; // square of a type icon
const PIC_H_DIP: i32 = 168; // tallest the picture preview area gets (its width follows the pane)
const PIC_STEP_DIP: i32 = 32; // the preview width snaps to this so dragging the pane does not re-decode every pixel
const NAME_LINE_DIP: i32 = 20; // one wrapped line of the file name
const VALUE_LINE_DIP: i32 = 18; // one wrapped line of a field value
const CAPTION_DIP: i32 = 15; // one field caption
const MAX_VALUE_LINES: usize = 2; // a long non-path value wraps to at most two lines

/// A picture's size and time: another pair means that the file was changed.
type Stamp = (u64, u64);
/// One decoded preview: the picture fitted into `px`, and the picture's own pixel size (None if it could not be read).
struct Preview { seq: u64, path: PathBuf, px: i32, stamp: Stamp, bmp: isize, dims: Option<(u32, u32)> }
/// What the picture area draws right now.
#[derive(Clone, Copy)]
enum Shown { Pending, Failed, Image(isize) }
struct PreviewReq { seq: u64, hwnd: isize, path: PathBuf, px: i32, stamp: Stamp }

/// A text selection in the pane: offsets into the flattened selectable text, plus that text so a repaint with another
/// item drops the stale selection.
#[derive(Clone)]
struct Selection { anchor: usize, focus: usize, text: Vec<char> }

fn sel_range(s: &Selection) -> (usize, usize) {
    if s.anchor <= s.focus { (s.anchor, s.focus) } else { (s.focus, s.anchor) }
}

static PREVIEW_GEN: AtomicU64 = AtomicU64::new(0);
static PREVIEW_TX: OnceLock<mpsc::Sender<PreviewReq>> = OnceLock::new();
static PREVIEW_DONE: Mutex<Option<Preview>> = Mutex::new(None);

thread_local! {
    static WND: Cell<isize> = const { Cell::new(0) };
    static ENABLED: Cell<bool> = const { Cell::new(false) };
    static HOVER: Cell<bool> = const { Cell::new(false) }; // the pointer rests on the Properties button
    static GRIP_HOT: Cell<bool> = const { Cell::new(false) }; // the pointer rests on the left-edge grip
    static W_CUR: Cell<i32> = const { Cell::new(-1) }; // remembered width in DIP
    static DRAG: Cell<Option<(i32, i32)>> = const { Cell::new(None) }; // (screen x at drag start, pane width px at drag start)
    static PENDING: Cell<Option<i32>> = const { Cell::new(None) }; // DIP width asked for by the latest pointer move, laid out on the next tick
    static ICON: RefCell<Option<(i32, i32, isize)>> = const { RefCell::new(None) }; // (image index, px, HBITMAP) of the icon shown
    static PREVIEW: RefCell<Option<Preview>> = const { RefCell::new(None) }; // the picture preview on screen
    static PREVIEW_ASKED: RefCell<Option<(PathBuf, i32, Stamp)>> = const { RefCell::new(None) }; // what was last requested
    static SELECTION: RefCell<Option<Selection>> = const { RefCell::new(None) }; // selected text in the pane (None: none)
    static SEL_DRAG: Cell<bool> = const { Cell::new(false) }; // the pointer is dragging out a selection
    static TEXT_HOT: Cell<bool> = const { Cell::new(false) }; // the pointer rests on selectable text
    static SCROLL: Cell<i32> = const { Cell::new(0) }; // pixels the text area is scrolled down (when the name / fields overflow)
    static MAX_SCROLL: Cell<i32> = const { Cell::new(0) }; // largest useful SCROLL of the current layout
    static CONTENT_KEY: RefCell<Option<String>> = const { RefCell::new(None) }; // the item the pane shows, to reset SCROLL on change
}

fn marker() -> PathBuf { place_file().with_file_name("details-pane") }
fn width_file() -> PathBuf { place_file().with_file_name("details-pane-w") }

fn drop_bitmap(bmp: isize) { if bmp != 0 { unsafe { DeleteObject(bmp as HGDIOBJ); } } }

/// Pictures and .ico files show their own image in the pane instead of their type icon.
fn is_picture(p: &Path) -> bool {
    is_pic(p) || p.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("ico"))
}

/// Width and height of the largest image in an ICO header; an entry stores 0 for 256.
fn ico_dims(data: &[u8]) -> Option<(u32, u32)> {
    if data.len() < 6 || data[0] != 0 || data[1] != 0 || data[2] != 1 || data[3] != 0 { return None; }
    let n = usize::from(u16::from_le_bytes([data[4], data[5]]));
    let mut best: Option<(u32, u32)> = None;
    for i in 0..n {
        let o = 6 + i * 16;
        let Some(e) = data.get(o..o + 16) else { break };
        let (w, h) = (if e[0] == 0 { 256 } else { u32::from(e[0]) }, if e[1] == 0 { 256 } else { u32::from(e[1]) });
        if best.is_none_or(|(bw, bh)| w * h > bw * bh) { best = Some((w, h)); }
    }
    best
}

fn ico_file_dims(path: &Path) -> Option<(u32, u32)> {
    use std::io::Read;
    let mut head = [0u8; 6];
    let mut f = fs::File::open(path).ok()?;
    f.read_exact(&mut head).ok()?;
    let n = usize::from(u16::from_le_bytes([head[4], head[5]])).min(256);
    let mut buf = vec![0u8; 6 + n * 16];
    buf[..6].copy_from_slice(&head);
    let mut got = 6;
    while got < buf.len() {
        let k = f.read(&mut buf[got..]).ok()?;
        if k == 0 { break; }
        got += k;
    }
    buf.truncate(got);
    ico_dims(&buf)
}

/// The picture's own pixel size, from WIC (any picture Windows has a codec for).
fn wic_dims(path: &Path) -> Option<(u32, u32)> {
    use windows::core::HSTRING;
    use windows::Win32::{Foundation::GENERIC_READ, Graphics::Imaging::*, System::Com::*};
    unsafe {
        let f: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER).ok()?;
        let dec = f.CreateDecoderFromFilename(&HSTRING::from(path.to_string_lossy().as_ref()), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand).ok()?;
        let frame = dec.GetFrame(0).ok()?;
        let (mut w, mut h) = (0u32, 0u32);
        frame.GetSize(&mut w, &mut h).ok()?;
        (w > 0 && h > 0).then_some((w, h))
    }
}

fn picture_dims(path: &Path) -> Option<(u32, u32)> {
    // reading an online-only (OneDrive) file downloads it: RECALL_ON_OPEN | RECALL_ON_DATA_ACCESS
    use std::os::windows::fs::MetadataExt;
    if std::fs::metadata(path).is_ok_and(|m| m.file_attributes() & 0x0044_0000 != 0) { return None; }
    if path.extension().and_then(|e| e.to_str()).is_some_and(|e| e.eq_ignore_ascii_case("ico")) {
        if let Some(d) = ico_file_dims(path) { return Some(d); }
    }
    wic_dims(path)
}

/// One background worker: shell image of the picture (its content, fitted to `px`) and its pixel size. Keeps the pane's
/// paint off any decoding, and skips requests a newer selection has already replaced.
fn preview_worker() -> &'static mpsc::Sender<PreviewReq> {
    PREVIEW_TX.get_or_init(|| {
        use windows::Win32::System::Com::{CoInitializeEx, COINIT_MULTITHREADED};
        let (tx, rx) = mpsc::channel::<PreviewReq>();
        std::thread::spawn(move || {
            let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
            for req in rx {
                if req.seq != PREVIEW_GEN.load(Ord::Relaxed) { continue; }
                let bmp = sh::image(&req.path, req.px).unwrap_or(0);
                if req.seq != PREVIEW_GEN.load(Ord::Relaxed) { drop_bitmap(bmp); continue; }
                let dims = picture_dims(&req.path);
                let res = Preview { seq: req.seq, path: req.path, px: req.px, stamp: req.stamp, bmp, dims };
                match PREVIEW_DONE.lock() {
                    Ok(mut done) => { if let Some(old) = done.replace(res) { drop_bitmap(old.bmp); } }
                    Err(_) => { drop_bitmap(res.bmp); continue; }
                }
                if unsafe { PostMessageW(req.hwnd as HWND, WM_PREVIEW, req.seq as usize, 0) } == 0 {
                    if let Ok(mut done) = PREVIEW_DONE.lock() {
                        if let Some(old) = done.take() { drop_bitmap(old.bmp); }
                    }
                }
            }
        });
        tx
    })
}

/// The preview of `path` at `px`: the bitmap on screen, a fresh request on its way, or a decode that failed. While a
/// request for another `px` or a changed file is on its way, the picture already decoded is shown scaled until the new one arrives.
fn shown_preview(h: HWND, path: &PathBuf, px: i32, stamp: Stamp) -> Shown {
    let cached = PREVIEW.with_borrow(|p| p.as_ref().filter(|p| &p.path == path && p.px == px && p.stamp == stamp).map(|p| p.bmp));
    if let Some(bmp) = cached { return if bmp != 0 { Shown::Image(bmp) } else { Shown::Failed }; }
    let asked = PREVIEW_ASKED.with_borrow(|a| a.as_ref().is_some_and(|(p, q, s)| p == path && *q == px && *s == stamp));
    if !asked {
        PREVIEW_ASKED.with_borrow_mut(|a| *a = Some((path.clone(), px, stamp)));
        let seq = PREVIEW_GEN.fetch_add(1, Ord::Relaxed) + 1;
        let _ = preview_worker().send(PreviewReq { seq, hwnd: h as isize, path: path.clone(), px, stamp });
    }
    let old = PREVIEW.with_borrow(|p| p.as_ref().filter(|p| &p.path == path && p.bmp != 0).map(|p| p.bmp));
    match old {
        Some(bmp) => Shown::Image(bmp),
        None => Shown::Pending,
    }
}

/// The pixel size of the picture on screen, when its preview already arrived.
fn preview_dims(path: &Path) -> Option<(u32, u32)> {
    PREVIEW.with_borrow(|p| p.as_ref().filter(|p| p.path.as_path() == path).and_then(|p| p.dims))
}

/// The pane width in DIP, as loaded from the saved file or set by a drag.
fn w_cur() -> i32 {
    let w = W_CUR.get();
    if w >= 0 { return w; }
    let loaded = fs::read_to_string(width_file()).ok().and_then(|s| s.trim().parse::<i32>().ok()).unwrap_or(W_DIP).clamp(MIN_W_DIP, MAX_W_DIP);
    W_CUR.set(loaded);
    loaded
}

fn save_w() {
    let f = width_file();
    let _ = fs::create_dir_all(f.parent().unwrap_or(&f));
    let _ = fs::write(f, w_cur().to_string());
}

/// Whether the left edge is being dragged (the layout freezes the list while it is).
pub(super) fn dragging() -> bool { DRAG.with(|d| d.get().is_some()) }

/// `w` clamped to [min_px, max_px] and to what leaves the file list `list_min_px` of `avail` pixels.
fn clamp_pane_px(want_px: i32, avail_px: i32, min_px: i32, max_px: i32, list_min_px: i32) -> i32 {
    want_px.clamp(min_px, max_px.min(avail_px - list_min_px).max(min_px))
}

/// Whether the details pane is switched on (the toolbar button's state).
pub(super) fn enabled() -> bool { ENABLED.with(|e| e.get()) }
/// The pane's window (null in the desktop process and unit tests).
pub(super) fn window() -> HWND { WND.with(|w| w.get() as HWND) }

/// `avail` pixels for the file list and the pane: the pane's width, or 0 while there is no room for both.
fn fit_width(avail: i32, want: i32, min: i32, list_min: i32) -> i32 {
    if avail < list_min + min { 0 } else { want.min(avail - list_min).max(min) }
}

/// Width the details pane takes from the client area, given the left navigation pane's width.
pub(super) fn pane_w(cw: i32, nw: i32) -> i32 {
    if !enabled() || desk() || WND.with(|w| w.get()) == 0 { return 0; }
    fit_width(cw - nw, sc(w_cur()), sc(MIN_W_DIP), sc(LIST_MIN_DIP))
}

/// `x` (pane client) is on its left-edge drag grip.
fn on_grip(cr: &RECT, x: i32) -> bool { cr.right > 0 && x >= 0 && x < sc(GRIP_DIP) }

pub(super) unsafe fn init(parent: HWND) {
    ENABLED.set(marker().exists());
    let inst = GetModuleHandleW(ptr::null());
    let h = CreateWindowExW(0, w("RxDetails").as_ptr(), ptr::null(), WS_CHILD | WS_VISIBLE, 0, 0, 0, 0, parent, 0 as _, inst, ptr::null());
    WND.with(|w| w.set(h as isize));
}

/// Shows or hides the pane, remembers the choice, and lays the window's children out again.
pub(super) unsafe fn toggle(h: HWND) {
    let on = !enabled();
    ENABLED.set(on);
    let m = marker();
    if on {
        if let Some(d) = m.parent() { let _ = fs::create_dir_all(d); }
        let _ = fs::write(&m, "");
    } else {
        let _ = fs::remove_file(&m);
    }
    let mut cr: RECT = std::mem::zeroed();
    GetClientRect(h, &mut cr);
    ui::layout_children(cr.right, cr.bottom);
    let chrome = ST.with_borrow(|st| st.tab);
    if !chrome.is_null() { InvalidateRect(chrome, ptr::null(), 0); } // the toolbar button lights up / goes dark
    refresh();
}

/// The selection, the listing or a folder size changed: repaint the details.
pub(super) fn refresh() {
    let h = window();
    if !h.is_null() && !desk() { unsafe { InvalidateRect(h, ptr::null(), 0); } }
}


mod layout;
mod paint;
mod snapshot;
mod window;
pub(super) use window::proc;
