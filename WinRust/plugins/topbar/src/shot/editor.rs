use super::*;

use super::upload::{is_video};

/// Puts a picture file on the clipboard as a bitmap (which the clipboard then owns).
pub(super) unsafe fn copy_image(file: &std::path::Path) -> bool {
    use windows_sys::Win32::Graphics::GdiPlus::{GdipCreateBitmapFromFile, GdipCreateHBITMAPFromBitmap, GdipDisposeImage, GpBitmap};
    use windows_sys::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, SetClipboardData};
    let mut bm: *mut GpBitmap = null_mut();
    if GdipCreateBitmapFromFile(wide(&file.to_string_lossy()).as_ptr(), &mut bm) != 0 || bm.is_null() {
        return false;
    }
    let mut hb: HBITMAP = null_mut();
    let ok = GdipCreateHBITMAPFromBitmap(bm as _, &mut hb, 0xFF00_0000) == 0 && !hb.is_null();
    GdipDisposeImage(bm as _);
    if !ok {
        return false;
    }
    let mut ok = false;
    if crate::hist::open_clipboard(BAR.load(Relaxed) as HWND) {
        EmptyClipboard();
        ok = !SetClipboardData(2, hb as _).is_null(); // CF_BITMAP: the clipboard owns the bitmap from here on
        CloseClipboard();
    }
    if !ok {
        DeleteObject(hb);
    }
    ok
}

/// Opens a saved screenshot in the user's session via `--edit` (falls back to direct `edit`).
pub(crate) unsafe fn open_editor(file: &std::path::Path) {
    // The notice window has WS_EX_NOACTIVATE, so grant foreground permission before launching the editor.
    AllowSetForegroundWindow(u32::MAX);
    // An elevated bar with a non-elevated session token hands opening to a short-lived `topbar --edit` helper running
    // with the desktop user's token (Store apps cannot activate properly under an elevated or runas basic-user token).
    if winrust_common::proc::elevated() && winrust_common::launch::has_session_user_token() {
        let own = std::env::current_exe()
            .map(|exe| winrust_common::launch::executable_args(&exe, &["--edit", &file.to_string_lossy()]))
            .unwrap_or(false);
        if own {
            return;
        }
    }
    if BAR.load(Relaxed) != 0 {
        let owned = file.to_path_buf();
        if shared::spawn(move || { unsafe { edit(&owned); } }) {
            return;
        }
    }
    edit(file);
}

/// Opens a picture for editing: in Snipping Tool (its window is made for marking a screenshot up, copying and sharing
/// it), else in Paint, else in whatever edits or opens such a file. A recording opens in the video player. `topbar --edit <file>` does the same.
pub(crate) unsafe fn edit(file: &std::path::Path) -> bool {
    let com = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    let ok = edit_inner(file);
    if com.is_ok() {
        windows::Win32::System::Com::CoUninitialize();
    }
    ok
}

unsafe fn edit_inner(file: &std::path::Path) -> bool {
    let video = is_video(file);
    if !video {
        let subkey = open_with_subkey(file);
        let mut candidates = editor_candidates(&open_with_apps(&subkey));
        if candidates.is_empty() && subkey != r".png\OpenWithProgids" {
            candidates = editor_candidates(&open_with_apps(r".png\OpenWithProgids"));
        }
        for (class, aumid) in candidates {
            if activate_for_file(&aumid, file) || shell_execute_sync(file, "open", Some(&class)) {
                return true;
            }
        }
    }
    let verbs: &[&str] = if video { &["open"] } else { &["edit", "open"] };
    verbs.iter().any(|verb| shell_execute_sync(file, verb, None))
}

