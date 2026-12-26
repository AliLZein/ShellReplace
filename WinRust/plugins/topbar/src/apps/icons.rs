use super::*;

/// Like `lnk_icon`, but takes an explicit pixel size (safe from background threads) and only resolves `lnk_target`
/// via COM if `item_icon` returns null.
pub(crate) unsafe fn lnk_icon_at(lnk: &[u16], px: i32) -> HICON {
    let raw = wstr_of(lnk);
    let resolved = resolve_cmd(&raw);
    let ic = item_icon(&resolved, px);
    if !ic.is_null() {
        return ic;
    }
    if resolved != raw {
        let ic = item_icon(&raw, px);
        if !ic.is_null() {
            return ic;
        }
    }
    let target = lnk_target(lnk);
    let mut icon: HICON = null_mut();
    if !target.is_empty() {
        let ic = item_icon(&target, px);
        if !ic.is_null() {
            return ic;
        }
        ExtractIconExW(wide(&target).as_ptr(), 0, &mut icon, null_mut(), 1);
    }
    if icon.is_null() {
        let mut sfi: SHFILEINFOW = zeroed();
        SHGetFileInfoW(lnk.as_ptr(), 0, &mut sfi, size_of::<SHFILEINFOW>() as u32, SHGFI_ICON | SHGFI_LARGEICON);
        icon = sfi.hIcon;
    }
    icon
}

/// The target's own icon: SHGetFileInfo on the .lnk adds the shortcut arrow, so that is only the fallback.
pub(crate) unsafe fn lnk_icon(lnk: &[u16], target: &str) -> HICON {
    let ic = msix_exe_icon(target, || lnk_aumid(lnk));
    if !ic.is_null() {
        return ic;
    }
    let ic = item_icon(&resolve_cmd(&wstr_of(lnk)), icon_px());
    if !ic.is_null() {
        return ic;
    }
    let mut icon: HICON = null_mut();
    if !target.is_empty() {
        let ic = item_icon(target, icon_px());
        if !ic.is_null() {
            return ic;
        }
        ExtractIconExW(wide(target).as_ptr(), 0, &mut icon, null_mut(), 1);
    }
    if icon.is_null() {
        let mut sfi: SHFILEINFOW = zeroed();
        SHGetFileInfoW(lnk.as_ptr(), 0, &mut sfi, size_of::<SHFILEINFOW>() as u32, SHGFI_ICON | SHGFI_LARGEICON);
        icon = sfi.hIcon;
    }
    icon
}

/// Icon of a Store (MSIX) app's exe, from its app id: the exe itself (WhatsApp.Root.exe) may embed none and the shell then
/// gives a blank one. `known` gives the AppUserModelID the shortcut or window names, "" if none. Null if `exe` is not
/// inside a package folder or no app of the package is its own (`pick_app_id`).
pub(super) unsafe fn msix_exe_icon(exe: &str, known: impl FnOnce() -> String) -> HICON {
    let Some((family, _)) = msix_family(exe) else { return null_mut() };
    let known = known();
    let names = if known.trim().to_lowercase().starts_with(&format!("{family}!")) { vec![] } else { exe_names(exe) };
    let list = || fly::apps_folder();
    let Some(id) = APP_IDS.with(|ids| family_app_id(ids, &family, &known, &names, list)) else { return null_mut() };
    item_icon(&format!(r"shell:AppsFolder\{id}"), icon_px())
}

/// The Apps folder listing, (display name, app id), shared by the icon loads of one `reload_icons` pass: None outside
/// a pass, Some(None) until its first Store app asks. Listing the Apps folder enumerates every Start menu app through the shell.
pub(super) type AppIds = RefCell<Option<Option<Vec<(String, String)>>>>;

thread_local! {
    static APP_IDS: AppIds = const { RefCell::new(None) };
}

