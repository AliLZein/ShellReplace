//! rust-explorer: the pictures of the icon views, in the image list of the list on screen. They stay when the same folder is read
//! again, and only so many are kept: the ones furthest from the rows on screen make way for new ones.

use crate::*;
use std::collections::HashMap;

/// The most memory the pictures take, in bytes (256 px: 512 pictures). A screen of them fits in many times over.
const MOST: usize = 128 << 20;

thread_local! { static FREE: RefCell<Vec<i32>> = const { RefCell::new(Vec::new()) }; } // places in the image list whose row is gone

/// The rows get other numbers: pictures and icons still being read for the old ones are not taken any more.
pub(crate) fn renumber() {
    wm::LISTING.bump();
    forget_asked();
}

/// The image lists were emptied or replaced: no row has a picture, and the waiting icons went with them.
pub(crate) fn forget() {
    FREE.take();
    THUMB_ICONS.with_borrow_mut(HashMap::clear);
    THUMB_ICONS_GROUPED.with_borrow_mut(HashMap::clear);
    ST.with_borrow_mut(|st| {
        let State { rows, hidden, .. } = st;
        rows.iter_mut().chain(hidden.iter_mut().flatten()).for_each(|r| r.thumb = -2);
    });
}

/// `fresh` are about to take the place of `shown`, the same folder's rows: a file that did not change keeps its picture. Returns
/// the places of the pictures that no row has any more.
fn carry(shown: &[Row], fresh: &mut [Row]) -> Vec<i32> {
    let mut had: HashMap<&str, &Row> = shown.iter().filter(|r| r.thumb >= 0).map(|r| (r.name.as_str(), r)).collect();
    if had.is_empty() { return Vec::new(); }
    for r in fresh {
        let same = |o: &&Row| (o.time, o.dir) == (r.time, r.dir) && (r.dir || o.size == r.size); // a folder's size is counted later
        if let Some(o) = had.get(r.name.as_str()).filter(|o| same(o)) {
            r.thumb = o.thumb;
            had.remove(r.name.as_str());
        }
    }
    had.into_values().map(|o| o.thumb).collect()
}

/// Before the rows on screen are replaced by `fresh`, read from the same folder and shown in the same icon list.
pub(crate) fn keep(fresh: &mut [Row]) {
    renumber();
    release(ST.with_borrow(|st| carry(&st.rows, fresh)));
}

/// These places in the image list are free again.
pub(crate) fn release(places: Vec<i32>) { FREE.with_borrow_mut(|f| f.extend(places)); }

/// Which row gives its picture up for that of `row`: the one furthest from the screen, if it is further than `row`.
fn victim(rows: &[Row], row: usize, away: impl Fn(usize) -> usize) -> Option<usize> {
    let far = (0..rows.len()).filter(|&i| rows[i].thumb >= 0).max_by_key(|&i| away(i))?;
    (away(far) > away(row)).then_some(far)
}

