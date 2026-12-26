//! Task Manager display names and toggles for packaged startup tasks.
use super::{APP, Item};
use winrust_common::{reg, startup::apps::tasks};

// StartupTaskState of Windows
const OFF_BY_USER: u32 = 1;
const ON: u32 = 2;

/// What `SHLoadIndirectString` needs for a text of a manifest; None: the text is no reference.
fn indirect(full: &str, text: &str) -> Option<String> {
    let key = text.strip_prefix("ms-resource:")?;
    let name = full.split('_').next()?;
    let uri = match key {
        k if k.starts_with("//") => text.to_string(),
        k if k.contains('/') => format!("ms-resource://{name}/{}", k.trim_start_matches('/')),
        k => format!("ms-resource://{name}/Resources/{k}"),
    };
    Some(format!("@{{{full}?{uri}}}"))
}

fn load_indirect(source: &str) -> Option<String> {
    #[link(name = "shlwapi")]
    unsafe extern "system" {
        fn SHLoadIndirectString(source: *const u16, out: *mut u16, len: u32, reserved: *mut std::ffi::c_void) -> i32;
    }
    let mut buf = [0u16; 512];
    if unsafe { SHLoadIndirectString(super::w(source).as_ptr(), buf.as_mut_ptr(), buf.len() as u32, std::ptr::null_mut()) } < 0 {
        return None;
    }
    let text = String::from_utf16_lossy(&buf[..buf.iter().position(|&c| c == 0)?]);
    (!text.trim().is_empty() && !text.starts_with('@')).then_some(text)
}

/// The name to show: the task's own, else the package's, else the last part of the package name ("YourPhone").
fn title(full: &str, task: &str, package: &str) -> String {
    let shown = |t: &str| match indirect(full, t) {
        Some(source) => load_indirect(&source),
        None => (!t.trim().is_empty()).then(|| t.to_string()),
    };
    shown(task).or_else(|| shown(package)).unwrap_or_else(|| {
        let name = full.split('_').next().unwrap_or(full);
        name.rsplit('.').next().unwrap_or(name).to_string()
    })
}

pub(super) fn apps() -> Vec<(String, Item)> {
    tasks().into_iter().map(|t| {
        let item = Item { name: title(&t.full, &t.title, &t.package), command: t.command(), source: APP, enabled: t.enabled };
        (t.key, item)
    }).collect()
}

/// The state to write; Err(1260) when a policy decides (ERROR_ACCESS_DISABLED_BY_POLICY).
fn changed(state: u32, on: bool) -> Result<u32, u32> {
    match state {
        0..=2 => Ok(if on { ON } else { OFF_BY_USER }),
        _ => Err(1260),
    }
}

pub(super) fn set(it: &Item, on: bool) -> Result<(), u32> {
    const GONE: u32 = 2; // ERROR_FILE_NOT_FOUND: removed or updated since the list was read
    let (key, _) = apps().into_iter().find(|a| a.1.key() == it.key()).ok_or(GONE)?;
    let state = changed(reg::get_dword(&key, "State").ok_or(GONE)?, on)?;
    if reg::set_dword(&key, "State", state) { Ok(()) } else { Err(5) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resource_names_of_a_package() {
        let full = "Microsoft.YourPhone_1.2.3.4_x64__8wekyb3d8bbwe";
        assert_eq!(indirect(full, "ms-resource:AppName").unwrap(), format!("@{{{full}?ms-resource://Microsoft.YourPhone/Resources/AppName}}"));
        assert_eq!(indirect(full, "ms-resource:Main/AppName").unwrap(), format!("@{{{full}?ms-resource://Microsoft.YourPhone/Main/AppName}}"));
        assert_eq!(indirect(full, "ms-resource://X/R/N").unwrap(), format!("@{{{full}?ms-resource://X/R/N}}"));
        assert_eq!(indirect(full, "Phone Link"), None);
        // no such package here: the text cannot be loaded, and a reference must never be shown
        assert_eq!(title(full, "ms-resource:No", "Phone Link"), "Phone Link");
        assert_eq!(title(full, "", ""), "YourPhone");
    }

    #[test]
    fn states_are_those_of_windows() {
        assert_eq!((changed(0, true), changed(2, false), changed(1, true)), (Ok(ON), Ok(OFF_BY_USER), Ok(ON)));
        assert_eq!((changed(3, true), changed(4, false)), (Err(1260), Err(1260)));
    }

    #[test]
    #[ignore = "reads the Store apps of this PC and prints them with the time it took"]
    fn live_apps() {
        for _ in 0..3 {
            let t = std::time::Instant::now();
            let n = apps().len();
            println!("{n} startup tasks in {:?}", t.elapsed());
        }
        for (key, i) in apps() {
            println!("{} | {} | {} | {}", i.enabled, i.name, key, i.command);
        }
        let t = std::time::Instant::now();
        println!("whole list: {} in {:?}", super::super::list().len(), t.elapsed());
    }
}
