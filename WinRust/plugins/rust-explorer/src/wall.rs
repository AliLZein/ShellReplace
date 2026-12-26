use windows_sys::Win32::{Foundation::RECT, Graphics::Gdi::*, UI::WindowsAndMessaging::{IMAGE_BITMAP, LR_LOADFROMFILE, LoadImageW}};

/// The part of a bw x bh picture that "fill" shows on a cw x ch screen: centered, cropped to the screen's aspect.
/// (x, y, w, h) in the picture.
pub fn fill_src(bw: i32, bh: i32, cw: i32, ch: i32) -> (i32, i32, i32, i32) {
    let (sw, sh) = if bw as i64 * ch as i64 > bh as i64 * cw as i64 { (bh * cw / ch.max(1), bh) } else { (bw, bw * ch / cw.max(1)) };
    ((bw - sw) / 2, (bh - sh) / 2, sw, sh)
}

/// How the picture is laid over the screens, as Windows' own choice says (#2707). The other fits (center, stretch, fit) are
/// drawn as "fill".
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Fit { Fill, Span, Tile }

/// `WallpaperStyle` and `TileWallpaper` of `Control Panel\Desktop`, both texts: 22 = span; tile is style 0 with the tile flag.
pub fn fit_of(style: Option<&str>, tile: Option<&str>) -> Fit {
    match (style.map_or("0", str::trim), tile.map_or("0", str::trim)) {
        ("22", _) => Fit::Span,
        ("0" | "", "1") => Fit::Tile,
        _ => Fit::Fill,
    }
}

pub fn fit() -> Fit {
    const KEY: &str = r"HKCU\Control Panel\Desktop";
    let text = |name| winrust_common::reg::get_text(KEY, name);
    fit_of(text("WallpaperStyle").as_deref(), text("TileWallpaper").as_deref())
}

/// Where the first tile starts along one axis of the virtual screen, which begins at `v` (0 or below): the tiles are
/// counted from the primary monitor's corner, so a monitor to its left or above it gets a cut tile first. `b` = the tile.
pub fn tile_start(v: i32, b: i32) -> i32 {
    match (-v).rem_euclid(b.max(1)) { 0 => 0, r => r - b.max(1) }
}

/// Every monitor's rectangle, relative to the virtual screen's top-left (vx, vy).
pub fn monitors(vx: i32, vy: i32) -> Vec<RECT> {
    unsafe extern "system" fn each(_: HMONITOR, _: HDC, r: *mut RECT, lp: isize) -> i32 {
        unsafe { (*(lp as *mut Vec<RECT>)).push(*r) };
        1
    }
    let mut v: Vec<RECT> = Vec::new();
    unsafe { EnumDisplayMonitors(std::ptr::null_mut(), std::ptr::null(), Some(each), &mut v as *mut _ as isize) };
    v.iter().map(|r| RECT { left: r.left - vx, top: r.top - vy, right: r.right - vx, bottom: r.bottom - vy }).collect()
}

/// Pictures in paint order (0 = the common one). A switcher can put all the monitors' pictures in one bitmap (#2971).
/// Span or tile it across the whole desktop before drawing any screen's own picture on top. Cropping from the middle
/// separately for each remaining screen would show parts of its neighbours.
fn layers(mut screens: Vec<(RECT, isize)>, cw: i32, ch: i32, fit: Fit) -> Vec<(RECT, isize)> {
    if screens.is_empty() || (fit != Fit::Fill && screens.iter().any(|m| m.1 == 0)) {
        screens.retain(|m| m.1 != 0);
        screens.insert(0, (RECT { left: 0, top: 0, right: cw, bottom: ch }, 0));
    }
    screens
}

