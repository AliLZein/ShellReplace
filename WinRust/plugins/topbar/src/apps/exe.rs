use super::*;
use super::winfilter::{hidden_app_score, is_tray_main_window, is_vcl_proxy_window, too_small, visible_listable, WinFacts};

pub(crate) unsafe fn exe_of(h: HWND) -> String {
    let mut pid = 0u32;
    GetWindowThreadProcessId(h, &mut pid);
    if let Some(e) = EXE_CACHE.with_borrow(|c| c.get(&(h as usize)).filter(|(p, e)| *p == pid && !e.is_empty()).map(|(_, e)| e.clone())) {
        return e;
    }
    let p = OpenProcess(0x1000, 0, pid); // PROCESS_QUERY_LIMITED_INFORMATION
    if p.is_null() {
        return String::new();
    }
    let (mut b, mut n) = ([0u16; 520], 520u32);
    let ok = QueryFullProcessImageNameW(p, 0, b.as_mut_ptr(), &mut n);
    CloseHandle(p);
    let exe = if ok == 0 { String::new() } else { String::from_utf16_lossy(&b[..n as usize]).to_lowercase() };
    EXE_CACHE.with_borrow_mut(|c| {
        if c.len() > 512 {
            c.clear(); // closed windows never leave on their own
        }
        c.insert(h as usize, (pid, exe.clone()));
    });
    exe
}

/// Full exe path of the process that owns the window, keeping the case the file system reports (for showing/copying to the user).
pub(crate) unsafe fn exe_raw(h: HWND) -> String {
    let mut pid = 0u32;
    GetWindowThreadProcessId(h, &mut pid);
    let p = OpenProcess(0x1000, 0, pid); // PROCESS_QUERY_LIMITED_INFORMATION
    if p.is_null() {
        return String::new();
    }
    let (mut b, mut n) = ([0u16; 520], 520u32);
    let ok = QueryFullProcessImageNameW(p, 0, b.as_mut_ptr(), &mut n);
    CloseHandle(p);
    if ok == 0 { String::new() } else { String::from_utf16_lossy(&b[..n as usize]) }
}

/// A window's class name. 128 UTF-16 units: the old 32-char buffer cut longer classes (Qt, Chromium, helpers) short.
unsafe fn window_class(h: HWND) -> String {
    let mut buf = [0u16; 128];
    let n = GetClassNameW(h, buf.as_mut_ptr(), buf.len() as i32).max(0) as usize;
    String::from_utf16_lossy(&buf[..n.min(buf.len())])
}

/// A window's title, long enough to match helper titles such as "DWM Notification Window" or Qt tray sinks.
unsafe fn window_title(h: HWND) -> String {
    let mut buf = [0u16; 128];
    let n = GetWindowTextW(h, buf.as_mut_ptr(), buf.len() as i32).max(0) as usize;
    String::from_utf16_lossy(&buf[..n.min(buf.len())])
}

/// Whether `owner` is VCL's hidden `TApplication` window: Delphi/C++Builder forms are owned by that visible,
/// zero-height `WS_EX_APPWINDOW` proxy, so the forms themselves must stand for the app on the bar (`TFormMain`
/// has a real frame and rect). The proxy class is rejected as a helper in `winfilter::is_helper_window`.
unsafe fn owner_is_vcl_proxy(owner: HWND) -> bool {
    !owner.is_null() && is_vcl_proxy_window(&window_class(owner), GetWindowLongW(owner, GWL_EXSTYLE) as u32)
}

