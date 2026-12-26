//! Store startup tasks. Only declarations still present in the newest installed package count.
use crate::reg;
use quick_xml::{Reader, XmlVersion, events::{BytesStart, Event}};
use std::{collections::HashMap, path::Path};

const STATES: &str = r"HKCU\Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\SystemAppData";
const PACKAGES: &str = r"HKCU\Software\Classes\Local Settings\Software\Microsoft\Windows\CurrentVersion\AppModel\Repository\Packages";

pub struct Task {
    pub key: String,
    pub enabled: bool,
    pub full: String,
    pub package: String,
    pub title: String,
    pub exe: String,
    pub args: String,
    /// A distinct desktop helper must run its own command instead of opening the main app.
    pub aumid: Option<String>,
}

impl Task {
    pub fn command(&self) -> String {
        let space = if self.args.is_empty() { "" } else { " " };
        format!("\"{}\"{space}{}", self.exe, self.args)
    }
}

// StartupTaskState: enabled by user or by policy.
pub fn is_on(state: u32) -> bool {
    matches!(state, 2 | 4)
}

#[derive(Debug, PartialEq)]
struct Declared {
    id: String,
    title: String,
    exe: String,
    args: String,
    app: Option<String>,
}

fn attributes<'a>(tag: &'a BytesStart) -> Option<HashMap<&'a str, String>> {
    tag.attributes().map(|a| {
        let a = a.ok()?;
        let name = std::str::from_utf8(a.key.local_name().into_inner()).ok()?;
        Some((name, a.normalized_value(XmlVersion::Implicit1_0).ok()?.into_owned()))
    }).collect()
}

fn executable(path: String) -> Option<String> {
    let path = path.replace('/', "\\");
    if !path.to_ascii_lowercase().ends_with(".exe") || path.contains([':', '"', '<', '>', '|', '?', '*', '\0'])
        || path.split('\\').any(|part| part.is_empty() || part.ends_with(['.', ' '])) {
        return None;
    }
    Some(path)
}

fn declaration(tags: &[BytesStart]) -> Option<Declared> {
    let [pkg, apps, app, extensions, ext, task] = tags else { return None };
    if pkg.local_name().as_ref() != b"Package" || apps.local_name().as_ref() != b"Applications"
        || app.local_name().as_ref() != b"Application" || extensions.local_name().as_ref() != b"Extensions"
        || ext.local_name().as_ref() != b"Extension" {
        return None;
    }
    let mut ext = attributes(ext)?;
    if ext.get("Category")? != "windows.startupTask" { return None; }
    let mut app = attributes(app)?;
    let mut task = attributes(task)?;
    let id = task.remove("TaskId")?;
    let app_id = app.remove("Id")?;
    if id.trim().is_empty() || app_id.trim().is_empty() { return None; }
    let main = app.remove("Executable").and_then(executable);
    let exe = match ext.remove("Executable") {
        Some(path) => executable(path)?,
        None => main.clone()?,
    };
    Some(Declared {
        id, title: task.remove("DisplayName").unwrap_or_default(),
        app: main.is_some_and(|p| p.to_lowercase() == exe.to_lowercase()).then_some(app_id),
        exe, args: ext.remove("Parameters").unwrap_or_default(),
    })
}

fn declared(xml: &str) -> Vec<Declared> {
    let mut reader = Reader::from_str(xml);
    reader.config_mut().expand_empty_elements = true;
    let (mut tags, mut out) = (vec![], vec![]);
    loop {
        match reader.read_event() {
            Ok(Event::Start(tag)) => {
                let task = tag.local_name().as_ref() == b"StartupTask";
                tags.push(tag);
                if task && let Some(d) = declaration(&tags) { out.push(d); }
            }
            Ok(Event::End(_)) => { tags.pop(); }
            Ok(Event::Eof) if tags.is_empty() => return out,
            Ok(Event::Eof) | Err(_) => return vec![],
            _ => {}
        }
    }
}

/// `Name_Version_Arch_Resource_Publisher` as (family `Name_Publisher`, version). None: a language or scale package.
fn family(full: &str) -> Option<(String, Vec<u32>)> {
    let [name, version, _, resource, publisher] = full.split('_').collect::<Vec<_>>()[..] else { return None };
    matches!(resource, "" | "neutral").then(|| (format!("{name}_{publisher}"), version.split('.').map(|n| n.parse().unwrap_or(0)).collect()))
}

fn newest(packages: Vec<String>) -> HashMap<String, (Vec<u32>, String)> {
    let mut latest = HashMap::new();
    for full in packages {
        if let Some((family, version)) = family(&full) {
            let entry = (version, full);
            if latest.get(&family).is_none_or(|old| old < &entry) {
                latest.insert(family, entry);
            }
        }
    }
    latest
}

