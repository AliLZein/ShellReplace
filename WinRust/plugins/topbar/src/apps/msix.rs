use super::*;

/// "c:\program files\windowsapps\claude_5.1.0.0_x64__pzs8\app\claude.exe" -> ("claude_pzs8", "app\claude.exe"):
/// the package family (name + publisher id, the same across versions) and the path inside the package folder.
pub(crate) fn msix_family(target: &str) -> Option<(String, String)> {
    let l = target.to_lowercase();
    let (_, tail) = l.split_once(r"\windowsapps\")?;
    let (folder, rest) = tail.split_once('\\')?;
    let parts: Vec<&str> = folder.split('_').collect(); // name_version_arch_resourceid_publisherid
    (parts.len() == 5).then(|| (format!("{}_{}", parts[0], parts[4]), rest.to_string()))
}

/// The FileDescription and ProductName of an exe's version resource, in that order (the name `mac::app_name` shows).
pub(crate) unsafe fn version_strings(exe: &str) -> Vec<String> {
    use windows_sys::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
    let mut names = vec![];
    let w = wide(exe);
    let size = GetFileVersionInfoSizeW(w.as_ptr(), null_mut());
    if size > 0 {
        let mut buf = vec![0u16; (size as usize).div_ceil(2)];
        if GetFileVersionInfoW(w.as_ptr(), 0, size, buf.as_mut_ptr() as _) != 0 {
            // the first language / code page the file lists
            let (mut p, mut n) = (null_mut(), 0u32);
            if VerQueryValueW(buf.as_ptr() as _, wide(r"\VarFileInfo\Translation").as_ptr(), &mut p, &mut n) != 0 && !p.is_null() && n >= 4 {
                let (lang, cp) = (std::ptr::read_unaligned(p as *const u16), std::ptr::read_unaligned((p as *const u16).add(1)));
                for key in ["FileDescription", "ProductName"] {
                    let q = wide(&format!(r"\StringFileInfo\{lang:04x}{cp:04x}\{key}"));
                    let (mut v, mut vn) = (null_mut(), 0u32);
                    if VerQueryValueW(buf.as_ptr() as _, q.as_ptr(), &mut v, &mut vn) != 0 && !v.is_null() && vn > 0 {
                        let units: Vec<u16> = (0..vn as usize)
                            .map(|i| std::ptr::read_unaligned((v as *const u16).add(i)))
                            .take_while(|&c| c != 0)
                            .collect();
                        let s = String::from_utf16_lossy(&units).trim().to_string();
                        if !s.is_empty() && s.chars().count() < 48 {
                            names.push(s);
                        }
                    }
                }
            }
        }
    }
    names
}

/// The names an exe gives itself: its file name and stem and its version strings. The Apps folder display name of an
/// app is one of these for the exe the package starts (#2072).
pub(crate) unsafe fn exe_names(exe: &str) -> Vec<String> {
    let mut names = vec![];
    let file = exe.rsplit('\\').next().unwrap_or(exe);
    if !file.is_empty() {
        names.push(file.to_string());
        if file.len() > 4 && file[file.len() - 4..].eq_ignore_ascii_case(".exe") {
            names.push(file[..file.len() - 4].to_string());
        }
    }
    names.extend(version_strings(exe));
    names
}

/// A pin of a Store (MSIX) app points into its versioned package folder, which is gone after every app update
/// ("Windows cannot find ...\Claude_5.11492.5.0_x64__...\claude.exe"). Re-points the .lnk to the installed version.
/// Returns the new target (lower-case), None if the target exists or is not in a package.
pub(crate) unsafe fn fix_msix_pin(lnk: &[u16], target: &str) -> Option<String> {
    if target.is_empty() || std::path::Path::new(target).exists() {
        return None;
    }
    let (family, rest) = msix_family(target)?;
    let new = package_dir(&family)?.join(rest);
    if !new.exists() {
        return None;
    }
    let new = new.to_string_lossy().to_lowercase();
    let sl: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
    let pf = sl.cast::<IPersistFile>().ok()?;
    pf.Load(PCWSTR(lnk.as_ptr()), STGM(0)).ok()?;
    sl.SetPath(PCWSTR(wide(&new).as_ptr())).ok()?;
    pf.Save(PCWSTR(lnk.as_ptr()), true).ok()?;
    Some(new)
}

pub(crate) unsafe fn package_dir(family: &str) -> Option<PathBuf> {
    use windows_sys::Win32::Storage::Packaging::Appx::{GetPackagePathByFullName, GetPackagesByPackageFamily};
    let fam = wide(family);
    let (mut count, mut len) = (0u32, 0u32);
    GetPackagesByPackageFamily(fam.as_ptr(), &mut count, null_mut(), &mut len, null_mut()); // sizes only
    if count == 0 {
        return None; // the app was uninstalled
    }
    let (mut names, mut buf) = (vec![null_mut::<u16>(); count as usize], vec![0u16; len as usize]);
    if GetPackagesByPackageFamily(fam.as_ptr(), &mut count, names.as_mut_ptr(), &mut len, buf.as_mut_ptr()) != 0 {
        return None;
    }
    let mut path = [0u16; 520];
    let mut plen = path.len() as u32;
    if GetPackagePathByFullName(names[0], &mut plen, path.as_mut_ptr()) != 0 {
        return None;
    }
    Some(PathBuf::from(wstr_of(&path)))
}

pub(crate) fn pin_order_file() -> PathBuf {
    appdata_file("topbar-pin-order.txt")
}

/// The pins' current order, one per line: the pin's key (target and arguments) when it has one, else its .lnk file
/// name - so a shortcut Windows renames, recreates or duplicates keeps its place after a restart.
pub(crate) unsafe fn save_pin_order() {
    let text: String = PINS.with_borrow(|p| p.iter().map(|x| {
        let k = pin_key(&x.lnk);
        let line = if k.0.is_empty() { std::path::Path::new(&wstr_of(&x.lnk)).file_name().unwrap_or_default().to_string_lossy().into_owned() } else { crate::pins::key_line(&k) };
        format!("{line}\n")
    }).collect());
    let _ = std::fs::write(pin_order_file(), text);
}

/// What makes two pins the same app: the target exe and its arguments, or the app id of a Store app (no file target).
/// ("", "") when neither is known.
pub(crate) unsafe fn pin_key(lnk: &[u16]) -> (String, String) {
    let target = lnk_target(lnk);
    if !target.is_empty() {
        return (target, lnk_args(lnk).to_lowercase());
    }
    let id = lnk_aumid(lnk).to_lowercase();
    (if id.is_empty() { id } else { format!("aumid:{id}") }, String::new())
}

/// The AppUserModelID a shortcut carries (Store and web app pins), "" if none.
pub(crate) unsafe fn lnk_aumid(lnk: &[u16]) -> String {
    use windows::{core::GUID, Win32::{Foundation::PROPERTYKEY, System::Com::{CoTaskMemFree, StructuredStorage::PropVariantToStringAlloc}, UI::Shell::PropertiesSystem::IPropertyStore}};
    (|| -> Option<String> {
        let sl: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        sl.cast::<IPersistFile>().ok()?.Load(PCWSTR(lnk.as_ptr()), STGM(0)).ok()?;
        let ps: IPropertyStore = sl.cast().ok()?;
        let key = PROPERTYKEY { fmtid: GUID::from_u128(0x9F4C2855_9F79_4B39_A8D0_E1D42DE1D5F3), pid: 5 }; // PKEY_AppUserModel_ID
        let v = ps.GetValue(&key).ok()?;
        let p = PropVariantToStringAlloc(&v).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s
    })()
    .unwrap_or_default()
}

/// A text property of a window's property store (PKEY_AppUserModel_*: 2 command, 3 icon, 4 name, 5 app id), "" if none.
pub(crate) unsafe fn win_text_prop(h: HWND, pid: u32) -> String {
    use windows::{core::GUID, Win32::{Foundation::{HWND as WHWND, PROPERTYKEY}, System::Com::{CoTaskMemFree, StructuredStorage::PropVariantToStringAlloc}, UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow}}};
    (|| -> Option<String> {
        let ps: IPropertyStore = SHGetPropertyStoreForWindow(WHWND(h)).ok()?;
        let key = PROPERTYKEY { fmtid: GUID::from_u128(0x9F4C2855_9F79_4B39_A8D0_E1D42DE1D5F3), pid };
        let p = PropVariantToStringAlloc(&ps.GetValue(&key).ok()?).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s
    })()
    .unwrap_or_default()
}

