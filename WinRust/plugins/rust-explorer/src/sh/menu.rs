use std::{ffi::c_void, path::{Path, PathBuf}};
use windows::{core::*, Win32::{Foundation::*, System::Ole::*, UI::{Shell::*, WindowsAndMessaging::*}}};
use super::{is_portable, bg_menu::folder_bg_context_menu, clip::selection_ui, menu_util::{CMIC_MASK_ASYNCOK, CMIC_MASK_NOASYNC, QUERY_TIMEOUT_MS, MenuMessages, SHELL_MENU_BUSY, MENU_HOST_REG, MenuMessagesGuard, strip_system_zip, hide_shell_pins, insert_extra_items, MenuChoice, command_verb, shell_verb_is_read_only, invoke_shell_verb, menu_host_proc, query_shell_menu}};
#[cfg(test)]
use super::{clip::ui, menu_util::{is_plain_command, query_populated}};

pub(super) enum MenuTarget {
    Selection(Vec<PathBuf>),
    FolderBg(PathBuf),
}

impl MenuTarget {
    fn is_portable(&self) -> bool {
        matches!(self, Self::Selection(paths) if paths.iter().any(is_portable))
    }
    unsafe fn context_menu(&self, hwnd: HWND, desktop: bool) -> Result<IContextMenu> {
        match self {
            Self::Selection(paths) => selection_ui(hwnd, paths, desktop),
            Self::FolderBg(dir) => unsafe { folder_bg_context_menu(hwnd, dir) },
        }
    }
    fn query_flags(&self, shift: bool) -> u32 {
        let base = match self { Self::Selection(_) => CMF_NORMAL, Self::FolderBg(_) => CMF_NORMAL | CMF_EXPLORE };
        if shift { base | CMF_EXTENDEDVERBS } else { base }
    }
    fn extra_at_bottom(&self) -> bool { matches!(self, Self::FolderBg(_)) }
    fn intercept_properties(&self) -> bool {
        match self { Self::Selection(paths) => !paths.is_empty(), Self::FolderBg(_) => true }
    }
    fn invoke_dir(&self) -> Option<&Path> {
        match self { Self::Selection(_) => None, Self::FolderBg(dir) => Some(dir.as_path()) }
    }
}

/// Runs the shell menu synchronously on the current thread (used for MTP portable items whose IShellItem lives in main TLS, or fallback).
unsafe fn show_inline(hwnd: HWND, target: &MenuTarget, extra: &[(u32, &str)], pt: POINT, shift: bool, desktop: bool, themed: bool, undoable: bool) -> Result<MenuChoice> {
    unsafe {
        let cm: IContextMenu = target.context_menu(hwnd, desktop)?;
        let menu = CreatePopupMenu()?;
        let mut popup = crate::menu::Popup::new(menu.0);
        query_shell_menu(&cm, menu, target.query_flags(shift))?;
        strip_system_zip(menu);
        if extra.iter().any(|&(id, _)| id == crate::MENU_PIN) { hide_shell_pins(&cm, menu); }
        insert_extra_items(menu, extra, target.extra_at_bottom());
        if themed { popup.apply_shell_theme(); }
        let msg = if crate::menu::themed_shell_active() { cm.cast::<IContextMenu3>().ok().map(MenuMessages::Themed) } else { None };
        let _guard = MenuMessagesGuard::set(msg.or_else(|| cm.cast::<IContextMenu2>().ok().map(MenuMessages::Native)));
        let _ = SetForegroundWindow(hwnd);
        let id = TrackPopupMenuEx(menu, TPM_RETURNCMD.0 | TPM_RIGHTBUTTON.0, pt.x, pt.y, hwnd, None).0;
        let _ = PostMessageW(Some(hwnd), WM_NULL, WPARAM(0), LPARAM(0));
        drop(_guard);
        if id == 0 || extra.iter().any(|e| e.0 as i32 == id) {
            return Ok(if id == 0 { MenuChoice::Dismissed } else { MenuChoice::Custom(id as u32) });
        }
        if id > 0 {
            if target.intercept_properties() && command_verb(&cm, id).as_deref() == Some("properties") {
                return Ok(MenuChoice::Custom(crate::MENU_PROPERTIES));
            }
            let verb = if undoable { command_verb(&cm, id) } else { None };
            match verb.as_deref() {
                Some("delete") => return Ok(MenuChoice::Delete),
                Some("rename") => return Ok(MenuChoice::Rename),
                Some("paste") => return Ok(MenuChoice::Paste),
                _ => {}
            }
            invoke_shell_verb(&cm, hwnd, id, pt, CMIC_MASK_ASYNCOK, target.invoke_dir())?;
            let mutates = undoable && !verb.as_deref().is_some_and(shell_verb_is_read_only);
            return Ok(MenuChoice::Shell { mutates });
        }
        Ok(MenuChoice::Dismissed)
    }
}

