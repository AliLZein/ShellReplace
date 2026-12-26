//! Cached GDI drawing resources: offscreen backbuffer, program icons, and scaled wallpaper.

use super::*;
use std::{collections::BTreeMap, sync::{LazyLock, Mutex, mpsc}};

thread_local! {
    /// The window's picture, kept between paints: (bitmap, width, height).
    pub(super) static SURFACE: std::cell::Cell<Option<(HBITMAP, i32, i32)>> = const { std::cell::Cell::new(None) };
}

/// Program icons of the Apps page by (file, index, size), kept for the process. None: asked for, not here yet; 0: the file has
/// no such icon.
type IconKey = (String, i32, i32);
static PROGRAM_ICONS: Mutex<BTreeMap<IconKey, Option<isize>>> = Mutex::new(BTreeMap::new());

/// Loads icons in a thread of its own: the first look into a program's file waits for the virus scanner, half a second and
/// more for a big one (#2183).
static WANTED: LazyLock<mpsc::Sender<IconKey>> = LazyLock::new(|| {
    let (send, wanted) = mpsc::channel::<IconKey>();
    std::thread::spawn(move || {
        for key in wanted {
            let mut ic: HICON = null_mut();
            let ok = unsafe { windows_sys::Win32::UI::Shell::SHDefExtractIconW(wide(&key.0).as_ptr(), key.1, 0, &mut ic, null_mut(), key.2 as u32 & 0xFFFF) } == 0;
            PROGRAM_ICONS.lock().unwrap().insert(key, Some(if ok { ic as isize } else { 0 }));
            unsafe { InvalidateRect(MAIN.load(std::sync::atomic::Ordering::Relaxed) as HWND, null(), 0) };
        }
    });
    send
});

/// The icon of an installed program at `px` pixels; the generic program icon until it is loaded, or when it has none.
pub(super) unsafe fn program_icon(src: &Option<(String, i32)>, px: i32) -> HICON {
    let ic = src.as_ref().map_or(0, |(file, index)| {
        let key = (file.clone(), *index, px);
        let known = PROGRAM_ICONS.lock().unwrap().get(&key).copied();
        if known.is_none() {
            PROGRAM_ICONS.lock().unwrap().insert(key.clone(), None);
            let _ = WANTED.send(key);
        }
        known.flatten().unwrap_or(0)
    });
    if ic == 0 { unsafe { LoadIconW(null_mut(), IDI_APPLICATION) } } else { ic as HICON }
}

const THUMB_CAP: usize = 32;

struct WallKey {
    path: Option<std::path::PathBuf>,
    mtime: Option<std::time::SystemTime>,
    w: i32,
    h: i32,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Slot {
    Preview,
    Thumb,
}

/// Bounded cache of scaled pictures: one active slot for the wallpaper preview and a bounded LRU for video thumbnails.
/// Generic over handle type `V` so eviction, resize replacement, and teardown are testable without GDI handles.
struct ThumbCache<V: Copy> {
    preview: Option<(WallKey, V)>,
    thumbs: Vec<(WallKey, V)>,
    cap: usize,
}

impl<V: Copy> ThumbCache<V> {
    const fn new(cap: usize) -> Self {
        Self { preview: None, thumbs: Vec::new(), cap }
    }

    fn matches(key: &WallKey, path: Option<&std::path::Path>, mtime: Option<std::time::SystemTime>, w: i32, h: i32) -> bool {
        key.path.as_deref() == path && key.mtime == mtime && key.w == w && key.h == h
    }

    fn get(&mut self, slot: Slot, source: (Option<&std::path::Path>, Option<std::time::SystemTime>), w: i32, h: i32) -> Option<V> {
        let (path, mtime) = source;
        match slot {
            Slot::Preview => self.preview.as_ref().filter(|(k, _)| Self::matches(k, path, mtime, w, h)).map(|&(_, v)| v),
            Slot::Thumb => {
                let i = self.thumbs.iter().position(|(k, _)| Self::matches(k, path, mtime, w, h))?;
                let v = self.thumbs[i].1;
                if i + 1 < self.thumbs.len() {
                    let entry = self.thumbs.remove(i);
                    self.thumbs.push(entry);
                }
                Some(v)
            }
        }
    }

    fn insert(&mut self, slot: Slot, key: WallKey, val: V, mut free: impl FnMut(V)) {
        match slot {
            Slot::Preview => {
                if let Some((_, old)) = self.preview.replace((key, val)) {
                    free(old);
                }
            }
            Slot::Thumb => {
                // Replace any older size or mtime for the same source path immediately.
                let mut i = 0;
                while i < self.thumbs.len() {
                    if self.thumbs[i].0.path == key.path {
                        let (_, old) = self.thumbs.remove(i);
                        free(old);
                    } else {
                        i += 1;
                    }
                }
                if self.cap == 0 {
                    free(val);
                    return;
                }
                while self.thumbs.len() >= self.cap {
                    let (_, old) = self.thumbs.remove(0);
                    free(old);
                }
                self.thumbs.push((key, val));
            }
        }
    }