pub(crate) unsafe extern "system" fn collect(h: HWND, lp: LPARAM) -> i32 {
    if IsWindowVisible(h) == 0 {
        return 1;
    }
    let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
    let mut cloaked = 0u32; // UWP windows that are suspended / on another desktop are visible but cloaked
    DwmGetWindowAttribute(h, 14, &mut cloaked as *mut _ as *mut _, 4);
    let class = window_class(h);
    let title_len = GetWindowTextLengthW(h);
    let title = if title_len > 0 { window_title(h) } else { String::new() };
    let owner = GetWindow(h, GW_OWNER);
    let facts = WinFacts {
        class: &class,
        title: &title,
        has_title: title_len > 0,
        ex,
        style: GetWindowLongW(h, GWL_STYLE) as u32,
        owned: !owner.is_null(),
        owner_vcl_proxy: owner_is_vcl_proxy(owner),
        cloaked: cloaked != 0,
        skipped: SKIP.with_borrow(|s| s.contains(&h)),
        iconic: IsIconic(h) != 0,
        width: 0,
        height: 0,
        hung: false,
    };
    if !visible_listable(&facts) {
        return 1;
    }
    let mut r: RECT = std::mem::zeroed();
    if GetWindowRect(h, &mut r) != 0 && too_small(&WinFacts { width: r.right - r.left, height: r.bottom - r.top, ..facts }) {
        return 1;
    }
    (*(lp as *mut Vec<HWND>)).push(h);
    1
}

/// Shared with `winrust_common::desktop` (Win+D) so taskbar, Alt+Tab, and Show Desktop apply one rule.
#[cfg(test)]
pub(crate) use winrust_common::window_list::app_style;

/// Whether `exe` or the process `pid` has a tray icon registered with the bar. Such an app restores its own window
/// from the tray when its shortcut is launched; we must not force-show its hidden helper or Chromium/CEF window.
pub(crate) unsafe fn app_has_tray_icon(exe: &str, pid: u32) -> bool {
    let name = exe.rsplit('\\').next().unwrap_or(exe);
    TAPPS.with_borrow(|t| t.iter().any(|x| !x.hwnd.is_null() && (x.pid == pid || x.key.eq_ignore_ascii_case(name))))
}

/// A hidden top-level main window of `exe` that can stand for the app, plus whether it is that app's tray main
/// window (#1948). `collect` only lists visible windows, so a pinned app hidden by ShowWindow looks "not running";
/// a click would launch a second instance, which a single-instance app forwards to the hidden one and exits, and
/// nothing appears (#1193). Message sinks, tray helper windows, overlays and tiny placeholders are skipped and the
/// best real app frame wins; the caller decides launch vs. show (see `hidden_pin_action`).
pub(crate) unsafe fn hidden_window_of(exe: &str) -> Option<(HWND, bool)> {
    struct Find { exe: String, best: Option<(u64, HWND, bool)> }
    unsafe extern "system" fn find(h: HWND, lp: LPARAM) -> i32 {
        let f = &mut *(lp as *mut Find);
        if IsWindowVisible(h) != 0 || exe_of(h) != f.exe {
            return 1;
        }
        let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
        let mut cloaked = 0u32;
        DwmGetWindowAttribute(h, 14, &mut cloaked as *mut _ as *mut _, 4);
        let class = window_class(h);
        let title_len = GetWindowTextLengthW(h);
        let title = if title_len > 0 { window_title(h) } else { String::new() };
        let mut wp: WINDOWPLACEMENT = std::mem::zeroed();
        wp.length = std::mem::size_of::<WINDOWPLACEMENT>() as u32;
        let placed = GetWindowPlacement(h, &mut wp) != 0;
        let (width, height) = if placed {
            (wp.rcNormalPosition.right - wp.rcNormalPosition.left, wp.rcNormalPosition.bottom - wp.rcNormalPosition.top)
        } else {
            (0, 0)
        };
        let owner = GetWindow(h, GW_OWNER);
        let facts = WinFacts {
            class: &class,
            title: &title,
            has_title: title_len > 0,
            ex,
            style: GetWindowLongW(h, GWL_STYLE) as u32,
            owned: !owner.is_null(),
            owner_vcl_proxy: owner_is_vcl_proxy(owner),
            cloaked: cloaked != 0,
            skipped: SKIP.with_borrow(|s| s.contains(&h)),
            iconic: IsIconic(h) != 0,
            width,
            height,
            hung: IsHungAppWindow(h) != 0,
        };
        let Some(score) = hidden_app_score(&facts) else { return 1; };
        let tray_main = is_tray_main_window(&facts);
        if f.best.is_none_or(|(best, _, _)| score > best) {
            f.best = Some((score, h, tray_main));
        }
        1
    }
    let mut f = Find { exe: exe.to_string(), best: None };
    EnumWindows(Some(find), &mut f as *mut _ as LPARAM);
    f.best.map(|(_, h, tray_main)| (h, tray_main))
}