fn wait_menu_event(done_ev: windows_sys::Win32::Foundation::HANDLE, ready: &std::sync::atomic::AtomicBool, cancelled: &std::sync::atomic::AtomicBool, timeout_ms: u64) -> bool {
    use std::sync::atomic::Ordering::Relaxed;
    use windows_sys::Win32::UI::WindowsAndMessaging::*;
    let started = std::time::Instant::now();
    loop {
        let is_ready = ready.load(Relaxed);
        let wait_ms = if is_ready {
            100u32
        } else {
            let elapsed = started.elapsed().as_millis() as u64;
            if elapsed >= timeout_ms {
                cancelled.store(true, Relaxed);
                return false;
            }
            (timeout_ms - elapsed).min(50) as u32
        };
        let r = unsafe { MsgWaitForMultipleObjects(1, &done_ev, 0, wait_ms, QS_PAINT | QS_TIMER | QS_SENDMESSAGE | QS_KEY) };
        if r == 0 { return true; } // WAIT_OBJECT_0: worker finished
        unsafe {
            let mut msg: MSG = std::mem::zeroed();
            // Keep the main window painting and responsive to DWM/SendMessage while QueryContextMenu runs off-thread.
            while PeekMessageW(&mut msg, std::ptr::null_mut(), WM_PAINT, WM_PAINT, PM_REMOVE) != 0 { DispatchMessageW(&msg); }
            while PeekMessageW(&mut msg, std::ptr::null_mut(), WM_TIMER, WM_TIMER, PM_REMOVE) != 0 { DispatchMessageW(&msg); }
            while PeekMessageW(&mut msg, std::ptr::null_mut(), WM_KEYFIRST, WM_KEYLAST, PM_REMOVE) != 0 {
                if msg.message == WM_KEYDOWN && msg.wParam == 0x1B && !ready.load(Relaxed) {
                    cancelled.store(true, Relaxed);
                    return false;
                }
            }
            let _ = PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_NOREMOVE | PM_QS_SENDMESSAGE);
        }
    }
}

pub fn is_busy() -> bool { SHELL_MENU_BUSY.load(std::sync::atomic::Ordering::Relaxed) }

pub fn show(h: *mut c_void, paths: &[PathBuf], extra: &[(u32, &str)], at: Option<windows_sys::Win32::Foundation::POINT>, undoable: bool) -> Result<MenuChoice> {
    show_target(h, MenuTarget::Selection(paths.to_vec()), extra, at, undoable)
}