    fn clear(&mut self, mut free: impl FnMut(V)) {
        if let Some((_, old)) = self.preview.take() {
            free(old);
        }
        for (_, old) in self.thumbs.drain(..) {
            free(old);
        }
    }

    #[cfg(test)]
    fn len(&self) -> usize {
        usize::from(self.preview.is_some()) + self.thumbs.len()
    }
}

thread_local! {
    /// The scaled pictures (the wallpaper, the video previews): decoding them on every repaint would make hovering crawl.
    static THUMBS: RefCell<ThumbCache<HBITMAP>> = const { RefCell::new(ThumbCache::new(THUMB_CAP)) };
}

fn free_bitmap(bmp: HBITMAP) {
    if !bmp.is_null() {
        unsafe { DeleteObject(bmp as _) };
    }
}

/// Releases cached backbuffer and preview/thumbnail GDI bitmaps on window teardown.
pub(crate) fn clear_caches() {
    if let Some((bmp, ..)) = SURFACE.with(|c| c.take()) {
        free_bitmap(bmp);
    }
    THUMBS.with_borrow_mut(|c| c.clear(free_bitmap));
}

/// The picture scaled to `w`x`h`; the desktop colour where there is none (or GDI+ cannot read it).
pub(crate) unsafe fn scaled_wallpaper(dc: HDC, path: Option<&std::path::Path>, w: i32, h: i32) -> HBITMAP {
    use windows_sys::Win32::Graphics::GdiPlus::*;
    unsafe {
        let (mem, bmp) = (CreateCompatibleDC(dc), CreateCompatibleBitmap(dc, w, h));
        let old = SelectObject(mem, bmp);
        FillRect(mem, &RECT { left: 0, top: 0, right: w, bottom: h }, GetSysColorBrush(COLOR_DESKTOP));
        if let Some(path) = path.filter(|p| live::is_video(p)) {
            if let Some(frame) = live::thumbnail(path, w.max(h) * 2) {
                let mut info: BITMAP = std::mem::zeroed();
                GetObjectW(frame as _, size_of::<BITMAP>() as i32, &mut info as *mut _ as _);
                let src = CreateCompatibleDC(dc);
                let was = SelectObject(src, frame as _);
                let (x, y, cw, ch) = winrust_common::live_wallpaper::fill_crop(info.bmWidth, info.bmHeight, w, h);
                SetStretchBltMode(mem, HALFTONE);
                StretchBlt(mem, 0, 0, w, h, src, x, y, cw, ch, SRCCOPY);
                SelectObject(src, was);
                DeleteDC(src);
                DeleteObject(frame as _);
            }
        } else if let Some(path) = path {
            let (mut img, mut g) = (null_mut(), null_mut());
            if GdipLoadImageFromFile(wide(&path.to_string_lossy()).as_ptr(), &mut img) == Ok {
                let (mut iw, mut ih) = (0, 0);
                GdipGetImageWidth(img, &mut iw);
                GdipGetImageHeight(img, &mut ih);
                if GdipCreateFromHDC(mem, &mut g) == Ok {
                    let (x, y, cw, ch) = winrust_common::live_wallpaper::fill_crop(iw as i32, ih as i32, w, h);
                    GdipSetInterpolationMode(g, InterpolationModeHighQualityBicubic);
                    // mirrored at its edges: past them is nothing, and scaling a small picture up (a solid color) mixes that in as stripes
                    let mut attrs = null_mut();
                    GdipCreateImageAttributes(&mut attrs);
                    GdipSetImageAttributesWrapMode(attrs, WrapModeTileFlipXY, 0, 0);
                    GdipDrawImageRectRectI(g, img, 0, 0, w, h, x, y, cw, ch, UnitPixel, attrs, 0, null_mut());
                    GdipDisposeImageAttributes(attrs);
                    GdipDeleteGraphics(g);
                }
                GdipDisposeImage(img); // releases the file
            }
        }
        SelectObject(mem, old);
        DeleteDC(mem);
        bmp
    }
}

/// Draws the active wallpaper preview in `r`, corners of diameter `d` (single-slot cache).
pub(super) unsafe fn preview_picture(dc: HDC, r: RECT, d: i32, source: (Option<&std::path::Path>, Option<std::time::SystemTime>)) {
    unsafe { draw_picture(dc, r, d, Slot::Preview, source) };
}

/// Draws a video thumbnail `source` in `r`, corners of diameter `d` (bounded LRU cache).
pub(super) unsafe fn picture(dc: HDC, r: RECT, d: i32, source: (Option<&std::path::Path>, Option<std::time::SystemTime>)) {
    unsafe { draw_picture(dc, r, d, Slot::Thumb, source) };
}

unsafe fn draw_picture(dc: HDC, r: RECT, d: i32, slot: Slot, source: (Option<&std::path::Path>, Option<std::time::SystemTime>)) {
    let (w, h) = (r.right - r.left, r.bottom - r.top);
    if w <= 0 || h <= 0 {
        return;
    }
    unsafe {
        let bmp = match THUMBS.with_borrow_mut(|c| c.get(slot, source, w, h)) {
            Some(b) => b,
            None => {
                // Render outside the THUMBS borrow: video thumbnails call Shell COM.
                let b = scaled_wallpaper(dc, source.0, w, h);
                if b.is_null() {
                    return;
                }
                let key = WallKey { path: source.0.map(std::path::PathBuf::from), mtime: source.1, w, h };
                THUMBS.with_borrow_mut(|c| c.insert(slot, key, b, free_bitmap));
                b
            }
        };
        let mem = CreateCompatibleDC(dc);
        let old = SelectObject(mem, bmp);
        let saved = SaveDC(dc);
        let rgn = CreateRoundRectRgn(r.left, r.top, r.right + 1, r.bottom + 1, d, d);
        ExtSelectClipRgn(dc, rgn, RGN_AND);
        BitBlt(dc, r.left, r.top, w, h, mem, 0, 0, SRCCOPY);
        RestoreDC(dc, saved);
        DeleteObject(rgn as _);
        SelectObject(mem, old);
        DeleteDC(mem);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{path::{Path, PathBuf}, time::{Duration, UNIX_EPOCH}};

    fn key(path: Option<&str>, secs: Option<u64>, w: i32, h: i32) -> WallKey {
        WallKey { path: path.map(PathBuf::from), mtime: secs.map(|s| UNIX_EPOCH + Duration::from_secs(s)), w, h }
    }

    fn src(path: Option<&str>, secs: Option<u64>) -> (Option<&Path>, Option<std::time::SystemTime>) {
        (path.map(Path::new), secs.map(|s| UNIX_EPOCH + Duration::from_secs(s)))
    }

    #[test]
    fn preview_slot_replaces_and_frees_on_resize_and_source_change() {
        let mut c = ThumbCache::<u32>::new(4);
        let mut freed = Vec::new();

        c.insert(Slot::Preview, key(Some("a.jpg"), Some(1), 320, 180), 1, |v| freed.push(v));
        assert_eq!(c.get(Slot::Preview, src(Some("a.jpg"), Some(1)), 320, 180), Some(1));
        assert!(freed.is_empty() && c.len() == 1);

        // Narrow window resize: same image at a new width replaces and frees the old preview immediately.
        c.insert(Slot::Preview, key(Some("a.jpg"), Some(1), 280, 180), 2, |v| freed.push(v));
        assert_eq!(freed, [1]);
        assert_eq!(c.get(Slot::Preview, src(Some("a.jpg"), Some(1)), 320, 180), None);
        assert_eq!(c.get(Slot::Preview, src(Some("a.jpg"), Some(1)), 280, 180), Some(2));
        assert_eq!(c.len(), 1);

        // Switching wallpaper or falling back to a solid colour frees the prior bitmap too.
        c.insert(Slot::Preview, key(Some("b.jpg"), Some(2), 280, 180), 3, |v| freed.push(v));
        c.insert(Slot::Preview, key(None, None, 280, 180), 4, |v| freed.push(v));
        assert_eq!(freed, [1, 2, 3]);
        assert_eq!(c.get(Slot::Preview, src(None, None), 280, 180), Some(4));
        assert_eq!(c.len(), 1);
    }

    #[test]
    fn thumb_lru_evicts_least_recently_used_and_caps_entries() {
        let mut c = ThumbCache::<u32>::new(3);
        let mut freed = Vec::new();

        c.insert(Slot::Thumb, key(Some("a.mp4"), None, 64, 36), 1, |v| freed.push(v));
        c.insert(Slot::Thumb, key(Some("b.mp4"), None, 64, 36), 2, |v| freed.push(v));
        c.insert(Slot::Thumb, key(Some("c.mp4"), None, 64, 36), 3, |v| freed.push(v));
        assert!(freed.is_empty() && c.len() == 3);

        // Touching "a.mp4" promotes it to MRU, making "b.mp4" the LRU entry.
        assert_eq!(c.get(Slot::Thumb, src(Some("a.mp4"), None), 64, 36), Some(1));
        c.insert(Slot::Thumb, key(Some("d.mp4"), None, 64, 36), 4, |v| freed.push(v));
        assert_eq!(freed, [2]);
        assert_eq!(c.len(), 3);
        assert_eq!(c.get(Slot::Thumb, src(Some("b.mp4"), None), 64, 36), None);

        // Next eviction drops "c.mp4" (the oldest untouched entry).
        c.insert(Slot::Thumb, key(Some("e.mp4"), None, 64, 36), 5, |v| freed.push(v));
        assert_eq!(freed, [2, 3]);
        assert_eq!(c.len(), 3);
        assert_eq!(c.get(Slot::Thumb, src(Some("a.mp4"), None), 64, 36), Some(1));
        assert_eq!(c.get(Slot::Thumb, src(Some("d.mp4"), None), 64, 36), Some(4));
        assert_eq!(c.get(Slot::Thumb, src(Some("e.mp4"), None), 64, 36), Some(5));
    }

    #[test]
    fn thumb_same_source_replaces_old_size_and_mtime_without_evicting_other_paths() {
        let mut c = ThumbCache::<u32>::new(3);
        let mut freed = Vec::new();

        c.insert(Slot::Thumb, key(Some("a.mp4"), Some(1), 64, 36), 1, |v| freed.push(v));
        c.insert(Slot::Thumb, key(Some("b.mp4"), Some(1), 64, 36), 2, |v| freed.push(v));
        c.insert(Slot::Thumb, key(Some("c.mp4"), Some(1), 64, 36), 3, |v| freed.push(v));

        // DPI change for "a.mp4": frees old "a.mp4" instead of evicting "b.mp4".
        c.insert(Slot::Thumb, key(Some("a.mp4"), Some(1), 96, 54), 4, |v| freed.push(v));
        assert_eq!(freed, [1]);
        assert_eq!(c.len(), 3);
        assert_eq!(c.get(Slot::Thumb, src(Some("a.mp4"), Some(1)), 64, 36), None);
        assert_eq!(c.get(Slot::Thumb, src(Some("a.mp4"), Some(1)), 96, 54), Some(4));
        assert_eq!(c.get(Slot::Thumb, src(Some("b.mp4"), Some(1)), 64, 36), Some(2));

        // Updated mtime for "b.mp4": frees old "b.mp4" while keeping "a.mp4" and "c.mp4".
        c.insert(Slot::Thumb, key(Some("b.mp4"), Some(2), 64, 36), 5, |v| freed.push(v));
        assert_eq!(freed, [1, 2]);
        assert_eq!(c.len(), 3);
        assert_eq!(c.get(Slot::Thumb, src(Some("c.mp4"), Some(1)), 64, 36), Some(3));
    }

    #[test]
    fn preview_and_thumb_slots_do_not_evict_each_other_for_same_video() {
        let mut c = ThumbCache::<u32>::new(2);
        let mut freed = Vec::new();

        c.insert(Slot::Preview, key(Some("rain.mp4"), None, 320, 180), 10, |v| freed.push(v));
        c.insert(Slot::Thumb, key(Some("rain.mp4"), None, 64, 36), 20, |v| freed.push(v));
        assert!(freed.is_empty() && c.len() == 2);
        assert_eq!(c.get(Slot::Preview, src(Some("rain.mp4"), None), 320, 180), Some(10));
        assert_eq!(c.get(Slot::Thumb, src(Some("rain.mp4"), None), 64, 36), Some(20));

        // Resizing the preview only frees the old preview, leaving the video row thumbnail cached.
        c.insert(Slot::Preview, key(Some("rain.mp4"), None, 290, 180), 11, |v| freed.push(v));
        assert_eq!(freed, [10]);
        assert_eq!(c.get(Slot::Thumb, src(Some("rain.mp4"), None), 64, 36), Some(20));
    }

    #[test]
    fn clear_frees_all_cached_entries_once() {
        let mut c = ThumbCache::<u32>::new(4);
        let mut freed = Vec::new();

        c.insert(Slot::Preview, key(Some("wall.jpg"), Some(10), 320, 180), 10, |_| {});
        c.insert(Slot::Thumb, key(Some("v1.mp4"), None, 64, 36), 1, |_| {});
        c.insert(Slot::Thumb, key(Some("v2.mp4"), None, 64, 36), 2, |_| {});
        assert_eq!(c.len(), 3);

        c.clear(|v| freed.push(v));
        assert_eq!(freed, [10, 1, 2]);
        assert_eq!(c.len(), 0);
        assert_eq!(c.get(Slot::Preview, src(Some("wall.jpg"), Some(10)), 320, 180), None);
        assert_eq!(c.get(Slot::Thumb, src(Some("v1.mp4"), None), 64, 36), None);

        // Calling clear again is a no-op (no double-free).
        c.clear(|v| freed.push(v));
        assert_eq!(freed, [10, 1, 2]);
    }
}