/// Activates a Store app synchronously for `file` via `IApplicationActivationManager::ActivateForFile`.
unsafe fn activate_for_file(aumid: &str, file: &std::path::Path) -> bool {
    use windows::Win32::UI::Shell::{
        ApplicationActivationManager, IApplicationActivationManager, IShellItem, IShellItemArray,
        SHCreateItemFromParsingName, SHCreateShellItemArrayFromShellItem,
    };
    let abs = std::path::absolute(file).unwrap_or_else(|_| file.to_path_buf());
    let path = wide(&abs.to_string_lossy());
    let Ok(item) = SHCreateItemFromParsingName::<_, _, IShellItem>(PCWSTR(path.as_ptr()), None) else {
        return false;
    };
    let Ok(items) = SHCreateShellItemArrayFromShellItem::<_, IShellItemArray>(&item) else {
        return false;
    };
    let Ok(mgr) = CoCreateInstance::<_, IApplicationActivationManager>(&ApplicationActivationManager, None, CLSCTX_ALL) else {
        return false;
    };
    mgr.ActivateForFile(PCWSTR(wide(aumid).as_ptr()), &items, PCWSTR(wide("open").as_ptr())).is_ok()
}

/// `ShellExecuteExW` flags: always wait synchronously for COM `DelegateExecute` and suppress error dialogs.
fn shell_exec_flags(with_class: bool) -> u32 {
    use windows_sys::Win32::UI::Shell::{SEE_MASK_CLASSNAME, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC};
    let base = SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI;
    if with_class { base | SEE_MASK_CLASSNAME } else { base }
}

/// Runs `ShellExecuteExW` synchronously so a short-lived `topbar --edit` process does not exit before activation finishes.
unsafe fn shell_execute_sync(file: &std::path::Path, verb: &str, class: Option<&str>) -> bool {
    use windows_sys::Win32::UI::Shell::{SHELLEXECUTEINFOW, ShellExecuteExW};
    let (path, verb) = (wide(&file.to_string_lossy()), wide(verb));
    let class_w = class.map(wide);
    let mut i: SHELLEXECUTEINFOW = zeroed();
    i.cbSize = size_of::<SHELLEXECUTEINFOW>() as u32;
    i.fMask = shell_exec_flags(class_w.is_some());
    i.lpVerb = verb.as_ptr();
    i.lpFile = path.as_ptr();
    if let Some(c) = &class_w {
        i.lpClass = c.as_ptr();
    }
    i.nShow = SW_SHOWNORMAL;
    ShellExecuteExW(&mut i) != 0
}

/// Registry subkey under `HKCR` listing OpenWith ProgIDs for `file`'s extension (defaults to `.png\OpenWithProgids`).
fn open_with_subkey(file: &std::path::Path) -> String {
    match file.extension().and_then(|e| e.to_str()) {
        Some(ext) if !ext.is_empty() && ext.bytes().all(|b| b.is_ascii_alphanumeric()) => {
            format!(".{}\\OpenWithProgids", ext.to_ascii_lowercase())
        }
        _ => r".png\OpenWithProgids".to_string(),
    }
}

/// The apps that offer to open files registered under `subkey`: each `(ProgID, AppUserModelID)`.
unsafe fn open_with_apps(subkey: &str) -> Vec<(String, String)> {
    use windows_sys::Win32::System::Registry::*;
    let mut k = null_mut();
    if RegOpenKeyExW(HKEY_CLASSES_ROOT, wide(subkey).as_ptr(), 0, KEY_READ, &mut k) != 0 {
        return Vec::new();
    }
    let mut out = Vec::new();
    for i in 0u32.. {
        let (mut name, mut n) = ([0u16; 256], 256u32);
        let rc = RegEnumValueW(k, i, name.as_mut_ptr(), &mut n, null(), null_mut(), null_mut(), null_mut());
        if rc == ERROR_MORE_DATA {
            continue;
        }
        if rc != 0 {
            break;
        }
        let class = String::from_utf16_lossy(&name[..n as usize]);
        if class.is_empty() {
            continue;
        }
        let (mut app, mut len) = ([0u16; 260], 520u32);
        let key = wide(&format!(r"{class}\Application"));
        if RegGetValueW(HKEY_CLASSES_ROOT, key.as_ptr(), wide("AppUserModelID").as_ptr(), RRF_RT_REG_SZ, null_mut(), app.as_mut_ptr().cast(), &mut len) == 0 {
            let app = String::from_utf16_lossy(&app[..(len as usize / 2).min(app.len())]);
            let app = app.trim_end_matches('\0');
            if !app.is_empty() {
                out.push((class, app.to_string()));
            }
        }
    }
    RegCloseKey(k);
    out
}