pub(super) fn show_target(h: *mut c_void, target: MenuTarget, extra: &[(u32, &str)], at: Option<windows_sys::Win32::Foundation::POINT>, undoable: bool) -> Result<MenuChoice> {
    use std::sync::{Arc, atomic::{AtomicBool, Ordering::Relaxed}, mpsc};
    use windows_sys::Win32::System::Threading::{CreateEventW, SetEvent};
    if SHELL_MENU_BUSY.swap(true, Relaxed) { return Ok(MenuChoice::Dismissed); }
    struct BusyGuard;
    impl Drop for BusyGuard { fn drop(&mut self) { SHELL_MENU_BUSY.store(false, Relaxed); } }
    let _busy = BusyGuard;
    crate::ui::dark_mode();

    unsafe {
        let hwnd = HWND(h);
        let pt = match at {
            Some(at) => POINT { x: at.x, y: at.y },
            None => { let mut pt = POINT::default(); GetCursorPos(&mut pt)?; pt }
        };
        let shift = windows_sys::Win32::UI::Input::KeyboardAndMouse::GetKeyState(0x10) < 0; // VK_SHIFT
        let desktop = crate::desk();
        let themed = desktop && crate::desktop_menu_theme().exists();
        if target.is_portable() {
            return show_inline(hwnd, &target, extra, pt, shift, desktop, themed, undoable);
        }

        struct EventHandle(usize);
        impl EventHandle {
            fn raw(&self) -> windows_sys::Win32::Foundation::HANDLE { self.0 as _ }
            fn set(&self) { unsafe { SetEvent(self.raw()); } }
        }
        impl Drop for EventHandle {
            fn drop(&mut self) { if self.0 != 0 { unsafe { windows_sys::Win32::Foundation::CloseHandle(self.raw()); } } }
        }

        let done_ev = CreateEventW(std::ptr::null(), 1, 0, std::ptr::null());
        if done_ev.is_null() { return show_inline(hwnd, &target, extra, pt, shift, desktop, themed, undoable); }
        let ev = Arc::new(EventHandle(done_ev as usize));
        let ev_w = Arc::clone(&ev);
        let main_raw = h as isize;
        let dpi = (crate::ui::sc(96) as u32).max(96);
        let extra_owned: Vec<(u32, String)> = extra.iter().map(|&(id, s)| (id, s.to_string())).collect();
        let ready = Arc::new(AtomicBool::new(false));
        let cancelled = Arc::new(AtomicBool::new(false));
        let (ready_w, cancel_w) = (Arc::clone(&ready), Arc::clone(&cancelled));
        let (tx, rx) = mpsc::channel::<Result<MenuChoice>>();
        let target_fallback = match &target {
            MenuTarget::Selection(p) => MenuTarget::Selection(p.clone()),
            MenuTarget::FolderBg(d) => MenuTarget::FolderBg(d.clone()),
        };

        let spawned = std::thread::Builder::new().name("rx-shell-menu".into()).spawn(move || {
            struct OleGuard(bool);
            impl Drop for OleGuard { fn drop(&mut self) { if self.0 { unsafe { OleUninitialize(); } } } }
            struct HostGuard(HWND);
            impl Drop for HostGuard { fn drop(&mut self) { if !self.0.0.is_null() { unsafe { let _ = DestroyWindow(self.0); } } } }

            let ole_ok = OleInitialize(None).is_ok();
            let _ole = OleGuard(ole_ok);
            crate::ui::set_dpi(dpi);
            let inst = windows_sys::Win32::System::LibraryLoader::GetModuleHandleW(std::ptr::null());
            let cls = crate::w("RxShellMenuHost");
            MENU_HOST_REG.call_once(|| {
                let wc = windows_sys::Win32::UI::WindowsAndMessaging::WNDCLASSW {
                    lpfnWndProc: Some(menu_host_proc), hInstance: inst, lpszClassName: cls.as_ptr(), ..std::mem::zeroed()
                };
                windows_sys::Win32::UI::WindowsAndMessaging::RegisterClassW(&wc);
            });
            let host_raw = windows_sys::Win32::UI::WindowsAndMessaging::CreateWindowExW(
                windows_sys::Win32::UI::WindowsAndMessaging::WS_EX_TOOLWINDOW,
                cls.as_ptr(), std::ptr::null(), windows_sys::Win32::UI::WindowsAndMessaging::WS_POPUP,
                pt.x, pt.y, 0, 0, std::ptr::null_mut(), std::ptr::null_mut(), inst, std::ptr::null(),
            );
            let host = HWND(host_raw);
            let _host = HostGuard(host);

            let signal = |res: Result<MenuChoice>| {
                let _ = tx.send(res);
                ev_w.set();
            };

            let built = (|| -> Result<(IContextMenu, crate::menu::Popup, HMENU)> {
                let cm: IContextMenu = target.context_menu(host, desktop)?;
                let menu = CreatePopupMenu()?;
                let popup = crate::menu::Popup::new(menu.0);
                query_shell_menu(&cm, menu, target.query_flags(shift))?;
                Ok((cm, popup, menu))
            })();

            let (cm, mut popup, menu) = match built {
                Ok(v) => v,
                Err(e) => { signal(Err(e)); return; }
            };
            if cancel_w.load(Relaxed) { return; }

            strip_system_zip(menu);
            if extra_owned.iter().any(|&(id, _)| id == crate::MENU_PIN) { hide_shell_pins(&cm, menu); }
            insert_extra_items(menu, &extra_owned, target.extra_at_bottom());
            if themed { popup.apply_shell_theme(); }
            let msg = if crate::menu::themed_shell_active() { cm.cast::<IContextMenu3>().ok().map(MenuMessages::Themed) } else { None };
            let _guard = MenuMessagesGuard::set(msg.or_else(|| cm.cast::<IContextMenu2>().ok().map(MenuMessages::Native)));

            ready_w.store(true, Relaxed);
            let _ = SetForegroundWindow(host);
            let id = TrackPopupMenuEx(menu, TPM_RETURNCMD.0 | TPM_RIGHTBUTTON.0, pt.x, pt.y, host, None).0;
            let _ = PostMessageW(Some(host), WM_NULL, WPARAM(0), LPARAM(0));
            drop(_guard);

            if id == 0 || extra_owned.iter().any(|e| e.0 as i32 == id) {
                if !desktop && GetForegroundWindow() == host {
                    let _ = SetForegroundWindow(HWND(main_raw as *mut c_void));
                }
                signal(Ok(if id == 0 { MenuChoice::Dismissed } else { MenuChoice::Custom(id as u32) }));
                return;
            }
            // the shell's "properties" verb fails from this host (the bin #1106, the desktop, folder windows #2625): ours opens it
            if target.intercept_properties() && command_verb(&cm, id).as_deref() == Some("properties") {
                signal(Ok(MenuChoice::Custom(crate::MENU_PROPERTIES)));
                return;
            }
            let verb = if undoable { command_verb(&cm, id) } else { None };
            let intercepted = match verb.as_deref() {
                Some("delete") => Some(MenuChoice::Delete),
                Some("rename") => Some(MenuChoice::Rename),
                Some("paste") => Some(MenuChoice::Paste),
                _ => None,
            };
            if let Some(choice) = intercepted {
                if !desktop && GetForegroundWindow() == host {
                    let _ = SetForegroundWindow(HWND(main_raw as *mut c_void));
                }
                signal(Ok(choice));
                return;
            }
            let mutates = undoable && !verb.as_deref().is_some_and(shell_verb_is_read_only);
            // Release the main UI thread immediately while InvokeCommand runs off-thread.
            signal(Ok(MenuChoice::Shell { mutates }));
            let _ = invoke_shell_verb(&cm, HWND(main_raw as *mut c_void), id, pt, CMIC_MASK_NOASYNC, target.invoke_dir());
            // Preserve any clipboard data (e.g. Copy / Cut / Copy as path) before OleUninitialize.
            let _ = OleFlushClipboard();
            let _ = PostMessageW(Some(HWND(main_raw as *mut c_void)), crate::WM_APP, WPARAM(0), LPARAM(0));
            drop(popup);
        });

        if spawned.is_err() {
            return show_inline(hwnd, &target_fallback, extra, pt, shift, desktop, themed, undoable);
        }
        let finished = wait_menu_event(ev.raw(), &ready, &cancelled, QUERY_TIMEOUT_MS);
        if !finished { return Err(E_ABORT.into()); }
        rx.recv().unwrap_or(Ok(MenuChoice::Dismissed))
    }
}