/// Includes disabled tasks for Task Manager. Ignore stale state keys left by package updates.
pub fn tasks() -> Vec<Task> {
    let mut out = vec![];
    for (family, (_, full)) in newest(reg::subkeys(PACKAGES)) {
        let states: Vec<(String, u32)> = reg::subkeys(&format!(r"{STATES}\{family}")).into_iter()
            .filter_map(|task| reg::get_dword(&format!(r"{STATES}\{family}\{task}"), "State").map(|s| (task, s))).collect();
        if states.is_empty() {
            continue;
        }
        let key = format!(r"{PACKAGES}\{full}");
        let Some(root) = reg::get_text(&key, "PackageRootFolder") else { continue };
        if !Path::new(&root).is_absolute() { continue; }
        let Ok(xml) = std::fs::read_to_string(Path::new(&root).join("AppxManifest.xml")) else { continue };
        let package = reg::get_text(&key, "DisplayName").unwrap_or_default();
        for d in declared(&xml) {
            let Some((_, state)) = states.iter().find(|s| s.0.eq_ignore_ascii_case(&d.id)) else { continue };
            out.push(Task {
                key: format!(r"{STATES}\{family}\{}", d.id), enabled: is_on(*state),
                full: full.clone(), package: package.clone(), title: d.title,
                exe: Path::new(&root).join(d.exe).to_string_lossy().into_owned(), args: d.args,
                aumid: d.app.map(|id| format!("{family}!{id}")),
            });
        }
    }
    out.sort_by(|a, b| a.key.cmp(&b.key));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const MANIFEST: &str = r#"<?xml version="1.0"?><Package><Applications>
        <Application Id="App" Executable="App.exe"><Extensions>
            <uap:Extension Category="windows.protocol"><uap:Protocol Name="x"/></uap:Extension>
            <uap5:Extension Category="windows.startupTask"><uap5:StartupTask TaskId="Own.Start" Enabled="true" DisplayName='ms-resource:AppName' /></uap5:Extension>
        </Extensions></Application>
        <Application Id="Tray" Executable="Other.exe"><Extensions>
            <desktop:Extension Category="windows.startupTask" Executable="app/Tray.exe" uap10:Parameters="--a &amp; b" EntryPoint="Windows.FullTrustApplication">
                <desktop:StartupTask TaskId="Tray" Enabled="false" DisplayName="Tom &amp; Co" /></desktop:Extension>
            <uap5:Extension Category="windows.appExecutionAlias"/><StartupTask TaskId="Stray"/>
        </Extensions></Application></Applications></Package>"#;

    #[test]
    fn a_manifest_gives_its_startup_tasks() {
        assert_eq!(declared(MANIFEST), [
            Declared { id: "Own.Start".into(), title: "ms-resource:AppName".into(), exe: "App.exe".into(), args: "".into(), app: Some("App".into()) },
            Declared { id: "Tray".into(), title: "Tom & Co".into(), exe: r"app\Tray.exe".into(), args: "--a & b".into(), app: None },
        ]);
        let same = MANIFEST.replace("app/Tray.exe", "OTHER.EXE");
        assert_eq!(declared(&same)[1].app.as_deref(), Some("Tray"));
        assert!(declared(&MANIFEST[..MANIFEST.len() - 1]).is_empty());
        assert_eq!(declared(&MANIFEST.replace("Id=\"App\"", "")).len(), 1);
        assert!(declared(&MANIFEST.replace("TaskId", "Missing")).is_empty());
    }

    #[test]
    fn a_start_page_can_have_an_explicit_helper() {
        let xml = MANIFEST.replace("Executable=\"Other.exe\"", "StartPage=\"index.html\"")
            .replace("Executable=\"App.exe\"", "StartPage=\"app.html\"");
        assert_eq!(declared(&xml), [Declared {
            id: "Tray".into(), title: "Tom & Co".into(), exe: r"app\Tray.exe".into(), args: "--a & b".into(), app: None,
        }]);
    }

    #[test]
    fn helpers_stay_inside_the_package() {
        for bad in ["", "x.cmd", "../x.exe", r"a\..\x.exe", r"\x.exe", "C:x.exe", "C:/x.exe", "//server/x.exe", "x.exe:stream.exe", "x&quot;.exe"] {
            assert_eq!(declared(&MANIFEST.replace("app/Tray.exe", bad)).len(), 1, "{bad}");
        }
    }

    #[test]
    fn package_names_split_into_family_and_version() {
        let (family_name, new) = family("SpotifyAB.SpotifyMusic_1.314.3042.0_x64__zpdnekdrzrea0").unwrap();
        assert_eq!(family_name, "SpotifyAB.SpotifyMusic_zpdnekdrzrea0");
        assert!(new > family("SpotifyAB.SpotifyMusic_1.99.0.0_x64__zpdnekdrzrea0").unwrap().1, "versions compare as numbers");
        assert_eq!(family("A.B_1.0.0.0_neutral_split.language-pl_abc"), None);
        assert_eq!(family("junk"), None);
    }

    #[test]
    fn newer_version_wins_even_if_the_old_one_was_listed_last() {
        let versions = newest(vec!["A_1.10.0.0_x64__p".into(), "A_1.9.0.0_x64__p".into()]);
        assert_eq!(versions["A_p"].1, "A_1.10.0.0_x64__p");
        assert_eq!([0, 1, 2, 3, 4, 5].map(is_on), [false, false, true, false, true, false]);
    }
}