/// The app id `pick_app_id` picks for exe package `family` from the Apps folder (`list` gives (display name, app id)).
/// Inside a pass (`with_app_ids`) the folder is listed once and shared; outside one it is listed on every call, as before.
pub(super) fn family_app_id(ids: &AppIds, family: &str, known: &str, names: &[String], list: impl FnOnce() -> Vec<(String, String)>) -> Option<String> {
    let pick = |v: &[(String, String)]| pick_app_id(family, known, names, v);
    let pass = match &*ids.borrow() {
        Some(Some(v)) => return pick(v),
        Some(None) => true,
        None => false,
    };
    // listing can pump COM messages (a re-entrant pass): no borrow is held across it
    if !pass {
        return pick(&list());
    }
    let v = list();
    let found = pick(&v);
    let mut m = ids.borrow_mut();
    if matches!(*m, Some(None)) {
        *m = Some(Some(v));
    }
    found
}

/// Runs `f` as one pass whose Store app icons share a single Apps folder listing; a nested pass joins the outer one.
pub(super) fn with_app_ids<R>(ids: &AppIds, f: impl FnOnce() -> R) -> R {
    struct End<'a>(&'a AppIds, bool);
    impl Drop for End<'_> {
        fn drop(&mut self) {
            if !self.1 {
                *self.0.borrow_mut() = None; // the next pass lists again: apps come and go
            }
        }
    }
    let outer = ids.borrow().is_some();
    if !outer {
        *ids.borrow_mut() = Some(None);
    }
    let _end = End(ids, outer);
    f()
}

/// Size app icons are drawn at. Icons are loaded at exactly this size:
/// a 32 px icon stretched by DrawIconEx comes out jagged.
pub(crate) fn icon_px() -> i32 {
    if mac_dock() {
        return mac::icon_load_px();
    }
    // Auto follows the bar size the way Explorer's does: 16 / 24 / 32 px (#490). The general "Icons" percentage
    // scales the bar's other symbols, not these.
    sc(app_icon::logical(i18n::style::bar_size(), i18n::style::icon_size(), opt(Opt::AppIconPx)))
}

/// The largest icon a labeled button ("never combine") draws: 20 px unless the user chose an app icon size.
pub(crate) fn labeled_icon_cap() -> i32 {
    if opt(Opt::AppIconPx) == 0 { sc(if crate::win7() { 18 } else { 20 }) } else { icon_px() }
}

/// Whether `path` targets the shell AppsFolder namespace (`shell:AppsFolder\...`).
pub(super) fn is_apps_folder(path: &str) -> bool {
    path.get(..17).is_some_and(|p| p.eq_ignore_ascii_case(r"shell:appsfolder\"))
}

fn load_icon_at_size<T>(px: i32, mut load: impl FnMut(i32) -> Option<T>) -> Option<T> {
    load(px).or_else(|| if px > 48 { load(48) } else { None })
}

/// Icon of a file, shortcut (its target's icon, no arrow) or shell item ("shell:AppsFolder\<app id>") rendered by the
/// shell at the requested size, retrying at 48 pixels if a larger icon is unavailable. Null if the shell has none.
pub(crate) unsafe fn item_icon(path: &str, px: i32) -> HICON {
    use windows::Win32::UI::Shell::{IShellItem, IShellItemImageFactory, SHCreateItemFromParsingName};
    if px <= 0 {
        return null_mut();
    }
    let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(wide(path).as_ptr()), None) else { return null_mut() };
    let Ok(f) = item.cast::<IShellItemImageFactory>() else { return null_mut() };
    load_icon_at_size(px, |size| {
        let icon = item_icon_at(&f, size, is_apps_folder(path));
        (!icon.is_null()).then_some(icon)
    }).unwrap_or(null_mut())
}

unsafe fn item_icon_at(f: &windows::Win32::UI::Shell::IShellItemImageFactory, px: i32, apps_folder: bool) -> HICON {
    use windows::Win32::{Foundation::SIZE, UI::Shell::{SIIGBF_BIGGERSIZEOK, SIIGBF_ICONONLY, SIIGBF_RESIZETOFIT}};
    let size = SIZE { cx: px, cy: px };
    let img = f.GetImage(size, SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK).or_else(|e| {
        if apps_folder { f.GetImage(size, SIIGBF_RESIZETOFIT) } else { Err(e) }
    });
    let Ok(bmp) = img else { return null_mut() };
    let color = bmp.0 as HBITMAP;
    let mut bm: BITMAP = zeroed();
    let (mw, mh) = if GetObjectW(color as _, size_of::<BITMAP>() as i32, &mut bm as *mut _ as *mut _) != 0 && bm.bmWidth > 0 && bm.bmHeight > 0 {
        (bm.bmWidth, bm.bmHeight)
    } else {
        (px, px)
    };
    // An all-transparent/empty bitmap paired with an all-zero mask renders as a solid black square in
    // GDI+ (`mac::bitmap_of`); return null so callers fall back to the target or system icon (#1033).
    if let Some(byte_len) = (mw as usize).checked_mul(mh as usize).and_then(|n| n.checked_mul(4)) {
        let mut bi: BITMAPINFO = zeroed();
        bi.bmiHeader = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: mw, biHeight: -mh, biPlanes: 1, biBitCount: 32, biCompression: 0, ..zeroed() };
        let mut argb = vec![0u8; byte_len];
        let dc = GetDC(null_mut());
        let got = if !dc.is_null() {
            let n = GetDIBits(dc, color, 0, mh as u32, argb.as_mut_ptr() as *mut _, &mut bi, DIB_RGB_COLORS);
            ReleaseDC(null_mut(), dc);
            n
        } else {
            0
        };
        if got > 0 && argb.iter().all(|&b| b == 0) {
            DeleteObject(color);
            return null_mut();
        }
    }
    let Some(len) = (mw as usize).div_ceil(16).checked_mul(2).and_then(|s| s.checked_mul(mh as usize)) else {
        DeleteObject(color);
        return null_mut();
    };
    let zeros = vec![0u8; len];
    let mask = CreateBitmap(mw, mh, 1, 1, zeros.as_ptr() as *const _); // match the actual colour bitmap dimensions
    if mask.is_null() {
        DeleteObject(color);
        return null_mut();
    }
    let ii = ICONINFO { fIcon: 1, xHotspot: 0, yHotspot: 0, hbmMask: mask, hbmColor: color };
    let ic = CreateIconIndirect(&ii);
    DeleteObject(mask);
    DeleteObject(color);
    ic
}