#[cfg(test)]
pub fn menu_dump(paths: &[PathBuf]) -> Vec<String> {
    use windows::Win32::UI::WindowsAndMessaging::{GetMenuItemCount, GetMenuItemID, GetMenuStringW, GetSubMenu, MF_BYPOSITION};
    fn walk(cm2: Option<&IContextMenu2>, m: HMENU, depth: usize, out: &mut Vec<String>) {
        unsafe {
            strip_system_zip(m);
            for i in 0..GetMenuItemCount(Some(m)).max(0) as u32 {
                let mut b = [0u16; 256];
                let n = GetMenuStringW(m, i, Some(&mut b), MF_BYPOSITION);
                out.push(format!("{}{} (id {})", "  ".repeat(depth), String::from_utf16_lossy(&b[..n.max(0) as usize]), GetMenuItemID(m, i as i32)));
                let sub = GetSubMenu(m, i as i32);
                if !sub.is_invalid() {
                    if let Some(c2) = cm2 { let _ = c2.HandleMenuMsg(0x0117, WPARAM(sub.0 as usize), LPARAM(0)); }
                    walk(cm2, sub, depth + 1, out);
                }
            }
        }
    }
    let mut out = vec![];
    unsafe {
        let cm: IContextMenu = ui(HWND::default(), paths).unwrap();
        let menu = CreatePopupMenu().unwrap();
        cm.QueryContextMenu(menu, 0, 1, 0x7FFF, CMF_NORMAL).ok().unwrap();
        let cm2 = cm.cast::<IContextMenu2>().ok();
        walk(cm2.as_ref(), menu, 0, &mut out);
    }
    out
}

