use std::{ffi::c_void, path::Path};
use windows::{core::*, Win32::{Foundation::*, UI::Shell::*}};
use super::{fileop::item, menu::{MenuTarget, show_target}, menu_util::MenuChoice};

/// Binds a real filesystem directory to Windows' native folder background `IContextMenu`
/// (`HKCR\Directory\Background\shell` and `shellex\ContextMenuHandlers`, #2882).
pub(super) unsafe fn folder_bg_context_menu(hwnd: HWND, dir: &Path) -> Result<IContextMenu> {
    let dir_buf = dir.to_path_buf();
    unsafe {
        let folder: IShellFolder = item(&dir_buf)?.BindToHandler(None, &BHID_SFObject)?;
        folder.CreateViewObject(hwnd)
    }
}

/// Shows Windows' native folder background Shell context menu for `dir` with `extra` appended at the bottom.
pub fn show_folder_bg(
    h: *mut c_void,
    dir: &Path,
    extra: &[(u32, &str)],
    at: Option<windows_sys::Win32::Foundation::POINT>,
) -> Result<MenuChoice> {
    show_target(h, MenuTarget::FolderBg(dir.to_path_buf()), extra, at, true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use windows::Win32::UI::WindowsAndMessaging::{CreatePopupMenu, DestroyMenu, GetMenuItemCount, GetMenuItemID};
    use super::super::menu_util::insert_extra_items;

    #[test]
    fn folder_bg_context_menu_binds_and_populates_real_temp_directory() {
        super::super::init();
        let dir = std::env::temp_dir().join(format!("rx-folder-bg-menu-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let (count, after_extra, last_id) = unsafe {
            let cm: IContextMenu = folder_bg_context_menu(HWND::default(), &dir).unwrap();
            let menu = CreatePopupMenu().unwrap();
            let loaded = cm.QueryContextMenu(menu, 0, 1, 0x7FFF, CMF_NORMAL | CMF_EXPLORE);
            let count = GetMenuItemCount(Some(menu));
            let extra = [(crate::MENU_BG_FULL, "Show full menu".to_string())];
            insert_extra_items(menu, &extra, true);
            let after_extra = GetMenuItemCount(Some(menu));
            let last_id = GetMenuItemID(menu, after_extra - 1);
            DestroyMenu(menu).unwrap();
            drop(cm);
            loaded.ok().unwrap();
            (count, after_extra, last_id)
        };

        let _ = fs::remove_dir_all(&dir);
        assert!(count > 0, "expected Windows folder background menu items, got {count}");
        assert_eq!(after_extra, count + 2, "expected separator + extra item appended at bottom");
        assert_eq!(last_id, crate::MENU_BG_FULL);
    }

    #[test]
    fn folder_bg_context_menu_rejects_missing_directory() {
        super::super::init();
        let missing = std::env::temp_dir().join(format!("rx-folder-bg-missing-{}", std::process::id()));
        let _ = fs::remove_dir_all(&missing);
        let res = unsafe { folder_bg_context_menu(HWND::default(), &missing) };
        assert!(res.is_err());
    }
}