/// The BMP for the whole virtual screen (vx, vy, cw x ch). 0 = no wallpaper file.
pub fn load(vx: i32, vy: i32, cw: i32, ch: i32, fit: Fit) -> isize {
    let Ok(base) = std::env::var("LOCALAPPDATA") else { return 0 };
    let path: Vec<u16> = format!(r"{base}\rs-shell\wallpaper.bmp").encode_utf16().chain([0]).collect();
    let mut screens = own_pictures(vx, vy);
    if screens.is_empty() && fit == Fit::Fill {
        screens = monitors(vx, vy).into_iter().map(|m| (m, 0)).collect();
    }
    unsafe {
        let src = LoadImageW(std::ptr::null_mut(), path.as_ptr(), IMAGE_BITMAP, 0, 0, LR_LOADFROMFILE);
        if src.is_null() && screens.iter().all(|m| m.1 == 0) { return 0; }
        let screen = GetDC(std::ptr::null_mut());
        let (sdc, ddc) = (CreateCompatibleDC(screen), CreateCompatibleDC(screen));
        let mut bi: BITMAPINFO = std::mem::zeroed();
        bi.bmiHeader = BITMAPINFOHEADER {
            biSize: size_of::<BITMAPINFOHEADER>() as u32,
            biWidth: cw,
            biHeight: -ch,
            biPlanes: 1,
            biBitCount: 32,
            biCompression: BI_RGB,
            ..std::mem::zeroed()
        };
        let mut bits: *mut std::ffi::c_void = std::ptr::null_mut();
        let dst = if sdc.is_null() || ddc.is_null() {
            std::ptr::null_mut()
        } else {
            CreateDIBSection(ddc, &bi, DIB_RGB_COLORS, &mut bits, std::ptr::null_mut(), 0)
        };
        if dst.is_null() {
            if !sdc.is_null() { DeleteDC(sdc); }
            if !ddc.is_null() { DeleteDC(ddc); }
            ReleaseDC(std::ptr::null_mut(), screen);
            if !src.is_null() { DeleteObject(src); }
            for (_, own) in screens { if own != 0 { DeleteObject(own as _); } }
            return 0;
        }
        let o2 = SelectObject(ddc, dst);
        PatBlt(ddc, 0, 0, cw, ch, BLACKNESS); // the gaps between monitors of different heights
        SetStretchBltMode(ddc, HALFTONE);
        for (m, own) in layers(screens, cw, ch, fit) {
            let pic = if own != 0 { own as HBITMAP } else { src };
            if pic.is_null() { continue; }
            let mut bm: BITMAP = std::mem::zeroed();
            GetObjectW(pic, size_of::<BITMAP>() as i32, &mut bm as *mut _ as _);
            let o1 = SelectObject(sdc, pic);
            if own == 0 && fit == Fit::Tile {
                let (bw, bh) = (bm.bmWidth.max(1), bm.bmHeight.max(1));
                for y in (tile_start(vy, bh)..ch).step_by(bh as usize) {
                    for x in (tile_start(vx, bw)..cw).step_by(bw as usize) {
                        BitBlt(ddc, x, y, bw, bh, sdc, 0, 0, SRCCOPY);
                    }
                }
            } else {
                let (mw, mh) = (m.right - m.left, m.bottom - m.top);
                let (sx, sy, sw, sh) = fill_src(bm.bmWidth, bm.bmHeight, mw, mh);
                StretchBlt(ddc, m.left, m.top, mw, mh, sdc, sx, sy, sw, sh, SRCCOPY);
            }
            SelectObject(sdc, o1);
            if own != 0 { DeleteObject(pic); }
        }
        SelectObject(ddc, o2);
        // Flush queued GDI blits before writing DIB bits on the CPU, then pre-fill alpha once.
        GdiFlush();
        if !bits.is_null() && cw > 0 && ch > 0 {
            if let Some(len) = (cw as usize).checked_mul(ch as usize) {
                let px = std::slice::from_raw_parts_mut(bits as *mut u32, len);
                for p in px { *p |= 0xFF00_0000; }
            }
        }
        DeleteDC(sdc); DeleteDC(ddc); ReleaseDC(std::ptr::null_mut(), screen);
        if !src.is_null() { DeleteObject(src); }
        dst as isize
    }
}

/// Each monitor with its own picture's bitmap (0 = it shows the common one); empty when no monitor has one.
fn own_pictures(vx: i32, vy: i32) -> Vec<(RECT, isize)> {
    use winrust_common::{live_wallpaper::displays, wallpaper};
    let own = wallpaper::screens();
    if own.is_empty() { return Vec::new(); }
    displays().into_iter().map(|d| {
        let (l, t, r, b) = d.rect;
        let bmp = own.iter().find(|(k, _)| k.eq_ignore_ascii_case(&d.key)).map_or(0, |(_, p)| wallpaper::bitmap(p));
        (RECT { left: l - vx, top: t - vy, right: r - vx, bottom: b - vy }, bmp)
    }).collect()
}