#[cfg(test)]
mod menu_hang_tests {
    use super::*;
    use std::sync::{Arc, atomic::{AtomicBool, Ordering::Relaxed}};

    #[test]
    fn mixed_desktop_selection_keeps_same_named_files_distinct() {
        use std::fs;
        use super::super::drop_util::hdrop_paths;
        use windows::Win32::System::Com::IDataObject;

        super::super::init();
        let root = std::env::temp_dir().join(format!("rx-mixed-desktop-{}", std::process::id()));
        let paths = [root.join("user").join("same.txt"), root.join("public").join("same.txt")];
        for path in &paths {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, b"desktop selection fixture").unwrap();
        }
        unsafe {
            let data: IDataObject = selection_ui(HWND::default(), &paths, true).unwrap();
            let selected = hdrop_paths(&data).unwrap();
            let cm: IContextMenu = selection_ui(HWND::default(), &paths, true).unwrap();
            let menu = CreatePopupMenu().unwrap();
            let loaded = cm.QueryContextMenu(menu, 0, 1, 0x7FFF, CMF_NORMAL);
            let menu_items = GetMenuItemCount(Some(menu));
            DestroyMenu(menu).unwrap();
            // the shell answers with long names, TEMP may be a short one (RUNNER~1 on CI)
            let real = |v: &[PathBuf]| { let mut v: Vec<PathBuf> = v.iter().map(|p| fs::canonicalize(p).unwrap()).collect(); v.sort(); v };
            let (got, want) = (real(&selected), real(&paths));
            let search: IDataObject = selection_ui(HWND::default(), &paths, false).unwrap();
            let search = real(&hdrop_paths(&search).unwrap());
            fs::remove_dir_all(root).unwrap();
            assert_eq!(got, want);
            assert_eq!(search, want);
            loaded.ok().unwrap();
            assert!(menu_items > 0);
        }
    }

    #[test]
    fn plain_command_filter_skips_submenus_separators_and_owner_draw() {
        assert!(is_plain_command(MFT_STRING.0, false, 42));
        assert!(!is_plain_command(MFT_STRING.0, true, 42));
        assert!(!is_plain_command(MFT_SEPARATOR.0, false, 42));
        assert!(!is_plain_command(MFT_OWNERDRAW.0, false, 42));
        assert!(!is_plain_command(MFT_STRING.0, false, 0));
        assert!(!is_plain_command(MFT_STRING.0, false, 0x9001));
    }

    #[test]
    fn strip_menu_name_removes_matching_entry_case_insensitively() {
        unsafe {
            let m = CreatePopupMenu().unwrap();
            let a = crate::w("蓝牙设备");
            let b = crate::w("压缩(zipped)文件夹");
            let c = crate::w("桌面快捷方式");
            let _ = AppendMenuW(m, MF_STRING, 1, PCWSTR(a.as_ptr()));
            let _ = AppendMenuW(m, MF_STRING, 2, PCWSTR(b.as_ptr()));
            let _ = AppendMenuW(m, MF_STRING, 3, PCWSTR(c.as_ptr()));
            super::super::menu_util::strip_menu_name(m, "压缩(zipped)文件夹");
            assert_eq!(GetMenuItemCount(Some(m)), 2);
            assert_eq!(GetMenuItemID(m, 0), 1);
            assert_eq!(GetMenuItemID(m, 1), 3);
            let _ = DestroyMenu(m);
        }
    }

    #[test]
    fn wait_menu_event_times_out_and_cancels_hanging_query() {
        unsafe {
            let ev = windows_sys::Win32::System::Threading::CreateEventW(std::ptr::null(), 1, 0, std::ptr::null());
            let ready = Arc::new(AtomicBool::new(false));
            let cancelled = Arc::new(AtomicBool::new(false));
            assert!(!wait_menu_event(ev, &ready, &cancelled, 60));
            assert!(cancelled.load(Relaxed));
            windows_sys::Win32::Foundation::CloseHandle(ev);
        }
    }

    #[test]
    fn query_populated_keeps_partial_shell_menus_and_rejects_empty_failures() {
        assert!(query_populated(S_OK, 0));
        assert!(query_populated(HRESULT(0x0000_0070), 24));
        assert!(query_populated(E_FAIL, 5));
        assert!(!query_populated(E_FAIL, 0));
        assert!(!query_populated(E_FAIL, -1));
    }

    #[test]
    fn bat_file_context_menu_populates_shell_verbs() {
        super::super::init();
        let d = std::env::temp_dir().join(format!("rx-bat-menu-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let bat = d.join("Grammar Correct (2).bat");
        std::fs::write(&bat, "@echo off\r\necho hi\r\n").unwrap();
        unsafe {
            let cm: IContextMenu = selection_ui(HWND::default(), std::slice::from_ref(&bat), false).unwrap();
            let menu = CreatePopupMenu().unwrap();
            let hr = cm.QueryContextMenu(menu, 0, 1, 0x7FFF, CMF_NORMAL);
            let count = GetMenuItemCount(Some(menu));
            let mut verbs = Vec::new();
            for i in 0..count.max(0) {
                let id = GetMenuItemID(menu, i);
                if (1..=0x7FFF).contains(&id) {
                    if let Some(v) = command_verb(&cm, id as i32) { verbs.push(v); }
                }
            }
            let _ = DestroyMenu(menu);
            let _ = std::fs::remove_dir_all(&d);
            assert!(query_populated(hr, count));
            assert!(count > 0);
            assert!(verbs.iter().any(|v| v == "open"), "missing open verb: {verbs:?}");
            assert!(verbs.iter().any(|v| v == "edit"), "missing edit verb: {verbs:?}");
            assert!(verbs.iter().any(|v| v == "properties"), "missing properties verb: {verbs:?}");
        }
    }
}
