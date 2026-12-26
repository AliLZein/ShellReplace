use std::{cell::RefCell, path::{Path, PathBuf}};
use windows::core::{Interface, HSTRING};
use windows::Win32::{System::Com::*, UI::Shell::{IShellLinkW, ShellLink}};

thread_local! { static PINS: RefCell<Option<Vec<String>>> = const { RefCell::new(None) }; }

fn file() -> PathBuf {
    Path::new(&std::env::var("APPDATA").unwrap_or_default()).join("topbar_dock.txt")
}

fn app_dir() -> String {
    let exe = std::env::current_exe().unwrap_or_default();
    exe.parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default()
}

pub fn list() -> Vec<String> {
    PINS.with_borrow_mut(|pins| {
        pins.get_or_insert_with(|| {
            let user = std::env::var("USERNAME").unwrap_or_default();
            std::fs::read_to_string(file())
                .or_else(|_| std::fs::read_to_string("dock.txt"))
                .unwrap_or_else(|_| crate::DEFAULT_APPS.into())
                .lines()
                .map(|l| {
                    let path = l.trim().replace("%USERNAME%", &user).replace("%APPDIR%", &app_dir());
                    // Without the WinRust tools built, use the built-in Files window.
                    if path.to_lowercase().ends_with("rust-explorer.exe") && !Path::new(&path).exists() {
                        std::env::current_exe()
                            .map(|p| p.to_string_lossy().into_owned())
                            .unwrap_or_else(|_| r"C:\Windows\explorer.exe".to_string())
                    } else {
                        path
                    }
                })
                .filter(|p| Path::new(p).exists())
                .collect()
        })
        .clone()
    })
}

/// The program a shortcut points to, so the dock can tell when it's running.
fn target(path: &str) -> Option<String> {
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).ok()?;
        link.cast::<IPersistFile>().ok()?.Load(&HSTRING::from(path), STGM_READ).ok()?;
        let mut buf = [0u16; 520];
        link.GetPath(&mut buf, std::ptr::null_mut(), 0).ok()?;
        let end = buf.iter().position(|c| *c == 0)?;
        let found = String::from_utf16_lossy(&buf[..end]);
        found.to_lowercase().ends_with(".exe").then_some(found)
    }
}

fn resolve(path: &str) -> String {
    let shortcut = path.to_lowercase().ends_with(".lnk");
    shortcut.then(|| target(path)).flatten().unwrap_or_else(|| path.to_string())
}

pub fn contains(path: &str) -> bool {
    let path = resolve(path);
    list().iter().any(|p| p.eq_ignore_ascii_case(&path))
}

/// Adds the item to the dock, or removes it if it's already there.
pub fn toggle(path: &str) {
    if path.is_empty() || path.starts_with("https:") || path.starts_with("steam:") {
        return;
    }
    let pinned = contains(path);
    let path = resolve(path);
    let mut pins = list();
    if pinned {
        pins.retain(|p| !p.eq_ignore_ascii_case(&path));
    } else {
        pins.push(path);
    }
    let _ = std::fs::write(file(), pins.join("\n"));
    PINS.set(Some(pins));
}