pub fn paint(dc: HDC, bmp: isize, cw: i32, ch: i32) {
    unsafe {
        let m = CreateCompatibleDC(dc);
        let old = SelectObject(m, bmp as _);
        BitBlt(dc, 0, 0, cw, ch, m, 0, 0, SRCCOPY);
        SelectObject(m, old);
        DeleteDC(m);
    }
}

#[cfg(test)]
mod tests {
    use super::{Fit, RECT};

    // A smaller screen to the left of the primary, with their bottom edges aligned. The primary is enumerated first.
    fn layout(fit: Fit, primary: isize, left: isize) -> Vec<(i32, i32, i32, i32, isize)> {
        let screens = vec![
            (RECT { left: 1920, top: 0, right: 4480, bottom: 1440 }, primary),
            (RECT { left: 0, top: 360, right: 1920, bottom: 1440 }, left),
        ];
        super::layers(screens, 4480, 1440, fit).into_iter().map(|(r, pic)| (r.left, r.top, r.right, r.bottom, pic)).collect()
    }

    #[test]
    fn a_switchers_bitmap_covers_the_virtual_screen_once() {
        for fit in [Fit::Span, Fit::Tile] {
            let layers = super::layers(Vec::new(), 4480, 1440, fit);
            let [(r, 0)] = layers[..] else { panic!("expected one common picture") };
            assert_eq!((r.left, r.top, r.right, r.bottom), (0, 0, 4480, 1440));
        }
    }

    #[test]
    fn a_screen_picture_does_not_shift_the_common_wallpaper() {
        let desktop = (0, 0, 4480, 1440, 0);
        for fit in [Fit::Span, Fit::Tile] {
            assert_eq!(layout(fit, 0, 0), [desktop]); // a saved picture is missing or its monitor was unplugged
            assert_eq!(layout(fit, 0, 1), [desktop, (0, 360, 1920, 1440, 1)]);
            assert_eq!(layout(fit, 2, 0), [desktop, (1920, 0, 4480, 1440, 2)]);
            assert_eq!(layout(fit, 2, 1), [(1920, 0, 4480, 1440, 2), (0, 360, 1920, 1440, 1)]);
        }
    }

    #[test]
    fn fill_still_crops_the_common_picture_per_monitor() {
        assert_eq!(layout(Fit::Fill, 0, 0), [(1920, 0, 4480, 1440, 0), (0, 360, 1920, 1440, 0)]);
        assert_eq!(layout(Fit::Fill, 0, 1), [(1920, 0, 4480, 1440, 0), (0, 360, 1920, 1440, 1)]);
    }

    #[test]
    fn fill_crops_to_the_screen_aspect() {
        assert_eq!(super::fill_src(1920, 1080, 1920, 1080), (0, 0, 1920, 1080));
        assert_eq!(super::fill_src(1920, 1080, 1080, 1080), (420, 0, 1080, 1080)); // square screen: the sides go
        assert_eq!(super::fill_src(1920, 1080, 2560, 1080), (0, 135, 1920, 810)); // ultrawide: top and bottom go
        assert_eq!(super::fill_src(100, 100, 0, 0).2, 100); // no division by zero
    }

    #[test]
    fn windows_choice_of_span_and_tile_is_followed() {
        use super::fit_of;
        assert_eq!(fit_of(Some("22"), Some("0")), Fit::Span);
        assert_eq!(fit_of(Some("0"), Some("1")), Fit::Tile);
        assert_eq!(fit_of(None, Some(" 1 ")), Fit::Tile);
        assert_eq!(fit_of(Some("10"), Some("1")), Fit::Fill, "a stale tile flag next to another style");
        for style in [None, Some("0"), Some("2"), Some("6"), Some("10"), Some("x")] {
            assert_eq!(fit_of(style, Some("0")), Fit::Fill, "{style:?}");
            assert_eq!(fit_of(style, None), Fit::Fill, "{style:?}");
        }
    }

    #[test]
    fn tiles_are_counted_from_the_primary_monitor() {
        use super::tile_start;
        assert_eq!(tile_start(0, 100), 0);
        assert_eq!(tile_start(-200, 100), 0); // a whole number of tiles to the left
        assert_eq!(tile_start(-150, 100), -50); // tiles at -50, 50, 150: one starts at the primary's corner
        assert_eq!(tile_start(-30, 100), -70);
        assert_eq!(tile_start(-30, 0), 0); // no division by zero
    }
}