/// The icon resource ("file,index") a window names in PKEY_AppUserModel_RelaunchIconResource, "" if none.
pub(crate) unsafe fn win_relaunch_icon(h: HWND) -> String {
    win_text_prop(h, 3)
}

/// The app name a window names in PKEY_AppUserModel_RelaunchDisplayNameResource, "" if none.
pub(crate) unsafe fn win_relaunch_name(h: HWND) -> String {
    win_text_prop(h, 4)
}

/// "C:\x\app.ico,0" or "app.exe,-101" as the file and the icon's index in it.
pub(crate) fn icon_res(res: &str) -> (String, i32) {
    let (file, idx) = match res.rsplit_once(',') {
        Some((f, i)) if i.trim().parse::<i32>().is_ok() => (f, i.trim().parse::<i32>().unwrap_or(0)),
        _ => (res, 0),
    };
    (expand_env(file.trim().trim_matches('"')), idx)
}

/// An icon resource (see `icon_res`) rendered at `px` pixels; null if it cannot be loaded.
pub(crate) unsafe fn relaunch_icon(res: &str, px: i32) -> HICON {
    use windows_sys::Win32::UI::Shell::SHDefExtractIconW;
    let (file, idx) = icon_res(res);
    if file.is_empty() {
        return null_mut();
    }
    let mut big: HICON = null_mut();
    let hr = SHDefExtractIconW(wide(&file).as_ptr(), idx, 0, &mut big, null_mut(), px as u32 & 0xFFFF);
    if hr != 0 { null_mut() } else { big }
}

/// The AppUserModelID a window carries (Store apps, installed web apps), "" if none.
pub(crate) unsafe fn win_aumid(h: HWND) -> String {
    win_text_prop(h, 5).to_lowercase()
}