/// "%windir%\explorer.exe" -> "C:\Windows\explorer.exe" (unknown variables stay as they are).
/// A Run-box command ("cmd", "%appdata%", "control") as a real path the shell can draw an icon for: environment
/// variables expanded, a bare name looked up on PATH like Win+R does. Anything else comes back as it was.
pub(super) unsafe fn resolve_cmd(s: &str) -> String {
    use windows_sys::Win32::Storage::FileSystem::SearchPathW;
    let e = expand_env(s);
    if e.contains(['\\', '/', ':']) {
        return e;
    }
    let mut b = [0u16; 520];
    let n = SearchPathW(null(), wide(&e).as_ptr(), wide(".exe").as_ptr(), b.len() as u32, b.as_mut_ptr(), null_mut()) as usize;
    if n > 0 && n < b.len() { String::from_utf16_lossy(&b[..n]) } else { e }
}

pub(crate) fn expand_env(s: &str) -> String {
    let parts: Vec<&str> = s.split('%').collect();
    let mut out = String::new();
    for (i, p) in parts.iter().enumerate() {
        match std::env::var(p) {
            // odd pieces sit between two '%': a variable name
            Ok(v) if i % 2 == 1 && i + 1 < parts.len() => out.push_str(&v),
            _ if i % 2 == 1 && i + 1 < parts.len() => out.push_str(&format!("%{p}%")),
            _ if i % 2 == 1 => out.push_str(&format!("%{p}")), // a lone '%' with nothing to close it
            _ => out.push_str(p),
        }
    }
    out
}

/// Target exe of a shortcut, as written in the link, "" if it has none (e.g. Store apps).
pub(crate) unsafe fn lnk_path(lnk: &[u16]) -> String {
    read_link(lnk, None, None)
}

/// Start needs both fields. Load the shortcut once and share the result across its list passes.
pub(crate) unsafe fn read_link(lnk: &[u16], has_args: Option<&mut bool>, factory: Option<&windows::Win32::System::Com::IClassFactory>) -> String {
    (|| -> Option<String> {
        let sl: IShellLinkW = match factory {
            Some(f) => f.CreateInstance(None),
            None => CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER),
        }.ok()?;
        sl.cast::<IPersistFile>().ok()?.Load(PCWSTR(lnk.as_ptr()), STGM(0)).ok()?;
        if let Some(args) = has_args {
            let mut buf = [0u16; 2048];
            *args = sl.GetArguments(&mut buf).is_ok() && buf[0] != 0;
        }
        let mut b = [0u16; 520];
        sl.GetPath(&mut b, null_mut(), 0).ok()?;
        let path = String::from_utf16_lossy(&b[..b.iter().position(|&c| c == 0)?]);
        if !path.is_empty() {
            return Some(path);
        }
        // shell links without a file target (the File Explorer pin) usually take their icon from the app's exe:
        // "%windir%\explorer.exe,0" -> match the app's windows by that exe
        let mut idx = 0;
        sl.GetIconLocation(&mut b, &mut idx).ok()?;
        let icon = String::from_utf16_lossy(&b[..b.iter().position(|&c| c == 0)?]);
        let icon = expand_env(&icon);
        icon.ends_with(".exe").then_some(icon)
    })()
    .unwrap_or_default()
}

/// Target exe of a shortcut (lower-case), "" if it has none (e.g. Store apps).
pub(crate) unsafe fn lnk_target(lnk: &[u16]) -> String {
    lnk_path(lnk).to_lowercase()
}