/// Recreate cached app icons after the size changes so they remain crisp.
pub(crate) unsafe fn reload_icons() {
    // pins and running windows of Store apps each look up their app id: one Apps folder listing serves them all
    APP_IDS.with(|ids| with_app_ids(ids, || reload_icons_now()));
}

unsafe fn reload_icons_now() {
    // Shell icon resolution can pump COM messages. Keep the old icons alive until all calls have returned.
    let keys: Vec<_> = PINS.with_borrow(|pins| pins.iter().map(|p| (p.lnk.clone(), p.target.clone())).collect());
    let loaded: Vec<_> = keys.into_iter().map(|(lnk, target)| {
        let icon = lnk_icon(&lnk, &target);
        (lnk, target, icon)
    }).collect();
    mac::forget_icons();
    icon_contrast::clear_cache();
    PINS.with_borrow_mut(|pins| {
        for (lnk, target, icon) in loaded {
            if icon.is_null() { continue; }
            if let Some(pin) = pins.iter_mut().find(|p| p.lnk == lnk && p.target == target) {
                if !pin.icon.is_null() { DestroyIcon(pin.icon); }
                pin.icon = icon;
            } else {
                DestroyIcon(icon);
            }
        }
    });
    EXE_ICONS.with_borrow_mut(|icons| {
        for icon in icons.values() {
            if !icon.is_null() { DestroyIcon(*icon); }
        }
        icons.clear();
        icons.shrink_to_fit();
    });
    paint::clear_exe_icons();
    thumbs::clear_exe_cards();
    AUMID_FAILS.with_borrow_mut(|m| m.clear());
    META.with_borrow_mut(|m| m.clear());
    fly::clear_icons();
    second::clear_icons();
    refresh_buttons();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unavailable_large_icon_retries_at_48_only_once() {
        for (requested, available, expected, sizes) in [
            (96, 48, Some(48), &[96, 48][..]),
            (96, 96, Some(96), &[96][..]),
            (48, 32, None, &[48][..]),
            (96, 32, None, &[96, 48][..]),
        ] {
            let mut asked = Vec::new();
            let icon = load_icon_at_size(requested, |size| { asked.push(size); (size <= available).then_some(size) });
            assert_eq!(icon, expected);
            assert_eq!(asked, sizes);
        }
    }
}