/// WM_THUMB: puts the picture `bmp` on row `row` of listing `era`. The bitmap is the caller's.
pub(crate) unsafe fn arrived(era: u32, row: usize, bmp: isize) { unsafe {
    use windows_sys::Win32::Graphics::Gdi::{BITMAP, DeleteObject, GetObjectW};
    // a picture made for the size before a Ctrl+wheel step does not fit the new image list
    let mut bm: BITMAP = std::mem::zeroed();
    GetObjectW(bmp as _, size_of::<BITMAP>() as i32, &mut bm as *mut _ as _);
    if icons_only::on() || !wm::LISTING.is_live(era) || bm.bmWidth != thumb() { return; }
    let (list, images, grouped) = ST.with_borrow(|st| (st.list, if st.grouped_icons { st.ghiml } else { st.himl }, st.grouped_icons));
    // the grouped icon view has its own taller image list, which leaves room above the picture for the heading
    let pic = if grouped { sh::pad_group(bmp as _) as isize } else { bmp };
    if pic == 0 { return; }
    let most = MOST / (bm.bmWidth as usize * bm.bmWidth as usize * 4).max(1);
    let place = FREE.with_borrow_mut(Vec::pop).or_else(|| {
        if (ImageList_GetImageCount(images as _) as usize) < most { return None; }
        ST.with_borrow_mut(|st| {
            let i = victim(&st.rows, row, |i| thumbq::THUMBS.away(i))?;
            Some(std::mem::replace(&mut st.rows[i].thumb, -2)) // asked for again when it comes near the screen
        })
    });
    let place = match place {
        Some(i) if ImageList_Replace(images as _, i, pic as _, ptr::null_mut()) != 0 => i,
        _ => ImageList_Add(images as _, pic as _, ptr::null_mut()),
    };
    if grouped { DeleteObject(pic as _); }
    if place < 0 { return; }
    // the icon shown while Windows was still making the picture leaves its place
    let Some(old) = ST.with_borrow_mut(|st| st.rows.get_mut(row).map(|r| std::mem::replace(&mut r.thumb, place))) else { return release(vec![place]) };
    if old >= 0 { release(vec![old]); }
    put(list, LVM_REDRAWITEMS, row, row as isize);
}}

/// WM_PICTURE: the picture of a file is there now. Its row is asked for once more, unless it has not been near the screen yet.
pub(crate) unsafe fn made_later(wp: WPARAM, lp: LPARAM) {
    let Some(path) = (unsafe { sh::picture_path(wp, lp) }) else { return };
    let row = ST.with_borrow(|st| if st.thumbs { asked_row(&st.dir, &st.rows, &path) } else { None });
    if let Some(row) = row { thumbq::THUMBS.push(thumbq::Ask { era: wm::LISTING.current(), row, path, make: false }); }
}

/// The row of the file `path` in the folder (or search) `dir`, if its picture was asked for.
fn asked_row(dir: &Path, rows: &[Row], path: &Path) -> Option<usize> {
    let path = path.to_string_lossy();
    rows.iter().position(|r| !r.hdr && r.thumb != -2 && same_path(&crate::exact::row_path(dir, &r.name).to_string_lossy(), &path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_made_later_goes_to_the_row_that_asked_for_it() {
        let hits = [row("a.png", 1, 3), row("b.png", 1, -2), row(r"D:\other\a.png", 1, -1)];
        let at = |p: &str| asked_row(Path::new(r"D:\photos"), &hits, Path::new(p));
        assert_eq!(at(r"D:\Photos\a.png"), Some(0), "it shows its type's icon until now");
        assert_eq!(at(r"D:\photos\b.png"), None, "not asked for yet: the cache has it when it is");
        assert_eq!(at(r"D:\other\a.png"), Some(2), "a search hit");
        assert_eq!(at(r"D:\photos\new.png"), None);
    }

    fn row(name: &str, time: u64, thumb: i32) -> Row { Row { display_date: None, name: name.into(), dir: false, size: 1, time, icon: -1, thumb, hdr: false, grp: -1 } }

    #[test]
    fn unchanged_files_keep_their_pictures_and_the_other_places_are_free() {
        let shown = [row("a", 1, 10), row("b", 1, 11), row("gone", 1, 12), row("asked", 1, -1)];
        let mut fresh = [row("new", 1, -2), row("b", 2, -2), row("asked", 1, -2), row("a", 1, -2)];
        let mut free = carry(&shown, &mut fresh);
        free.sort();
        assert_eq!(fresh.each_ref().map(|r| r.thumb), [-2, -2, -2, 10]);
        assert_eq!(free, [11, 12]);
    }

    #[test]
    fn the_picture_furthest_from_the_screen_makes_way() {
        let rows = [row("a", 1, 5), row("b", 1, -2), row("c", 1, 6), row("d", 1, 7), row("e", 1, -1)];
        let away = |i: usize| i.abs_diff(3);
        assert_eq!(victim(&rows, 4, away), Some(0));
        assert_eq!(victim(&rows, 0, away), None, "nothing further away than the new one");
    }
}