/// Matching `(class, aumid)` pairs that edit a screenshot, in priority order: Snipping Tool before Paint.
fn editor_candidates(apps: &[(String, String)]) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for want in ["microsoft.screensketch_", "microsoft.paint_"] {
        for (class, app) in apps {
            if app.to_ascii_lowercase().starts_with(want) && !out.iter().any(|(_, seen)| seen.eq_ignore_ascii_case(app)) {
                out.push((class.clone(), app.clone()));
            }
        }
    }
    out
}

/// Which of them edits a screenshot: Snipping Tool before Paint.
#[cfg(test)]
pub(crate) fn editor_class(apps: &[(String, String)]) -> Option<String> {
    editor_candidates(apps).into_iter().next().map(|(class, _)| class)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;
    use windows_sys::Win32::UI::Shell::{SEE_MASK_CLASSNAME, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC};

    #[test]
    fn editor_candidates_prioritize_snipping_tool_then_paint_and_ignore_viewers() {
        let app = |class: &str, id: &str| (class.to_string(), id.to_string());
        let all = [
            app("AppXphotos", "Microsoft.Windows.Photos_8wekyb3d8bbwe!App"),
            app("AppXpaint", "MICROSOFT.PAINT_8wekyb3d8bbwe!App"),
            app("AppXsnip", "microsoft.screensketch_8wekyb3d8bbwe!App"),
            app("AppXsnipDup", "Microsoft.ScreenSketch_8wekyb3d8bbwe!App"),
        ];
        assert_eq!(
            editor_candidates(&all),
            vec![
                app("AppXsnip", "microsoft.screensketch_8wekyb3d8bbwe!App"),
                app("AppXpaint", "MICROSOFT.PAINT_8wekyb3d8bbwe!App"),
            ]
        );
        // .webp on Win11 26H2 registers Paint and Photos (not ScreenSketch)
        let webp = [
            app("AppXphotos", "Microsoft.Windows.Photos_8wekyb3d8bbwe!App"),
            app("AppXpaint", "Microsoft.Paint_8wekyb3d8bbwe!App"),
        ];
        assert_eq!(editor_candidates(&webp), vec![app("AppXpaint", "Microsoft.Paint_8wekyb3d8bbwe!App")]);
        // Only viewers present -> empty
        assert!(editor_candidates(&webp[..1]).is_empty());
    }

    #[test]
    fn open_with_subkey_follows_extension_and_defaults_to_png() {
        assert_eq!(open_with_subkey(Path::new(r"C:\shots\a.png")), r".png\OpenWithProgids");
        assert_eq!(open_with_subkey(Path::new(r"C:\shots\a.PNG")), r".png\OpenWithProgids");
        assert_eq!(open_with_subkey(Path::new(r"C:\shots\a.jpg")), r".jpg\OpenWithProgids");
        assert_eq!(open_with_subkey(Path::new(r"C:\shots\a.webp")), r".webp\OpenWithProgids");
        assert_eq!(open_with_subkey(Path::new(r"C:\shots\noext")), r".png\OpenWithProgids");
        assert_eq!(open_with_subkey(Path::new("shot.пнг")), r".png\OpenWithProgids");
    }

    #[test]
    fn shell_exec_flags_always_wait_synchronously_without_ui() {
        let plain = shell_exec_flags(false);
        assert_eq!(plain & SEE_MASK_NOASYNC, SEE_MASK_NOASYNC);
        assert_eq!(plain & SEE_MASK_FLAG_NO_UI, SEE_MASK_FLAG_NO_UI);
        assert_eq!(plain & SEE_MASK_CLASSNAME, 0);

        let with_class = shell_exec_flags(true);
        assert_eq!(with_class & SEE_MASK_NOASYNC, SEE_MASK_NOASYNC);
        assert_eq!(with_class & SEE_MASK_FLAG_NO_UI, SEE_MASK_FLAG_NO_UI);
        assert_eq!(with_class & SEE_MASK_CLASSNAME, SEE_MASK_CLASSNAME);
    }
}
