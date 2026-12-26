//! App discovery helpers: filtering, deduplication, and Start menu shortcut scanning.
#![allow(unsafe_op_in_unsafe_fn)]
use crate::*;
use crate::openwith::App;
use windows::{
    Win32::{
        Storage::FileSystem::WIN32_FIND_DATAW,
        System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistFile, STGM_READ},
        UI::Shell::{IShellLinkW, ShellLink},
    },
    core::{HSTRING, Interface},
};

// ---------- pure parts ----------

/// The apps whose name contains `q`, any case (an empty `q`: all), as indexes into `apps`.
pub(super) fn filter(apps: &[App], q: &str) -> Vec<usize> {
    let q = q.trim().to_lowercase();
    apps.iter().enumerate().filter(|(_, a)| q.is_empty() || a.name.to_lowercase().contains(&q)).map(|(i, _)| i).collect()
}

/// Both sources as one list: by name, a program that is in two of them (same name, or the same exe) once. The first group wins.
pub(super) fn merge(groups: Vec<Vec<App>>) -> Vec<App> { crate::openwith::ordered(groups.into_iter().flatten().collect(), |a| (&a.name, &a.exe)) }

/// Whether a Start menu shortcut called `name` that points to `target` is an app to offer: a program (.exe), not an uninstaller, an
/// installer or the Windows installer's launcher. (Help and web shortcuts point to no .exe.)
pub(super) fn is_app_target(name: &str, target: &str) -> bool {
    let target = target.to_lowercase();
    let Some(stem) = target.rsplit(['\\', '/']).next().and_then(|f| f.strip_suffix(".exe")) else { return false };
    !(stem.starts_with("unins") || stem.contains("uninstall") || matches!(stem, "setup" | "install" | "installer" | "msiexec") || name.to_lowercase().contains("uninstall"))
}

// ---------- the Start menu ----------

fn walk(dir: &Path, out: &mut Vec<PathBuf>, depth: u32) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() { if depth < 8 { walk(&p, out, depth + 1); } }
        else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("lnk")) { out.push(p); }
    }
}

fn text_of(buf: &[u16]) -> String { String::from_utf16_lossy(&buf[..buf.iter().position(|&c| c == 0).unwrap_or(buf.len())]) }

/// The desktop programs of the Start menu (both Programs folders, subfolders too), by their shortcuts.
pub(super) unsafe fn start_apps() -> Vec<App> {
    let mut files = vec![];
    for v in ["ProgramData", "APPDATA"] {
        if let Some(d) = env::var_os(v) { walk(&PathBuf::from(d).join(r"Microsoft\Windows\Start Menu\Programs"), &mut files, 0); }
    }
    let Ok(link) = CoCreateInstance::<_, IShellLinkW>(&ShellLink, None, CLSCTX_INPROC_SERVER) else { return vec![] };
    let Ok(saved) = link.cast::<IPersistFile>() else { return vec![] };
    let mut apps = vec![];
    for f in files {
        if saved.Load(&HSTRING::from(f.as_os_str()), STGM_READ).is_err() { continue; }
        let (mut buf, mut fd) = ([0u16; 520], WIN32_FIND_DATAW::default());
        if link.GetPath(&mut buf, &mut fd, 0).is_err() { continue; }
        let (target, name) = (text_of(&buf), f.file_stem().map_or(String::new(), |n| n.to_string_lossy().into_owned()));
        if !is_app_target(&name, &target) || !Path::new(&target).is_file() { continue; }
        let (mut ibuf, mut index) = ([0u16; 520], 0i32);
        let own = if link.GetIconLocation(&mut ibuf, &mut index).is_ok() { Some(text_of(&ibuf)).filter(|p| Path::new(p).is_file()).map(|p| (p, index)) } else { None };
        apps.push(App { name, icon: own.or_else(|| Some((target.clone(), 0))), exe: target, program: true });
    }
    apps
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(name: &str, exe: &str, program: bool) -> App { App { name: name.into(), exe: exe.into(), icon: None, program } }
    fn names(v: &[App]) -> Vec<&str> { v.iter().map(|a| a.name.as_str()).collect() }

    #[test]
    fn the_search_is_a_substring_of_the_name_in_any_case() {
        let v = vec![app("Notepad", "", false), app("Visual Studio Code", "", false), app("WordPad", "", true)];
        assert_eq!(filter(&v, "PAD"), vec![0, 2]);
        assert_eq!(filter(&v, "  studio "), vec![1]);
        assert_eq!(filter(&v, ""), vec![0, 1, 2]);
        assert!(filter(&v, "zzz").is_empty());
    }

    #[test]
    fn both_sources_merge_by_name_and_by_exe_and_the_first_one_wins() {
        let known = vec![app("Notepad", r"C:\Program Files\WindowsApps\Notepad.exe", false), app("Visual Studio Code", r"C:\Code\Code.exe", false)];
        let start = vec![app("notepad", r"C:\Windows\notepad.exe", true), app("Code", r"c:\code\CODE.EXE", true), app("Paint", r"C:\Windows\mspaint.exe", true), app("7-Zip", r"C:\7z\7zFM.exe", true)];
        let all = merge(vec![known, start]);
        assert_eq!(names(&all), vec!["7-Zip", "Notepad", "Paint", "Visual Studio Code"]);
        assert!(!all[1].program && !all[3].program && all[2].program);
    }

    #[test]
    fn only_programs_that_are_apps_come_from_the_start_menu() {
        assert!(is_app_target("Paint", r"C:\Windows\System32\mspaint.exe"));
        assert!(is_app_target("Tool", r"C:\Tools\SetupTool.EXE"));
        assert!(!is_app_target("Uninstall Foo", r"C:\Foo\foo.exe"));
        assert!(!is_app_target("Foo", r"C:\Foo\unins000.exe"));
        assert!(!is_app_target("Foo", r"C:\Windows\System32\msiexec.exe"));
        assert!(!is_app_target("Foo", r"C:\Foo\setup.exe"));
        assert!(!is_app_target("Foo help", r"C:\Foo\foo.chm"));
        assert!(!is_app_target("Foo", ""));
    }
}
