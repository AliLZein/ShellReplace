//! Pins of windows that name how to start their app again: web apps and profiles of a browser. They run in the browser's
//! exe, whose own command line says nothing about them, so the window's properties are pinned, as Windows' taskbar does (#2098).

use super::*;
use windows::Win32::{Foundation::PROPERTYKEY, System::Com::StructuredStorage::PROPVARIANT, UI::Shell::{PropertiesSystem::IPropertyStore, SHLoadIndirectString}};

/// What a window says its pin should be (PKEY_AppUserModel_Relaunch*).
#[derive(Debug, PartialEq)]
pub(crate) struct Relaunch {
    id: String, // as the window writes it, not lower-case
    exe: String,
    args: String,
    name: String,
    icon: String, // "file,index", "" for the exe's own
}

/// A command line as (program, arguments): the quoted path, else the first words that together are a file (a path with
/// spaces nobody quoted). None when it starts no file (`shell:::{...}`).
fn split_command(line: &str, is_file: impl Fn(&str) -> bool) -> Option<(&str, &str)> {
    let line = line.trim();
    let (exe, args) = match line.strip_prefix('"') {
        Some(r) => r.split_once('"').filter(|x| is_file(x.0))?,
        None => line.match_indices(' ').map(|x| x.0).chain([line.len()]).map(|i| line.split_at(i)).find(|x| is_file(x.0))?,
    };
    Some((exe, args.trim()))
}

/// The app's name as a file name.
fn pin_name(name: &str) -> String {
    let s: String = name.trim().chars().take(80).map(|c| if c.is_control() || r#"\/:*?"<>|"#.contains(c) { '_' } else { c }).collect();
    let s = s.trim_end_matches([' ', '.']);
    if s.is_empty() { "App".into() } else { s.into() }
}

/// What the window `w` wants pinned. Windows' rule: an app id, a command and a name, or the window is pinned as its program.
pub(crate) unsafe fn relaunch_of(w: HWND) -> Option<Relaunch> {
    let prop = |pid| Some(win_text_prop(w, pid)).filter(|s| !s.trim().is_empty());
    let (id, command, mut name) = (prop(5)?, prop(2)?, prop(4)?);
    let (exe, args) = split_command(&command, |p| {
        let p = expand_env(p);
        let p = std::path::Path::new(&p);
        p.is_absolute() && p.is_file()
    })?;
    if name.starts_with('@') {
        let mut b = [0u16; 512]; // "@C:\app.dll,-101": a string resource
        SHLoadIndirectString(PCWSTR(wide(&name).as_ptr()), &mut b, None).ok()?;
        name = wstr_of(&b);
    }
    Some(Relaunch { exe: expand_env(exe), args: args.into(), icon: win_relaunch_icon(w), id, name })
}

/// Writes the shortcut Windows' taskbar would make for it.
unsafe fn write_link(r: &Relaunch, file: &std::path::Path) -> windows::core::Result<()> {
    let sl: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
    sl.SetPath(PCWSTR(wide(&r.exe).as_ptr()))?;
    sl.SetArguments(PCWSTR(wide(&r.args).as_ptr()))?;
    let (icon, index) = icon_res(&r.icon);
    if !icon.is_empty() {
        sl.SetIconLocation(PCWSTR(wide(&icon).as_ptr()), index)?;
    }
    let ps: IPropertyStore = sl.cast()?;
    let key = PROPERTYKEY { fmtid: windows::core::GUID::from_u128(0x9F4C2855_9F79_4B39_A8D0_E1D42DE1D5F3), pid: 5 }; // PKEY_AppUserModel_ID
    ps.SetValue(&key, &PROPVARIANT::from(r.id.as_str()))?;
    ps.Commit()?;
    sl.cast::<IPersistFile>()?.Save(PCWSTR(wide(&file.to_string_lossy()).as_ptr()), true)
}

/// Pins the app a window named, under its own name, icon and app id. Already pinned = nothing.
pub(crate) unsafe fn pin_relaunch(r: &Relaunch) {
    if PINS.with_borrow(|p| p.iter().any(|p| p.aumid.eq_ignore_ascii_case(&r.id))) {
        return;
    }
    let _ = std::fs::create_dir_all(pin_dir());
    let Some(file) = free_pin_file(&pin_name(&r.name)) else { return };
    if write_link(r, &file).is_err() {
        return;
    }
    let lnk = wide(&file.to_string_lossy());
    forget_unpinned(&pin_key(&lnk));
    let target = lnk_target(&lnk);
    let pin = new_pin(lnk, &target, r.args.clone(), false);
    PINS.with_borrow_mut(|p| p.push(pin));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_relaunch_command_is_split_at_its_program() {
        let files = [r"C:\Program Files (x86)\Microsoft\Edge\Application\msedge_proxy.exe", r"C:\Chrome\chrome.exe"];
        let args = r#"--profile-directory="Profile 2" --app-id=abc --app-url=https://www.netflix.com/"#;
        let is_file = |p: &str| files.contains(&p);
        for exe in files {
            assert_eq!(split_command(&format!("\"{exe}\" {args}"), is_file), Some((exe, args)));
            assert_eq!(split_command(&format!("{exe} {args}"), is_file), Some((exe, args)), "also without quotes");
            assert_eq!(split_command(exe, is_file), Some((exe, "")));
        }
        for none in ["", "\"", r#""C:\gone\app.exe" --x"#, "shell:::{ED228FDF-9EA8-4870-83B1-96B02CFE0D52}"] {
            assert_eq!(split_command(none, is_file), None, "{none}");
        }
    }

    #[test]
    fn an_app_name_becomes_a_file_name() {
        assert_eq!(pin_name("Netflix"), "Netflix");
        assert_eq!(pin_name(r#" A/B: "C"? Inc. "#), "A_B_ _C__ Inc");
        assert_eq!(pin_name(" ... "), "App");
        assert_eq!(pin_name(&"网".repeat(200)).chars().count(), 80);
    }

    /// A window that names its app like Edge's web apps do: what is read from it, written and read back at the next start.
    #[test]
    fn a_web_app_window_is_pinned_as_the_web_app() {
        use windows::Win32::UI::Shell::PropertiesSystem::SHGetPropertyStoreForWindow;
        let exe = std::env::current_exe().unwrap().to_string_lossy().into_owned();
        let icon = expand_env(r"%windir%\regedit.exe");
        let args = r#"--profile-directory="Profile 2" --app-id=AbC"#;
        let file = std::env::temp_dir().join(format!("winrust-webapp-pin-{}.lnk", std::process::id()));
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok().unwrap();
            let w = CreateWindowExW(0, wide("STATIC").as_ptr(), null(), 0, 0, 0, 0, 0, null_mut(), null_mut(), null_mut(), null());
            assert!(!w.is_null());
            let ps: IPropertyStore = SHGetPropertyStoreForWindow(windows::Win32::Foundation::HWND(w)).unwrap();
            let set = |pid, text: &str| {
                let key = PROPERTYKEY { fmtid: windows::core::GUID::from_u128(0x9F4C2855_9F79_4B39_A8D0_E1D42DE1D5F3), pid };
                ps.SetValue(&key, &PROPVARIANT::from(text)).unwrap();
            };
            set(5, "Netflix.WebApp");
            assert_eq!(relaunch_of(w), None, "an app id alone does not say how to start it");
            set(2, &format!("\"{exe}\" {args}"));
            assert_eq!(relaunch_of(w), None, "command and name count only together");
            set(4, "Netflix");
            set(3, &format!("{icon},1"));
            let r = relaunch_of(w).unwrap();
            assert_eq!(r, Relaunch { id: "Netflix.WebApp".into(), exe: exe.clone(), args: args.into(), name: "Netflix".into(), icon: format!("{icon},1") });
            for pid in 2..=5 {
                ps.SetValue(&PROPERTYKEY { fmtid: windows::core::GUID::from_u128(0x9F4C2855_9F79_4B39_A8D0_E1D42DE1D5F3), pid }, &PROPVARIANT::default()).unwrap();
            }
            drop(ps);
            DestroyWindow(w);

            write_link(&r, &file).unwrap();
            let lnk = wide(&file.to_string_lossy());
            let sl: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
            sl.cast::<IPersistFile>().unwrap().Load(PCWSTR(lnk.as_ptr()), STGM(0)).unwrap();
            let (mut b, mut index) = ([0u16; 520], 0);
            sl.GetIconLocation(&mut b, &mut index).unwrap();
            assert_eq!((expand_env(&wstr_of(&b)).to_lowercase(), index), (icon.to_lowercase(), 1));
            assert_eq!(pin_key(&lnk), (exe.to_lowercase(), args.to_lowercase()));
            let pins = load_pin_files(vec![file.clone()], None, false);
            let p = &pins[0];
            assert_eq!((pins.len(), p.aumid.as_str(), &p.target, p.args.as_str()), (1, "netflix.webapp", &exe.to_lowercase(), args));
            DestroyIcon(p.icon);
        }
        std::fs::remove_file(file).unwrap();
    }
}
